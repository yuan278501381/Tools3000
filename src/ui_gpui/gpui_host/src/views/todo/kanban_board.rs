// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban_board.rs — 独立看板多列泳道与卡片拖拽排序视图
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::sync::atomic::Ordering as AtomicOrdering;

use chrono::Local;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, px, AppContext as _, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Render, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use tools3000_todo_engine::{
    resolve_effective_status_id, DueUrgency, KanbanStatus, TodoTask, LIST_GLOBAL_BOARD,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{pill_shadows, truncated_text_with_tooltip, R_CONTROL};

use super::detail_pane::{describe_due_date_i18n, format_reminder_display_i18n};
use super::kanban_window::{
    kanban_status_palette_color, sanitize_single_line_title, status_color_hex, BoardHScrollDrag,
    BoardPanDrag, KanbanAppView, KanbanPopover,
};

const KANBAN_COLUMN_WIDTH_DIP: f32 = 296.0;
const KANBAN_COLLAPSED_WIDTH_DIP: f32 = 48.0;
const KANBAN_COLUMN_GAP_DIP: f32 = 12.0;
const KANBAN_BOARD_PAD_X_DIP: f32 = 16.0;
const KANBAN_HSCROLL_GUTTER_H: f32 = 12.0;
const KANBAN_PAN_THRESHOLD_PX: f32 = 4.0;

fn compute_hscroll_ratio(
    cursor_x: f32,
    track_x: f32,
    track_w: f32,
    thumb_w: f32,
    grab_offset: f32,
    rtl: bool,
) -> f32 {
    let travel = (track_w - thumb_w).max(0.0);
    if travel <= 0.5 {
        return 0.0;
    }
    let left = (cursor_x - track_x - grab_offset).clamp(0.0, travel);
    let raw = (left / travel).clamp(0.0, 1.0);
    if rtl {
        1.0 - raw
    } else {
        raw
    }
}

#[derive(Debug, Clone)]
struct DraggedTaskPayload {
    task_id: String,
    title: String,
}

struct DraggedTaskPreview {
    title: String,
    dark: bool,
    accent: String,
}

impl Render for DraggedTaskPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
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
            .w(px(236.0))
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

impl KanbanAppView {
    pub(super) fn reset_board_hscroll(&mut self) {
        self.board_hscroll_px = 0.0;
        self.board_pan_drag = None;
        self.board_hscroll_drag = None;
        self.board_pan_blocked_pos = None;
        self.suppress_next_board_click = false;
    }

    pub(super) fn scroll_board_to_end(&mut self) {
        self.board_hscroll_px = 1.0e7;
    }

    pub(super) fn handle_board_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(drag) = self.board_hscroll_drag {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                return;
            }
            let max_hscroll = self.board_max_hscroll_px;
            if max_hscroll <= 1.0 {
                self.board_hscroll_px = 0.0;
                self.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                return;
            }
            let measured_tx = f32::from_bits(self.board_htrack_x.load(AtomicOrdering::Relaxed));
            let track_x = if measured_tx.is_finite() && measured_tx > 0.0 {
                measured_tx
            } else {
                f32::from_bits(self.board_viewport_x.load(AtomicOrdering::Relaxed))
                    + KANBAN_BOARD_PAD_X_DIP
            };
            let measured_tw = f32::from_bits(self.board_htrack_w.load(AtomicOrdering::Relaxed));
            let track_w = if measured_tw.is_finite() && measured_tw >= 80.0 {
                measured_tw
            } else {
                let vw = f32::from_bits(self.board_viewport_w.load(AtomicOrdering::Relaxed));
                (vw - KANBAN_BOARD_PAD_X_DIP * 2.0).max(120.0)
            };
            let total_w = (track_w + max_hscroll).max(track_w);
            let thumb_w = ((track_w / total_w) * track_w).clamp(36.0, track_w);
            let ratio = compute_hscroll_ratio(
                f32::from(ev.position.x),
                track_x,
                track_w,
                thumb_w,
                drag.grab_offset,
                is_rtl(),
            );
            let next_px = (ratio * max_hscroll).clamp(0.0, max_hscroll);
            if (next_px - self.board_hscroll_px).abs() >= 0.25
                || (ratio == 0.0 && self.board_hscroll_px > 0.0)
                || (ratio == 1.0 && (self.board_hscroll_px - max_hscroll).abs() > 0.25)
            {
                self.board_hscroll_px = next_px;
                cx.notify();
            }
            return;
        }

        if let Some(mut drag) = self.board_pan_drag {
            if ev.pressed_button != Some(drag.button) {
                self.finish_board_pointer_drag(Some(drag.button), cx);
                return;
            }
            let max_hscroll = self.board_max_hscroll_px;
            if max_hscroll <= 1.0 {
                self.board_hscroll_px = 0.0;
                self.finish_board_pointer_drag(Some(drag.button), cx);
                return;
            }
            let cur_x: f32 = ev.position.x.into();
            let dx = cur_x - drag.start_x;
            let just_activated = !drag.active && dx.abs() >= KANBAN_PAN_THRESHOLD_PX;
            if !drag.active {
                if !just_activated {
                    return;
                }
                drag.active = true;
                self.board_pan_drag = Some(drag);
            }
            let delta_scroll = if is_rtl() { dx } else { -dx };
            let next_px = (drag.start_scroll_px + delta_scroll).clamp(0.0, max_hscroll);
            if just_activated || (next_px - self.board_hscroll_px).abs() >= 0.25 {
                self.board_hscroll_px = next_px;
                cx.notify();
            }
        }
    }

    pub(super) fn finish_board_pointer_drag(
        &mut self,
        button: Option<MouseButton>,
        cx: &mut Context<Self>,
    ) {
        self.board_pan_blocked_pos = None;
        let mut changed = false;
        if (button.is_none() || button == Some(MouseButton::Left))
            && self.board_hscroll_drag.take().is_some()
        {
            changed = true;
        }
        if let Some(drag) = self.board_pan_drag {
            if button.is_none() || button == Some(drag.button) {
                self.board_pan_drag = None;
                if drag.active {
                    self.suppress_next_board_click = true;
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn render_board_drag_scrim(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let is_panning = self.board_pan_drag.as_ref().is_some_and(|d| d.active);
        let is_thumb_dragging = self.board_hscroll_drag.is_some();
        if !is_panning && !is_thumb_dragging {
            return None;
        }
        Some(
            div()
                .id("kb-board-drag-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .when(is_panning, |d| d.cursor_grabbing())
                .when(!is_panning, |d| d.cursor_pointer())
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    cx.stop_propagation();
                    this.handle_board_mouse_move(ev, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_board_pointer_drag(Some(MouseButton::Middle), cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Middle,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_board_pointer_drag(Some(MouseButton::Middle), cx);
                    }),
                )
                // 防锁死逃生阀：若系统吞掉松键，下一次任意点击立刻释放遮罩
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.finish_board_pointer_drag(None, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.finish_board_pointer_drag(None, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(|this, _, _, cx| {
                        this.finish_board_pointer_drag(None, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_board_columns(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let board_id = self.active_board.clone();
        let is_global = board_id == LIST_GLOBAL_BOARD;
        let statuses = self.store.board_statuses(&board_id);
        let tasks = self.query_board_tasks();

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
        // 列内按显式 position 降序（回退 created_at 降序）排列，保证拖拽上下排序 100% 确定生效
        for bucket in &mut buckets {
            bucket.sort_by(|a, b| {
                a.position
                    .is_empty()
                    .cmp(&b.position.is_empty())
                    .then_with(|| b.position.cmp(&a.position))
                    .then_with(|| b.created_at.cmp(&a.created_at))
            });
        }

        let add_col_w = KANBAN_COLUMN_WIDTH_DIP;
        let cols_sum_w: f32 = statuses
            .iter()
            .map(|st| {
                if st.collapsed {
                    KANBAN_COLLAPSED_WIDTH_DIP
                } else {
                    KANBAN_COLUMN_WIDTH_DIP
                }
            })
            .sum();
        let total_gaps_w = (statuses.len() as f32) * KANBAN_COLUMN_GAP_DIP;
        let total_content_w =
            KANBAN_BOARD_PAD_X_DIP * 2.0 + cols_sum_w + total_gaps_w + add_col_w;

        let measured_vw = f32::from_bits(self.board_viewport_w.load(AtomicOrdering::Relaxed));
        let viewport_w = if measured_vw.is_finite() && measured_vw >= 120.0 {
            measured_vw
        } else {
            960.0
        };
        let max_hscroll = (total_content_w - viewport_w).max(0.0);
        self.board_max_hscroll_px = max_hscroll;
        if max_hscroll <= 1.0 {
            self.board_hscroll_px = 0.0;
        } else {
            self.board_hscroll_px = self.board_hscroll_px.clamp(0.0, max_hscroll);
        }
        let cur_hscroll = self.board_hscroll_px;
        let can_hscroll = max_hscroll > 1.5;
        let rtl = is_rtl();
        let is_panning_active = self.board_pan_drag.as_ref().is_some_and(|d| d.active);
        let track_w = total_content_w.max(viewport_w);

        let board_for_add = board_id.clone();
        // 与前方看板列等宽等高的「新建状态列」整列占位卡片（点击即新建并聚焦重命名，左右拖拽仍可平滑平移画布）
        let add_column_btn = v_flex()
            .id("kb-canvas-add-col")
            .w(px(KANBAN_COLUMN_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(12.0))
            .bg(if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.025)
            } else {
                hsla(0.0, 0.0, 0.0, 0.018)
            })
            .border_1()
            .border_color(pal.border_hairline)
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .px(px(20.0))
            .cursor_pointer()
            .hover(|s| s.bg(pal.wash).border_color(pal.accent))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.suppress_next_board_click {
                    this.suppress_next_board_click = false;
                    return;
                }
                let color = {
                    let len = this.store.board_statuses(&board_for_add).len();
                    kanban_status_palette_color(len)
                };
                let default_name = i18n::tr_zh_str("新状态");
                match this
                    .store
                    .add_kanban_status(&board_for_add, &default_name, None, color)
                {
                    Ok(st) => {
                        this.add_target_status_id = None;
                        this.scroll_board_to_end();
                        this.begin_rename_status(&board_for_add, &st.id, window, cx);
                        this.status_notice = Some(i18n::tr_zh_str("已新增看板状态列"));
                        this.notify_peer_todo_window();
                        cx.notify();
                    }
                    Err(e) => this.report_store_error(&e),
                }
            }))
            .child(
                div()
                    .size(px(40.0))
                    .rounded(px(99.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide_svg("plus", 18.0).text_color(pal.accent_text)),
            )
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .child(i18n::tr_zh("新建状态列")),
            )
            .child(
                div()
                    .text_center()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("点击添加新的看板状态列")),
            );

        let rendered_columns: Vec<gpui_kit::AnyElement> = statuses
            .iter()
            .enumerate()
            .map(|(idx, status)| {
                self.render_column(&board_id, is_global, status, &buckets[idx], pal, cx)
            })
            .collect();

        let vp_w_slot = self.board_viewport_w.clone();
        let vp_x_slot = self.board_viewport_x.clone();

        let board_viewport = div()
            .id("kb-board-viewport")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .when(rtl, |d| d.items_end())
            .overflow_hidden()
            .when(is_panning_active, |d| d.cursor_grabbing())
            .when(!is_panning_active && can_hscroll, |d| d.cursor_grab())
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let (raw_dx, raw_dy): (f32, f32) = match ev.delta {
                    ScrollDelta::Lines(pt) => (pt.x * 42.0, pt.y * 42.0),
                    ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
                };
                let wants_horizontal = ev.modifiers.shift
                    || (raw_dx.abs() > 0.1 && raw_dx.abs() > raw_dy.abs());
                if !wants_horizontal || this.board_max_hscroll_px <= 1.5 {
                    return;
                }
                cx.stop_propagation();
                let step = if ev.modifiers.shift && raw_dx.abs() < 0.1 {
                    -raw_dy
                } else {
                    -raw_dx
                };
                let directed = if is_rtl() { -step } else { step };
                let next_x = (this.board_hscroll_px + directed).clamp(0.0, this.board_max_hscroll_px);
                if (next_x - this.board_hscroll_px).abs() >= 0.5 {
                    this.board_hscroll_px = next_x;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                    this.suppress_next_board_click = false;
                    let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
                    if let Some(blocked) = this.board_pan_blocked_pos.take() {
                        if (blocked.0 - pos.0).abs() < 0.01 && (blocked.1 - pos.1).abs() < 0.01 {
                            return;
                        }
                    }
                    // 双击列标题用于原地重命名，不进入画布平移
                    if ev.click_count >= 2 || this.board_max_hscroll_px <= 1.5 {
                        return;
                    }
                    this.board_pan_drag = Some(BoardPanDrag {
                        start_x: pos.0,
                        start_scroll_px: this.board_hscroll_px,
                        button: MouseButton::Left,
                        active: false,
                    });
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if this.board_max_hscroll_px <= 1.5 {
                        return;
                    }
                    cx.stop_propagation();
                    let start_x: f32 = ev.position.x.into();
                    this.board_pan_drag = Some(BoardPanDrag {
                        start_x,
                        start_scroll_px: this.board_hscroll_px,
                        button: MouseButton::Middle,
                        active: true,
                    });
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let vx: f32 = bounds.origin.x.into();
                        let vw: f32 = bounds.size.width.into();
                        if vx.is_finite() {
                            vp_x_slot.store(vx.to_bits(), AtomicOrdering::Relaxed);
                        }
                        if vw.is_finite() && vw >= 120.0 {
                            let prev = f32::from_bits(vp_w_slot.load(AtomicOrdering::Relaxed));
                            if (vw - prev).abs() >= 1.0 {
                                vp_w_slot.store(vw.to_bits(), AtomicOrdering::Relaxed);
                                window.refresh();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                h_dir()
                    .id("kb-board-columns-track")
                    .flex_1()
                    .min_h_0()
                    .w(px(track_w))
                    .items_start()
                    .gap(px(KANBAN_COLUMN_GAP_DIP))
                    .px(px(KANBAN_BOARD_PAD_X_DIP))
                    .pt(px(4.0))
                    .pb(px(if can_hscroll { 4.0 } else { 12.0 }))
                    .when(!rtl, |d| d.ml(px(-cur_hscroll)))
                    .when(rtl, |d| d.mr(px(-cur_hscroll)))
                    .children(rendered_columns)
                    .child(add_column_btn),
            );

        // 底部受控横向微晶胶囊滚动条（列数溢出时显示，支持点击轨道直达与滑块拖拽）
        let is_dragging_hscroll = self.board_hscroll_drag.is_some();
        let hscroll_bar = if can_hscroll {
            let measured_tw = f32::from_bits(self.board_htrack_w.load(AtomicOrdering::Relaxed));
            let htrack_w = if measured_tw.is_finite() && measured_tw >= 80.0 {
                measured_tw
            } else {
                (viewport_w - KANBAN_BOARD_PAD_X_DIP * 2.0).max(120.0)
            };
            let h_total_w = (htrack_w + max_hscroll).max(htrack_w);
            let h_thumb_w = ((htrack_w / h_total_w) * htrack_w).clamp(36.0, htrack_w);
            let h_travel = (htrack_w - h_thumb_w).max(0.0);
            let ratio = if max_hscroll > 0.0 {
                (cur_hscroll / max_hscroll).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let h_thumb_left = if h_travel > 0.0 {
                if rtl {
                    (1.0 - ratio) * h_travel
                } else {
                    ratio * h_travel
                }
            } else {
                0.0
            };
            let h_bar_thick = if is_dragging_hscroll {
                9.0f32
            } else if self.board_hscroll_hovered {
                7.5f32
            } else {
                4.5f32
            };
            let h_bg = if is_dragging_hscroll {
                pal.accent
            } else if self.board_hscroll_hovered {
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.42)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.36)
                }
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.22)
            } else {
                hsla(0.0, 0.0, 0.0, 0.18)
            };

            let htrack_x_slot = self.board_htrack_x.clone();
            let htrack_w_slot = self.board_htrack_w.clone();

            Some(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(KANBAN_BOARD_PAD_X_DIP))
                    .pb(px(4.0))
                    .child(
                        div()
                            .id("kb-board-hscroll-track")
                            .relative()
                            .w_full()
                            .h(px(KANBAN_HSCROLL_GUTTER_H))
                            .cursor_pointer()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if this.board_hscroll_hovered != *hovered {
                                    this.board_hscroll_hovered = *hovered;
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let measured_hx = f32::from_bits(
                                        this.board_htrack_x.load(AtomicOrdering::Relaxed),
                                    );
                                    let ox = if measured_hx.is_finite() && measured_hx > 0.0 {
                                        measured_hx
                                    } else {
                                        f32::from_bits(
                                            this.board_viewport_x.load(AtomicOrdering::Relaxed),
                                        ) + KANBAN_BOARD_PAD_X_DIP
                                    };
                                    let grab = h_thumb_w * 0.5;
                                    let next_ratio = compute_hscroll_ratio(
                                        f32::from(ev.position.x),
                                        ox,
                                        htrack_w,
                                        h_thumb_w,
                                        grab,
                                        rtl,
                                    );
                                    this.board_hscroll_px =
                                        (next_ratio * max_hscroll).clamp(0.0, max_hscroll);
                                    this.board_hscroll_drag =
                                        Some(BoardHScrollDrag { grab_offset: grab });
                                    cx.notify();
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, window, _| {
                                        let hx: f32 = bounds.origin.x.into();
                                        let hw: f32 = bounds.size.width.into();
                                        if hx.is_finite() {
                                            htrack_x_slot
                                                .store(hx.to_bits(), AtomicOrdering::Relaxed);
                                        }
                                        if hw.is_finite() && hw >= 80.0 {
                                            let prev = f32::from_bits(
                                                htrack_w_slot.load(AtomicOrdering::Relaxed),
                                            );
                                            if (hw - prev).abs() >= 1.0 {
                                                htrack_w_slot
                                                    .store(hw.to_bits(), AtomicOrdering::Relaxed);
                                                window.refresh();
                                            }
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .id("kb-board-hscroll-thumb")
                                    .absolute()
                                    .top_0()
                                    .h_full()
                                    .left(px(h_thumb_left))
                                    .w(px(h_thumb_w))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let measured_hx = f32::from_bits(
                                                this.board_htrack_x.load(AtomicOrdering::Relaxed),
                                            );
                                            let ox = if measured_hx.is_finite() && measured_hx > 0.0
                                            {
                                                measured_hx
                                            } else {
                                                f32::from_bits(
                                                    this.board_viewport_x
                                                        .load(AtomicOrdering::Relaxed),
                                                ) + KANBAN_BOARD_PAD_X_DIP
                                            };
                                            let grab = (f32::from(ev.position.x)
                                                - (ox + h_thumb_left))
                                                .clamp(0.0, h_thumb_w);
                                            this.board_hscroll_drag =
                                                Some(BoardHScrollDrag { grab_offset: grab });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(h_bar_thick))
                                            .rounded(px(99.0))
                                            .bg(h_bg),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(board_viewport)
            .when_some(hscroll_bar, |col, bar| col.child(bar))
    }

    fn render_column(
        &self,
        board_id: &str,
        is_global: bool,
        status: &KanbanStatus,
        tasks: &[TodoTask],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let color_hex = status_color_hex(&status.color);
        let dot_color = hex_alpha(color_hex, 0xFF);
        let drop_bg = hex_alpha(color_hex, if pal.dark { 0x26 } else { 0x14 });
        let drop_border = hex_alpha(color_hex, if pal.dark { 0x55 } else { 0x3D });

        let board_drop = board_id.to_string();
        let status_drop = status.id.clone();
        let board_toggle = board_id.to_string();
        let status_toggle = status.id.clone();

        if status.collapsed {
            let status_label = i18n::tr_zh_str(&status.name);
            let count_text = tasks.len().to_string();
            let tip = i18n::tr_zh_fmt_str(
                "{{name}} · {{count}}（点击展开）",
                &[
                    ("name", status_label.as_str()),
                    ("count", count_text.as_str()),
                ],
            );
            let is_done_col = status.is_done();
            return v_flex()
                .id(SharedString::from(format!(
                    "kb-col-collapsed-{board_id}-{}",
                    status.id
                )))
                .w(px(KANBAN_COLLAPSED_WIDTH_DIP))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .rounded(px(12.0))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.border_hairline)
                .items_center()
                .py(px(10.0))
                .gap(px(9.0))
                .cursor_pointer()
                .hover(|s| s.bg(pal.wash).border_color(dot_color))
                .tooltip(move |w, cx| Tooltip::new(SharedString::from(tip.clone())).build(w, cx))
                .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                    s.bg(drop_bg).border_color(drop_border)
                })
                .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                    this.apply_kanban_drop(&payload.task_id, &board_drop, &status_drop, cx);
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.suppress_next_board_click {
                        this.suppress_next_board_click = false;
                        return;
                    }
                    if let Err(e) = this
                        .store
                        .toggle_kanban_status_collapsed(&board_toggle, &status_toggle)
                    {
                        this.report_store_error(&e);
                    } else {
                        this.notify_peer_todo_window();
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
                                .text_color(pal.text_secondary),
                        ),
                )
                // 统一 20px 固定高度图标槽，确保普通列圆点与「已完成」勾选图标下方的标题起始纵坐标 100% 水平对齐
                .child(
                    div()
                        .size(px(20.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if is_done_col {
                            div()
                                .size(px(18.0))
                                .rounded(px(99.0))
                                .bg(hex_alpha(color_hex, if pal.dark { 0x33 } else { 0x1F }))
                                .border_1()
                                .border_color(dot_color)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg("check", 10.5).text_color(dot_color))
                                .into_any_element()
                        } else {
                            div()
                                .size(px(9.0))
                                .rounded(px(99.0))
                                .bg(dot_color)
                                .into_any_element()
                        }),
                )
                // 竖排显示折叠列标题（统一基线对齐，过长自动截断并保留完整悬停提示）
                .child({
                    let chars: Vec<char> = status_label
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    let truncated = chars.len() > 14;
                    let visible: Vec<String> = chars
                        .into_iter()
                        .take(14)
                        .map(|c| c.to_string())
                        .collect();
                    v_flex()
                        .flex_shrink_0()
                        .w_full()
                        .px(px(4.0))
                        .gap(px(1.5))
                        .items_center()
                        .overflow_hidden()
                        .children(visible.into_iter().map(|ch| {
                            if ch.trim().is_empty() {
                                div().h(px(5.0)).into_any_element()
                            } else {
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .line_height(px(15.0))
                                    .child(ch)
                                    .into_any_element()
                            }
                        }))
                        .when(truncated, |col| {
                            col.child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child("…"),
                            )
                        })
                })
                // 任务数量徽标放在标题最后
                .child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(26.0))
                        .px(px(6.0))
                        .py(px(2.5))
                        .rounded(px(99.0))
                        .bg(if is_done_col {
                            hex_alpha(color_hex, if pal.dark { 0x2A } else { 0x18 })
                        } else {
                            pal.control_track
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_done_col {
                            dot_color
                        } else {
                            pal.text_primary
                        })
                        .child(count_text),
                )
                .into_any_element();
        }

        let is_renaming = matches!(
            &self.renaming_status,
            Some((b, s)) if b == board_id && s == &status.id
        );
        let board_menu = board_id.to_string();
        let status_menu = status.id.clone();
        let board_dbl = board_id.to_string();
        let status_dbl = status.id.clone();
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
                .bg(pal.window_bg)
                .border_1()
                .border_color(pal.accent)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, _| {
                        this.board_pan_blocked_pos =
                            Some((ev.position.x.into(), ev.position.y.into()));
                    }),
                )
                .child(Input::new(&self.rename_status_input).appearance(false))
                .into_any_element()
        } else {
            truncated_text_with_tooltip(
                SharedString::from(format!("kb-col-name-{board_id}-{}", status.id)),
                i18n::tr_zh_str(&status.name),
                crate::typography::TYPE_BODY,
                FontWeight::SEMIBOLD,
                pal.text_primary,
            )
            .flex_1()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        cx.stop_propagation();
                        this.begin_rename_status(&board_dbl, &status_dbl, window, cx);
                    }
                }),
            )
            .into_any_element()
        };

        let header = h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(11.0))
            .py(px(9.0))
            .gap(px(6.0))
            .items_center()
            .border_b_1()
            .border_color(pal.divider)
            .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
            .child(name_node)
            .child(
                div()
                    .px(px(6.5))
                    .py(px(1.0))
                    .rounded(px(99.0))
                    .bg(pal.control_track)
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_secondary)
                    .child(tasks.len().to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-add-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在此列新建任务")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.add_target_status_id = Some(status_add.clone());
                        this.new_task_input.update(cx, |s, cx| s.focus(window, cx));
                        cx.notify();
                    }))
                    .child(lucide_svg("plus", 13.5).text_color(pal.text_secondary)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-collapse-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("折叠此状态列")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Err(e) = this
                            .store
                            .toggle_kanban_status_collapsed(&board_collapse, &status_collapse)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        cx.notify();
                    }))
                    .child(lucide_svg("chevron-down", 13.0).text_color(pal.text_secondary)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-menu-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| {
                        Tooltip::new(i18n::tr_zh("状态列选项：重命名、改色、排序、类型与删除"))
                            .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let ax: f32 = ev.position.x.into();
                            let ay: f32 = ev.position.y.into();
                            this.open_column_menu(
                                board_menu.clone(),
                                status_menu.clone(),
                                (ax, ay),
                                window,
                                cx,
                            );
                        }),
                    )
                    .child(lucide_svg("ellipsis", 15.0).text_color(pal.text_secondary)),
            );

        let cards: Vec<gpui_kit::AnyElement> = tasks
            .iter()
            .map(|task| {
                self.render_card(board_id, &status.id, is_global, task, pal, cx)
                    .into_any_element()
            })
            .collect();

        let body = div()
            .id(SharedString::from(format!(
                "kb-col-body-{board_id}-{}",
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
                    .p(px(8.0))
                    .when(tasks.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .px(px(8.0))
                                .py(px(22.0))
                                .text_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh("拖拽任务卡片到此列")),
                        )
                    })
                    .children(cards),
            );

        v_flex()
            .id(SharedString::from(format!("kb-col-{board_id}-{}", status.id)))
            .w(px(KANBAN_COLUMN_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(12.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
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
    fn render_card(
        &self,
        board_id: &str,
        status_id: &str,
        is_global: bool,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_ctx = task.id.clone();
        let tid_drop_before = task.id.clone();
        let board_drop_before = board_id.to_string();
        let status_drop_before = status_id.to_string();
        let tid_toggle = task.id.clone();
        let tid_star = task.id.clone();
        let is_dark = self.dark;
        let accent = self.accent.clone();

        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let has_steps = steps_total > 0;
        let has_assignee = !task.assignee.trim().is_empty();
        let now = Local::now();
        let today = now.date_naive();
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, today, task.completed);
        let reminder_info = format_reminder_display_i18n(&task.reminder_at, now);
        let due_color = match due_urgency {
            DueUrgency::Overdue => pal.danger,
            DueUrgency::Today => pal.accent_text,
            DueUrgency::Tomorrow => pal.warning,
            DueUrgency::Upcoming => pal.text_secondary,
            DueUrgency::Archived | DueUrgency::None => pal.text_muted,
        };
        let show_meta = due_urgency != DueUrgency::None
            || reminder_info.is_some()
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
            pal.accent_soft
        } else {
            pal.surface_elevated
        };
        let card_border = if selected {
            pal.accent
        } else {
            pal.border_hairline
        };

        let title_single_line = sanitize_single_line_title(&task.title);
        let note_preview = sanitize_single_line_title(&task.note);
        let has_note = !note_preview.is_empty();

        // 卡片本体仅记录防平移坐标而不调用 stop_propagation，保障 GPUI on_drag 与 on_click 顺畅触发，同时不误触发画布平移
        v_flex()
            .id(SharedString::from(format!("kb-card-{}", task.id)))
            .w_full()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .shadow(pill_shadows(pal.dark))
            .hover(move |s| s.bg(if selected { pal.accent_soft } else { pal.wash }))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, _| {
                    this.board_pan_blocked_pos =
                        Some((ev.position.x.into(), ev.position.y.into()));
                }),
            )
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let title = payload.title.clone();
                let acc = accent.clone();
                cx.new(|_| DraggedTaskPreview {
                    title,
                    dark: is_dark,
                    accent: acc,
                })
            })
            .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                s.border_2().border_color(pal.accent)
            })
            .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                cx.stop_propagation();
                this.apply_kanban_reorder_before(
                    &payload.task_id,
                    &tid_drop_before,
                    &board_drop_before,
                    &status_drop_before,
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let ax: f32 = ev.position.x.into();
                    let ay: f32 = ev.position.y.into();
                    this.popover = KanbanPopover::CardMenu {
                        task_id: tid_ctx.clone(),
                        anchor: (ax, ay),
                        confirm_delete: false,
                    };
                    this.release_input_focus(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.select_task(&tid_select, window, cx);
            }))
            .child(
                h_dir()
                    .w_full()
                    .items_start()
                    .gap(px(7.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-chk-{}", task.id)))
                            .mt(px(1.5))
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if task.completed {
                                pal.accent
                            } else {
                                pal.border_strong
                            })
                            .bg(if task.completed {
                                pal.accent
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_completed(&tid_toggle) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .when(task.completed, |d| {
                                d.child(lucide_svg("check", 10.0).text_color(pal.on_accent))
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if task.completed {
                                        pal.text_muted
                                    } else {
                                        pal.text_primary
                                    })
                                    .when(task.completed, |d| d.line_through())
                                    .truncate()
                                    .child(if title_single_line.is_empty() {
                                        " ".to_string()
                                    } else {
                                        title_single_line
                                    }),
                            )
                            .when(has_note, |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(note_preview),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-star-{}", task.id)))
                            .mt(px(-2.0))
                            .size(px(22.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_important(&tid_star) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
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
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.control_track)
                                    .gap(px(3.5))
                                    .items_center()
                                    .child(lucide_svg("folder", 10.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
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
                                    .child(lucide_svg("calendar", 11.0).text_color(due_color))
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
                        .when_some(reminder_info, |row, (rem_lbl, overdue)| {
                            let rem_color = if overdue && !task.completed {
                                pal.danger
                            } else {
                                pal.accent_text
                            };
                            row.child(
                                h_dir()
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(lucide_svg("bell", 10.5).text_color(rem_color))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rem_color)
                                            .child(rem_lbl),
                                    ),
                            )
                        })
                        .when(has_steps, |row| {
                            row.child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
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
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(hex_alpha(0x2563EB, if pal.dark { 0x22 } else { 0x10 }))
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("user-check", 10.5).text_color(pal.accent_text),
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
}
