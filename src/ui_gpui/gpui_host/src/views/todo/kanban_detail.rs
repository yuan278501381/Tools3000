// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban_detail.rs — 独立看板工作台右侧任务详情抽屉
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Datelike, Local, NaiveDate};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use tools3000_todo_engine::{
    offset_iso_date, resolve_effective_status_id, today_iso_date, KanbanStatus, LIST_GLOBAL_BOARD,
    LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::{push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{flat_divider, BTN_H_COMPACT, R_CARD, R_CONTROL};

use super::detail_pane::{describe_due_date_i18n, format_reminder_display_i18n};
use super::kanban_window::{
    status_color_hex, KanbanAppView, KanbanPopover, KANBAN_DETAIL_WIDTH_DIP,
};

impl KanbanAppView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_status_pills(
        &self,
        prefix: &'static str,
        board_id: &str,
        statuses: &[KanbanStatus],
        active_sid: &str,
        task_id: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut pills: Vec<gpui_kit::AnyElement> = Vec::with_capacity(statuses.len());
        for st in statuses {
            let active = st.id == active_sid;
            let hex = status_color_hex(&st.color);
            let bid = board_id.to_string();
            let sid = st.id.clone();
            let tid = task_id.to_string();
            pills.push(
                h_dir()
                    .id(SharedString::from(format!("{prefix}-{}-{}", st.id, tid)))
                    .h(px(26.0))
                    .px(px(8.0))
                    .gap(px(5.0))
                    .rounded(px(99.0))
                    .items_center()
                    .cursor_pointer()
                    .bg(if active {
                        hex_alpha(hex, if pal.dark { 0x33 } else { 0x1A })
                    } else {
                        pal.window_bg
                    })
                    .border_1()
                    .border_color(if active {
                        hex_alpha(hex, 0xFF)
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_kanban_drop(&tid, &bid, &sid, cx);
                    }))
                    .child(div().size(px(7.0)).rounded(px(99.0)).bg(hex_alpha(hex, 0xFF)))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh(&st.name)),
                    )
                    .into_any_element(),
            );
        }
        h_dir()
            .w_full()
            .gap(px(5.0))
            .flex_wrap()
            .children(pills)
            .into_any_element()
    }

    pub(super) fn render_detail_drawer(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let task_id = self.selected_task_id.as_deref()?;
        let task = self.store.get_task(task_id)?.clone();

        let global_statuses = self.store.global_kanban_statuses();
        let active_global_id = resolve_effective_status_id(&task, &global_statuses, true);
        let has_custom_project = self
            .store
            .database()
            .lists
            .iter()
            .any(|l| l.id == task.list_id);
        let project_statuses = if has_custom_project {
            self.store.kanban_statuses_for_list(&task.list_id)
        } else {
            Vec::new()
        };
        let active_project_id = if has_custom_project {
            resolve_effective_status_id(&task, &project_statuses, false)
        } else {
            String::new()
        };
        let project_pills_el = has_custom_project.then(|| {
            self.render_status_pills(
                "kb-det-pst",
                &task.list_id,
                &project_statuses,
                &active_project_id,
                &task.id,
                pal,
                cx,
            )
        });
        // 项目下的任务只维护项目看板状态；仅未归属项目的任务展示全局看板状态
        let global_pills_el = (!has_custom_project).then(|| {
            self.render_status_pills(
                "kb-det-gst",
                LIST_GLOBAL_BOARD,
                &global_statuses,
                &active_global_id,
                &task.id,
                pal,
                cx,
            )
        });

        let lists = self.store.database().lists.clone();
        let tid_open_todo = task.id.clone();
        let list_open_todo = task.list_id.clone();
        let tid_done = task.id.clone();
        let tid_imp = task.id.clone();
        let tid_myday = task.id.clone();
        let tid_due_today = task.id.clone();
        let tid_due_tmrw = task.id.clone();
        let tid_due_week = task.id.clone();
        let tid_due_clear = task.id.clone();
        let tid_rem_clear = task.id.clone();
        let tid_del = task.id.clone();

        let now = Local::now();
        let today = now.date_naive();
        let (due_label, _) = describe_due_date_i18n(&task.due_date, today, task.completed);
        let reminder_info = format_reminder_display_i18n(&task.reminder_at, now);
        let due_open_date = NaiveDate::parse_from_str(&task.due_date, "%Y-%m-%d").unwrap_or(today);
        let due_open_y = due_open_date.year();
        let due_open_m = due_open_date.month();
        let tid_due_cal = task.id.clone();

        let current_list_name = if task.list_id == LIST_TASKS {
            i18n::tr_zh_str("收集箱")
        } else {
            lists
                .iter()
                .find(|l| l.id == task.list_id)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| i18n::tr_zh_str("收集箱"))
        };
        let current_list_hex = lists
            .iter()
            .find(|l| l.id == task.list_id)
            .map(|l| status_color_hex(&l.color));
        let tid_list_select = task.id.clone();

        let mut step_rows: Vec<gpui_kit::AnyElement> = Vec::with_capacity(task.steps.len());
        for step in &task.steps {
            let tid_t = task.id.clone();
            let sid_t = step.id.clone();
            let tid_d = task.id.clone();
            let sid_d = step.id.clone();
            step_rows.push(
                h_dir()
                    .w_full()
                    .gap(px(7.0))
                    .items_center()
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-step-chk-{}", step.id)))
                            .size(px(15.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if step.completed {
                                pal.accent
                            } else {
                                pal.border_strong
                            })
                            .bg(if step.completed {
                                pal.accent
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.store.toggle_step(&tid_t, &sid_t) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                cx.notify();
                            }))
                            .when(step.completed, |d| {
                                d.child(lucide_svg("check", 9.5).text_color(pal.on_accent))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if step.completed {
                                pal.text_muted
                            } else {
                                pal.text_primary
                            })
                            .when(step.completed, |d| d.line_through())
                            .child(step.title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-step-del-{}", step.id)))
                            .size(px(20.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.store.delete_step(&tid_d, &sid_d) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                    )
                    .into_any_element(),
            );
        }

        let due_btn = |id: &'static str, label: SharedString, danger: bool| {
            div()
                .id(id)
                .h(px(25.0))
                .px(px(8.0))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(pal.window_bg)
                .border_1()
                .border_color(pal.border_hairline)
                .hover(|s| s.bg(pal.wash_strong))
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if danger { pal.danger } else { pal.text_primary })
                .child(label)
        };

        let drawer = v_flex()
            .w(px(KANBAN_DETAIL_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .bg(pal.surface_bg)
            .border_l_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(10.0))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(pal.divider)
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("任务详情")),
                    )
                    .child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("kb-detail-open-in-todo")
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .gap(px(4.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("在待办清单窗口中打开此任务"))
                                            .build(w, cx)
                                    })
                                    .on_click(move |_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: Some(list_open_todo.clone()),
                                            task_id: Some(tid_open_todo.clone()),
                                        });
                                    })
                                    .child(
                                        lucide_svg("external-link", 12.5)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("待办视图")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("kb-detail-close")
                                    .size(px(26.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.flush_detail_assignee(cx);
                                        this.selected_task_id = None;
                                        this.detail_delete_confirm = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("kb-detail-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .p(px(14.0))
                            .gap(px(12.0))
                            // 1. 标题与快捷开关
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(30.0))
                                            .px(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.window_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .flex()
                                            .items_center()
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.detail_title_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                h_dir()
                                                    .id("kb-det-done")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.completed {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.completed {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_completed(&tid_done)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("square-check", 12.0).text_color(
                                                        if task.completed {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("已完成")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("kb-det-star")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.important {
                                                        hex_alpha(
                                                            0xD97706,
                                                            if pal.dark { 0x2A } else { 0x16 },
                                                        )
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_important(&tid_imp)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("star", 12.0).text_color(
                                                        if task.important {
                                                            pal.warning
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("重要")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("kb-det-myday")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.in_my_day {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.in_my_day {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_my_day(&tid_myday)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("sun", 12.0).text_color(
                                                        if task.in_my_day {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("我的一天")),
                                                    ),
                                            ),
                                    ),
                            )
                            // 2. 看板状态卡（项目看板状态 + 全局看板状态双向可见可切）
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(9.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .when_some(project_pills_el, |card, pills| {
                                        card.child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh("项目看板状态")),
                                                )
                                                .child(pills),
                                        )
                                    })
                                    .when_some(global_pills_el, |card, pills| {
                                        card.child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh("全局看板状态")),
                                                )
                                                .child(pills),
                                        )
                                    }),
                            )
                            // 3. 所属项目清单
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("所属项目清单")),
                                    )
                                    .child(
                                        h_dir()
                                            .id("kb-det-list-select")
                                            .w_full()
                                            .h(px(34.0))
                                            .px(px(10.0))
                                            .gap(px(8.0))
                                            .items_center()
                                            .justify_between()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.window_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, window, cx| {
                                                        let ax: f32 = ev.position.x.into();
                                                        let ay: f32 = ev.position.y.into();
                                                        this.popover =
                                                            KanbanPopover::DetailListMenu {
                                                                task_id: tid_list_select.clone(),
                                                                anchor: (ax, ay),
                                                            };
                                                        this.release_input_focus(window, cx);
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(if let Some(hex) = current_list_hex {
                                                        div()
                                                            .size(px(8.0))
                                                            .flex_shrink_0()
                                                            .rounded(px(99.0))
                                                            .bg(hex_alpha(hex, 0xFF))
                                                            .into_any_element()
                                                    } else {
                                                        lucide_svg("layers", 13.0)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_secondary)
                                                            .into_any_element()
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(current_list_name),
                                                    ),
                                            )
                                            .child(
                                                lucide_svg("chevron-down", 13.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_muted),
                                            ),
                                    ),
                            )
                            // 4. 截止日期快捷设置 + 跟进人
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("截止日期")),
                                            )
                                            .when(!due_label.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .child(due_label.clone()),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .child(due_btn("kb-due-today", i18n::tr_zh("今天"), false).on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    let d = today_iso_date();
                                                    if let Err(e) = this.store.update_task_details(
                                                        &tid_due_today,
                                                        None,
                                                        None,
                                                        Some(&d),
                                                        None,
                                                    ) {
                                                        this.report_store_error(&e);
                                                    } else {
                                                        this.detail_due_date_input
                                                            .update(cx, |s, cx| s.set_value(d, window, cx));
                                                        this.notify_peer_todo_window();
                                                    }
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(due_btn("kb-due-tmrw", i18n::tr_zh("明天"), false).on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    let d = offset_iso_date(1);
                                                    if let Err(e) = this.store.update_task_details(
                                                        &tid_due_tmrw,
                                                        None,
                                                        None,
                                                        Some(&d),
                                                        None,
                                                    ) {
                                                        this.report_store_error(&e);
                                                    } else {
                                                        this.detail_due_date_input
                                                            .update(cx, |s, cx| s.set_value(d, window, cx));
                                                        this.notify_peer_todo_window();
                                                    }
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(due_btn("kb-due-week", i18n::tr_zh("下周"), false).on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    let d = offset_iso_date(7);
                                                    if let Err(e) = this.store.update_task_details(
                                                        &tid_due_week,
                                                        None,
                                                        None,
                                                        Some(&d),
                                                        None,
                                                    ) {
                                                        this.report_store_error(&e);
                                                    } else {
                                                        this.detail_due_date_input
                                                            .update(cx, |s, cx| s.set_value(d, window, cx));
                                                        this.notify_peer_todo_window();
                                                    }
                                                    cx.notify();
                                                }),
                                            ))
                                            .when(!task.due_date.trim().is_empty(), |row| {
                                                row.child(
                                                    due_btn("kb-due-clear", i18n::tr_zh("清除"), true)
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            if let Err(e) =
                                                                this.store.update_task_details(
                                                                    &tid_due_clear,
                                                                    None,
                                                                    None,
                                                                    Some(""),
                                                                    None,
                                                                )
                                                            {
                                                                this.report_store_error(&e);
                                                            } else {
                                                                this.detail_due_date_input.update(
                                                                    cx,
                                                                    |s, cx| s.set_value("", window, cx),
                                                                );
                                                                this.notify_peer_todo_window();
                                                            }
                                                            cx.notify();
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .id("kb-det-due-picker")
                                            .w_full()
                                            .h(px(32.0))
                                            .px(px(10.0))
                                            .gap(px(8.0))
                                            .items_center()
                                            .justify_between()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.window_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this,
                                                          ev: &MouseDownEvent,
                                                          window,
                                                          cx| {
                                                        let ax: f32 = ev.position.x.into();
                                                        let ay: f32 = ev.position.y.into();
                                                        this.popover =
                                                            KanbanPopover::DetailDueDateCalendar {
                                                                task_id: tid_due_cal.clone(),
                                                                anchor: (ax, ay),
                                                                year: due_open_y,
                                                                month: due_open_m,
                                                            };
                                                        this.release_input_focus(window, cx);
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("calendar", 13.5)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if due_label.is_empty() {
                                                                pal.text_secondary
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child(if due_label.is_empty() {
                                                                i18n::tr_zh("选择截止日期")
                                                            } else {
                                                                SharedString::from(due_label.clone())
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                lucide_svg("chevron-down", 13.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_muted),
                                            ),
                                    )
                                    .child(flat_divider(pal))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("bell", 13.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::tr_zh("提醒时间")),
                                                    ),
                                            )
                                            .when_some(reminder_info.clone(), |row, (lbl, overdue)| {
                                                row.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if overdue {
                                                                    pal.danger
                                                                } else {
                                                                    pal.accent_text
                                                                })
                                                                .child(lbl),
                                                        )
                                                        .child(
                                                            due_btn(
                                                                "kb-rem-clear",
                                                                i18n::tr_zh("清除"),
                                                                true,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if let Err(e) = this
                                                                        .store
                                                                        .set_task_reminder(
                                                                            &tid_rem_clear,
                                                                            "",
                                                                        )
                                                                    {
                                                                        this.report_store_error(&e);
                                                                    } else {
                                                                        this.notify_peer_todo_window();
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(28.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.window_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            Input::new(&self.detail_rem_date_input)
                                                                .appearance(false),
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w(px(74.0))
                                                    .flex_shrink_0()
                                                    .h(px(28.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.window_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            Input::new(&self.detail_rem_time_input)
                                                                .appearance(false),
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                Button::new("kb-rem-custom-apply")
                                                    .outline()
                                                    .h(px(28.0))
                                                    .px(px(8.0))
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .label(i18n::tr_zh("应用"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.apply_detail_custom_reminder(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(flat_divider(pal))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("user-check", 13.5)
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.detail_assignee_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    ),
                            )
                            // 5. 子步骤
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("子步骤")),
                                    )
                                    .children(step_rows)
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("plus", 12.5).text_color(pal.text_muted))
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.detail_step_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    ),
                            )
                            // 6. 备注
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("备注")),
                                    )
                                    .child(Textarea::new(&self.detail_note_input).appearance(false)),
                            ),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(9.0))
                    .items_center()
                    .justify_end()
                    .border_t_1()
                    .border_color(pal.divider)
                    .child(if self.detail_delete_confirm {
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                Button::new("kb-del-cancel")
                                    .ghost()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .label(i18n::tr_zh("取消"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.detail_delete_confirm = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("kb-del-confirm")
                                    .danger()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .label(i18n::tr_zh("确认删除"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Err(e) = this.store.delete_task(&tid_del) {
                                            this.report_store_error(&e);
                                        } else {
                                            this.selected_task_id = None;
                                            this.detail_delete_confirm = false;
                                            this.status_notice =
                                                Some(i18n::tr_zh_str("已删除任务"));
                                            this.notify_peer_todo_window();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    } else {
                        h_dir()
                            .id("kb-del-trigger")
                            .h(px(26.0))
                            .px(px(9.0))
                            .gap(px(5.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 }))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.detail_delete_confirm = true;
                                cx.notify();
                            }))
                            .child(lucide_svg("trash-2", 13.0).text_color(pal.danger))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.danger)
                                    .child(i18n::tr_zh("删除任务")),
                            )
                            .into_any_element()
                    }),
            );

        Some(drawer.into_any_element())
    }
}
