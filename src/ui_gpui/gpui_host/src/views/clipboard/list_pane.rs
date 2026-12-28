// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/list_pane.rs — 剪贴板 5000 条定高虚拟化列表、三档密度卡片、
//                                融合式有序多选徽章、#543 行内操作条、置顶排序把手与三态滚槽
//
// 严格遵守：
//   - 严禁绕过 `ui_primitives.rs` 裸写 `Input::new(`/`Textarea::new(`/`Button::new(`；
//   - 全部字号 `fpx(TYPE_*)`，字重 >= `WEIGHT_BODY`（0 `FontWeight::NORMAL`）；
//   - 严守 `#464`：重新标注入口严格使用 `"pencil"`；
//   - 严守 `#543`：行内悬浮操作条固定顺序 `copy -> pinItem -> reannotate -> pin | delete`
//     与卡片内容尾端 `dx=0px` 锚点（RTL 自动镜像）；
//   - 严守 Rule-C2（绝不无保护组合 `.flex_shrink_0()` + `.whitespace_nowrap()`）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, img, px, AnyElement, ClickEvent, Context, ImageSource, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, ScrollDelta,
    ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
};
use t3k_clipboard_ui_core::domain::{
    format_bytes_compact, format_relative_time, parse_color_formats,
};
use t3k_clipboard_ui_core::media::ImageCacheKey;
use t3k_clipboard_ui_core::pin_drag_out::{is_item_screen_pinnable, PinDragTrigger};
use t3k_clipboard_ui_core::pin_order::{can_reorder_pinned_list, visible_pinned_count};
use t3k_clipboard_ui_core::protocol::ClipboardItemDto;
use t3k_clipboard_ui_core::scroll_pool::{
    compute_virtual_scroll_window, format_item_display_preview, VIRTUAL_POOL_OVERSCAN_ROWS,
};
use t3k_clipboard_ui_core::trash_ops::format_trash_remaining_label;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::typography::{
    fpx, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, WEIGHT_BODY, WEIGHT_STRONG,
};
use crate::ui_primitives::{R_CARD, R_CHIP, R_CONTROL};

use super::{now_unix_ms, ClipPalette, ClipboardAppView, PendingCardDrag};

/// 将换行/多余空白折叠为单行预览摘要，避免卡片文字溢出
fn collapse_preview_single_line(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars * 3));
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in raw.chars() {
        let mapped = if ch == '\r' || ch == '\n' || ch == '\t' {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                count += 1;
            }
            prev_space = true;
        } else {
            out.push(mapped);
            count += 1;
            prev_space = false;
        }
        if count >= max_chars {
            break;
        }
    }
    out.trim().to_string()
}

fn kind_icon_name(kind: &str) -> &'static str {
    match kind {
        "image" => "image",
        "files" => "folder",
        "color" => "palette",
        _ => "file-text",
    }
}

fn inline_action_btn(
    id: impl Into<SharedString>,
    icon: &str,
    active: bool,
    danger: bool,
    pal: ClipPalette,
    size_px: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let fg = if danger {
        pal.danger
    } else if active {
        pal.accent
    } else {
        pal.text_secondary
    };
    div()
        .id(id.into())
        .size(px(size_px))
        .rounded(px(R_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(fg)
        .bg(if active {
            pal.accent_soft
        } else {
            hsla(0.0, 0.0, 0.0, 0.0)
        })
        .hover(move |s| {
            s.bg(if danger {
                pal.danger_soft
            } else {
                pal.bg_elevated
            })
            .text_color(if danger { pal.danger } else { pal.text_primary })
        })
        .child(lucide_svg(icon, (size_px * 0.58).round()).text_color(fg))
}

/// 渲染定高虚拟化列表 + 独立 14px 三态自绘微晶滚槽
pub fn render_list_pane(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let rtl = view.is_rtl();
    let total_rows = view.items.len();

    if total_rows == 0 {
        let (icon_name, msg) = if view.is_loading {
            ("clock", view.tr("loading"))
        } else if view.trash.trash_mode {
            ("trash-2", view.tr("trashEmptyHint"))
        } else {
            ("clipboard-list", view.tr("emptyHint"))
        };
        return v_flex()
            .id("clip-list-empty")
            .size_full()
            .items_center()
            .justify_center()
            .gap(spx(10.0))
            .px(spx(24.0))
            .child(
                div()
                    .size(px(view.sc(48.0)))
                    .rounded_full()
                    .bg(pal.bg_surface)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide_svg(icon_name, view.sc(22.0)).text_color(pal.text_muted)),
            )
            .child(
                div()
                    .text_size(fpx(TYPE_BODY))
                    .font_weight(WEIGHT_BODY)
                    .text_color(pal.text_muted)
                    .text_center()
                    .child(msg),
            )
            .into_any_element();
    }

    let rh = view.row_height_px();
    let vwin = compute_virtual_scroll_window(
        view.list_scroll_y,
        view.list_viewport_h,
        rh,
        total_rows,
        VIRTUAL_POOL_OVERSCAN_ROWS,
    );
    let top_offset = (vwin.overscan_start as f32) * rh - view.list_scroll_y;
    let can_reorder = can_reorder_pinned_list(
        &view.items,
        view.trash.trash_mode,
        view.multi_select_mode || !view.selection.selected_ids.is_empty(),
    );
    let now_ms = now_unix_ms();
    let density = view.effective_density();
    let dpi_scale = (view.dpi as f32 / 96.0).max(1.0);
    let eff_scale = (dpi_scale * view.effective_ui_scale.clamp(0.85, 1.50)).max(1.0);
    let thumb_w_px = (56.0 * eff_scale).round() as u32;
    let thumb_h_px = (40.0 * eff_scale).round() as u32;
    let pinned_cnt = visible_pinned_count(&view.items);
    let drop_slot = view.pin_order.drop_indicator_slot;

    let mut visible_rows: Vec<AnyElement> =
        Vec::with_capacity(vwin.overscan_end.saturating_sub(vwin.overscan_start));
    for row in vwin.overscan_start..vwin.overscan_end {
        let Some(item) = view.items.get(row) else {
            continue;
        };
        let show_drop_top = drop_slot >= 0 && drop_slot as usize == row;
        let show_drop_bottom =
            drop_slot >= 0 && row + 1 == pinned_cnt && drop_slot as usize == pinned_cnt;
        visible_rows.push(render_card_row(
            view,
            item,
            row,
            rh,
            density,
            can_reorder,
            now_ms,
            thumb_w_px,
            thumb_h_px,
            show_drop_top,
            show_drop_bottom,
            pal,
            cx,
        ));
    }

    let max_scroll = view.max_list_scroll_y();
    let show_scrollbar = max_scroll > 0.5;

    h_dir()
        .id("clip-list-pane")
        .size_full()
        .when(rtl, |r| r.flex_row_reverse())
        .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _w, cx| {
            let dy = match ev.delta {
                ScrollDelta::Lines(pt) => pt.y * rh * 1.35,
                ScrollDelta::Pixels(pt) => f32::from(pt.y),
            };
            this.on_list_scroll_delta(dy, cx);
        }))
        .child(
            div()
                .id("clip-list-viewport")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(
                    v_flex()
                        .w_full()
                        .mt(px(top_offset))
                        .children(visible_rows),
                ),
        )
        .when(show_scrollbar, |row| {
            row.child(render_custom_scrollbar(view, max_scroll, pal, cx))
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_card_row(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    row: usize,
    rh: f32,
    density: &str,
    can_reorder: bool,
    now_ms: u64,
    thumb_w_px: u32,
    thumb_h_px: u32,
    show_drop_top: bool,
    show_drop_bottom: bool,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let rtl = view.is_rtl();
    let is_active = view.selection.active_index == row;
    let sel_order = view
        .selection
        .selected_ids
        .iter()
        .position(|&id| id == item.id)
        .map(|i| i + 1);
    let is_selected = sel_order.is_some();
    let is_hovered = view.list_hover_row == Some(row);
    let show_inline_actions = is_hovered
        && !view.scroll_freeze.is_scrolling
        && !view.dragging_card
        && view.pin_order.drag_source_row.is_none();
    let is_compact = density == "compact";
    let is_comfortable = density == "comfortable";
    let is_pinnable = is_item_screen_pinnable(item);
    let is_image = item.kind == "image";
    let item_id = item.id;
    let anchor_y_dip = ((row as f32) * rh - view.list_scroll_y + rh * 0.5).max(16.0);

    let card_bg = if is_selected {
        pal.card_selected_bg
    } else if is_active || is_hovered {
        pal.card_hover_bg
    } else {
        pal.card_bg
    };
    let card_border = if is_selected || is_active {
        pal.accent
    } else {
        pal.border_subtle
    };

    let preview_raw = format_item_display_preview(item);
    let preview_line = collapse_preview_single_line(&preview_raw, if is_comfortable { 140 } else { 88 });
    let app_name = view.app_display_name(&item.source_app);
    let app_icon = view.image_handles.get_cached_app_icon(&item.source_app);
    let group_name = view.group_name_by_id(&item.group_id);
    let queue_badge = view.queue_badge_for_item(item.id);
    let time_str = if view.trash.trash_mode {
        format_trash_remaining_label(
            item.deleted_at_ms,
            view.trash.retention_days,
            now_ms,
            &view.locale,
        )
    } else {
        format_relative_time(item.updated_at, now_ms)
    };
    let size_meta = if is_image && item.image_width > 0 && item.image_height > 0 {
        format!(
            "{}x{} · {}",
            item.image_width,
            item.image_height,
            format_bytes_compact(item.byte_size)
        )
    } else if item.kind == "files" {
        view.tr_fmt("filesCountBadge", &[("count", &item.line_count.max(1).to_string())])
    } else if item.char_count > 0 {
        format!("{} {}", item.char_count, view.tr("charsUnit"))
    } else {
        format_bytes_compact(item.byte_size)
    };

    let thumb_handle = if is_image && !item.image_file.is_empty() {
        let key = ImageCacheKey {
            file_name: item.image_file.clone(),
            max_w: thumb_w_px.clamp(24, 320),
            max_h: thumb_h_px.clamp(20, 240),
        };
        view.image_handles.get_cached_thumb(&key)
    } else {
        None
    };

    let color_swatch = if item.kind == "color" {
        parse_color_formats(&item.color_hex).map(|c| {
            let hex_val = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
            super::hex_to_hsla(hex_val, (c.a as f32) / 255.0)
        })
    } else {
        None
    };

    let show_multi_circle = !view.trash.trash_mode
        && (view.multi_select_mode || !view.selection.selected_ids.is_empty() || is_hovered);
    let show_quick_slot = !view.trash.trash_mode && row < 9 && !show_multi_circle;
    let show_grip = can_reorder && item.pinned;
    let badge_sz = view.sc(18.0);
    let act_btn_sz = view.sc(if is_compact { 22.0 } else { 24.0 });

    div()
        .id(SharedString::from(format!("clip-row-{row}")))
        .relative()
        .w_full()
        .h(px(rh))
        .px(spx(8.0))
        .py(px(if is_compact { 2.0 } else { 4.0 }))
        .flex()
        .flex_col()
        .justify_center()
        // 置顶拖拽插入指示线（顶边）
        .when(show_drop_top, |el| {
            el.child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(spx(10.0))
                    .right(spx(10.0))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(pal.accent),
            )
        })
        // 置顶拖拽插入指示线（底边）
        .when(show_drop_bottom, |el| {
            el.child(
                div()
                    .absolute()
                    .bottom(px(0.0))
                    .left(spx(10.0))
                    .right(spx(10.0))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(pal.accent),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!("clip-card-{row}")))
                .relative()
                .size_full()
                .px(spx(if is_compact { 8.0 } else { 10.0 }))
                .py(px(if is_compact { 2.0 } else { 6.0 }))
                .rounded(px(if is_compact { R_CONTROL } else { R_CARD }))
                .bg(card_bg)
                .border_1()
                .border_color(card_border)
                .cursor_pointer()
                .overflow_hidden()
                .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                    this.on_card_hover_changed(row, *hovered, anchor_y_dip, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, _cx| {
                        let mx = f32::from(ev.position.x);
                        let my = f32::from(ev.position.y);
                        let trigger = if ev.modifiers.alt && is_pinnable {
                            Some(PinDragTrigger::CardAltLeft)
                        } else {
                            None
                        };
                        this.pending_card_drag = Some(PendingCardDrag {
                            row,
                            item_id,
                            start_x: mx,
                            start_y: my,
                            trigger,
                        });
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, _cx| {
                        if is_pinnable {
                            this.pending_card_drag = Some(PendingCardDrag {
                                row,
                                item_id,
                                start_x: f32::from(ev.position.x),
                                start_y: f32::from(ev.position.y),
                                trigger: Some(PinDragTrigger::CardMiddleButton),
                            });
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        this.open_context_menu_for_row(
                            row,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            cx,
                        );
                    }),
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                    this.handle_card_click(
                        row,
                        ev.modifiers().control,
                        ev.modifiers().shift,
                        cx,
                    );
                }))
                .child(
                    h_dir()
                        .size_full()
                        .gap(spx(8.0))
                        .items_center()
                        .when(rtl, |r| r.flex_row_reverse())
                        // 左侧置顶拖拽排序把手
                        .when(show_grip, |r| {
                            r.child(
                                div()
                                    .id(SharedString::from(format!("clip-pin-grip-{row}")))
                                    .w(px(view.sc(14.0)))
                                    .h_full()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_grab()
                                    .text_color(pal.text_muted)
                                    .hover(move |s| s.text_color(pal.accent))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.start_pin_reorder_drag(row, cx);
                                        }),
                                    )
                                    .child(lucide_svg("grip-vertical", view.sc(13.0)).text_color(pal.text_muted)),
                            )
                        })
                        // 融合式有序多选正圆珠 / 常规态 Alt+1..9 快捷角标
                        .when(show_multi_circle || show_quick_slot, |r| {
                            if show_multi_circle {
                                r.child(
                                    div()
                                        .id(SharedString::from(format!("clip-sel-dot-{row}")))
                                        .size(px(badge_sz))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if is_selected {
                                            pal.accent
                                        } else {
                                            hsla(0.0, 0.0, 0.0, 0.0)
                                        })
                                        .border_1()
                                        .border_color(if is_selected {
                                            pal.accent
                                        } else {
                                            pal.border_strong
                                        })
                                        .text_color(pal.text_on_accent)
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_STRONG)
                                        .tabular_nums()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.handle_card_checkbox_click(row, cx);
                                        }))
                                        .when_some(sel_order, |d, ord| d.child(ord.to_string())),
                                )
                            } else {
                                r.child(
                                    div()
                                        .size(px(badge_sz))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(pal.bg_elevated)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(pal.text_muted)
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_BODY)
                                        .tabular_nums()
                                        .child((row + 1).to_string()),
                                )
                            }
                        })
                        // 图片缩略图 / 色值色块 / 类型小图标
                        .child(if let Some(handle) = thumb_handle {
                            let tw = view.sc(if is_compact { 28.0 } else { 52.0 });
                            let th = view.sc(if is_compact { 22.0 } else { 38.0 });
                            div()
                                .w(px(tw))
                                .h(px(th))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .overflow_hidden()
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .child(
                                    img(ImageSource::Render(handle))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                )
                                .into_any_element()
                        } else if let Some(swatch) = color_swatch {
                            let sw = view.sc(if is_compact { 18.0 } else { 28.0 });
                            div()
                                .size(px(sw))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .bg(swatch)
                                .border_1()
                                .border_color(pal.border_strong)
                                .into_any_element()
                        } else {
                            let iw = view.sc(if is_compact { 18.0 } else { 24.0 });
                            let icon_fg = if item.pinned {
                                pal.accent
                            } else {
                                pal.text_secondary
                            };
                            div()
                                .size(px(iw))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg(kind_icon_name(&item.kind), view.sc(13.5)).text_color(icon_fg))
                                .into_any_element()
                        })
                        // 主文与元数据区
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(if is_compact { 0.0 } else { 3.0 }))
                                .justify_center()
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(spx(6.0))
                                        .items_center()
                                        .when(rtl, |r| r.flex_row_reverse())
                                        .when(item.pinned && !view.trash.trash_mode, |r| {
                                            r.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent)
                                                    .child(lucide_svg("pin", view.sc(12.0)).text_color(pal.accent)),
                                            )
                                        })
                                        .when(!queue_badge.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .px(spx(4.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent)
                                                    .text_color(pal.text_on_accent)
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_STRONG)
                                                    .tabular_nums()
                                                    .child(queue_badge),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(fpx(TYPE_BODY))
                                                .font_weight(WEIGHT_BODY)
                                                .text_color(pal.text_primary)
                                                .child(if preview_line.is_empty() {
                                                    item.color_hex.clone()
                                                } else {
                                                    preview_line
                                                }),
                                        )
                                        .when(is_compact, |r| {
                                            r.child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_BODY)
                                                    .text_color(pal.text_muted)
                                                    .tabular_nums()
                                                    .child(time_str.clone()),
                                            )
                                        }),
                                )
                                .when(!is_compact, |col| {
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(spx(6.0))
                                            .items_center()
                                            .when(rtl, |r| r.flex_row_reverse())
                                            .when_some(app_icon, |r, icon_h| {
                                                r.child(
                                                    img(ImageSource::Render(icon_h))
                                                        .size(px(view.sc(13.0)))
                                                        .flex_shrink_0()
                                                        .object_fit(ObjectFit::Contain),
                                                )
                                            })
                                            .when(!app_name.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .max_w(spx(110.0))
                                                        .truncate()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(WEIGHT_BODY)
                                                        .text_color(pal.text_secondary)
                                                        .child(app_name),
                                                )
                                            })
                                            .when(!group_name.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .max_w(spx(96.0))
                                                        .px(spx(5.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.accent_soft)
                                                        .truncate()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(WEIGHT_BODY)
                                                        .text_color(pal.accent)
                                                        .child(group_name),
                                                )
                                            })
                                            .when(item.has_rich_text, |r| {
                                                r.child(
                                                    div()
                                                        .px(spx(4.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.bg_elevated)
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(WEIGHT_BODY)
                                                        .text_color(pal.text_secondary)
                                                        .child(view.tr("richTextBadge")),
                                                )
                                            })
                                            .when(is_image && item.has_sidecar, |r| {
                                                r.child(
                                                    div()
                                                        .px(spx(4.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.accent_soft)
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(WEIGHT_BODY)
                                                        .text_color(pal.accent)
                                                        .child(view.tr("editableLayersBadge")),
                                                )
                                            })
                                            .child(div().flex_1())
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_BODY)
                                                    .text_color(pal.text_muted)
                                                    .tabular_nums()
                                                    .child(format!("{size_meta} · {time_str}")),
                                            ),
                                    )
                                }),
                        ),
                )
                // #543 行内悬浮操作条：固定顺序 copy -> pinItem -> reannotate("pencil") -> pin | delete
                // 严格锚定卡片内容尾端 dx=0px（RTL 自动镜像至左侧）
                .when(show_inline_actions, |card| {
                    let bar = h_dir()
                        .id(SharedString::from(format!("clip-inline-bar-{row}")))
                        .absolute()
                        .top(px(if is_compact { 2.0 } else { 6.0 }))
                        .when(!rtl, |b| b.right(spx(8.0)))
                        .when(rtl, |b| b.left(spx(8.0)))
                        .px(spx(4.0))
                        .py(px(2.0))
                        .gap(px(2.0))
                        .items_center()
                        .rounded(px(R_CONTROL))
                        .bg(pal.bg_surface)
                        .border_1()
                        .border_color(pal.border_strong)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .when(view.trash.trash_mode, |b| {
                            b.child(
                                inline_action_btn(
                                    format!("clip-act-restore-{row}"),
                                    "rotate-ccw",
                                    false,
                                    false,
                                    pal,
                                    act_btn_sz,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.handle_card_inline_action(row, "restore", cx);
                                })),
                            )
                            .child(
                                inline_action_btn(
                                    format!("clip-act-purge-{row}"),
                                    "trash-2",
                                    false,
                                    true,
                                    pal,
                                    act_btn_sz,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.handle_card_inline_action(row, "purge", cx);
                                })),
                            )
                        })
                        .when(!view.trash.trash_mode, |b| {
                            b.child(
                                inline_action_btn(
                                    format!("clip-act-copy-{row}"),
                                    "copy",
                                    false,
                                    false,
                                    pal,
                                    act_btn_sz,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.handle_card_inline_action(row, "copy", cx);
                                })),
                            )
                            .when(is_pinnable, |b| {
                                b.child(
                                    inline_action_btn(
                                        format!("clip-act-pinitem-{row}"),
                                        "sticky-note",
                                        false,
                                        false,
                                        pal,
                                        act_btn_sz,
                                    )
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                            cx.stop_propagation();
                                            this.pending_card_drag = Some(PendingCardDrag {
                                                row,
                                                item_id,
                                                start_x: f32::from(ev.position.x),
                                                start_y: f32::from(ev.position.y),
                                                trigger: Some(PinDragTrigger::InlinePinButton),
                                            });
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.handle_card_inline_action(row, "pinItem", cx);
                                    })),
                                )
                            })
                            // #464 重新标注入口：严格使用 "pencil"
                            .when(is_image && !is_compact, |b| {
                                b.child(
                                    inline_action_btn(
                                        format!("clip-act-reannotate-{row}"),
                                        "pencil",
                                        item.has_sidecar,
                                        false,
                                        pal,
                                        act_btn_sz,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.handle_card_inline_action(row, "reannotate", cx);
                                    })),
                                )
                            })
                            .child(
                                inline_action_btn(
                                    format!("clip-act-pin-{row}"),
                                    if item.pinned { "pin-off" } else { "pin" },
                                    item.pinned,
                                    false,
                                    pal,
                                    act_btn_sz,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.handle_card_inline_action(row, "pin", cx);
                                })),
                            )
                            .child(
                                div()
                                    .w(px(1.0))
                                    .h(px(act_btn_sz * 0.65))
                                    .mx(px(2.0))
                                    .bg(pal.border_subtle),
                            )
                            .child(
                                inline_action_btn(
                                    format!("clip-act-del-{row}"),
                                    "trash-2",
                                    false,
                                    true,
                                    pal,
                                    act_btn_sz,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.handle_card_inline_action(row, "delete", cx);
                                })),
                            )
                        });
                    card.child(bar)
                }),
        )
        .into_any_element()
}

/// 独立 14px 三态自绘微晶滚槽（静止 4px / 悬停 6px / 拖拽 7px，点击轨道瞬跳）
fn render_custom_scrollbar(
    view: &ClipboardAppView,
    max_scroll: f32,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let track_h = (view.list_viewport_h - 4.0).max(40.0);
    let total_h = (view.items.len() as f32 * view.row_height_px()).max(track_h);
    let thumb_h = ((view.list_viewport_h / total_h) * track_h).clamp(28.0, track_h);
    let ratio = (view.list_scroll_y / max_scroll.max(1.0)).clamp(0.0, 1.0);
    let thumb_top = ratio * (track_h - thumb_h).max(0.0);
    let bar_w = if view.scrollbar_dragging {
        7.0
    } else if view.scrollbar_hovered {
        6.0
    } else {
        4.0
    };
    let bar_color = if view.scrollbar_dragging {
        pal.accent
    } else if view.scrollbar_hovered {
        pal.text_secondary
    } else {
        pal.border_strong
    };

    div()
        .id("clip-list-scrollbar")
        .relative()
        .w(px(14.0))
        .h_full()
        .flex_shrink_0()
        .py(px(2.0))
        .cursor_pointer()
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.scrollbar_hovered = *hovered;
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                let my = f32::from(ev.position.y);
                let top_origin = this.window_height - this.list_viewport_h - this.sc(24.0);
                this.scrollbar_grab_offset = top_origin;
                this.scrollbar_dragging = true;
                let next_ratio = ((my - top_origin) / track_h).clamp(0.0, 1.0);
                this.list_scroll_y = next_ratio * this.max_list_scroll_y();
                this.prefetch_visible_thumbs();
                cx.notify();
            }),
        )
        .child(
            div()
                .absolute()
                .top(px(thumb_top + 2.0))
                .left(px((14.0 - bar_w) * 0.5))
                .w(px(bar_w))
                .h(px(thumb_h))
                .rounded_full()
                .bg(bar_color),
        )
}
