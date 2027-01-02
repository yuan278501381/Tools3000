// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/list_pane.rs — 剪贴板 5000 条定高虚拟化列表、三档独立密度卡片
//                               （comfortable 116px 三行 / standard 68px 双行 / compact 34px 单行）、
//                               融合式有序多选徽章、#543 行内操作条、置顶排序把手与三态滚槽
//
// 严格遵守：
//   - 严禁绕过 `ui_primitives.rs` 裸写 `Input::new(`/`Textarea::new(`/`Button::new(`；
//   - 全部字号 `fpx(TYPE_*)`，字重 >= `WEIGHT_BODY`（0 `FontWeight::NORMAL`）；
//   - 严守 `#464`：重新标注入口严格使用 `"pencil"`，备注胶囊严格使用 `"file-pen-line"`；
//   - 严守 `#543`：行内悬浮操作条固定顺序 `copy -> pinItem -> reannotate -> pin | delete`
//     与卡片内容尾端 `dx=0px` 锚点（RTL 自动镜像）；
//   - 严守 Rule-C2（绝不无保护组合 `.flex_shrink_0()` + `.whitespace_nowrap()`）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, img, px, AnyElement, ClickEvent, Context, ImageSource, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, RenderImage,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _,
};
use std::sync::Arc;
use t3k_clipboard_ui_core::domain::{
    format_bytes_compact, format_relative_time, parse_color_formats,
};
use t3k_clipboard_ui_core::media::ImageCacheKey;
use t3k_clipboard_ui_core::pin_drag_out::{is_item_screen_pinnable, PinDragTrigger};
use t3k_clipboard_ui_core::pin_order::can_reorder_pinned_list;
use t3k_clipboard_ui_core::protocol::ClipboardItemDto;
use t3k_clipboard_ui_core::scroll_pool::{
    compute_virtual_scroll_window_f64, format_item_display_preview, VIRTUAL_POOL_OVERSCAN_ROWS,
};
use t3k_clipboard_ui_core::trash_ops::format_trash_remaining_label;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{
    fpx, lh_body_px, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, WEIGHT_BODY, WEIGHT_STRONG,
};
use crate::ui_primitives::{floating_shadows, R_CARD, R_CHIP, R_CONTROL};

use super::{now_unix_ms, ClipPalette, ClipboardAppView, PendingCardDrag};

/// 将换行/多余空白折叠为单行预览摘要（用于 standard / compact 单行标题）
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

/// 保留多行结构但限制最大字符数与最多 2 行，供 `comfortable` 116px 卡片清晰折行展示
fn format_multiline_card_preview(raw: &str, max_chars: usize) -> String {
    let mut lines: Vec<String> = Vec::with_capacity(2);
    let mut total = 0usize;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let remain = max_chars.saturating_sub(total);
        if remain == 0 {
            break;
        }
        let taken: String = trimmed.chars().take(remain).collect();
        total += taken.chars().count();
        lines.push(taken);
        if lines.len() >= 2 {
            break;
        }
    }
    if lines.is_empty() {
        collapse_preview_single_line(raw, max_chars)
    } else {
        lines.join("\n")
    }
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
    let total_rows = view.total_rows();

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
    let vwin = compute_virtual_scroll_window_f64(
        view.list_scroll_y,
        view.list_viewport_h as f64,
        rh as f64,
        total_rows,
        VIRTUAL_POOL_OVERSCAN_ROWS,
    );
    // 先在 f64 域做差值再转 f32，彻底消除 100 万行滚动偏移 > 1.67e7 px 时的 f32 精度漂移
    let top_offset = ((vwin.overscan_start as f64) * (rh as f64) - view.list_scroll_y) as f32;
    let can_reorder = can_reorder_pinned_list(
        view.viewport.first_page_slice(),
        view.trash.trash_mode,
        view.multi_select_mode || !view.selection.selected_ids.is_empty(),
    );
    let now_ms = now_unix_ms();
    let density = view.effective_density();
    let dpi_scale = (view.dpi as f32 / 96.0).max(1.0);
    let eff_scale = (dpi_scale * view.effective_ui_scale.clamp(0.85, 1.50)).max(1.0);
    let thumb_w_px = (56.0 * eff_scale).round() as u32;
    let thumb_h_px = (40.0 * eff_scale).round() as u32;
    let pinned_cnt = view.viewport.visible_pinned_count();
    let drop_slot = view.pin_order.drop_indicator_slot;

    let mut visible_rows: Vec<AnyElement> =
        Vec::with_capacity(vwin.overscan_end.saturating_sub(vwin.overscan_start));
    for row in vwin.overscan_start..vwin.overscan_end {
        let Some(item) = view.item_at(row) else {
            visible_rows.push(render_skeleton_card_row(row, rh, pal));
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
                .child(v_flex().w_full().mt(px(top_offset)).children(visible_rows)),
        )
        .when(show_scrollbar, |row| {
            row.child(render_custom_scrollbar(view, max_scroll, pal, cx))
        })
        .into_any_element()
}

/// 卡片渲染公共数据快照，避免三档密度渲染函数传参膨胀
struct CardDisplayData {
    row: usize,
    rtl: bool,
    is_selected: bool,
    sel_order: Option<usize>,
    show_inline_actions: bool,
    show_multi_circle: bool,
    show_quick_slot: bool,
    show_grip: bool,
    is_image: bool,
    is_color: bool,
    preview_raw: String,
    single_line: String,
    multiline: String,
    app_name: String,
    app_icon: Option<Arc<RenderImage>>,
    queue_badge: String,
    copy_count_label: String,
    note_trimmed: String,
    time_str: String,
    size_meta: String,
    thumb_handle: Option<Arc<RenderImage>>,
    color_swatch: Option<gpui_kit::Hsla>,
    mono: SharedString,
}

fn render_selection_or_slot_badge(
    view: &ClipboardAppView,
    d: &CardDisplayData,
    compact: bool,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> Option<AnyElement> {
    if !d.show_multi_circle && !d.show_quick_slot {
        return None;
    }
    let badge_sz = view.sc(if compact { 16.0 } else { 19.0 });
    let row = d.row;
    if d.show_multi_circle {
        Some(
            div()
                .id(SharedString::from(format!("clip-sel-dot-{row}")))
                .size(px(badge_sz))
                .flex_shrink_0()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if d.is_selected {
                    pal.accent
                } else {
                    hsla(0.0, 0.0, 0.0, 0.0)
                })
                .border_1()
                .border_color(if d.is_selected {
                    pal.accent
                } else {
                    pal.border_strong
                })
                .text_color(pal.text_on_accent)
                .font_family(d.mono.clone())
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .tabular_nums()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.handle_card_checkbox_click(row, cx);
                }))
                .when_some(d.sel_order, |el, ord| el.child(ord.to_string()))
                .into_any_element(),
        )
    } else {
        let slot_num = row + 1;
        let slot_tip = format!("Alt+{slot_num} · {}", view.tr("hintQuickPaste"));
        Some(
            div()
                .id(SharedString::from(format!("clip-slot-kbd-{row}")))
                .size(px(badge_sz))
                .flex_shrink_0()
                .rounded(px(5.0))
                .bg(pal.bg_elevated)
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .border_b(px(2.0))
                .border_color(if pal.high_contrast {
                    pal.border_strong
                } else {
                    pal.border_subtle
                })
                .flex()
                .items_center()
                .justify_center()
                .font_family(d.mono.clone())
                .text_color(pal.text_secondary)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .tabular_nums()
                .tooltip(move |w, cx| Tooltip::new(slot_tip.clone()).build(w, cx))
                .child(slot_num.to_string())
                .into_any_element(),
        )
    }
}

fn render_pin_grip(
    view: &ClipboardAppView,
    row: usize,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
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
        .child(lucide_svg("grip-vertical", view.sc(13.0)).text_color(pal.text_muted))
        .into_any_element()
}

/// 档位 1：舒适三行卡片 (116px，1:1 复刻 `main:list_pane.slint`)
fn render_comfortable_card_body(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    d: &CardDisplayData,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let show_note_pill = !d.note_trimmed.is_empty() && item.kind == "text";

    h_dir()
        .size_full()
        .gap(spx(4.0))
        .items_center()
        .when(d.rtl, |r| r.flex_row_reverse())
        .when(d.show_grip, |r| r.child(render_pin_grip(view, d.row, pal, cx)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_between()
                .gap(px(4.0))
                // ── Row 1: 编号/复选框 + 类型小标 + 来源应用彩色胶囊 + 富文本/分组/自定义备注胶囊 + 右侧 Q1 / ×N ──
                .child(
                    h_dir()
                        .w_full()
                        .h(px(view.sc(22.0)))
                        .gap(spx(6.0))
                        .items_center()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(spx(5.0))
                                .items_center()
                                .overflow_hidden()
                                .when(d.rtl, |r| r.flex_row_reverse())
                                .children(render_selection_or_slot_badge(view, d, false, pal, cx))
                                .child(
                                    div().flex_shrink_0().child(
                                        lucide_svg(kind_icon_name(&item.kind), view.sc(13.0))
                                            .text_color(if item.pinned {
                                                pal.accent
                                            } else {
                                                pal.text_secondary
                                            }),
                                    ),
                                )
                                // 来源应用彩色胶囊（真实 14x14 应用图标 + 友好名）
                                .when(!d.app_name.is_empty(), |r| {
                                    r.child(
                                        h_dir()
                                            .h(px(view.sc(20.0)))
                                            .px(spx(6.0))
                                            .gap(spx(4.0))
                                            .items_center()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.bg_elevated)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .child(if let Some(icon_h) = d.app_icon.clone() {
                                                img(ImageSource::Render(icon_h))
                                                    .size(px(view.sc(13.5)))
                                                    .flex_shrink_0()
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else {
                                                lucide_svg("app-window", view.sc(12.5))
                                                    .text_color(pal.text_secondary)
                                                    .into_any_element()
                                            })
                                            .child(
                                                div()
                                                    .max_w(spx(110.0))
                                                    .truncate()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_STRONG)
                                                    .text_color(pal.text_primary)
                                                    .child(d.app_name.clone()),
                                            ),
                                    )
                                })
                                // 富文本保留标识
                                .when(item.has_rich_text, |r| {
                                    r.child(
                                        h_dir()
                                            .h(px(view.sc(19.0)))
                                            .px(spx(5.0))
                                            .gap(px(3.0))
                                            .items_center()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.accent_soft)
                                            .child(
                                                lucide_svg("sparkles", view.sc(10.5))
                                                    .text_color(pal.accent),
                                            )
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_STRONG)
                                                    .text_color(pal.accent)
                                                    .child(view.tr("richTextBadge")),
                                            ),
                                    )
                                })
                                // 自定义备注微胶囊 (#464 file-pen-line)
                                .when(show_note_pill, |r| {
                                    r.child(
                                        h_dir()
                                            .max_w(spx(120.0))
                                            .h(px(view.sc(19.0)))
                                            .px(spx(5.0))
                                            .gap(px(3.0))
                                            .items_center()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent)
                                            .child(
                                                lucide_svg("file-pen-line", view.sc(10.5))
                                                    .text_color(pal.accent),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(WEIGHT_STRONG)
                                                    .text_color(pal.accent)
                                                    .child(d.note_trimmed.clone()),
                                            ),
                                    )
                                }),
                        )
                        // 右侧徽标簇（Q1 队列顺位 / ×N 重复计数，悬停操作条出现时自动让位）
                        .when(!d.show_inline_actions, |r| {
                            r.child(
                                h_dir()
                                    .gap(spx(4.0))
                                    .items_center()
                                    .when(!d.queue_badge.is_empty(), |b| {
                                        b.child(
                                            div()
                                                .h(px(view.sc(18.0)))
                                                .px(spx(5.5))
                                                .rounded_full()
                                                .bg(pal.accent)
                                                .text_color(pal.text_on_accent)
                                                .font_family(d.mono.clone())
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(WEIGHT_STRONG)
                                                .tabular_nums()
                                                .flex()
                                                .items_center()
                                                .child(d.queue_badge.clone()),
                                        )
                                    })
                                    .when(!d.copy_count_label.is_empty(), |b| {
                                        b.child(
                                            div()
                                                .h(px(view.sc(18.0)))
                                                .px(spx(5.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.bg_elevated)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .font_family(d.mono.clone())
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(WEIGHT_STRONG)
                                                .tabular_nums()
                                                .text_color(pal.text_secondary)
                                                .flex()
                                                .items_center()
                                                .child(d.copy_count_label.clone()),
                                        )
                                    }),
                            )
                        }),
                )
                // ── Row 2: 预览主体（图片 56×40 缩略图 / 色块 + 等宽 HEX + 原文并排 / 多行折行正文） ──
                .child(if d.is_image {
                    h_dir()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .gap(spx(10.0))
                        .items_center()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .child(
                            div()
                                .w(px(view.sc(56.0)))
                                .h(px(view.sc(40.0)))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .overflow_hidden()
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if let Some(handle) = d.thumb_handle.clone() {
                                    img(ImageSource::Render(handle))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    lucide_svg("image", view.sc(18.0))
                                        .text_color(pal.text_muted)
                                        .into_any_element()
                                }),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(WEIGHT_BODY)
                                        .text_color(pal.text_primary)
                                        .child(if !d.note_trimmed.is_empty() {
                                            d.note_trimmed.clone()
                                        } else if !d.single_line.is_empty() {
                                            d.single_line.clone()
                                        } else {
                                            format!("{} x {}", item.image_width, item.image_height)
                                        }),
                                )
                                .when(item.has_sidecar, |col| {
                                    col.child(
                                        div()
                                            .px(spx(5.0))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.accent_soft)
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_STRONG)
                                            .text_color(pal.accent)
                                            .child(view.tr("editableLayersBadge")),
                                    )
                                }),
                        )
                        .into_any_element()
                } else if d.is_color {
                    let swatch = d.color_swatch.unwrap_or(pal.accent);
                    let show_raw = !d.preview_raw.is_empty()
                        && !d.preview_raw.eq_ignore_ascii_case(&item.color_hex);
                    h_dir()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .gap(spx(10.0))
                        .items_center()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .child(
                            div()
                                .size(px(view.sc(26.0)))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .bg(swatch)
                                .border_1()
                                .border_color(pal.border_strong),
                        )
                        .child(
                            div()
                                .font_family(d.mono.clone())
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(WEIGHT_STRONG)
                                .tabular_nums()
                                .text_color(pal.text_primary)
                                .child(item.color_hex.clone()),
                        )
                        .when(show_raw, |r| {
                            r.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(d.mono.clone())
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(WEIGHT_BODY)
                                    .text_color(pal.text_secondary)
                                    .child(d.single_line.clone()),
                            )
                        })
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .overflow_hidden()
                        .text_size(fpx(TYPE_BODY))
                        .line_height(lh_body_px())
                        .font_weight(WEIGHT_BODY)
                        .text_color(pal.text_primary)
                        .child(d.multiline.clone())
                        .into_any_element()
                })
                // ── Row 3: 底部元信息（尺寸/大小/字符数 + 静态置顶图钉 + 相对时间） ──
                .child(
                    h_dir()
                        .w_full()
                        .h(px(view.sc(18.0)))
                        .gap(spx(6.0))
                        .items_center()
                        .justify_between()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(WEIGHT_BODY)
                                .text_color(pal.text_muted)
                                .tabular_nums()
                                .child(d.size_meta.clone()),
                        )
                        .child(
                            h_dir()
                                .gap(spx(5.0))
                                .items_center()
                                .when(item.pinned && !view.trash.trash_mode, |r| {
                                    r.child(
                                        lucide_svg("pin", view.sc(11.5)).text_color(pal.accent),
                                    )
                                })
                                .child(
                                    div()
                                        .font_family(d.mono.clone())
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(if view.trash.trash_mode {
                                            WEIGHT_STRONG
                                        } else {
                                            WEIGHT_BODY
                                        })
                                        .tabular_nums()
                                        .text_color(if view.trash.trash_mode {
                                            pal.warning
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(d.time_str.clone()),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

/// 档位 2：标准双行卡片 (68px，1:1 复刻 `main:list_pane.slint`)
fn render_standard_card_body(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    d: &CardDisplayData,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let show_color_raw = d.is_color
        && !d.single_line.is_empty()
        && !d.single_line.eq_ignore_ascii_case(&item.color_hex);

    h_dir()
        .size_full()
        .gap(spx(4.0))
        .items_center()
        .when(d.rtl, |r| r.flex_row_reverse())
        .when(d.show_grip, |r| r.child(render_pin_grip(view, d.row, pal, cx)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_center()
                .gap(px(4.0))
                // Row 1: 序号/复选框 + 32x32 缩略图 / 16x16 色块 / 14px 图标 + 单行精炼内容 + Q1 / ×N
                .child(
                    h_dir()
                        .w_full()
                        .h(px(view.sc(30.0)))
                        .gap(spx(6.0))
                        .items_center()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .children(render_selection_or_slot_badge(view, d, false, pal, cx))
                        .child(if d.is_image {
                            div()
                                .size(px(view.sc(30.0)))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .overflow_hidden()
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if let Some(handle) = d.thumb_handle.clone() {
                                    img(ImageSource::Render(handle))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    lucide_svg("image", view.sc(14.0))
                                        .text_color(pal.text_muted)
                                        .into_any_element()
                                })
                                .into_any_element()
                        } else if let Some(swatch) = d.color_swatch {
                            div()
                                .size(px(view.sc(16.0)))
                                .flex_shrink_0()
                                .rounded(px(4.0))
                                .bg(swatch)
                                .border_1()
                                .border_color(pal.border_strong)
                                .into_any_element()
                        } else {
                            div()
                                .flex_shrink_0()
                                .child(
                                    lucide_svg(kind_icon_name(&item.kind), view.sc(14.0))
                                        .text_color(if item.pinned {
                                            pal.accent
                                        } else {
                                            pal.text_secondary
                                        }),
                                )
                                .into_any_element()
                        })
                        .child(if d.is_color {
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(spx(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .font_family(d.mono.clone())
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(WEIGHT_STRONG)
                                        .text_color(pal.text_primary)
                                        .child(item.color_hex.clone()),
                                )
                                .when(show_color_raw, |r| {
                                    r.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(d.mono.clone())
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_BODY)
                                            .text_color(pal.text_secondary)
                                            .child(d.single_line.clone()),
                                    )
                                })
                                .into_any_element()
                        } else {
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(WEIGHT_BODY)
                                .text_color(pal.text_primary)
                                .child(if d.single_line.is_empty() {
                                    item.color_hex.clone()
                                } else {
                                    d.single_line.clone()
                                })
                                .into_any_element()
                        })
                        .when(!d.show_inline_actions, |r| {
                            r.when(!d.queue_badge.is_empty(), |b| {
                                b.child(
                                    div()
                                        .h(px(view.sc(17.0)))
                                        .px(spx(5.0))
                                        .rounded_full()
                                        .bg(pal.accent)
                                        .text_color(pal.text_on_accent)
                                        .font_family(d.mono.clone())
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_STRONG)
                                        .flex()
                                        .items_center()
                                        .child(d.queue_badge.clone()),
                                )
                            })
                            .when(!d.copy_count_label.is_empty(), |b| {
                                b.child(
                                    div()
                                        .h(px(view.sc(17.0)))
                                        .px(spx(5.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.bg_elevated)
                                        .font_family(d.mono.clone())
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_STRONG)
                                        .text_color(pal.text_secondary)
                                        .flex()
                                        .items_center()
                                        .child(d.copy_count_label.clone()),
                                )
                            })
                        }),
                )
                // Row 2: 来源应用图标+名称 + 置顶/备注/分组/富文本 + 右侧元信息与时间
                .child(
                    h_dir()
                        .w_full()
                        .h(px(view.sc(18.0)))
                        .gap(spx(5.0))
                        .items_center()
                        .when(d.rtl, |r| r.flex_row_reverse())
                        .when_some(d.app_icon.clone(), |r, icon_h| {
                            r.child(
                                img(ImageSource::Render(icon_h))
                                    .size(px(view.sc(12.5)))
                                    .flex_shrink_0()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .when(!d.app_name.is_empty(), |r| {
                            r.child(
                                div()
                                    .max_w(spx(104.0))
                                    .truncate()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(WEIGHT_BODY)
                                    .text_color(pal.text_secondary)
                                    .child(d.app_name.clone()),
                            )
                        })
                        .when(item.pinned && !view.trash.trash_mode, |r| {
                            r.child(lucide_svg("pin", view.sc(11.0)).text_color(pal.accent))
                        })
                        .when(!d.note_trimmed.is_empty() && item.kind == "text", |r| {
                            r.child(
                                h_dir()
                                    .max_w(spx(90.0))
                                    .px(spx(4.0))
                                    .gap(px(2.0))
                                    .items_center()
                                    .rounded(px(R_CHIP))
                                    .bg(pal.accent_soft)
                                    .child(
                                        lucide_svg("file-pen-line", view.sc(9.5))
                                            .text_color(pal.accent),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_BODY)
                                            .text_color(pal.accent)
                                            .child(d.note_trimmed.clone()),
                                    ),
                            )
                        })
                        .when(item.has_rich_text, |r| {
                            r.child(
                                div()
                                    .px(spx(4.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.accent_soft)
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(WEIGHT_BODY)
                                    .text_color(pal.accent)
                                    .child(view.tr("richTextBadge")),
                            )
                        })
                        .when(d.is_image && item.has_sidecar, |r| {
                            r.child(
                                h_dir()
                                    .px(spx(4.5))
                                    .gap(px(2.5))
                                    .items_center()
                                    .rounded(px(R_CHIP))
                                    .bg(pal.accent_soft)
                                    .child(
                                        lucide_svg("layers", view.sc(9.5)).text_color(pal.accent),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_STRONG)
                                            .text_color(pal.accent)
                                            .child(view.tr("editableLayersBadge")),
                                    ),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .font_family(d.mono.clone())
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(WEIGHT_BODY)
                                .tabular_nums()
                                .text_color(pal.text_muted)
                                .child(format!("{} · {}", d.size_meta, d.time_str)),
                        ),
                ),
        )
        .into_any_element()
}

/// 档位 3：紧凑单行卡片 (34px，超高密度一屏速览)
fn render_compact_card_body(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    d: &CardDisplayData,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    h_dir()
        .size_full()
        .gap(spx(6.0))
        .items_center()
        .when(d.rtl, |r| r.flex_row_reverse())
        .when(d.show_grip, |r| r.child(render_pin_grip(view, d.row, pal, cx)))
        .children(render_selection_or_slot_badge(view, d, true, pal, cx))
        .child(if let Some(handle) = d.thumb_handle.clone() {
            div()
                .w(px(view.sc(24.0)))
                .h(px(view.sc(20.0)))
                .flex_shrink_0()
                .rounded(px(4.0))
                .overflow_hidden()
                .bg(pal.bg_elevated)
                .child(
                    img(ImageSource::Render(handle))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else if let Some(swatch) = d.color_swatch {
            div()
                .size(px(view.sc(14.0)))
                .flex_shrink_0()
                .rounded(px(3.0))
                .bg(swatch)
                .border_1()
                .border_color(pal.border_strong)
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .child(
                    lucide_svg(kind_icon_name(&item.kind), view.sc(13.0)).text_color(
                        if item.pinned {
                            pal.accent
                        } else {
                            pal.text_secondary
                        },
                    ),
                )
                .into_any_element()
        })
        .when(item.pinned && !view.trash.trash_mode, |r| {
            r.child(
                div()
                    .flex_shrink_0()
                    .child(lucide_svg("pin", view.sc(11.0)).text_color(pal.accent)),
            )
        })
        .when(d.is_image && item.has_sidecar, |r| {
            let layers_tip = view.tr("editableLayersBadge");
            r.child(
                div()
                    .id(SharedString::from(format!("clip-compact-sidecar-{}", d.row)))
                    .flex_shrink_0()
                    .tooltip(move |w, cx| Tooltip::new(layers_tip.clone()).build(w, cx))
                    .child(lucide_svg("layers", view.sc(11.5)).text_color(pal.accent)),
            )
        })
        .when(!d.queue_badge.is_empty(), |r| {
            r.child(
                div()
                    .px(spx(4.0))
                    .rounded(px(R_CHIP))
                    .bg(pal.accent)
                    .text_color(pal.text_on_accent)
                    .font_family(d.mono.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_STRONG)
                    .child(d.queue_badge.clone()),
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
                .child(if d.is_color || d.single_line.is_empty() {
                    item.color_hex.clone()
                } else {
                    d.single_line.clone()
                }),
        )
        .when(!d.copy_count_label.is_empty() && !d.show_inline_actions, |r| {
            r.child(
                div()
                    .font_family(d.mono.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_STRONG)
                    .text_color(pal.text_secondary)
                    .child(d.copy_count_label.clone()),
            )
        })
        .when(!d.show_inline_actions, |r| {
            r.child(
                div()
                    .font_family(d.mono.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_BODY)
                    .text_color(pal.text_muted)
                    .tabular_nums()
                    .child(d.time_str.clone()),
            )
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
    let multi_select_active = view.multi_select_mode || !view.selection.selected_ids.is_empty();
    // 1:1 对齐 main:list_pane.slint:163：非多选态下，当前选中行或悬停行均展示快捷操作条
    let show_inline_actions = !multi_select_active
        && (is_active || is_hovered)
        && !view.scroll_freeze.is_scrolling
        && !view.dragging_card
        && view.pin_order.drag_source_row.is_none();
    let is_compact = density == "compact";
    let is_comfortable = density == "comfortable";
    let is_pinnable = is_item_screen_pinnable(item);
    let is_image = item.kind == "image";
    let is_color = item.kind == "color";
    let item_id = item.id;
    let anchor_y_dip = (view.compute_top_chrome_height_px() as f64
        + (row as f64) * (rh as f64)
        - view.list_scroll_y
        + (rh as f64) * 0.5)
        .max(16.0) as f32;

    // 1:1 复刻 main:list_pane.slint:174-206 同心圆角包边质感：
    // 外层壳在激活/勾选态呈主题色弯曲包边（左侧 3~4px，RTL 镜像），内层洁净卡面零尖角微染
    let outer_radius = if is_compact {
        R_CONTROL
    } else if is_comfortable {
        R_CARD + 2.0
    } else {
        R_CARD
    };
    let lead_inset = if is_active {
        if is_compact {
            3.0
        } else if is_comfortable {
            4.0
        } else {
            3.5
        }
    } else if is_selected {
        if is_compact {
            2.5
        } else if is_comfortable {
            3.5
        } else {
            3.0
        }
    } else {
        1.0
    };
    let outer_rim_bg = if is_active {
        pal.card_active_rim
    } else if is_selected {
        pal.card_checked_rim
    } else if is_hovered {
        pal.border_strong
    } else {
        pal.border_subtle
    };
    let card_bg = if is_active && is_selected {
        pal.card_active_checked_bg
    } else if is_selected {
        pal.card_selected_bg
    } else if is_active {
        pal.card_active_bg
    } else if is_hovered {
        pal.card_hover_bg
    } else {
        pal.card_bg
    };

    let preview_raw = format_item_display_preview(item);
    let single_line = collapse_preview_single_line(&preview_raw, 108);
    let multiline = format_multiline_card_preview(&preview_raw, 180);
    let app_name = view.app_display_name(&item.source_app);
    let app_icon = view.image_handles.get_cached_app_icon(&item.source_app);
    let queue_badge = view.queue_badge_for_item(item.id);
    let copy_count_label = if item.copy_count > 1 {
        format!("×{}", item.copy_count)
    } else {
        String::new()
    };
    let note_trimmed = item.note.trim().to_string();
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
            "{}×{} · {}",
            item.image_width,
            item.image_height,
            format_bytes_compact(item.byte_size)
        )
    } else if item.kind == "files" {
        view.tr_fmt(
            "filesCountBadge",
            &[("count", &item.line_count.max(1).to_string())],
        )
    } else if item.char_count > 0 {
        format!("{} {}", item.char_count, view.tr("charsUnit"))
    } else {
        format_bytes_compact(item.byte_size)
    };

    let thumb_handle = if is_image && !item.image_file.is_empty() {
        let key = ImageCacheKey {
            file_name: item.image_file.clone(),
            max_w: thumb_w_px.clamp(32, 320),
            max_h: thumb_h_px.clamp(24, 240),
        };
        view.image_handles.get_cached_thumb(&key)
    } else {
        None
    };

    let color_swatch = if is_color {
        parse_color_formats(&item.color_hex).map(|c| {
            let hex_val = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
            super::hex_to_hsla(hex_val, (c.a as f32) / 255.0)
        })
    } else {
        None
    };

    // 1:1 对齐 main:list_pane.slint:274：仅在显式多选态或已有勾选时切换为多选圆环，常规态常驻 1..9 快捷键编号
    let show_multi_circle = !view.trash.trash_mode && multi_select_active;
    let show_quick_slot = !view.trash.trash_mode && row < 9 && !show_multi_circle;
    let show_grip = can_reorder && item.pinned;
    let act_btn_sz = view.sc(if is_compact { 22.0 } else { 24.0 });

    let tip_copy = view.tr("actionCopyOnly");
    let tip_pin_screen = view.tr("actionPinToScreen");
    let tip_reannotate = view.tr("reannotateImageBtn");
    let tip_pin = view.tr(if item.pinned {
        "actionUnpin"
    } else {
        "actionPin"
    });
    let tip_delete = view.tr("actionDelete");
    let tip_restore = view.tr("trashRestoreBtn");
    let tip_purge = view.tr("trashPurgeBtn");

    let display = CardDisplayData {
        row,
        rtl,
        is_selected,
        sel_order,
        show_inline_actions,
        show_multi_circle,
        show_quick_slot,
        show_grip,
        is_image,
        is_color,
        preview_raw,
        single_line,
        multiline,
        app_name,
        app_icon,
        queue_badge,
        copy_count_label,
        note_trimmed,
        time_str,
        size_meta,
        thumb_handle,
        color_swatch,
        mono: cached_mono_font_family(),
    };

    let card_inner = if is_comfortable {
        render_comfortable_card_body(view, item, &display, pal, cx)
    } else if is_compact {
        render_compact_card_body(view, item, &display, pal, cx)
    } else {
        render_standard_card_body(view, item, &display, pal, cx)
    };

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
            // 外层同心圆角包边壳（选中/勾选态左侧 3~4px 顺滑弯曲指示带，RTL 自动镜像至右侧）
            div()
                .id(SharedString::from(format!("clip-card-{row}")))
                .relative()
                .size_full()
                .py(px(1.0))
                .when(!rtl, |el| el.pl(px(lead_inset)).pr(px(1.0)))
                .when(rtl, |el| el.pr(px(lead_inset)).pl(px(1.0)))
                .rounded(px(outer_radius))
                .bg(outer_rim_bg)
                .cursor_pointer()
                .overflow_hidden()
                .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                    this.on_card_hover_changed(row, *hovered, anchor_y_dip, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, win, cx| {
                        let ctrl = ev.modifiers.control || super::win32_bridge::last_pointer_had_ctrl();
                        let shift = ev.modifiers.shift || super::win32_bridge::last_pointer_had_shift();
                        this.handle_card_left_mouse_down(
                            row,
                            ctrl,
                            shift,
                            ev.click_count,
                            win,
                            cx,
                        );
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
                .on_click(cx.listener(move |this, ev: &ClickEvent, win, cx| {
                    let ctrl = ev.modifiers().control || super::win32_bridge::last_pointer_had_ctrl();
                    let shift = ev.modifiers().shift || super::win32_bridge::last_pointer_had_shift();
                    this.handle_card_click(
                        row,
                        ctrl,
                        shift,
                        win,
                        cx,
                    );
                }))
                // 内层同心圆角洁净卡面
                .child(
                    div()
                        .relative()
                        .size_full()
                        .px(spx(if is_compact { 8.0 } else { 10.0 }))
                        .py(px(if is_compact {
                            2.0
                        } else if is_comfortable {
                            6.0
                        } else {
                            4.0
                        }))
                        .rounded(px((outer_radius - 1.0).max(2.0)))
                        .bg(card_bg)
                        .overflow_hidden()
                        .child(card_inner),
                )
                // #543 行内悬浮操作条：固定顺序 copy -> pinItem -> reannotate("pencil") -> pin | delete（全 16 语种 Tooltip）
                .when(show_inline_actions, |card| {
                    let bar = h_dir()
                        .id(SharedString::from(format!("clip-inline-bar-{row}")))
                        .absolute()
                        .top(px(if is_compact { 3.0 } else { 6.0 }))
                        .when(!rtl, |b| b.right(spx(8.0)))
                        .when(rtl, |b| b.left(spx(8.0)))
                        .px(spx(4.0))
                        .py(px(2.0))
                        .gap(px(2.0))
                        .items_center()
                        .rounded(px(R_CONTROL))
                        .bg(pal.overlay_bg)
                        .border_1()
                        .border_color(pal.border_strong)
                        .shadow(floating_shadows(pal.dark))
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
                                .tooltip(move |w, cx| Tooltip::new(tip_restore.clone()).build(w, cx))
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
                                .tooltip(move |w, cx| Tooltip::new(tip_purge.clone()).build(w, cx))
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
                                .tooltip(move |w, cx| Tooltip::new(tip_copy.clone()).build(w, cx))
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
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_pin_screen.clone()).build(w, cx)
                                    })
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
                            // #464 重新标注入口：严格使用 "pencil"（全三档密度均可一键触发）
                            .when(is_image, |b| {
                                b.child(
                                    inline_action_btn(
                                        format!("clip-act-reannotate-{row}"),
                                        "pencil",
                                        item.has_sidecar,
                                        false,
                                        pal,
                                        act_btn_sz,
                                    )
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_reannotate.clone()).build(w, cx)
                                    })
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
                                .tooltip(move |w, cx| Tooltip::new(tip_pin.clone()).build(w, cx))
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
                                .tooltip(move |w, cx| Tooltip::new(tip_delete.clone()).build(w, cx))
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

/// 分页在途轻骨架占位卡（2ms 内由 SQLite WAL 按需分页无感替换，保障 100 万行高速拖动零空白闪烁）
fn render_skeleton_card_row(row: usize, row_h: f32, pal: ClipPalette) -> AnyElement {
    let inner_h = (row_h - 6.0).max(24.0);
    div()
        .id(SharedString::from(format!("clip-skel-row-{row}")))
        .w_full()
        .h(px(row_h))
        .px(spx(8.0))
        .py(px(3.0))
        .child(
            div()
                .w_full()
                .h(px(inner_h))
                .rounded(px(R_CARD))
                .bg(pal.card_bg)
                .border_1()
                .border_color(pal.border_subtle)
                .px(spx(10.0))
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(140.0))
                        .h(px(10.0))
                        .rounded(px(5.0))
                        .bg(pal.bg_elevated),
                ),
        )
        .into_any_element()
}

/// 独立 14px 三态自绘微晶滚槽（静止 5px / 悬停 7px / 拖拽 8px，滑块内抓取 0 跳变，点击轨道瞬跳，f64 支持 100 万+ 行）
fn render_custom_scrollbar(
    view: &ClipboardAppView,
    max_scroll: f64,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let track_h = (view.list_viewport_h - 4.0).max(40.0) as f64;
    let total_h = ((view.total_rows() as f64) * (view.row_height_px() as f64)).max(track_h);
    let thumb_h_f64 = (((view.list_viewport_h as f64) / total_h) * track_h).clamp(36.0, track_h);
    let max_thumb_travel = (track_h - thumb_h_f64).max(1.0);
    let ratio = (view.list_scroll_y / max_scroll.max(1.0)).clamp(0.0, 1.0);
    let thumb_top = (ratio * max_thumb_travel) as f32;
    let thumb_h = thumb_h_f64 as f32;
    let bar_w = if view.scrollbar_dragging {
        8.0
    } else if view.scrollbar_hovered {
        7.0
    } else {
        5.0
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
                let top_origin = this.compute_top_chrome_height_px() + 2.0;
                let local_y = my - top_origin;
                this.scrollbar_track_top = top_origin;
                this.scrollbar_dragging = true;
                if local_y >= thumb_top && local_y <= thumb_top + thumb_h {
                    // 命中滑块内部：精确锁定抓取点，拖拽 0 跳变
                    this.scrollbar_grab_in_thumb = local_y - thumb_top;
                } else {
                    // 命中轨道空白：滑块中心瞬跳到鼠标处并顺势跟手拖
                    this.scrollbar_grab_in_thumb = thumb_h * 0.5;
                    let next_top = ((local_y - thumb_h * 0.5) as f64).clamp(0.0, max_thumb_travel);
                    let next_ratio = (next_top / max_thumb_travel).clamp(0.0, 1.0);
                    this.list_scroll_y = next_ratio * this.max_list_scroll_y();
                    this.ensure_viewport_pages_loaded();
                    this.prefetch_visible_thumbs();
                }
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
