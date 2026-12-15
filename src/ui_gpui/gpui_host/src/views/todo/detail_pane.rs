// ─────────────────────────────────────────────────────────────────────────────
// detail_pane.rs — 任务右侧详情抽屉（1:1 复刻并超越 Microsoft To Do 卡片式工作流）
//
// 信息架构（对标用户截图 1，同时保持 Arke × Things 3 高级通透质感）：
//   1. 任务主卡（多行标题 + 紧贴下方的强关联子步骤列表与「+ 添加步骤」直录行）+ 我的一天 / 重要星标；
//   2. 统一日程卡片组（1px 细线分隔 3 行）：提醒我 / 添加截止日期 / 重复；
//   3. 跟进人 / 责任人卡片（离线本地协作方案 A，支持历史联想与委派筛选）；
//   4. 附件卡片（方案 A：本地路径引用 + Ctrl+V 托管截图 + 拖拽文件挂载 + 缩略预览/打开/定位/移除）；
//   5. 多行备注卡（底部附精确到分的「更新日期 + 星期 + 时间」脚注）+ 固定底栏（「创建日期 + 星期 + 时间」与安全删除）。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;

use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike, Weekday};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, Context, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _,
};
use tools3000_todo_engine::{DueUrgency, RecurrenceRule, TodoAttachment, TodoTask, LIST_TASKS};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{flat_divider, BTN_H_STANDARD, R_CARD, R_CONTROL};

use super::{
    describe_due_date_i18n, format_file_size, format_recurrence_summary_i18n,
    format_reminder_display_i18n, localized_weekday_short, ActivePopover, TodoAppView,
};

/// 将 chrono `Weekday` 映射为本地化星期简写文案
pub(super) fn weekday_zh_short(w: Weekday) -> SharedString {
    localized_weekday_short(w)
}

/// 格式化 Unix 毫秒时间戳为本地「YYYY年M月D日 周X HH:MM」（日期 + 星期几 + 精确到分）
pub(super) fn format_task_timestamp_zh(unix_ms: i64) -> Option<String> {
    if unix_ms <= 0 {
        return None;
    }
    let dt = Local.timestamp_millis_opt(unix_ms).single()?;
    let year = dt.year().to_string();
    let month = dt.month().to_string();
    let day = dt.day().to_string();
    let weekday = weekday_zh_short(dt.weekday());
    let time = format!("{:02}:{:02}", dt.hour(), dt.minute());
    Some(i18n::tr_zh_fmt_str(
        "{{year}}年{{month}}月{{day}}日 {{weekday}} {{time}}",
        &[
            ("year", &year),
            ("month", &month),
            ("day", &day),
            ("weekday", weekday.as_ref()),
            ("time", &time),
        ],
    ))
}

/// 格式化 Unix 毫秒时间戳为本地精确到秒的悬停详情文案（YYYY年M月D日 周X HH:MM:SS）
pub(super) fn format_task_timestamp_full_zh(unix_ms: i64) -> Option<String> {
    if unix_ms <= 0 {
        return None;
    }
    let dt = Local.timestamp_millis_opt(unix_ms).single()?;
    let year = dt.year().to_string();
    let month = dt.month().to_string();
    let day = dt.day().to_string();
    let weekday = weekday_zh_short(dt.weekday());
    let time = format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second());
    Some(i18n::tr_zh_fmt_str(
        "{{year}}年{{month}}月{{day}}日 {{weekday}} {{time}}",
        &[
            ("year", &year),
            ("month", &month),
            ("day", &day),
            ("weekday", weekday.as_ref()),
            ("time", &time),
        ],
    ))
}

impl TodoAppView {
    pub(super) fn render_detail_pane(
        &self,
        task: &TodoTask,
        width_dip: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_myday = task.id.clone();
        let tid_star = task.id.clone();
        let tid_drop = task.id.clone();
        let tid_clear_rem = task.id.clone();
        let tid_clear_due = task.id.clone();
        let tid_clear_rec = task.id.clone();
        let tid_clear_assignee = task.id.clone();
        let tid_browse_att = task.id.clone();
        let tid_paste_att = task.id.clone();
        let tid_del = task.id.clone();

        let now = Local::now();
        let today = now.date_naive();
        let reminder_info = format_reminder_display_i18n(&task.reminder_at, now);
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, today, task.completed);
        let has_recurrence = task.recurrence != RecurrenceRule::None;
        let rec_summary = format_recurrence_summary_i18n(
            task.recurrence,
            task.recurrence_interval,
            &task.recurrence_weekdays,
        );
        let has_assignee = !task.assignee.trim().is_empty();
        let list_name = self.resolve_list_display_name(&task.list_id);

        let due_open_date = NaiveDate::parse_from_str(&task.due_date, "%Y-%m-%d").unwrap_or(today);
        let due_open_y = due_open_date.year();
        let due_open_m = due_open_date.month();
        let cur_rec_rule = task.recurrence;
        let cur_rec_interval = task.recurrence_interval.max(1);
        let cur_rec_weekdays = task.recurrence_weekdays.clone();
        let cur_assignee = task.assignee.clone();
        let cur_reminder = task.reminder_at.clone();

        let card_box = |p: GpuiPalette| {
            v_flex()
                .w_full()
                .rounded(px(R_CARD))
                .bg(p.surface_bg)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_hidden()
        };

        v_flex()
            .id("todo-detail-drawer")
            .w(px(width_dip))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .bg(pal.popover_bg)
            .border_start_1()
            .border_color(pal.border_hairline)
            .overflow_hidden()
            // 支持直接将桌面/资源管理器文件拖放进右侧详情抽屉，零复制挂载为路径引用附件
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.attach_dropped_paths(&tid_drop, paths.paths(), cx);
            }))
            // 抽屉顶栏
            .child(
                h_dir()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .flex_1()
                            .gap(px(7.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("任务详情")),
                            )
                            .child(
                                h_dir()
                                    .id("detail-move-list-pill")
                                    .min_w_0()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(99.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("移动任务到其他清单")).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_popover(ActivePopover::MoveToList, cx);
                                    }))
                                    .child(
                                        lucide_svg("folder-input", 11.0)
                                            .flex_shrink_0()
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(110.0))
                                            .min_w_0()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .overflow_x_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(list_name),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("close-detail")
                            .size(px(24.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_task_id = None;
                                this.active_popover = ActivePopover::None;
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
                    .p(px(12.0))
                    .gap(px(10.0))
                    // 1. 任务主体与强关联子步骤融合主卡（标题 + 紧贴其下的步骤拆解与「+ 添加步骤」）+ 快捷标记
                    .child({
                        let total_steps = task.steps.len();
                        let done_steps = task.steps.iter().filter(|s| s.completed).count();
                        v_flex()
                            .gap(px(8.0))
                            .child(
                                card_box(pal)
                                    // 1a. 多行任务标题（支持 SQL / 分条换行编辑）
                                    .child(
                                        div()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .child(
                                                Textarea::new(&self.detail_title_input)
                                                    .appearance(false),
                                            ),
                                    )
                                    .child(div().px(px(11.0)).child(flat_divider(pal)))
                                    // 1b. 紧贴任务下方的子步骤列表（强关联呈现，0 步骤时不堆砌多余标题）
                                    .when(total_steps > 0, |box_el| {
                                        box_el.child(
                                            v_flex()
                                                .px(px(11.0))
                                                .pt(px(8.0))
                                                .pb(px(4.0))
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .items_center()
                                                        .justify_between()
                                                        .pb(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .text_start_dir()
                                                                .child(i18n::tr_zh("步骤")),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(6.0))
                                                                .py(px(1.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_elevated)
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if done_steps == total_steps {
                                                                    pal.success
                                                                } else {
                                                                    pal.text_muted
                                                                })
                                                                .child(ltr_isolate(&format!(
                                                                    "{done_steps}/{total_steps}"
                                                                ))),
                                                        ),
                                                )
                                                .children(task.steps.iter().map(|step| {
                                                    let tid_st = task.id.clone();
                                                    let sid_st = step.id.clone();
                                                    let tid_sd = task.id.clone();
                                                    let sid_sd = step.id.clone();
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .py(px(3.0))
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            h_dir()
                                                                .id(SharedString::from(format!(
                                                                    "step-{}",
                                                                    step.id
                                                                )))
                                                                .flex_1()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .gap(px(8.0))
                                                                .items_center()
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let _ = this
                                                                            .store
                                                                            .toggle_step(
                                                                                &tid_st, &sid_st,
                                                                            );
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .size(px(16.0))
                                                                        .flex_shrink_0()
                                                                        .rounded(px(99.0))
                                                                        .border_1()
                                                                        .border_color(
                                                                            if step.completed {
                                                                                pal.success
                                                                            } else {
                                                                                pal.border_strong
                                                                            },
                                                                        )
                                                                        .bg(if step.completed {
                                                                            pal.success
                                                                        } else {
                                                                            gpui_kit::transparent_black()
                                                                        })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(
                                                                            step.completed,
                                                                            |d| {
                                                                                d.child(
                                                                                    lucide_svg(
                                                                                        "check",
                                                                                        10.0,
                                                                                    )
                                                                                    .text_color(
                                                                                        pal.on_accent,
                                                                                    ),
                                                                                )
                                                                            },
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                                        .text_color(
                                                                            if step.completed {
                                                                                pal.text_muted
                                                                            } else {
                                                                                pal.text_primary
                                                                            },
                                                                        )
                                                                        .text_start_dir()
                                                                        .when(step.completed, |d| {
                                                                            d.line_through()
                                                                        })
                                                                        .overflow_x_hidden()
                                                                        .text_ellipsis()
                                                                        .whitespace_nowrap()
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
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let _ = this
                                                                            .store
                                                                            .delete_step(
                                                                                &tid_sd, &sid_sd,
                                                                            );
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(
                                                                    lucide_svg("x", 12.0)
                                                                        .text_color(pal.text_muted),
                                                                ),
                                                        )
                                                })),
                                        )
                                    })
                                    // 1c. 紧贴任务/已有步骤下方的「+ 添加步骤」无缝输入行
                                    .child(
                                        h_dir()
                                            .min_h(px(36.0))
                                            .px(px(11.0))
                                            .py(px(3.0))
                                            .gap(px(7.0))
                                            .items_center()
                                            .hover(|s| s.bg(pal.wash))
                                            .child(
                                                lucide_svg("plus", 14.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.new_step_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    ),
                            )
                            .child({
                                let myday_lbl = if task.in_my_day {
                                    i18n::tr_zh("已在我的一天")
                                } else {
                                    i18n::tr_zh("加入我的一天")
                                };
                                let star_lbl = if task.important {
                                    i18n::tr_zh("重要")
                                } else {
                                    i18n::tr_zh("标记重要")
                                };
                                let myday_tip = myday_lbl.clone();
                                let star_tip = star_lbl.clone();
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .id("detail-myday")
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(BTN_H_STANDARD))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(6.0))
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if task.in_my_day {
                                                hex_alpha(0x2563EB, if pal.dark { 0x24 } else { 0x10 })
                                            } else {
                                                pal.surface_bg
                                            })
                                            .border_1()
                                            .border_color(if task.in_my_day {
                                                hex_alpha(0x2563EB, if pal.dark { 0x55 } else { 0x3D })
                                            } else {
                                                pal.border_subtle
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(myday_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.toggle_my_day(&tid_myday);
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("sun", 13.5)
                                                    .flex_shrink_0()
                                                    .text_color(if task.in_my_day {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if task.in_my_day {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(myday_lbl),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("detail-priority-star")
                                            .min_w_0()
                                            .max_w(px(128.0))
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
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(star_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.toggle_important(&tid_star);
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("star", 13.5)
                                                    .flex_shrink_0()
                                                    .text_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(star_lbl),
                                            ),
                                    )
                            })
                    })
                    // 2. 统一日程三行卡片（1:1 复刻截图 1：提醒我 / 添加截止日期 / 重复）
                    .child(
                        card_box(pal)
                            // 2a. 提醒我
                            .child({
                                let is_set = reminder_info.is_some();
                                let is_overdue = !task.completed
                                    && reminder_info.as_ref().is_some_and(|(_, ov)| *ov);
                                let text = reminder_info
                                    .as_ref()
                                    .map(|(lbl, _)| {
                                        if task.completed {
                                            i18n::tr_zh_fmt_str(
                                                "原定提醒：{{time}}",
                                                &[("time", lbl.as_str())],
                                            )
                                        } else {
                                            i18n::tr_zh_fmt_str(
                                                "提醒：{{time}}",
                                                &[("time", lbl.as_str())],
                                            )
                                        }
                                    })
                                    .unwrap_or_else(|| i18n::tr_zh_str("提醒我"));
                                let rem_color = if is_overdue {
                                    pal.danger
                                } else if is_set && task.completed {
                                    pal.text_muted
                                } else if is_set {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                };
                                let active = matches!(self.active_popover, ActivePopover::Reminder);
                                h_dir()
                                    .id("detail-row-reminder")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.prepare_reminder_editor(&cur_reminder);
                                        this.toggle_popover(ActivePopover::Reminder, cx);
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("alarm-clock", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(rem_color),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(if is_set && !task.completed {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(rem_color)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(text),
                                            ),
                                    )
                                    .when(is_set, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-rem")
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
                                                    let _ = this.store.set_task_reminder(&tid_clear_rem, "");
                                                    this.status_notice = Some(i18n::tr_zh_str("已清除提醒"));
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            })
                            .child(div().px(px(11.0)).child(flat_divider(pal)))
                            // 2b. 添加截止日期
                            .child({
                                let is_set = due_urgency != DueUrgency::None;
                                let color = match due_urgency {
                                    DueUrgency::Overdue => pal.danger,
                                    DueUrgency::Today => pal.accent_text,
                                    DueUrgency::Tomorrow => pal.warning,
                                    DueUrgency::Upcoming => pal.accent_text,
                                    DueUrgency::Archived => pal.text_muted,
                                    DueUrgency::None => pal.text_secondary,
                                };
                                let label = if due_urgency == DueUrgency::Archived {
                                    i18n::tr_zh_fmt_str(
                                        "原定截止：{{date}}",
                                        &[("date", due_label.as_str())],
                                    )
                                } else if is_set {
                                    i18n::tr_zh_fmt_str(
                                        "截止：{{date}}",
                                        &[("date", due_label.as_str())],
                                    )
                                } else {
                                    i18n::tr_zh_str("添加截止日期")
                                };
                                let active = matches!(self.active_popover, ActivePopover::DueDate { .. });
                                h_dir()
                                    .id("detail-row-duedate")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_popover(
                                            ActivePopover::DueDate {
                                                year: due_open_y,
                                                month: due_open_m,
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("calendar", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(color),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(
                                                        if is_set
                                                            && due_urgency != DueUrgency::Archived
                                                        {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        },
                                                    )
                                                    .text_color(color)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(label),
                                            ),
                                    )
                                    .when(is_set, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-due")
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
                                                    let _ = this.store.update_task_details(
                                                        &tid_clear_due,
                                                        None,
                                                        None,
                                                        Some(""),
                                                        None,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            })
                            .child(div().px(px(11.0)).child(flat_divider(pal)))
                            // 2c. 重复周期（含每天/工作日/每周/每月/每年/自定义）
                            .child({
                                let active = matches!(self.active_popover, ActivePopover::Recurrence);
                                let text = if has_recurrence {
                                    i18n::tr_zh_fmt_str(
                                        "重复：{{rule}}",
                                        &[("rule", rec_summary.as_str())],
                                    )
                                } else {
                                    i18n::tr_zh_str("重复")
                                };
                                h_dir()
                                    .id("detail-row-recurrence")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rec_custom_rule = if cur_rec_rule == RecurrenceRule::None {
                                            RecurrenceRule::Weekly
                                        } else {
                                            cur_rec_rule
                                        };
                                        this.rec_custom_interval = cur_rec_interval;
                                        this.rec_custom_weekdays = cur_rec_weekdays.clone();
                                        this.toggle_popover(ActivePopover::Recurrence, cx);
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("repeat", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(if has_recurrence {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(if has_recurrence {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if has_recurrence {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(text),
                                            ),
                                    )
                                    .when(has_recurrence, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-rec")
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
                                                    let _ = this.store.set_task_recurrence(
                                                        &tid_clear_rec,
                                                        RecurrenceRule::None,
                                                        1,
                                                        Vec::new(),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            }),
                    )
                    // 3. 跟进人 / 责任人卡片（截图 1「分配给」的离线协作升级方案 A）
                    .child(
                        card_box(pal).child({
                            let active = matches!(self.active_popover, ActivePopover::Assignee);
                            let label = if has_assignee {
                                i18n::tr_zh_fmt_str(
                                    "跟进人：{{name}}",
                                    &[("name", task.assignee.trim())],
                                )
                            } else {
                                i18n::tr_zh_str("分配跟进人")
                            };
                            h_dir()
                                .id("detail-row-assignee")
                                .h(px(38.0))
                                .px(px(11.0))
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .bg(if active {
                                    pal.wash_strong
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .hover(|s| s.bg(pal.wash))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let val = cur_assignee.clone();
                                    this.assignee_input
                                        .update(cx, |s, cx| s.set_value(val, window, cx));
                                    this.toggle_popover(ActivePopover::Assignee, cx);
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .gap(px(9.0))
                                        .items_center()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(
                                            lucide_svg(
                                                if has_assignee { "user-check" } else { "user-plus" },
                                                15.0,
                                            )
                                            .flex_shrink_0()
                                            .text_color(if has_assignee {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(if has_assignee {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if has_assignee {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .text_start_dir()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(label),
                                        ),
                                )
                                .when(has_assignee, |row| {
                                    row.child(
                                        div()
                                            .id("detail-clear-assignee")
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
                                                let _ = this.store.set_task_assignee(&tid_clear_assignee, "");
                                                cx.notify();
                                            }))
                                            .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                    )
                                })
                        }),
                    )
                    // 4. 添加文件与附件卡片（截图 1「添加文件」：方案 A 本地路径引用 + 剪贴板截图托管副本 + 拖拽直挂）
                    .child(
                        card_box(pal)
                            .child(
                                h_dir()
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .id("detail-add-file")
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .h_full()
                                            .gap(px(9.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_browse_attachment_files(&tid_browse_att, cx);
                                            }))
                                            .child(
                                                lucide_svg("paperclip", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(if task.attachments.is_empty() {
                                                        i18n::tr_zh("添加文件（支持拖拽）")
                                                    } else {
                                                        let count = task.attachments.len().to_string();
                                                        i18n::tr_zh_fmt(
                                                            "添加文件 · 已挂 {{count}} 个",
                                                            &[("count", &count)],
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("detail-paste-clip-att")
                                            .flex_shrink_0()
                                            .px(px(7.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .gap(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh(
                                                    "粘贴剪贴板截图（自动托管防丢）或已复制文件 (Ctrl+V)",
                                                ))
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_paste_clipboard_attachment(&tid_paste_att, cx);
                                            }))
                                            .child(
                                                lucide_svg("image", 11.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("贴图")),
                                            ),
                                    ),
                            )
                            .when(!task.attachments.is_empty(), |box_el| {
                                box_el.child(flat_divider(pal)).child(
                                    v_flex()
                                        .p(px(8.0))
                                        .gap(px(6.0))
                                        .children(task.attachments.iter().map(|att| {
                                            self.render_attachment_row(&task.id, att, pal, cx)
                                        })),
                                )
                            }),
                    )
                    // 5. 多行备注编辑 + 底部精确「更新日期 + 星期 + 时间」脚注
                    .child({
                        let effective_updated_ms = if task.updated_at > 0 {
                            task.updated_at
                        } else {
                            task.created_at
                        };
                        let updated_label = format_task_timestamp_zh(effective_updated_ms)
                            .map(|s| i18n::tr_zh_fmt_str("已在 {{time}} 更新", &[("time", &s)]));
                        let updated_tip = format_task_timestamp_full_zh(effective_updated_ms)
                            .map(|s| i18n::tr_zh_fmt_str("最近更新时间：{{time}}", &[("time", &s)]));
                        v_flex()
                            .p(px(11.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(6.0))
                            .items_start_dir()
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("备注")),
                            )
                            .child(div().w_full().child(Textarea::new(&self.detail_note_input)))
                            .when_some(updated_label, |col, lbl| {
                                col.child(div().w_full().pt(px(3.0)).child(flat_divider(pal))).child(
                                    h_dir()
                                        .id("detail-updated-timestamp")
                                        .w_full()
                                        .pt(px(2.0))
                                        .gap(px(5.5))
                                        .items_center()
                                        .when_some(updated_tip, |el, tip| {
                                            el.tooltip(move |w, cx| {
                                                Tooltip::new(tip.clone()).build(w, cx)
                                            })
                                        })
                                        .child(
                                            lucide_svg("clock", 11.5)
                                                .flex_shrink_0()
                                                .text_color(pal.text_muted),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .text_start_dir()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(lbl),
                                        ),
                                )
                            })
                    })
                    .overflow_y_scrollbar(),
            )
            // 精致固定底栏（始终完整呈现「创建日期 + 星期几 + 精确时间」与「更新日期 + 星期几 + 精确时间」+ 安全删除图标按钮）
            .child(flat_divider(pal))
            .child({
                let effective_updated_ms = if task.updated_at > 0 {
                    task.updated_at
                } else {
                    task.created_at
                };
                let created_str = format_task_timestamp_zh(task.created_at)
                    .map(|s| i18n::tr_zh_fmt_str("创建于 {{time}}", &[("time", &s)]));
                let updated_str = format_task_timestamp_zh(effective_updated_ms)
                    .map(|s| i18n::tr_zh_fmt_str("更新于 {{time}}", &[("time", &s)]));
                let completed_str = if task.completed {
                    task.completed_at
                        .and_then(format_task_timestamp_zh)
                        .map(|s| i18n::tr_zh_fmt_str("完成于 {{time}}", &[("time", &s)]))
                } else {
                    None
                };
                let mut tip_parts: Vec<String> = Vec::new();
                if let Some(c) = format_task_timestamp_full_zh(task.created_at) {
                    tip_parts.push(i18n::tr_zh_fmt_str("创建于 {{time}}", &[("time", &c)]));
                }
                if let Some(u) = format_task_timestamp_full_zh(effective_updated_ms) {
                    tip_parts.push(i18n::tr_zh_fmt_str("更新于 {{time}}", &[("time", &u)]));
                }
                if task.completed {
                    if let Some(d) = task.completed_at.and_then(format_task_timestamp_full_zh) {
                        tip_parts.push(i18n::tr_zh_fmt_str("完成于 {{time}}", &[("time", &d)]));
                    }
                }
                let footer_tip = if tip_parts.is_empty() {
                    None
                } else {
                    Some(tip_parts.join(" · "))
                };
                let primary_label = created_str.unwrap_or_else(|| i18n::tr_zh_str("已同步至本地 WAL"));
                let secondary_label = completed_str.or(updated_str);

                h_dir()
                    .min_h(px(48.0))
                    .px(px(14.0))
                    .py(px(7.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .id("detail-footer-timestamp")
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .when_some(footer_tip, |el, tip| {
                                el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(primary_label),
                            )
                            .when_some(secondary_label, |col, sub_lbl| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(sub_lbl),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("delete-task")
                            .size(px(28.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 }))
                            })
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("删除此任务 (Delete)")).build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.store.delete_task(&tid_del);
                                this.selected_task_id = None;
                                this.active_popover = ActivePopover::None;
                                this.status_notice = Some(i18n::tr_zh_str("已删除任务"));
                                cx.notify();
                            }))
                            .child(lucide_svg("trash-2", 14.5).text_color(pal.text_secondary)),
                    )
            })
    }

    fn render_attachment_row(
        &self,
        task_id: &str,
        att: &TodoAttachment,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_rm = task_id.to_string();
        let aid_rm = att.id.clone();
        let open_path = att.path.clone();
        let reveal_path = att.path.clone();
        let exists = att.exists_locally();
        let is_img = att.is_image();
        let meta_label = if !att.path.trim().is_empty() {
            let tag = if !exists {
                i18n::tr_zh_str("文件已移动")
            } else if att.is_managed_copy {
                i18n::tr_zh_str("托管截图")
            } else {
                i18n::tr_zh_str("本地引用")
            };
            if att.size_bytes > 0 {
                let sz = format_file_size(att.size_bytes);
                i18n::tr_zh_fmt_str("{{tag}} · {{size}}", &[("tag", &tag), ("size", &sz)])
            } else {
                tag
            }
        } else {
            i18n::tr_zh_str("云端导入记录（无本地副本）")
        };

        h_dir()
            .id(SharedString::from(format!("att-row-{}", att.id)))
            .w_full()
            .p(px(6.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(8.0))
            .items_center()
            .when(exists, |el| el.cursor_pointer().hover(|s| s.bg(pal.wash_strong)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !open_path.trim().is_empty() {
                    this.open_attachment_path(&open_path, cx);
                }
            }))
            // 逻辑起始缩略图或文件类型微徽标
            .child(if exists && is_img {
                div()
                    .size(px(32.0))
                    .rounded(px(5.0))
                    .overflow_hidden()
                    .flex_shrink_0()
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        img(PathBuf::from(&att.path))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element()
            } else {
                div()
                    .size(px(32.0))
                    .rounded(px(5.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        lucide_svg(if is_img { "image" } else { "file" }, 14.5)
                            .text_color(pal.text_secondary),
                    )
                    .into_any_element()
            })
            // 中间文件名 + 状态元数据
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_start_dir()
                    .gap(px(1.5))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(ltr_isolate(&att.name)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(if !att.path.is_empty() && !exists {
                                pal.danger
                            } else {
                                pal.text_muted
                            })
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(meta_label),
                    ),
            )
            // 逻辑末端操作：在文件管理器中定位 + 移除
            .when(exists, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("att-reveal-{}", att.id)))
                        .size(px(22.0))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在文件管理器中定位")).build(w, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.reveal_attachment_path(&reveal_path, cx);
                        }))
                        .child(lucide_svg("folder-open", 12.5).text_color(pal.text_secondary)),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("att-rm-{}", att.id)))
                    .size(px(22.0))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("移除附件")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let _ = this.store.remove_attachment(&tid_rm, &aid_rm);
                        this.status_notice = Some(i18n::tr_zh_str("已移除附件"));
                        cx.notify();
                    }))
                    .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
            )
    }

    pub(super) fn resolve_list_display_name(&self, list_id: &str) -> String {
        if list_id.is_empty() || list_id == LIST_TASKS {
            return i18n::tr_zh_str("收集箱");
        }
        self.store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| i18n::tr_zh_str("收集箱"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_timestamp_format_includes_date_weekday_and_time() {
        assert_eq!(format_task_timestamp_zh(0), None);
        assert_eq!(format_task_timestamp_zh(-1), None);
        // 2025-06-20 14:35:12 (Local)
        let dt = Local.with_ymd_and_hms(2025, 6, 20, 14, 35, 12).single().unwrap();
        let ms = dt.timestamp_millis();
        let short = format_task_timestamp_zh(ms).expect("formatted short timestamp");
        let full = format_task_timestamp_full_zh(ms).expect("formatted full timestamp");
        assert!(short.contains("2025") && short.contains("14:35"));
        assert!(full.contains("2025") && full.contains("14:35:12"));
        if i18n::locale_code() == "zh" {
            assert_eq!(short, "2025年6月20日 周五 14:35");
            assert_eq!(full, "2025年6月20日 周五 14:35:12");
        }
    }
}
