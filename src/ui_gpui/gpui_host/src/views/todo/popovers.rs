// ─────────────────────────────────────────────────────────────────────────────
// popovers.rs — 待办全套精致弹出层（提醒/迷你日历/重复/跟进人/移动清单/列表...菜单/侧栏右键菜单）
//
// 所有弹出层共享同一套「全幅透明外点关闭层 + 高级浮起卡片阴影 + Esc 一键关闭」范式，
// 杜绝额外系统窗口闪烁，100%~200%+ DPI 自适应且无任何裁切。
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Datelike, Duration, Local};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgba, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use tools3000_todo_engine::{
    build_month_calendar, offset_iso_date, suggested_later_today_reminder,
    suggested_next_monday_reminder, today_iso_date, RecurrenceRule, TodoSortBy, LIST_MY_DAY,
    LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{
    self, h_dir, icon_chevron_back, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt,
};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::typography::TypographyExt as _;
use crate::ui_primitives::{
    flat_divider, floating_shadows, kbd_cap_compact, menu_shortcut_hint, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CONTROL,
};

use super::theme::{
    render_theme_swatch_preview, ART_THEME_PRESETS, SOLID_THEME_PRESETS, TINT_THEME_PRESETS,
};
use super::{localized_sort_label, localized_weekday_single, ActivePopover, TodoAppView};

/// 浮层卡片微晶材质底色（全站单一事实源 `pal.popover_bg`：随 5 档材质同步色温与高阻光微晶态，零透字重影）
fn opaque_popover_bg(pal: GpuiPalette) -> gpui_kit::Hsla {
    pal.popover_bg
}

/// 浮层内部子块/胶囊材质微差底色
fn opaque_popover_sub_bg(pal: GpuiPalette) -> gpui_kit::Hsla {
    pal.surface_elevated
}

/// 浮层外轮廓微晶边框色
fn opaque_popover_border(pal: GpuiPalette) -> gpui_kit::Hsla {
    pal.overlay_border
}

impl TodoAppView {
    pub(super) fn render_active_popover(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let pop = self.active_popover.clone();
        if matches!(pop, ActivePopover::None) {
            return None;
        }

        let vp = window.viewport_size();
        let vw: f32 = vp.width.into();
        let vh: f32 = vp.height.into();

        let popover_max_h = (vh - 104.0).clamp(180.0, 560.0);
        let card_shell = || v_flex().w_full().min_w_0();
        let wrap_card_inner = |id: &'static str, width: f32, content: gpui_kit::AnyElement| {
            v_flex()
                .id(id)
                .w(px(width.min((vw - 24.0).max(220.0))))
                .max_h(px(popover_max_h))
                .rounded(px(12.0))
                .bg(opaque_popover_bg(pal))
                .border_1()
                .border_color(opaque_popover_border(pal))
                .shadow(floating_shadows(pal.dark))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down(MouseButton::Right, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    v_flex()
                        .w_full()
                        .max_h(px((popover_max_h - 2.0).max(160.0)))
                        .overflow_y_scrollbar()
                        .child(content),
                )
        };
        macro_rules! wrap_card {
            ($id:expr, $w:expr, $content:expr) => {
                wrap_card_inner($id, $w, ($content).into_any_element())
            };
        }

        // 精准光标落位菜单（清单右键 / 分组右键 / 任务右键 + 级联移动浮卡）
        let positioned_node: Option<gpui_kit::AnyElement> = match &pop {
            ActivePopover::SidebarListMenu {
                list_id,
                list_name,
                anchor,
            } => {
                let menu_w = 242.0f32;
                let menu_h = 376.0f32;
                let left = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                let top = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                Some(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .child(wrap_card!(
                            "todo-pop-sidebar-list",
                            menu_w,
                            self.render_sidebar_context_menu(
                                card_shell(),
                                list_id.clone(),
                                list_name.clone(),
                                pal,
                                cx,
                            )
                        ))
                        .into_any_element(),
                )
            }
            ActivePopover::SidebarGroupMenu {
                group_id,
                group_name,
                anchor,
            } => {
                let menu_w = 224.0f32;
                let menu_h = 132.0f32;
                let left = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                let top = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                Some(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .child(wrap_card!(
                            "todo-pop-sidebar-group",
                            menu_w,
                            self.render_sidebar_group_menu(
                                card_shell(),
                                group_id.clone(),
                                group_name.clone(),
                                pal,
                                cx,
                            )
                        ))
                        .into_any_element(),
                )
            }
            ActivePopover::TaskContextMenu {
                task_id,
                anchor,
                move_sub_open,
            } => {
                let menu_w = 248.0f32;
                let menu_h = 324.0f32;
                let sub_w = 248.0f32;
                let left = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                let top = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                let sub_left = if is_rtl() {
                    if left - sub_w - 6.0 >= 8.0 {
                        left - sub_w - 6.0
                    } else {
                        (left + menu_w + 6.0).min((vw - sub_w - 10.0).max(10.0))
                    }
                } else if left + menu_w + 6.0 + sub_w <= vw - 8.0 {
                    left + menu_w + 6.0
                } else {
                    (left - sub_w - 6.0).max(10.0)
                };
                let sub_top = (top + 120.0).clamp(44.0, (vh - 380.0).max(44.0));

                Some(
                    div()
                        .absolute()
                        .inset_0()
                        .child(
                            div()
                                .absolute()
                                .left(px(left))
                                .top(px(top))
                                .child(wrap_card!(
                                    "todo-pop-task-menu",
                                    menu_w,
                                    self.render_task_context_menu(
                                        card_shell(),
                                        task_id.clone(),
                                        *anchor,
                                        *move_sub_open,
                                        pal,
                                        cx,
                                    )
                                )),
                        )
                        .when(*move_sub_open, |wrap| {
                            wrap.child(
                                div()
                                    .absolute()
                                    .left(px(sub_left))
                                    .top(px(sub_top))
                                    .child(wrap_card!(
                                        "todo-pop-task-move-sub",
                                        sub_w,
                                        self.render_cascade_move_list_card(
                                            card_shell(),
                                            task_id.clone(),
                                            pal,
                                            cx,
                                        )
                                    )),
                            )
                        })
                        .into_any_element(),
                )
            }
            ActivePopover::KanbanColumnMenu {
                board_id,
                status_id,
                anchor,
                confirm_delete,
            } => {
                let menu_w = 252.0f32;
                let menu_h = 360.0f32;
                let left = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                let top = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                Some(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .child(wrap_card!(
                            "todo-pop-kanban-column",
                            menu_w,
                            self.render_kanban_column_menu(
                                card_shell(),
                                board_id.clone(),
                                status_id.clone(),
                                *confirm_delete,
                                pal,
                                cx,
                            )
                        ))
                        .into_any_element(),
                )
            }
            _ => None,
        };

        let inner_node = if let Some(node) = positioned_node {
            node
        } else {
            let (align_right, top_offset, content): (bool, f32, gpui_kit::AnyElement) = match pop {
                ActivePopover::None
                | ActivePopover::SidebarListMenu { .. }
                | ActivePopover::SidebarGroupMenu { .. }
                | ActivePopover::TaskContextMenu { .. }
                | ActivePopover::KanbanColumnMenu { .. } => return None,
                ActivePopover::Reminder => (
                    true,
                    84.0,
                    wrap_card!(
                        "todo-pop-reminder",
                        324.0,
                        self.render_reminder_popover(card_shell(), pal, cx)
                    )
                    .into_any_element(),
                ),
                ActivePopover::DueDate { year, month } => (
                    true,
                    84.0,
                    wrap_card!(
                        "todo-pop-duedate",
                        296.0,
                        self.render_duedate_popover(card_shell(), year, month, pal, cx)
                    )
                    .into_any_element(),
                ),
                ActivePopover::Recurrence => (
                    true,
                    84.0,
                    wrap_card!(
                        "todo-pop-recurrence",
                        312.0,
                        self.render_recurrence_popover(card_shell(), pal, cx)
                    )
                    .into_any_element(),
                ),
                ActivePopover::Assignee => (
                    true,
                    110.0,
                    wrap_card!(
                        "todo-pop-assignee",
                        298.0,
                        self.render_assignee_popover(card_shell(), pal, cx)
                    )
                    .into_any_element(),
                ),
                ActivePopover::MoveToList => (
                    true,
                    68.0,
                    wrap_card!(
                        "todo-pop-move-list",
                        268.0,
                        self.render_move_list_popover(card_shell(), pal, cx)
                    )
                    .into_any_element(),
                ),
                ActivePopover::ListMoreMenu => (
                    true,
                    88.0,
                    wrap_card!(
                        "todo-pop-list-more",
                        286.0,
                        self.render_list_more_menu(card_shell(), pal, cx)
                    )
                    .into_any_element(),
                ),
            };

            let edge_inset = if matches!(self.active_popover, ActivePopover::ListMoreMenu) {
                if self.selected_task_id.is_some() && !self.compact_topmost {
                    352.0
                } else {
                    18.0
                }
            } else {
                16.0
            };
            let place_on_right = if is_rtl() { !align_right } else { align_right };

            div()
                .absolute()
                .top(px(top_offset))
                .when(place_on_right, |d| d.right(px(edge_inset)))
                .when(!place_on_right, |d| d.left(px(edge_inset)))
                .child(content)
                .into_any_element()
        };

        Some(
            div()
                .id("todo-popover-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000001))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    this.active_popover = ActivePopover::None;
                    this.more_menu_delete_confirm = false;
                    this.ctx_menu_group_expanded = false;
                    this.rem_input_error = None;
                    this.release_input_focus(window, cx);
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                    this.active_popover = ActivePopover::None;
                    this.more_menu_delete_confirm = false;
                    this.ctx_menu_group_expanded = false;
                    this.rem_input_error = None;
                    this.release_input_focus(window, cx);
                }))
                .child(inner_node)
                .into_any_element(),
        )
    }

    fn render_popover_header(
        &self,
        title: impl Into<SharedString>,
        icon: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_dir()
            .px(px(12.0))
            .py(px(9.0))
            .gap(px(8.0))
            .items_center()
            .justify_between()
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(7.0))
                    .items_center()
                    .child(lucide_svg(icon, 14.0).flex_shrink_0().text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title.into()),
                    ),
            )
            .child(
                div()
                    .id("pop-close-x")
                    .size(px(22.0))
                    .flex_shrink_0()
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.active_popover = ActivePopover::None;
                        this.more_menu_delete_confirm = false;
                        this.rem_input_error = None;
                        this.release_input_focus(window, cx);
                    }))
                    .child(lucide_svg("x", 12.5).text_color(pal.text_muted)),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 1. 提醒我弹出器（预设 + 可直输自定义日期/时刻 + 步进器联动，零 21:00 硬上限）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_reminder_popover(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = Local::now();
        let later = suggested_later_today_reminder(now);
        let tomorrow = format!("{} 09:00", offset_iso_date(1));
        let next_mon = suggested_next_monday_reminder(now);

        let preset_row =
            |id: &'static str, title: SharedString, val: String, cx: &mut Context<Self>| {
                let v_set = val.clone();
                h_dir()
                    .id(id)
                    .h(px(33.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .rounded(px(R_CONTROL))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let _ = this.store.set_task_reminder(&tid, &v_set);
                            this.status_notice = Some(i18n::tr_zh_fmt_str(
                                "已设定提醒：{{time}}",
                                &[("time", v_set.as_str())],
                            ));
                        }
                        this.active_popover = ActivePopover::None;
                        this.rem_input_error = None;
                        this.release_input_focus(window, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(&val)),
                    )
            };

        shell
            .child(self.render_popover_header(i18n::tr_zh("提醒我"), "alarm-clock", pal, cx))
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(8.0))
                    .gap(px(3.0))
                    .child(preset_row("rem-later", i18n::tr_zh("今天晚些时候"), later, cx))
                    .child(preset_row("rem-tomorrow", i18n::tr_zh("明天上午"), tomorrow, cx))
                    .child(preset_row("rem-nextmon", i18n::tr_zh("下周一上午"), next_mon, cx)),
            )
            .child(flat_divider(pal))
            // 自定义日期 + 时刻：支持直接键盘编辑（YYYY-MM-DD / HH:MM 或 2230），与步进按钮实时联动
            .child(
                v_flex()
                    .p(px(10.0))
                    .gap(px(8.0))
                    .items_start_dir()
                    .child(
                        div()
                            .w_full()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh("自定义日期与时刻")),
                    )
                    // 日期键盘直输 + 步进
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(5.0))
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("rem-day-prev")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(7.0))
                                    .label(i18n::tr_zh("-1天"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.rem_custom_date -= Duration::days(1);
                                        this.sync_reminder_inputs_from_draft(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(6.0))
                                    .rounded(px(5.0))
                                    .bg(opaque_popover_sub_bg(pal))
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .child(Input::new(&self.rem_date_input).appearance(false)),
                            )
                            .child(
                                Button::new("rem-day-next")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(7.0))
                                    .label(i18n::tr_zh("+1天"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.rem_custom_date += Duration::days(1);
                                        this.sync_reminder_inputs_from_draft(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    // 时刻键盘直输（如 22:30 / 23:45 / 2230）+ 时/分步进
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(4.0))
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .gap(px(3.0))
                                    .flex_shrink_0()
                                    .items_center()
                                    .child(
                                        Button::new("rem-h-dec")
                                            .outline()
                                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .px(crate::typography::spx(6.0))
                                            .label(i18n::tr_zh("-1时"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.rem_custom_hour = (this.rem_custom_hour + 23) % 24;
                                                this.sync_reminder_inputs_from_draft(window, cx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("rem-h-inc")
                                            .outline()
                                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .px(crate::typography::spx(6.0))
                                            .label(i18n::tr_zh("+1时"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.rem_custom_hour = (this.rem_custom_hour + 1) % 24;
                                                this.sync_reminder_inputs_from_draft(window, cx);
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(66.0))
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(6.0))
                                    .rounded(px(5.0))
                                    .bg(opaque_popover_sub_bg(pal))
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .child(Input::new(&self.rem_time_input).appearance(false)),
                            )
                            .child(
                                h_dir()
                                    .gap(px(3.0))
                                    .flex_shrink_0()
                                    .items_center()
                                    .child(
                                        Button::new("rem-m-dec")
                                            .outline()
                                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .px(crate::typography::spx(6.0))
                                            .label(i18n::tr_zh("-15分"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.rem_custom_minute = (this.rem_custom_minute + 45) % 60;
                                                this.sync_reminder_inputs_from_draft(window, cx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("rem-m-inc")
                                            .outline()
                                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .px(crate::typography::spx(6.0))
                                            .label(i18n::tr_zh("+15分"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.rem_custom_minute = (this.rem_custom_minute + 15) % 60;
                                                this.sync_reminder_inputs_from_draft(window, cx);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.rem_input_error.clone(), |col, err| {
                        col.child(
                            div()
                                .w_full()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .text_start_dir()
                                .child(err),
                        )
                    })
                    // 常用时刻胶囊（覆盖早间至深夜加班时段）
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(4.0))
                            .flex_wrap()
                            .children(
                                [
                                    (9u32, 0u32),
                                    (11, 0),
                                    (14, 0),
                                    (16, 30),
                                    (18, 0),
                                    (20, 0),
                                    (22, 0),
                                    (23, 0),
                                ]
                                .into_iter()
                                .map(|(hh, mm)| {
                                    let active =
                                        self.rem_custom_hour == hh && self.rem_custom_minute == mm;
                                    div()
                                        .id(SharedString::from(format!("rem-qt-{hh}-{mm}")))
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(if active {
                                            pal.accent
                                        } else {
                                            opaque_popover_sub_bg(pal).into()
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(if active {
                                            pal.on_accent
                                        } else {
                                            pal.text_secondary
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.rem_custom_hour = hh;
                                            this.rem_custom_minute = mm;
                                            this.sync_reminder_inputs_from_draft(window, cx);
                                            cx.notify();
                                        }))
                                        .child(ltr_isolate(&format!("{hh:02}:{mm:02}")))
                                }),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(6.0))
                            .child(
                                Button::new("rem-apply-custom")
                                    .primary()
                                    .flex_1()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .label(i18n::tr_zh("保存提醒"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_custom_reminder_from_inputs(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("rem-clear-btn")
                                    .ghost()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(9.0))
                                    .label(i18n::tr_zh("清除"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(tid) = this.selected_task_id.clone() {
                                            let _ = this.store.set_task_reminder(&tid, "");
                                        }
                                        this.active_popover = ActivePopover::None;
                                        this.rem_input_error = None;
                                        this.release_input_focus(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 2. 截止日期迷你月历弹出器（今天/明天/下周 + 完整交互月历）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_duedate_popover(
        &self,
        shell: gpui_kit::Div,
        year: i32,
        month: u32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let today = Local::now().date_naive();
        let selected_due = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id))
            .map(|t| t.due_date.clone())
            .unwrap_or_default();
        let cells = build_month_calendar(year, month, today);
        let (prev_y, prev_m) = if month <= 1 { (year - 1, 12) } else { (year, month - 1) };
        let (next_y, next_m) = if month >= 12 { (year + 1, 1) } else { (year, month + 1) };
        let year_str = year.to_string();
        let month_str = format!("{month:02}");

        let apply_due_btn =
            |id: &'static str, lbl: SharedString, iso: String, cx: &mut Context<Self>| {
                Button::new(id)
                    .outline()
                    .flex_1()
                    .h(crate::typography::spx(BTN_H_COMPACT))
                    .px(crate::typography::spx(6.0))
                    .label(lbl)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let _ = this.store.update_task_details(&tid, None, None, Some(&iso), None);
                        }
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    }))
            };

        shell
            .child(self.render_popover_header(i18n::tr_zh("选择截止日期"), "calendar", pal, cx))
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(10.0))
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(apply_due_btn("cal-today", i18n::tr_zh("今天"), today_iso_date(), cx))
                            .child(apply_due_btn("cal-tmr", i18n::tr_zh("明天"), offset_iso_date(1), cx))
                            .child(apply_due_btn("cal-week", i18n::tr_zh("下周"), offset_iso_date(7), cx)),
                    )
                    // 月份切换条
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .px(px(2.0))
                            .child(
                                div()
                                    .id("cal-prev-month")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_popover = ActivePopover::DueDate {
                                            year: prev_y,
                                            month: prev_m,
                                        };
                                        cx.notify();
                                    }))
                                    .child(lucide_svg(icon_chevron_back(), 14.0).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_fmt(
                                        "{{year}} 年 {{month}} 月",
                                        &[("year", &year_str), ("month", &month_str)],
                                    )),
                            )
                            .child(
                                div()
                                    .id("cal-next-month")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_popover = ActivePopover::DueDate {
                                            year: next_y,
                                            month: next_m,
                                        };
                                        cx.notify();
                                    }))
                                    .child(lucide_svg(icon_chevron_forward(), 14.0).text_color(pal.text_secondary)),
                            ),
                    )
                    // 星期表头
                    .child(
                        h_dir()
                            .w_full()
                            .justify_between()
                            .children((1u8..=7u8).map(|d| {
                                div()
                                    .w(px(36.0))
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(localized_weekday_single(d))
                            })),
                    )
                    // 6×7 月历格
                    .child(
                        v_flex().gap(px(2.0)).children((0..6).map(|row| {
                            h_dir().w_full().justify_between().children((0..7).map(|col| {
                                let cell = &cells[row * 7 + col];
                                let is_selected = cell.iso == selected_due;
                                let iso_click = cell.iso.clone();
                                div()
                                    .id(SharedString::from(format!("cal-d-{}", cell.iso)))
                                    .w(px(36.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if is_selected {
                                        pal.accent
                                    } else if cell.is_today {
                                        hex_alpha(0x2563EB, if pal.dark { 0x26 } else { 0x12 })
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if cell.is_today && !is_selected {
                                        pal.accent
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| {
                                        s.bg(if is_selected {
                                            pal.accent
                                        } else {
                                            pal.wash_strong
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(tid) = this.selected_task_id.clone() {
                                            let _ = this.store.update_task_details(
                                                &tid,
                                                None,
                                                None,
                                                Some(&iso_click),
                                                None,
                                            );
                                        }
                                        this.active_popover = ActivePopover::None;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if is_selected || cell.is_today {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if is_selected {
                                                pal.on_accent
                                            } else if !cell.in_current_month {
                                                pal.text_muted
                                            } else {
                                                pal.text_primary
                                            })
                                            .child(cell.day.to_string()),
                                    )
                            }))
                        })),
                    )
                    .child(flat_divider(pal))
                    .child(
                        Button::new("cal-clear")
                            .ghost()
                            .w_full()
                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .label(i18n::tr_zh("清除截止日期"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(tid) = this.selected_task_id.clone() {
                                    let _ = this.store.update_task_details(&tid, None, None, Some(""), None);
                                }
                                this.active_popover = ActivePopover::None;
                                cx.notify();
                            })),
                    ),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 3. 重复周期弹出器（每天/工作日/每周/每月/每年 + 自定义间隔与星期多选）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_recurrence_popover(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_task = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id));
        let cur_rule = cur_task.map(|t| t.recurrence).unwrap_or(RecurrenceRule::None);
        let cur_interval = cur_task.map(|t| t.recurrence_interval).unwrap_or(1);

        let presets: Vec<(&'static str, SharedString, RecurrenceRule)> = vec![
            ("rec-daily", i18n::tr_zh("每天"), RecurrenceRule::Daily),
            ("rec-weekdays", i18n::tr_zh("工作日（周一至周五）"), RecurrenceRule::Weekdays),
            ("rec-weekly", i18n::tr_zh("每周"), RecurrenceRule::Weekly),
            ("rec-monthly", i18n::tr_zh("每月"), RecurrenceRule::Monthly),
            ("rec-yearly", i18n::tr_zh("每年"), RecurrenceRule::Yearly),
            ("rec-none", i18n::tr_zh("不重复"), RecurrenceRule::None),
        ];

        let unit_pills: Vec<(SharedString, RecurrenceRule)> = vec![
            (i18n::tr_zh("天"), RecurrenceRule::Daily),
            (i18n::tr_zh("周"), RecurrenceRule::Weekly),
            (i18n::tr_zh("月"), RecurrenceRule::Monthly),
            (i18n::tr_zh("年"), RecurrenceRule::Yearly),
        ];

        shell
            .child(self.render_popover_header(i18n::tr_zh("重复周期"), "repeat", pal, cx))
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(8.0))
                    .gap(px(2.0))
                    .children(presets.into_iter().map(|(id, lbl, rule)| {
                        let selected = cur_rule == rule && cur_interval <= 1;
                        h_dir()
                            .id(id)
                            .h(px(32.0))
                            .px(px(10.0))
                            .gap(px(8.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if selected {
                                pal.wash_strong
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(tid) = this.selected_task_id.clone() {
                                    let _ = this.store.set_task_recurrence(&tid, rule, 1, Vec::new());
                                }
                                this.active_popover = ActivePopover::None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if selected {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    })
                                    .text_start_dir()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(lbl),
                            )
                            .when(selected, |r| {
                                r.child(
                                    lucide_svg("check", 13.5)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                            })
                    })),
            )
            .child(flat_divider(pal))
            // 自定义间隔 + 每周星期多选
            .child(
                v_flex()
                    .p(px(10.0))
                    .gap(px(8.0))
                    .items_start_dir()
                    .child(
                        div()
                            .w_full()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh("自定义循环频率")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("每")),
                            )
                            .child(
                                Button::new("rec-int-dec")
                                    .outline()
                                    .h(px(26.0))
                                    .px(px(7.0))
                                    .label("-")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rec_custom_interval =
                                            this.rec_custom_interval.saturating_sub(1).max(1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(28.0))
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(self.rec_custom_interval.to_string()),
                            )
                            .child(
                                Button::new("rec-int-inc")
                                    .outline()
                                    .h(px(26.0))
                                    .px(px(7.0))
                                    .label("+")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rec_custom_interval =
                                            (this.rec_custom_interval + 1).min(99);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                h_dir().flex_1().min_w(px(120.0)).gap(px(3.0)).children(
                                    unit_pills.into_iter().map(|(lbl, rule)| {
                                        let active = self.rec_custom_rule == rule;
                                        div()
                                            .id(SharedString::from(format!("rec-u-{}", rule.as_str())))
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(26.0))
                                            .px(px(3.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                pal.accent
                                            } else {
                                                opaque_popover_sub_bg(pal).into()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                pal.on_accent
                                            } else {
                                                pal.text_secondary
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.rec_custom_rule = rule;
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(lbl),
                                            )
                                    }),
                                ),
                            ),
                    )
                    .when(self.rec_custom_rule == RecurrenceRule::Weekly, |col| {
                        col.child(
                            h_dir().w_full().gap(px(4.0)).justify_between().children(
                                (1u8..=7u8).map(|day_num| {
                                    let picked = self.rec_custom_weekdays.contains(&day_num);
                                    let lbl = localized_weekday_single(day_num);
                                    div()
                                        .id(SharedString::from(format!("rec-wd-{day_num}")))
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(26.0))
                                        .rounded(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if picked {
                                            pal.accent
                                        } else {
                                            opaque_popover_sub_bg(pal).into()
                                        })
                                        .border_1()
                                        .border_color(if picked {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if picked {
                                            pal.on_accent
                                        } else {
                                            pal.text_secondary
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(pos) = this
                                                .rec_custom_weekdays
                                                .iter()
                                                .position(|&d| d == day_num)
                                            {
                                                this.rec_custom_weekdays.remove(pos);
                                            } else {
                                                this.rec_custom_weekdays.push(day_num);
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(lbl),
                                        )
                                }),
                            ),
                        )
                    })
                    .child(
                        Button::new("rec-apply-custom")
                            .primary()
                            .w_full()
                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .label(i18n::tr_zh("应用自定义周期"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(tid) = this.selected_task_id.clone() {
                                    let rule = if this.rec_custom_rule == RecurrenceRule::None {
                                        RecurrenceRule::Daily
                                    } else {
                                        this.rec_custom_rule
                                    };
                                    let _ = this.store.set_task_recurrence(
                                        &tid,
                                        rule,
                                        this.rec_custom_interval.max(1),
                                        this.rec_custom_weekdays.clone(),
                                    );
                                }
                                this.active_popover = ActivePopover::None;
                                cx.notify();
                            })),
                    ),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 4. 跟进人 / 责任人弹出器（输入 + 历史人名下拉联想）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_assignee_popover(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let history = self.store.known_assignees();
        let current_assignee = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id))
            .map(|t| t.assignee.clone())
            .unwrap_or_default();

        shell
            .child(self.render_popover_header(i18n::tr_zh("跟进人 / 责任人"), "user-plus", pal, cx))
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(10.0))
                    .gap(px(9.0))
                    .items_start_dir()
                    .child(
                        div()
                            .w_full()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh(
                                "记录负责跟进的同事或外部联系人，可在左侧「委派跟进」统一追踪。",
                            )),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.assignee_input)),
                            )
                            .child(
                                Button::new("assignee-save-btn")
                                    .primary()
                                    .h(crate::typography::spx(BTN_H_STANDARD)).text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .px(crate::typography::spx(11.0))
                                    .label(i18n::tr_zh("确定"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let name = this.assignee_input.read(cx).value().trim().to_string();
                                        if let Some(tid) = this.selected_task_id.clone() {
                                            let _ = this.store.set_task_assignee(&tid, &name);
                                            this.status_notice = Some(if name.is_empty() {
                                                i18n::tr_zh_str("已清除跟进人")
                                            } else {
                                                i18n::tr_zh_fmt_str(
                                                    "已指派跟进人：{{name}}",
                                                    &[("name", name.as_str())],
                                                )
                                            });
                                        }
                                        this.active_popover = ActivePopover::None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(!history.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .gap(px(5.0))
                                .items_start_dir()
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .child(i18n::tr_zh("常用跟进人（点击秒选）")),
                                )
                                .child(
                                    h_dir().w_full().gap(px(5.0)).flex_wrap().children(
                                        history.into_iter().take(12).map(|(name, cnt)| {
                                            let is_cur = name.eq_ignore_ascii_case(&current_assignee);
                                            let pick_name = name.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("hist-asg-{name}")))
                                                .px(px(8.0))
                                                .py(px(3.5))
                                                .rounded(px(99.0))
                                                .gap(px(5.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if is_cur {
                                                    pal.accent
                                                } else {
                                                    opaque_popover_sub_bg(pal).into()
                                                })
                                                .border_1()
                                                .border_color(if is_cur {
                                                    pal.accent
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .hover(|s| {
                                                    s.bg(if is_cur {
                                                        pal.accent
                                                    } else {
                                                        pal.wash_strong
                                                    })
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(tid) = this.selected_task_id.clone() {
                                                        let _ = this
                                                            .store
                                                            .set_task_assignee(&tid, &pick_name);
                                                        this.status_notice = Some(i18n::tr_zh_fmt_str(
                                                            "已指派跟进人：{{name}}",
                                                            &[("name", pick_name.as_str())],
                                                        ));
                                                    }
                                                    this.active_popover = ActivePopover::None;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if is_cur {
                                                            pal.on_accent
                                                        } else {
                                                            pal.text_primary
                                                        })
                                                        .child(name),
                                                )
                                                .when(cnt > 0, |chip| {
                                                    chip.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(if is_cur {
                                                                pal.on_accent
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(cnt.to_string()),
                                                    )
                                                })
                                        }),
                                    ),
                                ),
                        )
                    })
                    .when(!current_assignee.is_empty(), |col| {
                        col.child(div().w_full().child(flat_divider(pal))).child(
                            Button::new("assignee-clear-pop")
                                .ghost()
                                .w_full()
                                .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .label(i18n::tr_zh("清除当前跟进人"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tid) = this.selected_task_id.clone() {
                                        let _ = this.store.set_task_assignee(&tid, "");
                                    }
                                    this.active_popover = ActivePopover::None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 5. 移动任务到其他清单弹出器
    // ─────────────────────────────────────────────────────────────────────────
    fn render_move_list_popover(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_list_id = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id))
            .map(|t| t.list_id.clone())
            .unwrap_or_else(|| LIST_TASKS.to_string());
        let lists = self.store.database().lists.clone();

        let make_row = |id_key: String, target_id: String, name: String, icon: &'static str, active: bool, cx: &mut Context<Self>| {
            let notice_name = name.clone();
            h_dir()
                .id(SharedString::from(id_key))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(R_CONTROL))
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .bg(if active { pal.wash_strong } else { gpui_kit::transparent_black() })
                .hover(|s| s.bg(pal.wash_strong))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tid) = this.selected_task_id.clone() {
                        let _ = this.store.move_task_to_list(&tid, &target_id);
                        this.status_notice = Some(i18n::tr_zh_fmt_str(
                            "已移动至「{{name}}」",
                            &[("name", notice_name.as_str())],
                        ));
                    }
                    this.active_popover = ActivePopover::None;
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .flex_1()
                        .gap(px(8.0))
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            lucide_svg(icon, 13.5)
                                .flex_shrink_0()
                                .text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(name),
                        ),
                )
                .when(active, |r| {
                    r.child(
                        lucide_svg("check", 13.0)
                            .flex_shrink_0()
                            .text_color(pal.accent_text),
                    )
                })
        };

        shell
            .child(self.render_popover_header(i18n::tr_zh("移动到清单"), "folder-input", pal, cx))
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(6.0))
                    .gap(px(2.0))
                    .max_h(px(300.0))
                    .child(make_row(
                        "mv-inbox".into(),
                        LIST_TASKS.to_string(),
                        i18n::tr_zh_str("收集箱"),
                        "layers",
                        cur_list_id == LIST_TASKS,
                        cx,
                    ))
                    .children(lists.into_iter().map(|l| {
                        let act = cur_list_id == l.id;
                        make_row(format!("mv-{}", l.id), l.id, l.name, "folder", act, cx)
                    }))
                    .overflow_y_scrollbar(),
            )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 6. 列表右上角 `...` 更多菜单（1:1 复刻截图 3 + 日报复制 + 安全删除）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_list_more_menu(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_custom = self.is_active_view_custom_list();
        let active_view_id = self.active_view.clone();
        let (view_title, _) = self.current_view_meta();
        let (cur_sort, cur_asc) = self.store.get_view_sort(&active_view_id);
        let cur_theme_id = self
            .preview_theme_override
            .clone()
            .unwrap_or_else(|| self.store.get_view_theme(&active_view_id));
        let total_tasks_in_list = if is_custom {
            self.store.total_count_for_list(&active_view_id)
        } else {
            0
        };

        let menu_item = |id: &'static str, icon: &'static str, label: SharedString, danger: bool| {
            h_dir()
                .id(id)
                .h(px(34.0))
                .px(px(12.0))
                .gap(px(10.0))
                .items_center()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(if danger {
                        hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                    } else {
                        pal.wash_strong
                    })
                })
                .child(
                    lucide_svg(icon, 14.5)
                        .flex_shrink_0()
                        .text_color(if danger {
                            pal.danger
                        } else {
                            pal.text_secondary
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if danger { pal.danger } else { pal.text_primary })
                        .text_start_dir()
                        .overflow_x_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
        };

        let sort_options: &[TodoSortBy] = &[
            TodoSortBy::Default,
            TodoSortBy::Importance,
            TodoSortBy::DueDate,
            TodoSortBy::MyDay,
            TodoSortBy::Alphabetical,
            TodoSortBy::CreatedAt,
        ];

        let render_swatch_row = |presets: &'static [super::theme::ListThemePreset],
                                 cur_id: &str,
                                 view_id: &str,
                                 cx: &mut Context<Self>| {
            h_dir().gap(px(6.0)).children(presets.iter().map(|preset| {
                let selected = cur_id == preset.id;
                let vid = view_id.to_string();
                let pid = preset.id;
                let lbl = preset.label();
                let tip_lbl = lbl.clone();
                let notice_lbl = lbl.clone();
                div()
                    .id(SharedString::from(format!("th-sw-{pid}")))
                    .relative()
                    .w(px(31.0))
                    .h(px(27.0))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if selected {
                        pal.accent
                    } else {
                        pal.border_hairline
                    })
                    .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.set_view_theme(&vid, pid);
                        this.status_notice = Some(i18n::tr_zh_fmt_str(
                            "已切换主题「{{name}}」",
                            &[("name", notice_lbl.as_ref())],
                        ));
                        cx.notify();
                    }))
                    .child(render_theme_swatch_preview(preset, self.dark))
                    .when(selected, |tile| {
                        tile.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x00000038))
                                .child(lucide_svg("check", 13.0).text_color(gpui_kit::rgb(0xFFFFFF))),
                        )
                    })
            }))
        };

        let vid_reset = active_view_id.clone();
        let vid_neutral = active_view_id.clone();
        let vid_img = active_view_id.clone();
        let vid_pin_start = active_view_id.clone();
        let vname_pin_start = view_title.clone();
        let vid_pin_desk = active_view_id.clone();
        let vname_pin_desk = view_title.clone();
        let vid_del_keep = active_view_id.clone();
        let vid_del_all = active_view_id.clone();

        shell.child(
            v_flex()
                .w_full()
                .py(px(5.0))
                // 1. 重命名列表（自定义清单）
                .when(is_custom, |col| {
                    col.child(
                        menu_item("more-rename-list", "pencil", i18n::tr_zh("重命名列表"), false)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_rename_active_list(window, cx);
                            })),
                    )
                })
                // 2. 排序依据（带展开子区 + 升降序）
                .child(
                    menu_item("more-sort-toggle", "arrow-up-down", i18n::tr_zh("排序依据"), false)
                        .child(
                            div()
                                .max_w(px(96.0))
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(localized_sort_label(cur_sort)),
                        )
                        .child(
                            lucide_svg(
                                if self.more_menu_sort_expanded {
                                    "chevron-down"
                                } else {
                                    icon_chevron_forward()
                                },
                                13.0,
                            )
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.more_menu_sort_expanded = !this.more_menu_sort_expanded;
                            cx.notify();
                        })),
                )
                .when(self.more_menu_sort_expanded, |col| {
                    col.child(
                        v_flex()
                            .mx(px(10.0))
                            .mb(px(6.0))
                            .p(px(5.0))
                            .rounded(px(R_CONTROL))
                            .bg(opaque_popover_sub_bg(pal))
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(2.0))
                            .children(sort_options.iter().map(|&opt| {
                                let selected = cur_sort == opt;
                                let vid = active_view_id.clone();
                                let opt_lbl = localized_sort_label(opt);
                                let opt_lbl_notice = opt_lbl.clone();
                                h_dir()
                                    .id(SharedString::from(format!("sort-opt-{}", opt.as_str())))
                                    .h(px(28.0))
                                    .px(px(8.0))
                                    .gap(px(6.0))
                                    .rounded(px(5.0))
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .bg(if selected {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next_asc = if cur_sort == opt && opt != TodoSortBy::Default {
                                            !cur_asc
                                        } else {
                                            matches!(opt, TodoSortBy::DueDate | TodoSortBy::Alphabetical)
                                        };
                                        let _ = this.store.set_view_sort(&vid, opt, next_asc);
                                        this.status_notice = Some(i18n::tr_zh_fmt_str(
                                            "已切换排序：{{sort}}",
                                            &[("sort", opt_lbl_notice.as_ref())],
                                        ));
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if selected {
                                                pal.accent_text
                                            } else {
                                                pal.text_primary
                                            })
                                            .text_start_dir()
                                            .overflow_x_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(opt_lbl),
                                    )
                                    .when(selected && opt != TodoSortBy::Default, |r| {
                                        r.child(
                                            lucide_svg(
                                                if cur_asc { "arrow-up" } else { "arrow-down" },
                                                12.5,
                                            )
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                        )
                                    })
                                    .when(selected && opt == TodoSortBy::Default, |r| {
                                        r.child(
                                            lucide_svg("check", 12.5)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                    })
                            })),
                    )
                })
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                // 3. 主题三层网格选择器（纯色 7 + 淡彩纸 7 + 0KB GPU 艺术画布 8 + 自定义本地壁纸）
                .child(
                    v_flex()
                        .px(px(12.0))
                        .py(px(6.0))
                        .gap(px(7.0))
                        .child(
                            h_dir()
                                .flex_wrap()
                                .gap(px(6.0))
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .child(i18n::tr_zh("主题")),
                                )
                                .child(
                                    h_dir()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .items_center()
                                        .when(cur_theme_id != "neutral", |r| {
                                            r.child(
                                                div()
                                                    .id("th-set-neutral")
                                                    .px(px(6.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.preview_theme_override = None;
                                                        let _ = this.store.set_view_theme(&vid_neutral, "neutral");
                                                        this.status_notice = Some(i18n::tr_zh_str("已切换为纯净中性纸面"));
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("纯净纸面")),
                                            )
                                        })
                                        .when(!cur_theme_id.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .id("th-reset-default")
                                                    .px(px(6.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.accent_text)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.preview_theme_override = None;
                                                        let _ = this.store.set_view_theme(&vid_reset, "");
                                                        this.status_notice = Some(i18n::tr_zh_str("已恢复默认氛围主题"));
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("恢复默认")),
                                            )
                                        }),
                                ),
                        )
                        .child(render_swatch_row(
                            SOLID_THEME_PRESETS,
                            &cur_theme_id,
                            &active_view_id,
                            cx,
                        ))
                        .child(render_swatch_row(
                            TINT_THEME_PRESETS,
                            &cur_theme_id,
                            &active_view_id,
                            cx,
                        ))
                        .child(render_swatch_row(
                            &ART_THEME_PRESETS[..7],
                            &cur_theme_id,
                            &active_view_id,
                            cx,
                        ))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(render_swatch_row(
                                    &ART_THEME_PRESETS[7..],
                                    &cur_theme_id,
                                    &active_view_id,
                                    cx,
                                ))
                                .child(
                                    h_dir()
                                        .id("th-pick-local-img")
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(27.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .bg(opaque_popover_sub_bg(pal))
                                        .border_1()
                                        .border_color(if cur_theme_id.starts_with("image:") {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .gap(px(5.0))
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_browse_theme_image(&vid_img, cx);
                                        }))
                                        .child(
                                            lucide_svg("image", 12.5)
                                                .flex_shrink_0()
                                                .text_color(pal.text_secondary),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(if cur_theme_id.starts_with("image:") {
                                                    i18n::tr_zh("更换本地壁纸")
                                                } else {
                                                    i18n::tr_zh("自定义本地壁纸...")
                                                }),
                                        ),
                                ),
                        ),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                // 4. 打印 / 邮件 / 日报复制 / 快捷方式直达
                .child(
                    menu_item("more-print-list", "printer", i18n::tr_zh("打印此列表"), false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.active_popover = ActivePopover::None;
                            this.print_active_list(cx);
                        })),
                )
                .child(
                    menu_item("more-email-list", "mail", i18n::tr_zh("以电子邮件发送列表"), false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.active_popover = ActivePopover::None;
                            this.email_active_list(cx);
                        })),
                )
                .child(
                    menu_item(
                        "more-copy-report",
                        "copy",
                        i18n::tr_zh("复制为日报 / 纯文本清单"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.copy_active_list_plain_text(cx);
                    })),
                )
                .child(
                    menu_item(
                        "more-pin-start",
                        "pin",
                        i18n::tr_zh("固定到「开始」菜单快捷方式"),
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.create_shortcut_for_list(
                            &vid_pin_start,
                            &vname_pin_start,
                            false,
                            cx,
                        );
                    })),
                )
                .child(
                    menu_item(
                        "more-pin-desktop",
                        "external-link",
                        i18n::tr_zh("创建桌面直达快捷方式"),
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.create_shortcut_for_list(
                            &vid_pin_desk,
                            &vname_pin_desk,
                            true,
                            cx,
                        );
                    })),
                )
                // 5. 安全删除列表（仅自定义清单可见，提供二次确认与保留/清空双选项）
                .when(is_custom, |col| {
                    let count_str = total_tasks_in_list.to_string();
                    col.child(div().my(px(4.0)).child(flat_divider(pal))).child(
                        if !self.more_menu_delete_confirm {
                            menu_item("more-delete-list", "trash-2", i18n::tr_zh("删除列表"), true)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.more_menu_delete_confirm = true;
                                    cx.notify();
                                }))
                                .into_any_element()
                        } else {
                            v_flex()
                                .mx(px(10.0))
                                .my(px(4.0))
                                .p(px(9.0))
                                .rounded(px(R_CARD))
                                .bg(hex_alpha(0xE11D48, if pal.dark { 0x1E } else { 0x0C }))
                                .border_1()
                                .border_color(hex_alpha(0xE11D48, if pal.dark { 0x50 } else { 0x3A }))
                                .gap(px(7.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.danger)
                                        .text_start_dir()
                                        .child(i18n::tr_zh_fmt(
                                            "确认删除「{{name}}」（含 {{count}} 项任务）？",
                                            &[
                                                ("name", view_title.as_str()),
                                                ("count", count_str.as_str()),
                                            ],
                                        )),
                                )
                                .child(
                                    Button::new("confirm-del-keep")
                                        .outline()
                                        .w_full()
                                        .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .label(i18n::tr_zh("仅删清单（任务移入收集箱）"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this
                                                .store
                                                .delete_list_with_options(&vid_del_keep, false);
                                            this.active_view = LIST_MY_DAY.to_string();
                                            this.active_popover = ActivePopover::None;
                                            this.more_menu_delete_confirm = false;
                                            this.status_notice = Some(i18n::tr_zh_str(
                                                "已删除清单，原有任务已安全保留至「收集箱」",
                                            ));
                                            cx.notify();
                                        })),
                                )
                                .when(total_tasks_in_list > 0, |c2| {
                                    c2.child(
                                        Button::new("confirm-del-all")
                                            .danger()
                                            .w_full()
                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                            .label(i18n::tr_zh_fmt(
                                                "连同 {{count}} 项任务一并删除",
                                                &[("count", count_str.as_str())],
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this
                                                    .store
                                                    .delete_list_with_options(&vid_del_all, true);
                                                this.active_view = LIST_MY_DAY.to_string();
                                                this.selected_task_id = None;
                                                this.active_popover = ActivePopover::None;
                                                this.more_menu_delete_confirm = false;
                                                this.status_notice =
                                                    Some(i18n::tr_zh_str("已删除清单及内部任务"));
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("confirm-del-cancel")
                                        .ghost()
                                        .w_full()
                                        .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .label(i18n::tr_zh("取消"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.more_menu_delete_confirm = false;
                                            cx.notify();
                                        })),
                                )
                                .into_any_element()
                        },
                    )
                })
                .overflow_y_scrollbar(),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 7. 左侧自定义清单右键菜单（1:1 对齐用户图 1：重命名/移入分组/打印/邮件/固定开始/复制列表/删除）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_sidebar_context_menu(
        &self,
        shell: gpui_kit::Div,
        list_id: String,
        list_name: String,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lid_ren = list_id.clone();
        let lid_th = list_id.clone();
        let lid_print = list_id.clone();
        let lid_mail = list_id.clone();
        let lid_pin = list_id.clone();
        let lname_pin = list_name.clone();
        let lid_dup = list_id.clone();
        let lid_del_keep = list_id.clone();
        let lid_del_all = list_id.clone();
        let lid_ungroup = list_id.clone();

        let cur_group_id = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.group_id.clone())
            .unwrap_or_default();
        let groups = self.store.database().groups.clone();
        let total_tasks_in_list = self.store.total_count_for_list(&list_id);
        let count_str = total_tasks_in_list.to_string();

        let item = |id: &'static str, icon: &'static str, lbl: SharedString, kbd: &'static str, danger: bool| {
            h_dir()
                .id(id)
                .h(px(33.0))
                .px(px(12.0))
                .gap(px(9.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(if danger {
                        hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                    } else {
                        pal.wash_strong
                    })
                })
                .child(
                    h_dir()
                        .flex_1()
                        .gap(px(9.0))
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            lucide_svg(icon, 14.0)
                                .flex_shrink_0()
                                .text_color(if danger {
                                    pal.danger
                                } else {
                                    pal.text_secondary
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if danger { pal.danger } else { pal.text_primary })
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(lbl),
                        ),
                )
                .when(!kbd.is_empty(), |r| {
                    r.child(div().flex_shrink_0().child(menu_shortcut_hint(kbd, pal)))
                })
        };

        shell.child(
            v_flex()
                .py(px(5.0))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(4.0))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .overflow_x_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(list_name.clone()),
                )
                .child(flat_divider(pal))
                .child(
                    item("ctx-ren", "pencil", i18n::tr_zh("重命名列表"), "F2", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.active_view = lid_ren.clone();
                            this.begin_rename_active_list(window, cx);
                        }),
                    ),
                )
                .child(
                    item(
                        "ctx-theme",
                        "palette",
                        i18n::tr_zh("设置主题与排序..."),
                        "",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_view = lid_th.clone();
                        this.active_popover = ActivePopover::ListMoreMenu;
                        this.more_menu_delete_confirm = false;
                        cx.notify();
                    })),
                )
                // 移入分组 / 移出分组（拖拽之外的零失误双通道）
                .when(!groups.is_empty(), |col| {
                    let has_grp = !cur_group_id.is_empty();
                    col.child(
                        item("ctx-grp-toggle", "folder-input", i18n::tr_zh("移入分组"), "", false)
                            .child(
                                lucide_svg(
                                    if self.ctx_menu_group_expanded {
                                        "chevron-down"
                                    } else {
                                        icon_chevron_forward()
                                    },
                                    13.0,
                                )
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ctx_menu_group_expanded = !this.ctx_menu_group_expanded;
                                cx.notify();
                            })),
                    )
                    .when(self.ctx_menu_group_expanded, |c2| {
                        c2.child(
                            v_flex()
                                .mx(px(10.0))
                                .mb(px(4.0))
                                .p(px(4.0))
                                .rounded(px(R_CONTROL))
                                .bg(opaque_popover_sub_bg(pal))
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(2.0))
                                .children(groups.iter().map(|g| {
                                    let is_in = cur_group_id == g.id;
                                    let lid_assign = list_id.clone();
                                    let gid_assign = g.id.clone();
                                    let gname = g.name.clone();
                                    h_dir()
                                        .id(SharedString::from(format!("ctx-grp-{}", g.id)))
                                        .h(px(27.0))
                                        .px(px(8.0))
                                        .gap(px(6.0))
                                        .rounded(px(5.0))
                                        .items_center()
                                        .justify_between()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this
                                                .store
                                                .assign_list_to_group(&lid_assign, &gid_assign);
                                            this.status_notice = Some(i18n::tr_zh_fmt_str(
                                                "已移入分组「{{name}}」",
                                                &[("name", gname.as_str())],
                                            ));
                                            this.active_popover = ActivePopover::None;
                                            this.ctx_menu_group_expanded = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(if is_in {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_primary
                                                })
                                                .text_start_dir()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(g.name.clone()),
                                        )
                                        .when(is_in, |r| {
                                            r.child(
                                                lucide_svg("check", 12.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                        })
                                }))
                                .when(has_grp, |c3| {
                                    c3.child(flat_divider(pal)).child(
                                        h_dir()
                                            .id("ctx-grp-remove")
                                            .h(px(27.0))
                                            .px(px(8.0))
                                            .rounded(px(5.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this
                                                    .store
                                                    .assign_list_to_group(&lid_ungroup, "");
                                                this.status_notice =
                                                    Some(i18n::tr_zh_str("已移出分组回到顶层列表"));
                                                this.active_popover = ActivePopover::None;
                                                this.ctx_menu_group_expanded = false;
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("folder-minus", 12.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(i18n::tr_zh("移出当前分组")),
                                            ),
                                    )
                                }),
                        )
                    })
                })
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                .child(
                    item("ctx-print", "printer", i18n::tr_zh("打印此列表"), "", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.active_view = lid_print.clone();
                            this.active_popover = ActivePopover::None;
                            this.print_active_list(cx);
                        }),
                    ),
                )
                .child(
                    item(
                        "ctx-email",
                        "mail",
                        i18n::tr_zh("以电子邮件发送列表"),
                        "",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_view = lid_mail.clone();
                        this.active_popover = ActivePopover::None;
                        this.email_active_list(cx);
                    })),
                )
                .child(
                    item("ctx-pin", "pin", i18n::tr_zh("固定到「开始」"), "", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.active_popover = ActivePopover::None;
                            this.create_shortcut_for_list(&lid_pin, &lname_pin, false, cx);
                        }),
                    ),
                )
                .child(
                    item("ctx-dup", "copy", i18n::tr_zh("复制列表"), "", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Ok(Some(dup)) = this.store.duplicate_list(&lid_dup) {
                                this.active_view = dup.id;
                                this.status_notice = Some(i18n::tr_zh_fmt_str(
                                    "已复制清单「{{name}}」",
                                    &[("name", dup.name.as_str())],
                                ));
                            }
                            this.active_popover = ActivePopover::None;
                            cx.notify();
                        }),
                    ),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                .child(if !self.more_menu_delete_confirm {
                    item("ctx-del", "trash-2", i18n::tr_zh("删除列表"), "Delete", true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.more_menu_delete_confirm = true;
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    v_flex()
                        .mx(px(10.0))
                        .my(px(4.0))
                        .p(px(9.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x1E } else { 0x0C }))
                        .border_1()
                        .border_color(hex_alpha(0xE11D48, if pal.dark { 0x50 } else { 0x3A }))
                        .gap(px(6.0))
                        .child(
                            div()
                                .w_full()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.danger)
                                .text_start_dir()
                                .child(i18n::tr_zh_fmt(
                                    "确认删除「{{name}}」（含 {{count}} 项）？",
                                    &[
                                        ("name", list_name.as_str()),
                                        ("count", count_str.as_str()),
                                    ],
                                )),
                        )
                        .child(
                            Button::new("ctx-del-keep")
                                .outline()
                                .w_full()
                                .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .label(i18n::tr_zh("仅删清单（保留任务）"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.store.delete_list_with_options(&lid_del_keep, false);
                                    if this.active_view == lid_del_keep {
                                        this.active_view = LIST_MY_DAY.to_string();
                                    }
                                    this.active_popover = ActivePopover::None;
                                    this.more_menu_delete_confirm = false;
                                    this.status_notice = Some(i18n::tr_zh_str(
                                        "已删除清单，任务已安全移入「收集箱」",
                                    ));
                                    cx.notify();
                                })),
                        )
                        .when(total_tasks_in_list > 0, |c| {
                            c.child(
                                Button::new("ctx-del-all")
                                    .danger()
                                    .w_full()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .label(i18n::tr_zh_fmt(
                                        "连同 {{count}} 项任务一并删",
                                        &[("count", count_str.as_str())],
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.store.delete_list_with_options(&lid_del_all, true);
                                        if this.active_view == lid_del_all {
                                            this.active_view = LIST_MY_DAY.to_string();
                                        }
                                        this.selected_task_id = None;
                                        this.active_popover = ActivePopover::None;
                                        this.more_menu_delete_confirm = false;
                                        this.status_notice =
                                            Some(i18n::tr_zh_str("已删除清单及内部任务"));
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("ctx-del-cancel")
                                .ghost()
                                .w_full()
                                .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .label(i18n::tr_zh("取消"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.more_menu_delete_confirm = false;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                })
                .overflow_y_scrollbar(),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 8. 左侧清单分组右键菜单（重命名组 / 安全解散组）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_sidebar_group_menu(
        &self,
        shell: gpui_kit::Div,
        group_id: String,
        group_name: String,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let gid_ren = group_id.clone();
        let gid_del = group_id.clone();
        shell.child(
            v_flex()
                .py(px(5.0))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(4.0))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .overflow_x_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(group_name),
                )
                .child(flat_divider(pal))
                .child(
                    h_dir()
                        .id("grp-ctx-rename")
                        .h(px(33.0))
                        .px(px(12.0))
                        .gap(px(9.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.begin_rename_group(&gid_ren, window, cx);
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(px(9.0))
                                .items_center()
                                .child(
                                    lucide_svg("pencil", 14.0)
                                        .flex_shrink_0()
                                        .text_color(pal.text_secondary),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("重命名组")),
                                ),
                        )
                        .child(div().flex_shrink_0().child(kbd_cap_compact("F2", pal))),
                )
                .child(
                    h_dir()
                        .id("grp-ctx-ungroup")
                        .h(px(33.0))
                        .px(px(12.0))
                        .gap(px(9.0))
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.delete_group(&gid_del);
                            this.active_popover = ActivePopover::None;
                            this.status_notice =
                                Some(i18n::tr_zh_str("已解散分组，内部清单已安全释放回顶层"));
                            cx.notify();
                        }))
                        .child(lucide_svg("folder-minus", 14.0).flex_shrink_0().text_color(pal.danger))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(i18n::tr_zh("解散组（保留所有清单）")),
                        ),
                ),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 9. 任务行右键上下文菜单（1:1 对齐用户图 3 + 级联可搜索「将任务移动到...」）
    // ─────────────────────────────────────────────────────────────────────────
    fn render_task_context_menu(
        &self,
        shell: gpui_kit::Div,
        task_id: String,
        anchor: (f32, f32),
        move_sub_open: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(task) = self.store.get_task(&task_id).cloned() else {
            return shell;
        };

        let tid_myday = task_id.clone();
        let tid_imp = task_id.clone();
        let tid_done = task_id.clone();
        let tid_today = task_id.clone();
        let tid_tmr = task_id.clone();
        let tid_pick = task_id.clone();
        let tid_move = task_id.clone();
        let tid_del = task_id.clone();

        let menu_row = |id: &'static str, icon: &'static str, lbl: SharedString, kbd: &'static str, danger: bool| {
            h_dir()
                .id(id)
                .h(px(33.0))
                .px(px(12.0))
                .gap(px(9.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(if danger {
                        hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                    } else {
                        pal.wash_strong
                    })
                })
                .child(
                    h_dir()
                        .flex_1()
                        .gap(px(9.0))
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            lucide_svg(icon, 14.0)
                                .flex_shrink_0()
                                .text_color(if danger {
                                    pal.danger
                                } else {
                                    pal.text_secondary
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if danger { pal.danger } else { pal.text_primary })
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(lbl),
                        ),
                )
                .when(!kbd.is_empty(), |r| {
                    r.child(div().flex_shrink_0().child(menu_shortcut_hint(kbd, pal)))
                })
        };

        shell.child(
            v_flex()
                .py(px(5.0))
                .child(
                    menu_row(
                        "tctx-myday",
                        "sun",
                        if task.in_my_day {
                            i18n::tr_zh("从「我的一天」中删除")
                        } else {
                            i18n::tr_zh("添加到「我的一天」")
                        },
                        "Ctrl+T",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_my_day(&tid_myday);
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "tctx-imp",
                        "star",
                        if task.important {
                            i18n::tr_zh("取消重要标记")
                        } else {
                            i18n::tr_zh("标记为重要")
                        },
                        "",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_important(&tid_imp);
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "tctx-done",
                        if task.completed { "circle" } else { "square-check" },
                        if task.completed {
                            i18n::tr_zh("标记为未完成")
                        } else {
                            i18n::tr_zh("标记为已完成")
                        },
                        "",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_completed(&tid_done);
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                .child(
                    menu_row("tctx-due-today", "calendar", i18n::tr_zh("今天到期"), "", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let d = today_iso_date();
                            let _ = this.store.update_task_details(&tid_today, None, None, Some(&d), None);
                            this.active_popover = ActivePopover::None;
                            cx.notify();
                        })),
                )
                .child(
                    menu_row("tctx-due-tmr", "calendar", i18n::tr_zh("明天到期"), "", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let d = offset_iso_date(1);
                            let _ = this.store.update_task_details(&tid_tmr, None, None, Some(&d), None);
                            this.active_popover = ActivePopover::None;
                            cx.notify();
                        })),
                )
                .child(
                    menu_row("tctx-due-pick", "calendar", i18n::tr_zh("选择日期..."), "", false)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_task(&tid_pick, window, cx);
                            let today = Local::now().date_naive();
                            this.active_popover = ActivePopover::DueDate {
                                year: today.year(),
                                month: today.month(),
                            };
                            cx.notify();
                        })),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                .child(
                    h_dir()
                        .id("tctx-move-trigger")
                        .h(px(33.0))
                        .px(px(12.0))
                        .gap(px(9.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .bg(if move_sub_open {
                            pal.wash_strong
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let next_open = !move_sub_open;
                            this.active_popover = ActivePopover::TaskContextMenu {
                                task_id: tid_move.clone(),
                                anchor,
                                move_sub_open: next_open,
                            };
                            if next_open {
                                this.move_list_filter.clear();
                                this.move_list_search_input.update(cx, |s, cx| {
                                    s.set_value("", window, cx);
                                    s.focus(window, cx);
                                });
                            }
                            cx.notify();
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(px(9.0))
                                .items_center()
                                .child(
                                    lucide_svg("folder-input", 14.0)
                                        .flex_shrink_0()
                                        .text_color(pal.text_secondary),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("将任务移动到...")),
                                ),
                        )
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.5)
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                        ),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                .child(
                    menu_row("tctx-del", "trash-2", i18n::tr_zh("删除任务"), "Delete", true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.delete_task(&tid_del);
                            if this.selected_task_id.as_deref() == Some(tid_del.as_str()) {
                                this.selected_task_id = None;
                            }
                            this.active_popover = ActivePopover::None;
                            this.status_notice = Some(i18n::tr_zh_str("已删除任务"));
                            cx.notify();
                        })),
                ),
        )
    }

    /// 任务右键二级级联浮卡：「将任务移动到...」（内置顶部瞬筛搜索框，48 个客户清单 1 秒定位）
    fn render_cascade_move_list_card(
        &self,
        shell: gpui_kit::Div,
        task_id: String,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_list_id = self
            .store
            .get_task(&task_id)
            .map(|t| t.list_id.clone())
            .unwrap_or_else(|| LIST_TASKS.to_string());
        let filter_q = self.move_list_filter.trim().to_lowercase();
        let all_lists = self.store.database().lists.clone();

        let make_row = |id_key: String, target_id: String, name: String, icon: &'static str, active: bool, cx: &mut Context<Self>| {
            let tid_mv = task_id.clone();
            let notice_name = name.clone();
            h_dir()
                .id(SharedString::from(id_key))
                .h(px(31.0))
                .px(px(10.0))
                .rounded(px(R_CONTROL))
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .bg(if active {
                    pal.wash_strong
                } else {
                    gpui_kit::transparent_black()
                })
                .hover(|s| s.bg(pal.wash_strong))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.store.move_task_to_list(&tid_mv, &target_id);
                    this.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已将任务移至「{{name}}」",
                        &[("name", notice_name.as_str())],
                    ));
                    this.active_popover = ActivePopover::None;
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .flex_1()
                        .gap(px(8.0))
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            lucide_svg(icon, 13.5)
                                .flex_shrink_0()
                                .text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(name),
                        ),
                )
                .when(active, |r| {
                    r.child(
                        lucide_svg("check", 12.5)
                            .flex_shrink_0()
                            .text_color(pal.accent_text),
                    )
                })
        };

        let inbox_label = i18n::tr_zh_str("收集箱");
        let show_inbox = filter_q.is_empty()
            || inbox_label.to_lowercase().contains(&filter_q)
            || "tasks".contains(&filter_q);
        let filtered_lists: Vec<_> = all_lists
            .into_iter()
            .filter(|l| filter_q.is_empty() || l.name.to_lowercase().contains(&filter_q))
            .collect();

        shell
            .child(
                h_dir()
                    .px(px(9.0))
                    .py(px(7.0))
                    .gap(px(6.0))
                    .items_center()
                    .bg(opaque_popover_sub_bg(pal))
                    .child(lucide_svg("search", 13.0).flex_shrink_0().text_color(pal.text_muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.move_list_search_input)
                                .appearance(false)
                                .cleanable(true),
                        ),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .p(px(5.0))
                    .gap(px(2.0))
                    .max_h(px(330.0))
                    .when(show_inbox, |col| {
                        col.child(make_row(
                            "cas-mv-inbox".into(),
                            LIST_TASKS.to_string(),
                            inbox_label.clone(),
                            "layers",
                            cur_list_id == LIST_TASKS,
                            cx,
                        ))
                    })
                    .children(filtered_lists.into_iter().map(|l| {
                        let act = cur_list_id == l.id;
                        make_row(format!("cas-mv-{}", l.id), l.id, l.name, "list", act, cx)
                    }))
                    .overflow_y_scrollbar(),
            )
    }
}
