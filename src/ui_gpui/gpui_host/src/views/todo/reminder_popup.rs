// ─────────────────────────────────────────────────────────────────────────────
// reminder_popup.rs — 待办到点交互提醒浮窗（支持完成 / 推迟 / 直达任务）
//
// 当后台零轮询守护线程检测到某条待办到点时，于屏幕右下角平滑浮现本卡片：
//   - 即使 To Do 主窗口已关闭，也可一键勾选「完成」、推迟 10m/1h/明天09:00 或跳转定位；
//   - 所有写操作直落 TodoStore WAL 事务，并广播 ReloadTodo 通知打开中的待办窗即时刷新。
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Duration, Local};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{v_flex, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::Value;
use tools3000_todo_engine::{snooze_reminder_from, TodoStore};

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::host_router::{push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::{current_surface_material, hex_alpha, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    floating_shadows, tools3000_brand_logo, truncated_text_with_tooltip, BTN_H_COMPACT, R_CONTROL,
};
use crate::window_shell::hide_own_window_by_title;

use super::format_reminder_display_i18n;

pub const REMINDER_WINDOW_TITLE: &str = "Tools3000 待办提醒";
pub const REMINDER_WIDTH_DIP: f32 = 382.0;
pub const REMINDER_HEIGHT_DIP: f32 = 186.0;

#[derive(Debug, Clone)]
pub struct ReminderCardPayload {
    pub task_id: String,
    pub list_id: String,
    pub title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub assignee: String,
}

impl ReminderCardPayload {
    pub fn from_json(v: &Value) -> Self {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        Self {
            task_id: s("taskId"),
            list_id: s("listId"),
            title: s("title"),
            due_date: s("dueDate"),
            reminder_at: s("reminderAt"),
            assignee: s("assignee"),
        }
    }
}

pub struct TodoReminderView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    payload: ReminderCardPayload,
}

impl TodoReminderView {
    pub fn new(
        payload: ReminderCardPayload,
        dark: bool,
        accent: String,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            payload,
        }
    }

    pub fn update_payload(&mut self, payload: ReminderCardPayload, cx: &mut Context<Self>) {
        self.payload = payload;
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
        cx.notify();
    }

    fn dismiss_card(&mut self, mark_ack: bool, cx: &mut Context<Self>) {
        if mark_ack && !self.payload.task_id.is_empty() && !self.payload.reminder_at.is_empty() {
            if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
                let _ = store.mark_reminder_dismissed(&self.payload.task_id, &self.payload.reminder_at);
            }
            push_host_command(HostUiCommand::ReloadTodo);
        }
        cx.spawn(async move |_, _| {
            let _ = hide_own_window_by_title(REMINDER_WINDOW_TITLE);
        })
        .detach();
    }

    fn complete_task(&mut self, cx: &mut Context<Self>) {
        if !self.payload.task_id.is_empty() {
            if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
                let _ = store.mark_reminder_dismissed(&self.payload.task_id, &self.payload.reminder_at);
                let _ = store.toggle_completed(&self.payload.task_id);
            }
            push_host_command(HostUiCommand::ReloadTodo);
        }
        self.dismiss_card(false, cx);
    }

    fn snooze_to(&mut self, next_at: String, cx: &mut Context<Self>) {
        if !self.payload.task_id.is_empty() {
            if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
                let _ = store.set_task_reminder(&self.payload.task_id, &next_at);
            }
            push_host_command(HostUiCommand::ReloadTodo);
        }
        self.dismiss_card(false, cx);
    }

    fn open_task_in_todo(&mut self, cx: &mut Context<Self>) {
        let view = if self.payload.list_id.trim().is_empty() {
            None
        } else {
            Some(self.payload.list_id.clone())
        };
        let task_id = if self.payload.task_id.trim().is_empty() {
            None
        } else {
            Some(self.payload.task_id.clone())
        };
        self.dismiss_card(true, cx);
        push_host_command(HostUiCommand::ShowTodo { view, task_id });
    }
}

impl Render for TodoReminderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let time_label = format_reminder_display_i18n(&self.payload.reminder_at, Local::now())
            .map(|(s, _)| s)
            .unwrap_or_else(|| i18n::tr_zh_str("现在"));
        let display_title = if self.payload.title.trim().is_empty() {
            i18n::tr_zh_str("待办事项到点提醒")
        } else {
            self.payload.title.clone()
        };
        let shell_bg = pal.popover_bg;
        let footer_bg = pal.surface_elevated;
        let shell_border = pal.overlay_border;
        let tomorrow_9am = format!(
            "{} 09:00",
            (Local::now().date_naive() + Duration::days(1)).format("%Y-%m-%d")
        );

        div()
            .size_full()
            .p(crate::typography::spx(8.0))
            .bg(gpui_kit::transparent_black())
            .child(
                v_flex()
                    .size_full()
                    .rounded(crate::typography::spx(14.0))
                    .bg(shell_bg)
                    .border_1()
                    .border_color(shell_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .justify_between()
                    // 顶部提醒栏
                    .child(
                        h_dir()
                            .px(crate::typography::spx(14.0))
                            .pt(crate::typography::spx(12.0))
                            .pb(crate::typography::spx(8.0))
                            .gap(crate::typography::spx(8.0))
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(crate::typography::spx(7.0))
                                    .items_center()
                                    .child(tools3000_brand_logo(16.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_x_hidden()
                                            .text_ellipsis()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(i18n::tr_zh("待办提醒")),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .px(crate::typography::spx(7.0))
                                            .py(crate::typography::spx(1.5))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(0x2563EB, if pal.dark { 0x28 } else { 0x14 }))
                                            .gap(crate::typography::spx(4.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("alarm-clock", crate::typography::scale_dim(11.0))
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent_text)
                                                    .child(time_label),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("reminder-close-btn")
                                    .size(crate::typography::spx(24.0))
                                    .flex_shrink_0()
                                    .rounded(crate::typography::spx(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_card(true, cx);
                                    }))
                                    .child(lucide_svg("x", crate::typography::scale_dim(13.5)).text_color(pal.text_secondary)),
                            ),
                    )
                    // 任务标题与元信息
                    .child(
                        v_flex()
                            .px(crate::typography::spx(14.0))
                            .gap(crate::typography::spx(6.0))
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .justify_center()
                            .child(
                                truncated_text_with_tooltip(
                                    "reminder-title-text",
                                    display_title,
                                    crate::typography::TYPE_SUBHEAD,
                                    FontWeight::SEMIBOLD,
                                    pal.text_primary,
                                )
                                .w_full()
                                .text_start_dir(),
                            )
                            .when(
                                !self.payload.due_date.is_empty()
                                    || !self.payload.assignee.is_empty(),
                                |col| {
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .flex_wrap()
                                            .gap(crate::typography::spx(8.0))
                                            .items_center()
                                            .when(!self.payload.due_date.is_empty(), |r| {
                                                r.child(
                                                    h_dir()
                                                        .min_w_0()
                                                        .gap(crate::typography::spx(3.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("calendar", crate::typography::scale_dim(11.5))
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_x_hidden()
                                                                .text_ellipsis()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_fmt(
                                                                    "截止 {{date}}",
                                                                    &[("date", &self.payload.due_date)],
                                                                )),
                                                        ),
                                                )
                                            })
                                            .when(!self.payload.assignee.is_empty(), |r| {
                                                r.child(
                                                    h_dir()
                                                        .min_w_0()
                                                        .gap(crate::typography::spx(3.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("user-check", crate::typography::scale_dim(11.5))
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_x_hidden()
                                                                .text_ellipsis()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_fmt(
                                                                    "跟进人：{{name}}",
                                                                    &[("name", &self.payload.assignee)],
                                                                )),
                                                        ),
                                                )
                                            }),
                                    )
                                },
                            ),
                    )
                    // 底部 4+1 动作条（支持长语种弹性换行防重叠，圆角贴合外层 14px 卡片内壁）
                    .child(
                        h_dir()
                            .px(crate::typography::spx(12.0))
                            .py(crate::typography::spx(9.0))
                            .gap(crate::typography::spx(5.0))
                            .flex_wrap()
                            .items_center()
                            .bg(footer_bg)
                            .rounded_b(crate::typography::spx(13.0))
                            .border_t_1()
                            .border_color(pal.border_hairline)
                            .child(
                                Button::new("rem-done")
                                    .primary()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(9.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .icon(Icon::empty().path(t3k_icon_path("check")))
                                    .label(i18n::tr_zh("完成"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.complete_task(cx);
                                    })),
                            )
                            .child(
                                Button::new("rem-snooze-10m")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(7.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .label(i18n::tr_zh("+10分"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = snooze_reminder_from(Local::now(), 10);
                                        this.snooze_to(next, cx);
                                    })),
                            )
                            .child(
                                Button::new("rem-snooze-1h")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(7.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .label(i18n::tr_zh("+1小时"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = snooze_reminder_from(Local::now(), 60);
                                        this.snooze_to(next, cx);
                                    })),
                            )
                            .child(
                                Button::new("rem-snooze-tmr")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(7.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .label(i18n::tr_zh("明早9点"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.snooze_to(tomorrow_9am.clone(), cx);
                                    })),
                            )
                            .child(div().flex_1().min_w(crate::typography::spx(4.0)))
                            .child(
                                Button::new("rem-open")
                                    .ghost()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(7.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .label(i18n::tr_zh("查看"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_task_in_todo(cx);
                                    })),
                            ),
                    ),
            )
    }
}
