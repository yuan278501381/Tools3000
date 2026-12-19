// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban.rs — To Do 看板视图（项目看板 + 全局看板）
//
// 设计要点：
//   - 每个自定义清单 = 一个独立项目看板，拥有独立状态列配置（TodoList.kanban_statuses）；
//   - 侧栏「全局看板」= 跨项目聚合视图，拥有独立全局状态列（TodoDatabase.global_kanban_statuses）；
//   - 任务同时保存 project_status_id / global_status_id 双状态，互不干扰；
//   - 列语义类型 kind = Todo / Doing / Done，与现有 completed 勾选双向联动；
//   - 卡片支持鼠标拖拽跨列（gpui on_drag / drag_over / on_drop）、点击开详情、右键菜单、星标、完成勾选；
//   - 列头支持折叠/展开、列内快速新建、列管理菜单（重命名、左右移动、切换列类型、删除并迁移任务）。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

use chrono::Local;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgba, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use tools3000_todo_engine::{
    resolve_effective_status_id, DueUrgency, KanbanStatus, KanbanStatusKind, TodoTask,
    KANBAN_VIEW_MODE_KANBAN, KANBAN_VIEW_MODE_LIST, LIST_ALL, LIST_GLOBAL_BOARD,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, icon_chevron_forward, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{flat_divider, pill_shadows, truncated_text_with_tooltip, R_CONTROL};

use super::detail_pane::describe_due_date_i18n;
use super::theme::ResolvedListTheme;
use super::ActivePopover;

const KANBAN_COLUMN_WIDTH_DIP: f32 = 292.0;
const KANBAN_COLLAPSED_WIDTH_DIP: f32 = 50.0;

const KANBAN_STATUS_PALETTE: &[&str] = &[
    "blue", "violet", "amber", "teal", "rose", "green", "slate",
];

/// 看板卡片拖拽载荷
#[derive(Debug, Clone)]
pub(super) struct DraggedTaskPayload {
    pub task_id: String,
    pub title: String,
}

/// 拖拽卡片时跟随鼠标的精致悬浮微卡
struct DraggedTaskPreview {
    title: String,
    dark: bool,
}

impl Render for DraggedTaskPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pal = GpuiPalette::from_tokens(self.dark, "blue");
        let first_line = self
            .title
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .next()
            .unwrap_or(&self.title)
            .trim()
            .to_string();
        h_dir()
            .w(px(228.0))
            .px(px(10.0))
            .py(px(7.0))
            .gap(px(7.0))
            .items_center()
            .rounded(px(8.0))
            .bg(if self.dark {
                gpui_kit::rgb(0x232836)
            } else {
                gpui_kit::rgb(0xFFFFFF)
            })
            .border_1()
            .border_color(pal.accent)
            .shadow(pill_shadows(self.dark))
            .child(lucide_svg("square-check", 13.0).text_color(pal.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .truncate()
                    .child(first_line),
            )
    }
}

pub(super) fn status_color_hex(color: &str) -> u32 {
    match color.trim().to_ascii_lowercase().as_str() {
        "blue" => 0x2563EB,
        "violet" | "purple" => 0x7C3AED,
        "amber" | "orange" => 0xD97706,
        "teal" => 0x0D9488,
        "rose" | "red" => 0xE11D48,
        "green" | "emerald" => 0x16A34A,
        "slate" => 0x64748B,
        _ => 0x2563EB,
    }
}

fn kanban_status_palette_color(index: usize) -> &'static str {
    KANBAN_STATUS_PALETTE[index % KANBAN_STATUS_PALETTE.len()]
}

impl super::TodoAppView {
    pub(super) fn render_kanban_view_toggle(
        &self,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view_id = self.active_view.clone();
        let is_kanban = self.store.get_view_mode(&view_id) == KANBAN_VIEW_MODE_KANBAN;
        let view_for_list = view_id.clone();
        let view_for_kanban = view_id.clone();

        let list_btn = h_dir()
            .id("kanban-view-mode-list")
            .h(px(26.0))
            .px(px(8.0))
            .gap(px(4.0))
            .rounded(px(5.0))
            .items_center()
            .cursor_pointer()
            .when(!is_kanban, |s| {
                s.bg(pal.nav_active_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
            })
            .when(is_kanban, |s| s.hover(|h| h.bg(pal.wash_strong)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.store.get_view_mode(&view_for_list) != KANBAN_VIEW_MODE_LIST {
                    if let Err(e) = this.store.set_view_mode(&view_for_list, KANBAN_VIEW_MODE_LIST)
                    {
                        this.report_store_error(&e);
                    }
                    this.kanban_add_target = None;
                    this.active_popover = ActivePopover::None;
                    cx.notify();
                }
            }))
            .child(
                lucide_svg("list", 12.5)
                    .text_color(if !is_kanban {
                        list_theme.header_text
                    } else {
                        list_theme.header_subtext
                    }),
            )
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(if !is_kanban {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if !is_kanban {
                        list_theme.header_text
                    } else {
                        list_theme.header_subtext
                    })
                    .whitespace_nowrap()
                    .child(i18n::tr_zh("列表")),
            );

        let kanban_btn = h_dir()
            .id("kanban-view-mode-kanban")
            .h(px(26.0))
            .px(px(8.0))
            .gap(px(4.0))
            .rounded(px(5.0))
            .items_center()
            .cursor_pointer()
            .when(is_kanban, |s| {
                s.bg(pal.nav_active_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
            })
            .when(!is_kanban, |s| s.hover(|h| h.bg(pal.wash_strong)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.store.get_view_mode(&view_for_kanban) != KANBAN_VIEW_MODE_KANBAN {
                    if let Err(e) =
                        this.store.set_view_mode(&view_for_kanban, KANBAN_VIEW_MODE_KANBAN)
                    {
                        this.report_store_error(&e);
                    }
                    this.kanban_add_target = None;
                    this.active_popover = ActivePopover::None;
                    cx.notify();
                }
            }))
            .child(
                lucide_svg("columns-3", 12.5)
                    .text_color(if is_kanban {
                        list_theme.header_text
                    } else {
                        list_theme.header_subtext
                    }),
            )
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(if is_kanban {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if is_kanban {
                        list_theme.header_text
                    } else {
                        list_theme.header_subtext
                    })
                    .whitespace_nowrap()
                    .child(i18n::tr_zh("看板")),
            );

        h_dir()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(R_CONTROL))
            .bg(list_theme.header_btn_bg)
            .border_1()
            .border_color(list_theme.header_btn_border)
            .child(list_btn)
            .child(kanban_btn)
    }

    pub(super) fn render_kanban_board(
        &self,
        board_id: &str,
        list_theme: &ResolvedListTheme,
        compact_layout: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let is_global = board_id == LIST_GLOBAL_BOARD;
        let statuses = self.store.board_statuses(board_id);
        let tasks = if is_global {
            self.store.query_tasks(LIST_ALL, "")
        } else {
            self.store.query_tasks(board_id, "")
        };

        let mut buckets: Vec<Vec<TodoTask>> = vec![Vec::new(); statuses.len()];
        let mut index_by_id: HashMap<String, usize> = HashMap::new();
        for (idx, status) in statuses.iter().enumerate() {
            index_by_id.insert(status.id.clone(), idx);
        }
        for task in tasks {
            let effective = resolve_effective_status_id(&task, &statuses, is_global);
            if let Some(&idx) = index_by_id.get(&effective) {
                buckets[idx].push(task);
            } else if let Some(first) = buckets.first_mut() {
                first.push(task);
            }
        }

        let board_id_owned = board_id.to_string();
        let board_for_add = board_id.to_string();
        let add_column_btn = h_dir()
            .id("kanban-add-column")
            .flex_shrink_0()
            .h(px(38.0))
            .px(px(12.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(10.0))
            .bg(if list_theme.immersive_canvas {
                rgba(0xFFFFFF14).into()
            } else {
                pal.surface_bg
            })
            .border_1()
            .border_color(if list_theme.immersive_canvas {
                rgba(0xFFFFFF30).into()
            } else {
                pal.border_hairline
            })
            .cursor_pointer()
            .hover(|s| s.bg(pal.wash_strong))
            .on_click(cx.listener(move |this, _, window, cx| {
                let color = {
                    let len = this.store.board_statuses(&board_for_add).len();
                    kanban_status_palette_color(len)
                };
                match this
                    .store
                    .add_kanban_status(&board_for_add, "新状态", None, color)
                {
                    Ok(st) => {
                        this.kanban_add_target = None;
                        this.begin_rename_kanban_status(&board_for_add, &st.id, window, cx);
                        this.status_notice = Some(i18n::tr_zh_str("已新增看板状态列"));
                        cx.notify();
                    }
                    Err(e) => this.report_store_error(&e),
                }
            }))
            .child(lucide_svg("plus", 14.0).text_color(list_theme.header_text))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(list_theme.header_text)
                    .whitespace_nowrap()
                    .child(i18n::tr_zh("新建状态列")),
            );

        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(
                h_dir()
                    .id("todo-kanban-board-scroll")
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .gap(px(12.0))
                    .px(px(if compact_layout { 12.0 } else { 18.0 }))
                    .pt(px(6.0))
                    .pb(px(12.0))
                    .overflow_x_scrollbar()
                    .children(statuses.iter().enumerate().map(|(idx, status)| {
                        self.render_kanban_column(
                            &board_id_owned,
                            is_global,
                            status,
                            &buckets[idx],
                            list_theme,
                            pal,
                            cx,
                        )
                    }))
                    .child(add_column_btn),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_kanban_column(
        &self,
        board_id: &str,
        is_global: bool,
        status: &KanbanStatus,
        tasks: &[TodoTask],
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let color_hex = status_color_hex(&status.color);
        let dot_color = hex_alpha(color_hex, 0xFF);
        let soft_bg = hex_alpha(color_hex, if pal.dark { 0x26 } else { 0x14 });
        let soft_border = hex_alpha(color_hex, if pal.dark { 0x55 } else { 0x3D });
        let col_bg = if list_theme.immersive_canvas {
            rgba(0x00000030).into()
        } else {
            pal.surface_bg
        };
        let col_border = if list_theme.immersive_canvas {
            rgba(0xFFFFFF33).into()
        } else {
            pal.border_hairline
        };
        let drop_bg = soft_bg;
        let drop_border = soft_border;
        let col_header_text = list_theme.header_text;
        let col_header_subtext = list_theme.header_subtext;
        let col_header_btn_hover: gpui_kit::Hsla = if list_theme.immersive_canvas {
            rgba(0xFFFFFF24).into()
        } else {
            pal.wash_strong
        };
        let col_count_bg: gpui_kit::Hsla = if list_theme.immersive_canvas {
            rgba(0xFFFFFF24).into()
        } else {
            pal.control_track
        };

        let board_drop = board_id.to_string();
        let status_drop = status.id.clone();
        let board_toggle = board_id.to_string();
        let status_toggle = status.id.clone();

        if status.collapsed {
            let tip = format!(
                "{} · {}",
                i18n::tr_zh_str(&status.name),
                tasks.len()
            );
            return v_flex()
                .id(SharedString::from(format!(
                    "kanban-col-collapsed-{board_id}-{}",
                    status.id
                )))
                .w(px(KANBAN_COLLAPSED_WIDTH_DIP))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .rounded(px(12.0))
                .bg(col_bg)
                .border_1()
                .border_color(col_border)
                .items_center()
                .py(px(8.0))
                .gap(px(8.0))
                .cursor_pointer()
                .hover(|s| s.border_color(dot_color))
                .tooltip(move |w, cx| Tooltip::new(SharedString::from(tip.clone())).build(w, cx))
                .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                    s.bg(drop_bg).border_color(drop_border)
                })
                .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                    this.apply_kanban_drop(
                        &payload.task_id,
                        &board_drop,
                        &status_drop,
                        cx,
                    );
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = this
                        .store
                        .toggle_kanban_status_collapsed(&board_toggle, &status_toggle)
                    {
                        this.report_store_error(&e);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(26.0))
                        .rounded(px(R_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.5)
                                .text_color(col_header_subtext),
                        ),
                )
                .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(99.0))
                        .bg(col_count_bg)
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(col_header_text)
                        .child(tasks.len().to_string()),
                )
                .into_any_element();
        }

        let status_name = i18n::tr_zh(&status.name);
        let is_renaming = matches!(
            &self.renaming_kanban_status,
            Some((b, s)) if b == board_id && s == &status.id
        );

        let board_menu = board_id.to_string();
        let status_menu = status.id.clone();
        let status_add = status.id.clone();
        let board_collapse = board_id.to_string();
        let status_collapse = status.id.clone();

        let name_node: gpui_kit::AnyElement = if is_renaming {
            div()
                .flex_1()
                .min_w_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.accent)
                .child(Input::new(&self.rename_status_input).appearance(false))
                .into_any_element()
        } else {
            truncated_text_with_tooltip(
                SharedString::from(format!("kanban-col-name-{board_id}-{}", status.id)),
                status_name.to_string(),
                crate::typography::TYPE_BODY,
                FontWeight::SEMIBOLD,
                col_header_text,
            )
            .flex_1()
            .into_any_element()
        };

        let header = h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(8.0))
            .gap(px(6.0))
            .items_center()
            .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
            .child(name_node)
            .child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(99.0))
                    .bg(col_count_bg)
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(col_header_subtext)
                    .child(tasks.len().to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kanban-col-add-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(col_header_btn_hover))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在此列新建任务")).build(w, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.kanban_add_target = Some(status_add.clone());
                        this.new_task_input.update(cx, |s, cx| {
                            s.focus(window, cx);
                        });
                        cx.notify();
                    }))
                    .child(lucide_svg("plus", 13.5).text_color(col_header_subtext)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kanban-col-collapse-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(col_header_btn_hover))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("折叠此状态列")).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Err(e) = this
                            .store
                            .toggle_kanban_status_collapsed(&board_collapse, &status_collapse)
                        {
                            this.report_store_error(&e);
                        }
                        cx.notify();
                    }))
                    .child(lucide_svg("chevron-down", 13.0).text_color(col_header_subtext)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kanban-col-menu-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(col_header_btn_hover))
                    .tooltip(|w, cx| {
                        Tooltip::new(i18n::tr_zh("状态列选项：重命名、排序、类型与删除"))
                            .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let ax: f32 = ev.position.x.into();
                            let ay: f32 = ev.position.y.into();
                            this.active_popover = ActivePopover::KanbanColumnMenu {
                                board_id: board_menu.clone(),
                                status_id: status_menu.clone(),
                                anchor: (ax, ay),
                                confirm_delete: false,
                            };
                            this.release_input_focus(window, cx);
                        }),
                    )
                    .child(lucide_svg("ellipsis", 15.0).text_color(col_header_subtext)),
            );

        let cards: Vec<gpui_kit::AnyElement> = tasks
            .iter()
            .map(|task| {
                self.render_kanban_card(is_global, task, list_theme, pal, cx)
                    .into_any_element()
            })
            .collect();

        let empty_hint = tasks.is_empty().then(|| {
            div()
                .w_full()
                .px(px(8.0))
                .py(px(18.0))
                .text_center()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .text_color(col_header_subtext)
                .child(i18n::tr_zh("拖拽任务卡片到此列"))
        });

        let body = div()
            .id(SharedString::from(format!(
                "kanban-col-body-{board_id}-{}",
                status.id
            )))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .pt(px(2.0))
                    .pb(px(8.0))
                    .when(tasks.is_empty(), |col| col.child(empty_hint.unwrap()))
                    .children(cards),
            );

        v_flex()
            .id(SharedString::from(format!(
                "kanban-col-{board_id}-{}",
                status.id
            )))
            .w(px(KANBAN_COLUMN_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(12.0))
            .bg(col_bg)
            .border_1()
            .border_color(col_border)
            .overflow_hidden()
            .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                s.bg(drop_bg).border_color(drop_border)
            })
            .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                this.apply_kanban_drop(&payload.task_id, &board_drop, &status_drop, cx);
            }))
            .child(header)
            .child(body)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_kanban_card(
        &self,
        is_global: bool,
        task: &TodoTask,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_ctx = task.id.clone();
        let tid_star = task.id.clone();
        let tid_toggle = task.id.clone();
        let is_dark = self.dark;

        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let has_steps = steps_total > 0;
        let has_assignee = !task.assignee.trim().is_empty();
        let today = Local::now().date_naive();
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, today, task.completed);
        let due_color = match due_urgency {
            DueUrgency::Overdue => pal.danger,
            DueUrgency::Today => pal.accent_text,
            DueUrgency::Tomorrow => pal.warning,
            DueUrgency::Upcoming => pal.text_secondary,
            DueUrgency::Archived | DueUrgency::None => pal.text_muted,
        };
        let show_meta = due_urgency != DueUrgency::None
            || has_steps
            || has_assignee
            || is_global;
        let project_name = if is_global {
            self.resolve_list_display_name(&task.list_id)
        } else {
            String::new()
        };

        let drag_payload = DraggedTaskPayload {
            task_id: task.id.clone(),
            title: task.title.clone(),
        };

        let card_bg = if selected {
            list_theme.task_card_selected
        } else {
            list_theme.task_card_bg
        };
        let card_hover = if selected {
            list_theme.task_card_selected
        } else {
            list_theme.task_card_hover
        };
        let card_border = if selected {
            list_theme.check_accent
        } else {
            list_theme.task_card_border
        };

        v_flex()
            .id(SharedString::from(format!("kanban-card-{}", task.id)))
            .relative()
            .w_full()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .shadow(pill_shadows(pal.dark))
            .hover(move |s| s.bg(card_hover))
            .cursor_pointer()
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let title = payload.title.clone();
                cx.new(|_| DraggedTaskPreview { title, dark: is_dark })
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let ax: f32 = ev.position.x.into();
                    let ay: f32 = ev.position.y.into();
                    this.active_popover = ActivePopover::TaskContextMenu {
                        task_id: tid_ctx.clone(),
                        anchor: (ax, ay),
                        move_sub_open: false,
                    };
                    this.release_input_focus(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.sidebar_drawer_open = false;
                this.select_task(&tid_select, window, cx);
            }))
            .child(
                h_dir()
                    .w_full()
                    .items_start()
                    .gap(px(7.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("kanban-chk-{}", task.id)))
                            .mt(px(1.5))
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if task.completed {
                                list_theme.check_accent
                            } else {
                                pal.border_strong
                            })
                            .bg(if task.completed {
                                list_theme.check_accent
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
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_completed(&tid_toggle) {
                                    this.report_store_error(&e);
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .when(task.completed, |d| {
                                d.child(lucide_svg("check", 10.0).text_color(pal.on_accent))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Self::render_task_title_multiline(
                                &task.title,
                                task.completed,
                                pal,
                            )),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("kanban-star-{}", task.id)))
                            .mt(px(-2.0))
                            .size(px(22.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_important(&tid_star) {
                                    this.report_store_error(&e);
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .child(lucide_svg("star", 13.0).text_color(if task.important {
                                pal.warning
                            } else {
                                pal.text_muted
                            })),
                    ),
            )
            .when(show_meta, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .gap(px(7.0))
                        .flex_wrap()
                        .items_center()
                        .when(is_global, |row| {
                            row.child(
                                h_dir()
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("folder", 10.5)
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .text_color(pal.text_secondary)
                                            .child(project_name),
                                    ),
                            )
                        })
                        .when(due_urgency != DueUrgency::None, |row| {
                            row.child(
                                h_dir()
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("calendar", 11.0).text_color(due_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(due_color)
                                            .child(due_label.clone()),
                                    ),
                            )
                        })
                        .when(has_steps, |row| {
                            row.child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt(
                                        "步骤 {{done}}/{{total}}",
                                        &[
                                            ("done", &steps_done.to_string()),
                                            ("total", &steps_total.to_string()),
                                        ],
                                    )),
                            )
                        })
                        .when(has_assignee, |row| {
                            row.child(
                                h_dir()
                                    .px(px(5.0))
                                    .py(px(0.5))
                                    .rounded(px(4.0))
                                    .bg(hex_alpha(
                                        0x2563EB,
                                        if pal.dark { 0x22 } else { 0x10 },
                                    ))
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("user-check", 10.0)
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent_text)
                                            .child(task.assignee.clone()),
                                    ),
                            )
                        }),
                )
            })
    }

    pub(super) fn apply_kanban_drop(
        &mut self,
        task_id: &str,
        board_id: &str,
        status_id: &str,
        cx: &mut Context<Self>,
    ) {
        match self.store.set_task_board_status(task_id, board_id, status_id) {
            Ok(Some(updated)) => {
                let status_name = self
                    .store
                    .board_statuses(board_id)
                    .into_iter()
                    .find(|s| s.id == status_id)
                    .map(|s| i18n::tr_zh_str(&s.name))
                    .unwrap_or_default();
                let summary = updated
                    .title
                    .lines()
                    .next()
                    .unwrap_or(&updated.title)
                    .to_string();
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已将「{{title}}」移至「{{status}}」",
                    &[("title", summary.as_str()), ("status", status_name.as_str())],
                ));
                self.active_popover = ActivePopover::None;
            }
            Ok(None) => {}
            Err(e) => self.report_store_error(&e),
        }
        cx.notify();
    }

    pub(super) fn begin_rename_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_name = self
            .store
            .board_statuses(board_id)
            .into_iter()
            .find(|s| s.id == status_id)
            .map(|s| s.name)
            .unwrap_or_default();
        self.active_popover = ActivePopover::None;
        self.renaming_kanban_status = Some((board_id.to_string(), status_id.to_string()));
        self.rename_status_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn commit_rename_kanban_status(
        &mut self,
        new_name: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((board_id, status_id)) = self.renaming_kanban_status.take() else {
            return;
        };
        let clean = new_name.trim();
        if !clean.is_empty() {
            if let Err(e) = self.store.rename_kanban_status(&board_id, &status_id, clean) {
                self.report_store_error(&e);
            }
        }
        cx.notify();
    }

    pub(super) fn render_kanban_column_menu(
        &self,
        shell: gpui_kit::Div,
        board_id: String,
        status_id: String,
        confirm_delete: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let statuses = self.store.board_statuses(&board_id);
        let Some(column_idx) = statuses.iter().position(|s| s.id == status_id) else {
            return shell.child(
                div()
                    .p(px(12.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("状态列不存在")),
            );
        };
        let status = statuses[column_idx].clone();
        let total = statuses.len();
        let board_is_global =
            board_id == LIST_GLOBAL_BOARD || board_id.trim().is_empty();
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
        let color_hex = status_color_hex(&status.color);
        let dot_color = hex_alpha(color_hex, 0xFF);

        let menu_row = |id: &'static str,
                        icon: &'static str,
                        lbl: SharedString,
                        danger: bool,
                        disabled: bool| {
            h_dir()
                .id(id)
                .h(px(33.0))
                .px(px(12.0))
                .gap(px(9.0))
                .items_center()
                .justify_between()
                .when(!disabled, |row| {
                    row.cursor_pointer().hover(move |s| {
                        s.bg(if danger {
                            hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                        } else {
                            pal.wash_strong
                        })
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
                                .text_color(if disabled {
                                    pal.text_muted
                                } else if danger {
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
                                .text_color(if disabled {
                                    pal.text_muted
                                } else if danger {
                                    pal.danger
                                } else {
                                    pal.text_primary
                                })
                                .text_start_dir()
                                .overflow_x_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(lbl),
                        ),
                )
        };

        let board_rename = board_id.clone();
        let status_rename = status_id.clone();
        let board_left = board_id.clone();
        let status_left = status_id.clone();
        let board_right = board_id.clone();
        let status_right = status_id.clone();
        let board_kind = board_id.clone();
        let board_del = board_id.clone();
        let status_del = status_id.clone();
        let board_confirm = board_id.clone();
        let status_confirm = status_id.clone();
        let board_cancel = board_id.clone();
        let status_cancel = status_id.clone();

        let mut column = v_flex()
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
                            .text_color(pal.text_muted)
                            .child(
                                i18n::tr_zh_fmt(
                                    "{{count}} 项",
                                    &[("count", &task_count.to_string())],
                                ),
                            ),
                    ),
            )
            .child(
                menu_row(
                    "kcol-rename",
                    "pencil",
                    i18n::tr_zh("重命名状态列"),
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_rename_kanban_status(
                        &board_rename,
                        &status_rename,
                        window,
                        cx,
                    );
                })),
            )
            .when(column_idx > 0, |col| {
                col.child(
                    menu_row(
                        "kcol-left",
                        "arrow-left",
                        i18n::tr_zh("向左移动一列"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_kanban_status(&board_left, &status_left, -1) {
                            this.report_store_error(&e);
                        }
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
            })
            .when(column_idx + 1 < total, |col| {
                col.child(
                    menu_row(
                        "kcol-right",
                        "arrow-right",
                        i18n::tr_zh("向右移动一列"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_kanban_status(&board_right, &status_right, 1) {
                            this.report_store_error(&e);
                        }
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
            })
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
            .child(
                h_dir()
                    .px(px(10.0))
                    .pb(px(4.0))
                    .gap(px(5.0))
                    .children([
                        (KanbanStatusKind::Todo, "待处理"),
                        (KanbanStatusKind::Doing, "进行中"),
                        (KanbanStatusKind::Done, "完成"),
                    ]
                    .into_iter()
                    .map(|(kind, label)| {
                        let active = status.kind == kind;
                        let board_kind = board_kind.clone();
                        let status_kind = status_id.clone();
                        div()
                            .id(SharedString::from(format!("kcol-kind-{}", kind.as_str())))
                            .flex_1()
                            .h(px(26.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if active {
                                pal.accent_soft
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if active {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash_strong))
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
                                match this.store.set_kanban_status_kind(
                                    &board_kind,
                                    &status_kind,
                                    kind,
                                ) {
                                    Ok(_) => {
                                        this.status_notice = Some(i18n::tr_zh_str(
                                            "已更新状态列类型并同步任务完成状态",
                                        ));
                                    }
                                    Err(e) => this.report_store_error(&e),
                                }
                                this.active_popover = ActivePopover::None;
                                cx.notify();
                            }))
                            .child(i18n::tr_zh(label))
                    })),
            )
            .child(div().my(px(4.0)).child(flat_divider(pal)));

        if total <= 1 {
            column = column.child(menu_row(
                "kcol-del-disabled",
                "trash-2",
                i18n::tr_zh("至少保留一个状态列"),
                false,
                true,
            ));
        } else if confirm_delete {
            column = column
                .child(
                    menu_row(
                        "kcol-del-confirm",
                        "trash-2",
                        i18n::tr_zh_fmt(
                            "确认删除（{{count}} 个任务将迁移）",
                            &[("count", &task_count.to_string())],
                        ),
                        true,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.store.delete_kanban_status(&board_confirm, &status_confirm) {
                            Ok(true) => {
                                if matches!(
                                    &this.renaming_kanban_status,
                                    Some((_, sid)) if sid == &status_confirm
                                ) {
                                    this.renaming_kanban_status = None;
                                }
                                if this.kanban_add_target.as_deref() == Some(status_confirm.as_str())
                                {
                                    this.kanban_add_target = None;
                                }
                                this.status_notice = Some(i18n::tr_zh_str("已删除状态列"));
                            }
                            Ok(false) => {}
                            Err(e) => this.report_store_error(&e),
                        }
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "kcol-del-cancel",
                        "x",
                        i18n::tr_zh("取消"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_popover = ActivePopover::KanbanColumnMenu {
                            board_id: board_cancel.clone(),
                            status_id: status_cancel.clone(),
                            anchor: this
                                .kanban_column_menu_anchor()
                                .unwrap_or((120.0, 120.0)),
                            confirm_delete: false,
                        };
                        cx.notify();
                    })),
                );
        } else {
            column = column.child(
                menu_row(
                    "kcol-del",
                    "trash-2",
                    i18n::tr_zh("删除状态列"),
                    true,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let anchor = this.kanban_column_menu_anchor().unwrap_or((120.0, 120.0));
                    this.active_popover = ActivePopover::KanbanColumnMenu {
                        board_id: board_del.clone(),
                        status_id: status_del.clone(),
                        anchor,
                        confirm_delete: true,
                    };
                    cx.notify();
                })),
            );
        }

        shell.child(column)
    }

    fn kanban_column_menu_anchor(&self) -> Option<(f32, f32)> {
        match &self.active_popover {
            ActivePopover::KanbanColumnMenu { anchor, .. } => Some(*anchor),
            _ => None,
        }
    }
}
