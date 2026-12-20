// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban_popovers.rs — 独立看板工作台浮层菜单集合
//   - ColumnMenu           : 状态列选项（重命名 / 移动 / 7 色色板 / 类型 / 删除迁移）
//   - CardMenu             : 卡片右键菜单（移至状态列 / 完成 / 重要 / 我的一天 / 切换项目 / 待办打开 / 删除）
//   - BoardMenu            : 项目看板标签右键菜单（重命名项目看板 / 删除项目看板）
//   - AddTargetProjectMenu : 全局看板底部新建任务目标项目选择器
// ─────────────────────────────────────────────────────────────────────────────

use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use tools3000_todo_engine::{
    build_month_calendar, offset_iso_date, resolve_effective_status_id, today_iso_date,
    KanbanStatusKind, LIST_GLOBAL_BOARD, LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::{push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, icon_chevron_back, icon_chevron_forward};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{flat_divider, floating_shadows, BTN_H_COMPACT, R_CARD, R_CONTROL};

use super::kanban_window::{
    parse_hex_color_u32, status_color_hex, status_color_hex_string, KanbanAppView, KanbanPopover,
    KANBAN_STATUS_PALETTE,
};
use super::localized_weekday_single;

fn kb_menu_row(
    id: &'static str,
    icon: &'static str,
    lbl: SharedString,
    danger: bool,
    disabled: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .h(px(32.0))
        .px(px(12.0))
        .gap(px(9.0))
        .items_center()
        .when(!disabled, |row| {
            row.cursor_pointer().hover(move |s| {
                s.bg(if danger {
                    hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                } else {
                    pal.wash_strong
                })
            })
        })
        .child(lucide_svg(icon, 14.0).flex_shrink_0().text_color(if disabled {
            pal.text_muted
        } else if danger {
            pal.danger
        } else {
            pal.text_secondary
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if disabled {
                    pal.text_muted
                } else if danger {
                    pal.danger
                } else {
                    pal.text_primary
                })
                .truncate()
                .child(lbl),
        )
}

impl KanbanAppView {
    pub(super) fn render_popover_overlay(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let vp = window.viewport_size();
        let vw: f32 = vp.width.into();
        let vh: f32 = vp.height.into();

        let (left, top, width, content): (f32, f32, f32, gpui_kit::AnyElement) =
            match &self.popover {
                KanbanPopover::None => return None,
                KanbanPopover::ColumnMenu {
                    board_id,
                    status_id,
                    anchor,
                    confirm_delete,
                } => {
                    let menu_w = 286.0f32;
                    let menu_h = 468.0f32;
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_column_menu_body(
                        board_id,
                        status_id,
                        *confirm_delete,
                        pal,
                        cx,
                    )?;
                    (l, t, menu_w, body)
                }
                KanbanPopover::CardMenu {
                    task_id,
                    anchor,
                    confirm_delete,
                } => {
                    let menu_w = 268.0f32;
                    let menu_h = 430.0f32;
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_card_menu_body(task_id, *confirm_delete, pal, cx)?;
                    (l, t, menu_w, body)
                }
                KanbanPopover::BoardMenu {
                    list_id,
                    anchor,
                    confirm_delete,
                } => {
                    let menu_w = 276.0f32;
                    let menu_h = 304.0f32;
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_board_menu_body(list_id, *confirm_delete, pal, cx)?;
                    (l, t, menu_w, body)
                }
                KanbanPopover::AddTargetProjectMenu { anchor } => {
                    let menu_w = 224.0f32;
                    let item_cnt = self.store.database().lists.len() + 1;
                    let menu_h = (48.0 + item_cnt as f32 * 32.0).min(300.0);
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = (anchor.1 - menu_h - 8.0).clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_target_project_menu_body(pal, cx);
                    (l, t, menu_w, body)
                }
                KanbanPopover::DetailListMenu { task_id, anchor } => {
                    let menu_w = 236.0f32;
                    let item_cnt = self.store.database().lists.len() + 1;
                    let menu_h = (42.0 + item_cnt as f32 * 32.0).min(320.0);
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_detail_list_menu_body(task_id, pal, cx);
                    (l, t, menu_w, body)
                }
                KanbanPopover::DetailDueDateCalendar {
                    task_id,
                    anchor,
                    year,
                    month,
                } => {
                    let menu_w = 296.0f32;
                    let menu_h = 404.0f32;
                    let l = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
                    let t = (anchor.1 - menu_h - 6.0).clamp(42.0, (vh - menu_h - 14.0).max(42.0));
                    let body = self.render_detail_due_date_calendar_body(
                        task_id, *anchor, *year, *month, pal, cx,
                    );
                    (l, t, menu_w, body)
                }
                KanbanPopover::NewBoard { anchor, color } => {
                    let menu_w = 296.0f32;
                    let menu_h = 256.0f32;
                    let l = anchor.0.clamp(12.0, (vw - menu_w - 12.0).max(12.0));
                    let t = (anchor.1 - menu_h - 10.0).clamp(44.0, (vh - menu_h - 14.0).max(44.0));
                    let body = self.render_board_editor_popover_body(false, color, pal, cx);
                    (l, t, menu_w, body)
                }
                KanbanPopover::EditBoard { anchor, color, .. } => {
                    let menu_w = 296.0f32;
                    let menu_h = 256.0f32;
                    let l = anchor.0.clamp(12.0, (vw - menu_w - 12.0).max(12.0));
                    let t = anchor.1.clamp(44.0, (vh - menu_h - 14.0).max(44.0));
                    let body = self.render_board_editor_popover_body(true, color, pal, cx);
                    (l, t, menu_w, body)
                }
            };

        // 底层透明遮罩与顶层浮层卡片采用独立兄弟分层 + .occlude() 物理遮挡：
        // 点击卡片内部任意位置（含输入框、按钮、色点与留白）绝不会穿透或冒泡触发底层 backdrop 关闭弹窗！
        Some(
            div()
                .id("kb-popover-layer")
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("kb-popover-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.popover = KanbanPopover::None;
                                this.release_input_focus(window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| {
                                this.popover = KanbanPopover::None;
                                this.release_input_focus(window, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("kb-popover-card")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(width))
                        .rounded(px(R_CARD))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow(floating_shadows(pal.dark))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_column_menu_body(
        &self,
        board_id: &str,
        status_id: &str,
        confirm_delete: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let statuses = self.store.board_statuses(board_id);
        let column_idx = statuses.iter().position(|s| s.id == status_id)?;
        let status = statuses[column_idx].clone();
        let total = statuses.len();
        let board_is_global = board_id == LIST_GLOBAL_BOARD || board_id.trim().is_empty();
        let task_count = self
            .store
            .database()
            .tasks
            .iter()
            .filter(|t| {
                if !board_is_global && t.list_id != board_id {
                    return false;
                }
                resolve_effective_status_id(t, &statuses, board_is_global) == status.id
            })
            .count();
        let dot_color = hex_alpha(status_color_hex(&status.color), 0xFF);

        let board_rename = board_id.to_string();
        let status_rename = status_id.to_string();
        let board_left = board_id.to_string();
        let status_left = status_id.to_string();
        let board_right = board_id.to_string();
        let status_right = status_id.to_string();
        let board_del = board_id.to_string();
        let status_del = status_id.to_string();
        let board_confirm = board_id.to_string();
        let status_confirm = status_id.to_string();
        let board_cancel = board_id.to_string();
        let status_cancel = status_id.to_string();

        let mut color_dots: Vec<gpui_kit::AnyElement> =
            Vec::with_capacity(KANBAN_STATUS_PALETTE.len());
        for &cname in KANBAN_STATUS_PALETTE {
            let active = status.color.eq_ignore_ascii_case(cname);
            let hex = status_color_hex(cname);
            let b = board_id.to_string();
            let s = status_id.to_string();
            color_dots.push(
                div()
                    .id(SharedString::from(format!("kb-col-clr-{cname}")))
                    .size(px(22.0))
                    .rounded(px(99.0))
                    .bg(hex_alpha(hex, 0xFF))
                    .border_2()
                    .border_color(if active {
                        pal.text_primary
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.set_kanban_status_color(&b, &s, cname) {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .when(active, |d| {
                        d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                    })
                    .into_any_element(),
            );
        }

        let mut kind_btns: Vec<gpui_kit::AnyElement> = Vec::with_capacity(4);
        for (kind, label) in [
            (KanbanStatusKind::Backlog, "待规划"),
            (KanbanStatusKind::Todo, "待处理"),
            (KanbanStatusKind::Doing, "进行中"),
            (KanbanStatusKind::Done, "完成"),
        ] {
            let active = status.kind == kind;
            let b = board_id.to_string();
            let s = status_id.to_string();
            kind_btns.push(
                div()
                    .id(SharedString::from(format!("kb-col-kind-{}", kind.as_str())))
                    .flex_1()
                    .h(px(26.0))
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { pal.window_bg })
                    .border_1()
                    .border_color(if active { pal.accent } else { pal.border_subtle })
                    .hover(|el| el.bg(pal.wash_strong))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        pal.accent_text
                    } else {
                        pal.text_secondary
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.store.set_kanban_status_kind(&b, &s, kind) {
                            Ok(_) => {
                                this.status_notice = Some(i18n::tr_zh_str(
                                    "已更新状态列类型并同步任务完成状态",
                                ));
                                this.notify_peer_todo_window();
                            }
                            Err(e) => this.report_store_error(&e),
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(i18n::tr_zh(label))
                    .into_any_element(),
            );
        }

        let mut col = v_flex()
            .py(px(5.0))
            .child(
                h_dir()
                    .px(px(12.0))
                    .py(px(6.0))
                    .gap(px(7.0))
                    .items_center()
                    .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(i18n::tr_zh(&status.name)),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt(
                                "{{count}} 项",
                                &[("count", &task_count.to_string())],
                            )),
                    ),
            )
            .child(
                kb_menu_row(
                    "kb-col-rename",
                    "pencil",
                    i18n::tr_zh("重命名状态列"),
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_rename_status(&board_rename, &status_rename, window, cx);
                })),
            )
            .when(column_idx > 0, |c| {
                c.child(
                    kb_menu_row(
                        "kb-col-left",
                        "arrow-left",
                        i18n::tr_zh("向左移动一列"),
                        false,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_kanban_status(&board_left, &status_left, -1)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
            })
            .when(column_idx + 1 < total, |c| {
                c.child(
                    kb_menu_row(
                        "kb-col-right",
                        "arrow-right",
                        i18n::tr_zh("向右移动一列"),
                        false,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) =
                            this.store.move_kanban_status(&board_right, &status_right, 1)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
            })
            .child(div().my(px(4.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(5.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("列颜色")),
            )
            .child(h_dir().px(px(12.0)).pb(px(6.0)).gap(px(8.0)).items_center().children(color_dots))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(6.0))
                    .child(self.render_custom_color_row(
                        "kb-col-custom-clr-apply",
                        &status.color,
                        pal,
                        cx,
                    )),
            )
            .child(div().my(px(4.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("列类型")),
            )
            .child(h_dir().px(px(10.0)).pb(px(4.0)).gap(px(5.0)).children(kind_btns))
            .child(div().my(px(4.0)).child(flat_divider(pal)));

        if total <= 1 {
            col = col.child(kb_menu_row(
                "kb-col-del-disabled",
                "trash-2",
                i18n::tr_zh("至少保留一个状态列"),
                false,
                true,
                pal,
            ));
        } else if confirm_delete {
            col = col
                .child(
                    kb_menu_row(
                        "kb-col-del-confirm",
                        "trash-2",
                        i18n::tr_zh_fmt(
                            "确认删除（{{count}} 个任务将迁移）",
                            &[("count", &task_count.to_string())],
                        ),
                        true,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this
                            .store
                            .delete_kanban_status(&board_confirm, &status_confirm)
                        {
                            Ok(true) => {
                                if matches!(
                                    &this.renaming_status,
                                    Some((_, sid)) if sid == &status_confirm
                                ) {
                                    this.renaming_status = None;
                                }
                                if this.add_target_status_id.as_deref()
                                    == Some(status_confirm.as_str())
                                {
                                    this.add_target_status_id = None;
                                }
                                this.status_notice = Some(i18n::tr_zh_str("已删除状态列"));
                                this.notify_peer_todo_window();
                            }
                            Ok(false) => {}
                            Err(e) => this.report_store_error(&e),
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    kb_menu_row("kb-col-del-cancel", "x", i18n::tr_zh("取消"), false, false, pal)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                            this.popover = KanbanPopover::ColumnMenu {
                                board_id: board_cancel.clone(),
                                status_id: status_cancel.clone(),
                                anchor,
                                confirm_delete: false,
                            };
                            cx.notify();
                        })),
                );
        } else {
            col = col.child(
                kb_menu_row(
                    "kb-col-del",
                    "trash-2",
                    i18n::tr_zh("删除状态列"),
                    true,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                    this.popover = KanbanPopover::ColumnMenu {
                        board_id: board_del.clone(),
                        status_id: status_del.clone(),
                        anchor,
                        confirm_delete: true,
                    };
                    cx.notify();
                })),
            );
        }

        Some(col.into_any_element())
    }

    fn render_card_menu_body(
        &self,
        task_id: &str,
        confirm_delete: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let task = self.store.get_task(task_id)?.clone();
        let board_id = self.active_board.clone();
        let is_global = board_id == LIST_GLOBAL_BOARD;
        let statuses = self.store.board_statuses(&board_id);
        let active_sid = resolve_effective_status_id(&task, &statuses, is_global);
        let status_pills = self.render_status_pills(
            "kb-cmenu-st",
            &board_id,
            &statuses,
            &active_sid,
            &task.id,
            pal,
            cx,
        );

        let tid_done = task.id.clone();
        let tid_star = task.id.clone();
        let tid_myday = task.id.clone();
        let tid_todo = task.id.clone();
        let list_todo = task.list_id.clone();
        let tid_del = task.id.clone();
        let tid_del_confirm = task.id.clone();
        let tid_del_cancel = task.id.clone();

        let lists = self.store.database().lists.clone();
        let mut proj_pills: Vec<gpui_kit::AnyElement> = Vec::with_capacity(lists.len() + 1);
        {
            let active = task.list_id == LIST_TASKS;
            let tid = task.id.clone();
            proj_pills.push(
                div()
                    .id("kb-cmenu-proj-inbox")
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(99.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { pal.window_bg })
                    .border_1()
                    .border_color(if active { pal.accent } else { pal.border_hairline })
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_task_to_list(&tid, LIST_TASKS) {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(i18n::tr_zh("收集箱"))
                    .into_any_element(),
            );
        }
        for list in lists {
            let active = task.list_id == list.id;
            let tid = task.id.clone();
            let lid = list.id.clone();
            proj_pills.push(
                div()
                    .id(SharedString::from(format!("kb-cmenu-proj-{}", list.id)))
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(99.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { pal.window_bg })
                    .border_1()
                    .border_color(if active { pal.accent } else { pal.border_hairline })
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_task_to_list(&tid, &lid) {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(list.name)
                    .into_any_element(),
            );
        }

        let summary = task.title.lines().next().unwrap_or(&task.title).trim().to_string();
        let mut col = v_flex()
            .py(px(5.0))
            .child(
                div()
                    .px(px(12.0))
                    .py(px(5.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .truncate()
                    .child(summary),
            )
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("移至状态列")),
            )
            .child(div().px(px(10.0)).pb(px(6.0)).child(status_pills))
            .child(div().my(px(2.0)).child(flat_divider(pal)))
            .child(
                kb_menu_row(
                    "kb-cmenu-done",
                    "square-check",
                    if task.completed {
                        i18n::tr_zh("标记为未完成")
                    } else {
                        i18n::tr_zh("标记为已完成")
                    },
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = this.store.toggle_completed(&tid_done) {
                        this.report_store_error(&e);
                    } else {
                        this.notify_peer_todo_window();
                    }
                    this.popover = KanbanPopover::None;
                    cx.notify();
                })),
            )
            .child(
                kb_menu_row(
                    "kb-cmenu-star",
                    "star",
                    if task.important {
                        i18n::tr_zh("取消重要星标")
                    } else {
                        i18n::tr_zh("标记为重要")
                    },
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = this.store.toggle_important(&tid_star) {
                        this.report_store_error(&e);
                    } else {
                        this.notify_peer_todo_window();
                    }
                    this.popover = KanbanPopover::None;
                    cx.notify();
                })),
            )
            .child(
                kb_menu_row(
                    "kb-cmenu-myday",
                    "sun",
                    if task.in_my_day {
                        i18n::tr_zh("从「我的一天」移除")
                    } else {
                        i18n::tr_zh("添加到「我的一天」")
                    },
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = this.store.toggle_my_day(&tid_myday) {
                        this.report_store_error(&e);
                    } else {
                        this.notify_peer_todo_window();
                    }
                    this.popover = KanbanPopover::None;
                    cx.notify();
                })),
            )
            .child(
                kb_menu_row(
                    "kb-cmenu-open-todo",
                    "external-link",
                    i18n::tr_zh("在待办清单窗口中打开此任务"),
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.popover = KanbanPopover::None;
                    push_host_command(HostUiCommand::ShowTodo {
                        view: Some(list_todo.clone()),
                        task_id: Some(tid_todo.clone()),
                    });
                    cx.notify();
                })),
            )
            .child(div().my(px(3.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("移至项目清单")),
            )
            .child(
                h_dir()
                    .px(px(10.0))
                    .pb(px(5.0))
                    .gap(px(5.0))
                    .flex_wrap()
                    .children(proj_pills),
            )
            .child(div().my(px(3.0)).child(flat_divider(pal)));

        if confirm_delete {
            col = col
                .child(
                    kb_menu_row(
                        "kb-cmenu-del-confirm",
                        "trash-2",
                        i18n::tr_zh("确认删除此任务"),
                        true,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.delete_task(&tid_del_confirm) {
                            this.report_store_error(&e);
                        } else {
                            if this.selected_task_id.as_deref() == Some(tid_del_confirm.as_str()) {
                                this.selected_task_id = None;
                                this.detail_delete_confirm = false;
                            }
                            this.status_notice = Some(i18n::tr_zh_str("已删除任务"));
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    kb_menu_row(
                        "kb-cmenu-del-cancel",
                        "x",
                        i18n::tr_zh("取消"),
                        false,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                        this.popover = KanbanPopover::CardMenu {
                            task_id: tid_del_cancel.clone(),
                            anchor,
                            confirm_delete: false,
                        };
                        cx.notify();
                    })),
                );
        } else {
            col = col.child(
                kb_menu_row("kb-cmenu-del", "trash-2", i18n::tr_zh("删除任务"), true, false, pal)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                        this.popover = KanbanPopover::CardMenu {
                            task_id: tid_del.clone(),
                            anchor,
                            confirm_delete: true,
                        };
                        cx.notify();
                    })),
            );
        }

        Some(col.into_any_element())
    }

    fn render_board_menu_body(
        &self,
        list_id: &str,
        confirm_delete: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let list = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)?
            .clone();
        let lid_rename = list.id.clone();
        let lid_open_todo = list.id.clone();
        let lid_del = list.id.clone();
        let lid_del_confirm = list.id.clone();
        let lid_del_cancel = list.id.clone();

        let mut board_color_dots: Vec<gpui_kit::AnyElement> =
            Vec::with_capacity(KANBAN_STATUS_PALETTE.len());
        for &cname in KANBAN_STATUS_PALETTE {
            let active = list.color.eq_ignore_ascii_case(cname)
                || status_color_hex(&list.color) == status_color_hex(cname);
            let hex = status_color_hex(cname);
            let lid_clr = list.id.clone();
            board_color_dots.push(
                div()
                    .id(SharedString::from(format!("kb-bmenu-clr-{cname}")))
                    .size(px(22.0))
                    .rounded(px(99.0))
                    .bg(hex_alpha(hex, 0xFF))
                    .border_2()
                    .border_color(if active {
                        pal.text_primary
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.set_list_color(&lid_clr, cname) {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .when(active, |d| {
                        d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                    })
                    .into_any_element(),
            );
        }

        let mut col = v_flex()
            .py(px(5.0))
            .child(
                h_dir()
                    .px(px(12.0))
                    .py(px(5.0))
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded(px(99.0))
                            .bg(hex_alpha(status_color_hex(&list.color), 0xFF)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(list.name),
                    ),
            )
            .child(
                kb_menu_row(
                    "kb-bmenu-rename",
                    "pencil",
                    i18n::tr_zh("编辑项目看板"),
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                    this.open_edit_board_popover(&lid_rename, anchor, window, cx);
                })),
            )
            .child(
                kb_menu_row(
                    "kb-bmenu-open-todo",
                    "external-link",
                    i18n::tr_zh("在待办清单中查看"),
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.popover = KanbanPopover::None;
                    push_host_command(HostUiCommand::ShowTodo {
                        view: Some(lid_open_todo.clone()),
                        task_id: None,
                    });
                    cx.notify();
                })),
            )
            .child(div().my(px(3.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(5.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("项目颜色")),
            )
            .child(
                h_dir()
                    .px(px(12.0))
                    .pb(px(6.0))
                    .gap(px(8.0))
                    .items_center()
                    .children(board_color_dots),
            )
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(6.0))
                    .child(self.render_custom_color_row(
                        "kb-bmenu-custom-clr-apply",
                        &list.color,
                        pal,
                        cx,
                    )),
            )
            .child(div().my(px(3.0)).child(flat_divider(pal)));

        if confirm_delete {
            col = col
                .child(
                    kb_menu_row(
                        "kb-bmenu-del-confirm",
                        "trash-2",
                        i18n::tr_zh("确认删除（任务移入收集箱）"),
                        true,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.store.delete_list_with_options(&lid_del_confirm, false) {
                            Ok(true) => {
                                if this.active_board == lid_del_confirm {
                                    this.active_board = LIST_GLOBAL_BOARD.to_string();
                                    this.add_target_status_id = None;
                                    this.reset_board_hscroll();
                                }
                                if this.add_target_list_id.as_deref()
                                    == Some(lid_del_confirm.as_str())
                                {
                                    this.add_target_list_id = None;
                                }
                                this.status_notice = Some(i18n::tr_zh_str("已删除项目看板"));
                                this.notify_peer_todo_window();
                            }
                            Ok(false) => {}
                            Err(e) => this.report_store_error(&e),
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    kb_menu_row("kb-bmenu-del-cancel", "x", i18n::tr_zh("取消"), false, false, pal)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                            this.popover = KanbanPopover::BoardMenu {
                                list_id: lid_del_cancel.clone(),
                                anchor,
                                confirm_delete: false,
                            };
                            cx.notify();
                        })),
                );
        } else {
            col = col.child(
                kb_menu_row(
                    "kb-bmenu-del",
                    "trash-2",
                    i18n::tr_zh("删除项目看板"),
                    true,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let anchor = this.popover_anchor().unwrap_or((120.0, 120.0));
                    this.popover = KanbanPopover::BoardMenu {
                        list_id: lid_del.clone(),
                        anchor,
                        confirm_delete: true,
                    };
                    cx.notify();
                })),
            );
        }

        Some(col.into_any_element())
    }

    fn render_target_project_menu_body(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let active_target = self.resolve_effective_add_list_id();
        let lists = self.store.database().lists.clone();

        let mut rows: Vec<gpui_kit::AnyElement> = Vec::with_capacity(lists.len() + 1);
        {
            let selected = active_target == LIST_TASKS;
            rows.push(
                h_dir()
                    .id("kb-add-proj-inbox")
                    .h(px(30.0))
                    .px(px(12.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_target_list_id = Some(LIST_TASKS.to_string());
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("layers", 13.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("收集箱")),
                            ),
                    )
                    .when(selected, |r| {
                        r.child(lucide_svg("check", 12.5).text_color(pal.accent_text))
                    })
                    .into_any_element(),
            );
        }

        for list in lists {
            let selected = active_target == list.id;
            let lid = list.id.clone();
            let dot_hex = status_color_hex(&list.color);
            rows.push(
                h_dir()
                    .id(SharedString::from(format!("kb-add-proj-{}", list.id)))
                    .h(px(30.0))
                    .px(px(12.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.add_target_list_id = Some(lid.clone());
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .flex_shrink_0()
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(dot_hex, 0xFF)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(list.name),
                            ),
                    )
                    .when(selected, |r| {
                        r.child(lucide_svg("check", 12.5).text_color(pal.accent_text))
                    })
                    .into_any_element(),
            );
        }

        v_flex()
            .py(px(5.0))
            .child(
                div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("新建任务归属项目")),
            )
            .children(rows)
            .into_any_element()
    }

    fn render_detail_list_menu_body(
        &self,
        task_id: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let active_list = self
            .store
            .get_task(task_id)
            .map(|t| t.list_id.clone())
            .unwrap_or_default();
        let lists = self.store.database().lists.clone();
        let tid_inbox = task_id.to_string();
        let inbox_selected = active_list == LIST_TASKS;

        let mut rows: Vec<gpui_kit::AnyElement> = Vec::with_capacity(lists.len() + 1);
        rows.push(
            h_dir()
                .id("kb-det-proj-inbox")
                .h(px(32.0))
                .px(px(12.0))
                .gap(px(8.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(pal.wash_strong))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !inbox_selected {
                        if let Err(e) = this.store.move_task_to_list(&tid_inbox, LIST_TASKS) {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                    }
                    this.popover = KanbanPopover::None;
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .gap(px(7.0))
                        .items_center()
                        .child(lucide_svg("layers", 13.0).text_color(pal.text_secondary))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(
                                    crate::typography::TYPE_CAPTION,
                                ))
                                .font_weight(if inbox_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh("收集箱")),
                        ),
                )
                .when(inbox_selected, |r| {
                    r.child(lucide_svg("check", 12.5).text_color(pal.accent_text))
                })
                .into_any_element(),
        );

        for list in lists {
            let selected = active_list == list.id;
            let not_current = !selected;
            let tid = task_id.to_string();
            let lid = list.id.clone();
            let dot_hex = status_color_hex(&list.color);
            rows.push(
                h_dir()
                    .id(SharedString::from(format!("kb-det-proj-{}", list.id)))
                    .h(px(32.0))
                    .px(px(12.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if not_current {
                            if let Err(e) = this.store.move_task_to_list(&tid, &lid) {
                                this.report_store_error(&e);
                            } else {
                                this.notify_peer_todo_window();
                            }
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .flex_shrink_0()
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(dot_hex, 0xFF)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(list.name),
                            ),
                    )
                    .when(selected, |r| {
                        r.child(lucide_svg("check", 12.5).text_color(pal.accent_text))
                    })
                    .into_any_element(),
            );
        }

        v_flex()
            .py(px(5.0))
            .max_h(px(310.0))
            .children(rows)
            .into_any_element()
    }

    fn render_detail_due_date_calendar_body(
        &self,
        task_id: &str,
        anchor: (f32, f32),
        year: i32,
        month: u32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let selected_due = self
            .store
            .get_task(task_id)
            .map(|t| t.due_date.clone())
            .unwrap_or_default();
        let today = Local::now().date_naive();
        let cells = build_month_calendar(year, month, today);
        let (prev_y, prev_m) = if month <= 1 {
            (year - 1, 12)
        } else {
            (year, month - 1)
        };
        let (next_y, next_m) = if month >= 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        let year_str = year.to_string();
        let month_str = format!("{month:02}");

        let apply_due_btn =
            |id: &'static str, lbl: SharedString, iso: String, cx: &mut Context<Self>| {
                let tid = task_id.to_string();
                Button::new(id)
                    .outline()
                    .flex_1()
                    .h(px(BTN_H_COMPACT))
                    .px(px(6.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .label(lbl)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) =
                            this.store
                                .update_task_details(&tid, None, None, Some(&iso), None)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }))
            };

        let tid_prev = task_id.to_string();
        let tid_next = task_id.to_string();

        v_flex()
            .w_full()
            .child(
                h_dir()
                    .px(px(12.0))
                    .py(px(9.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("calendar", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("选择截止日期")),
                            ),
                    )
                    .child(
                        div()
                            .id("kb-cal-close")
                            .size(px(24.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.popover = KanbanPopover::None;
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                    ),
            )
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
                            .child(apply_due_btn(
                                "kb-cal-today",
                                i18n::tr_zh("今天"),
                                today_iso_date(),
                                cx,
                            ))
                            .child(apply_due_btn(
                                "kb-cal-tmr",
                                i18n::tr_zh("明天"),
                                offset_iso_date(1),
                                cx,
                            ))
                            .child(apply_due_btn(
                                "kb-cal-week",
                                i18n::tr_zh("下周"),
                                offset_iso_date(7),
                                cx,
                            )),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .px(px(2.0))
                            .child(
                                div()
                                    .id("kb-cal-prev-month")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.popover = KanbanPopover::DetailDueDateCalendar {
                                            task_id: tid_prev.clone(),
                                            anchor,
                                            year: prev_y,
                                            month: prev_m,
                                        };
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(icon_chevron_back(), 14.0)
                                            .text_color(pal.text_secondary),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_center()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_fmt(
                                        "{{year}} 年 {{month}} 月",
                                        &[("year", &year_str), ("month", &month_str)],
                                    )),
                            )
                            .child(
                                div()
                                    .id("kb-cal-next-month")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.popover = KanbanPopover::DetailDueDateCalendar {
                                            task_id: tid_next.clone(),
                                            anchor,
                                            year: next_y,
                                            month: next_m,
                                        };
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(icon_chevron_forward(), 14.0)
                                            .text_color(pal.text_secondary),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .justify_between()
                            .children((1u8..=7u8).map(|d| {
                                div()
                                    .w(px(36.0))
                                    .text_center()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(localized_weekday_single(d))
                            })),
                    )
                    .child(
                        v_flex().gap(px(2.0)).children((0..6).map(|row| {
                            h_dir().w_full().justify_between().children((0..7).map(|col| {
                                let cell = &cells[row * 7 + col];
                                let is_selected = cell.iso == selected_due;
                                let iso_click = cell.iso.clone();
                                let tid_cell = task_id.to_string();
                                div()
                                    .id(SharedString::from(format!("kb-cal-d-{}", cell.iso)))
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
                                        if let Err(e) = this.store.update_task_details(
                                            &tid_cell,
                                            None,
                                            None,
                                            Some(&iso_click),
                                            None,
                                        ) {
                                            this.report_store_error(&e);
                                        } else {
                                            this.notify_peer_todo_window();
                                        }
                                        this.popover = KanbanPopover::None;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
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
                    .child({
                        let tid_clear = task_id.to_string();
                        Button::new("kb-cal-clear")
                            .ghost()
                            .w_full()
                            .h(px(BTN_H_COMPACT))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .label(i18n::tr_zh("清除截止日期"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.store.update_task_details(
                                    &tid_clear,
                                    None,
                                    None,
                                    Some(""),
                                    None,
                                ) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                this.popover = KanbanPopover::None;
                                cx.notify();
                            }))
                    }),
            )
            .into_any_element()
    }

    fn render_board_editor_popover_body(
        &self,
        is_edit: bool,
        selected_color: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut color_dots: Vec<gpui_kit::AnyElement> =
            Vec::with_capacity(KANBAN_STATUS_PALETTE.len());
        for &cname in KANBAN_STATUS_PALETTE {
            let active = selected_color.eq_ignore_ascii_case(cname)
                || status_color_hex(selected_color) == status_color_hex(cname);
            let hex = status_color_hex(cname);
            color_dots.push(
                div()
                    .id(SharedString::from(format!("kb-new-board-clr-{cname}")))
                    .size(px(22.0))
                    .rounded(px(99.0))
                    .bg(hex_alpha(hex, 0xFF))
                    .border_2()
                    .border_color(if active {
                        pal.text_primary
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        match &mut this.popover {
                            KanbanPopover::NewBoard { ref mut color, .. }
                            | KanbanPopover::EditBoard { ref mut color, .. } => {
                                *color = cname.to_string();
                                let hex_str = status_color_hex_string(cname);
                                this.custom_color_input
                                    .update(cx, |s, cx| s.set_value(hex_str, window, cx));
                                cx.notify();
                            }
                            _ => {}
                        }
                    }))
                    .when(active, |d| {
                        d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                    })
                    .into_any_element(),
            );
        }

        v_flex()
            .w_full()
            .p(px(12.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg(if is_edit { "pencil" } else { "folder-plus" }, 14.5)
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_SUBHEAD,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(if is_edit {
                                        i18n::tr_zh("编辑项目看板")
                                    } else {
                                        i18n::tr_zh("新建项目看板")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("kb-new-board-close")
                            .size(px(22.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.popover = KanbanPopover::None;
                                this.release_input_focus(window, cx);
                            }))
                            .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh("项目名称")),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(32.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.window_bg)
                            .border_1()
                            .border_color(pal.border_strong)
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.new_board_input).appearance(false)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh("标识颜色")),
                    )
                    .child(h_dir().gap(px(7.0)).items_center().children(color_dots))
                    .child(self.render_custom_color_row(
                        "kb-new-board-custom-clr-apply",
                        selected_color,
                        pal,
                        cx,
                    )),
            )
            .child(flat_divider(pal))
            .child(
                h_dir()
                    .w_full()
                    .justify_end()
                    .gap(px(7.0))
                    .child(
                        Button::new("kb-new-board-cancel")
                            .outline()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(10.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .label(i18n::tr_zh("取消"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.popover = KanbanPopover::None;
                                this.release_input_focus(window, cx);
                            })),
                    )
                    .child(
                        Button::new("kb-new-board-confirm")
                            .primary()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(12.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .label(if is_edit {
                                i18n::tr_zh("保存")
                            } else {
                                i18n::tr_zh("创建")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_board_editor(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// 通用自定义十六进制颜色输入行（实时色块预览 + #RRGGBB 输入 + 应用按钮，支持回车直接生效）
    fn render_custom_color_row(
        &self,
        apply_btn_id: &'static str,
        fallback_color: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let draft = self.custom_color_input.read(cx).value().to_string();
        let preview_hex =
            parse_hex_color_u32(&draft).unwrap_or_else(|| status_color_hex(fallback_color));

        h_dir()
            .w_full()
            .gap(px(6.0))
            .items_center()
            .child(
                div()
                    .size(px(22.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .bg(hex_alpha(preview_hex, 0xFF))
                    .border_1()
                    .border_color(pal.border_strong),
            )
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
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.custom_color_input).appearance(false)),
                    ),
            )
            .child(
                Button::new(apply_btn_id)
                    .outline()
                    .h(px(28.0))
                    .px(px(8.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .label(i18n::tr_zh("应用"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_custom_color_from_input(window, cx);
                    })),
            )
            .into_any_element()
    }
}
