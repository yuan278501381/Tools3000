// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/header_bars_secondary.rs — 剪贴板次级横幅与底栏（从 header_bars.rs 拆分保 <= 2200L）
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::json;
use t3k_clipboard_ui_core::selection::apply_select_all;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{fpx, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, WEIGHT_BODY, WEIGHT_STRONG};
use crate::ui_primitives::R_CHIP;

use super::super::role_host::emit_clipboard_action;
use super::super::{win32_bridge, ClipPalette, ClipboardAppView, MERGE_SEPARATORS};
use super::header_icon_btn;

/// 回收站顶部横幅
pub fn render_trash_banner(
    view: &ClipboardAppView,
    pal: ClipPalette,
    summary: &str,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let empty_btn_label = if view.trash.empty_confirm_armed {
        view.tr("trashConfirmEmptyBtn")
    } else {
        view.tr("trashEmptyBtn")
    };
    let tip_exit = view.tr("trashExitTooltip");

    h_dir()
        .w_full()
        .h(px(view.sc(38.0)))
        .px(spx(10.0))
        .gap(spx(8.0))
        .items_center()
        .bg(pal.warning_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(div().child(lucide_svg("trash-2", view.sc(14.0)).text_color(pal.warning)))
        .child(
            div()
                .text_size(fpx(TYPE_BODY))
                .font_weight(WEIGHT_STRONG)
                .text_color(pal.text_primary)
                .child(view.tr("trashTitle")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .text_color(pal.text_secondary)
                .child(summary.to_string()),
        )
        .when(view.trash.trash_count > 0, |row| {
            row.child(
                div()
                    .id("clip-trash-restore-all")
                    .h(px(view.sc(24.0)))
                    .px(spx(8.0))
                    .rounded(px(R_CHIP))
                    .bg(pal.bg_surface)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .text_color(pal.text_primary)
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_STRONG)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        emit_clipboard_action("restoreAllTrash", json!({}));
                        let msg = this.tr_fmt(
                            "trashRestoredToast",
                            &[("count", &this.trash.trash_count.to_string())],
                        );
                        this.show_toast(msg, cx);
                    }))
                    .child(view.tr("trashRestoreAllBtn")),
            )
            .child(
                div()
                    .id("clip-trash-empty")
                    .h(px(view.sc(24.0)))
                    .px(spx(8.0))
                    .rounded(px(R_CHIP))
                    .bg(if view.trash.empty_confirm_armed {
                        pal.danger
                    } else {
                        pal.danger_soft
                    })
                    .text_color(if view.trash.empty_confirm_armed {
                        pal.text_on_accent
                    } else {
                        pal.danger
                    })
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_STRONG)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.click_empty_trash(cx);
                    }))
                    .child(empty_btn_label),
            )
        })
        .child(
            header_icon_btn("clip-trash-exit", "x", false, false, pal, view.sc(24.0))
                .tooltip(move |w, cx| Tooltip::new(tip_exit.clone()).build(w, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_trash_mode(cx);
                })),
        )
}

/// 多选批量操作条（含「全选」、本地化分隔符、修正全部 i18n Key）
pub fn render_batch_selection_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let count = view.selection.selected_ids.len();
    let count_lbl = view.tr_fmt("selectedCount", &[("count", &count.to_string())]);
    let sep_lbl = view.tr(match view.merge_sep_index % MERGE_SEPARATORS.len() {
        1 => "sepBlankLine",
        2 => "sepSpace",
        _ => "sepNewline",
    });
    let delete_lbl = view.tr_fmt("batchDelete", &[("count", &count.to_string())]);
    let tip_clear_sel = view.tr("clearSelection");
    let tip_sep = format!("{} · {}", view.tr("batchMergePaste"), sep_lbl);

    h_dir()
        .w_full()
        .min_h(px(view.sc(38.0)))
        .px(spx(10.0))
        .py(spx(4.0))
        .gap(spx(6.0))
        .items_center()
        .flex_wrap()
        .bg(pal.accent_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .text_color(pal.accent)
                .tabular_nums()
                .child(count_lbl),
        )
        // 全选按钮
        .child(
            div()
                .id("clip-batch-select-all")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .rounded(px(R_CHIP))
                .bg(pal.bg_surface)
                .border_1()
                .border_color(pal.border_subtle)
                .text_color(pal.text_primary)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(pal.card_hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    let ordered = this.viewport.collect_loaded_ids_in_range(
                        0,
                        this.total_rows().saturating_sub(1),
                        t3k_clipboard_ui_core::viewport_cache::CLIPBOARD_SAFE_SELECT_ALL_CAP,
                    );
                    this.selection = apply_select_all(&this.selection, &ordered);
                    if !this.selection.selected_ids.is_empty() {
                        this.multi_select_mode = true;
                    }
                    cx.notify();
                }))
                .child(view.tr("selectAll")),
        )
        .child(
            div()
                .id("clip-batch-merge")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .rounded(px(R_CHIP))
                .bg(pal.accent)
                .text_color(pal.text_on_accent)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.batch_merge_paste(cx);
                }))
                .child(view.tr("batchMergePaste")),
        )
        // 本地化合并分隔符按钮（不再展示原始 "\\n" 字面量）
        .child(
            div()
                .id("clip-batch-sep")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .rounded(px(R_CHIP))
                .bg(pal.bg_surface)
                .border_1()
                .border_color(pal.border_subtle)
                .text_color(pal.text_secondary)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.text_primary))
                .tooltip(move |w, cx| Tooltip::new(tip_sep.clone()).build(w, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.merge_sep_index = (this.merge_sep_index + 1) % MERGE_SEPARATORS.len();
                    cx.notify();
                }))
                .child(sep_lbl),
        )
        .child(
            div()
                .id("clip-batch-queue")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .rounded(px(R_CHIP))
                .bg(pal.bg_surface)
                .border_1()
                .border_color(pal.border_subtle)
                .text_color(pal.text_primary)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(pal.card_hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    emit_clipboard_action(
                        "queueEnqueueIds",
                        json!({
                            "ids": this.selection.selected_ids,
                            "append": false,
                            "hideAfter": !this.pinned,
                        }),
                    );
                    this.selection.selected_ids.clear();
                    this.multi_select_mode = false;
                    cx.notify();
                }))
                .child(view.tr("batchPasteQueue")),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("clip-batch-delete")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .rounded(px(R_CHIP))
                .bg(pal.danger_soft)
                .text_color(pal.danger)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.batch_delete_selected(cx);
                }))
                .child(delete_lbl),
        )
        .child(
            header_icon_btn("clip-batch-cancel", "x", false, false, pal, view.sc(22.0))
                .tooltip(move |w, cx| Tooltip::new(tip_clear_sel.clone()).build(w, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.selection.selected_ids.clear();
                    this.multi_select_mode = false;
                    cx.notify();
                })),
        )
}

/// 底栏（还原 `main:clipboard.slint` 全 6 组快捷键提示 + 右侧持久保留徽章 + 空白区拖窗；
/// 基于通用层 `ContainerMetrics` 按等效逻辑宽动态分级显示，杜绝临界宽度半字截断）
pub fn render_footer_hints(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let metrics = crate::responsive_primitives::ContainerMetrics::from_logical(
        view.window_width,
        view.effective_ui_scale,
    );
    let wide = metrics.effective_width >= 660.0;
    let show_plain_hint = metrics.is_at_least(crate::responsive_primitives::ContainerSizeClass::Medium);
    let show_drag_hint = metrics.effective_width >= 680.0;
    let show_multi_hint = metrics.is_at_least(crate::responsive_primitives::ContainerSizeClass::Wide);
    let footer_h = view.compute_footer_height_px();
    let mono = cached_mono_font_family();

    let mut hints: Vec<(String, String)> = vec![
        ("Alt+1..9".to_string(), view.tr("hintQuickPaste")),
        ("Enter".to_string(), view.tr("hintPaste")),
    ];
    if show_plain_hint {
        hints.push(("Shift+Enter".to_string(), view.tr("hintPlainText")));
    }
    if show_multi_hint {
        hints.push(("Ctrl/Shift+Click".to_string(), view.tr("hintMultiSelect")));
    }
    if show_drag_hint {
        hints.push((view.tr("hintDragKey"), view.tr("hintDragPaste")));
    }
    hints.push(("Esc".to_string(), view.tr("hintClose")));

    let persisted = view.tr("persistedBadge");
    let keycap_h = view.sc(19.0);
    let render_single_keycap = |tok: &str, mono: &gpui_kit::SharedString| {
        div()
            .h(px(keycap_h))
            .px(spx(5.5))
            .rounded(px(5.0))
            .bg(pal.card_bg)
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
            .font_family(mono.clone())
            .text_size(fpx(TYPE_CAPTION))
            .font_weight(WEIGHT_STRONG)
            .tabular_nums()
            .text_color(pal.text_primary)
            .child(tok.to_string())
    };
    let build_hint_pairs = |items: Vec<(String, String)>| {
        let split_multi_caps = metrics.effective_width >= 820.0;
        h_dir()
            .gap(spx(if wide { 8.0 } else { 6.0 }))
            .items_center()
            .overflow_hidden()
            .children(items.into_iter().map(|(k, desc)| {
                let split_combo = split_multi_caps && k.contains('+') && !k.contains('/');
                let key_el = if split_combo {
                    let parts: Vec<&str> = k.split('+').filter(|s| !s.is_empty()).collect();
                    let mut row = h_dir().gap(px(2.0)).items_center();
                    for (i, part) in parts.into_iter().enumerate() {
                        if i > 0 {
                            row = row.child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(WEIGHT_BODY)
                                    .text_color(pal.text_muted)
                                    .child("+"),
                            );
                        }
                        row = row.child(render_single_keycap(part, &mono));
                    }
                    row
                } else {
                    h_dir().items_center().child(render_single_keycap(&k, &mono))
                };
                h_dir()
                    .gap(spx(4.5))
                    .items_center()
                    .child(key_el)
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(WEIGHT_BODY)
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(desc),
                    )
            }))
    };

    let base = div()
        .id("clip-footer-bar")
        .w_full()
        .h(px(footer_h))
        .px(spx(12.0))
        .bg(pal.bg_surface)
        .border_t_1()
        .border_color(pal.border_subtle)
        .overflow_hidden()
        .cursor_grab()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _w, _cx| {
                if ev.click_count >= 2 && !this.bounds_locked {
                    emit_clipboard_action("toggleMaximize", json!({}));
                } else if !this.bounds_locked {
                    win32_bridge::begin_window_drag_move(win32_bridge::active_hwnd());
                }
            }),
        );

    if wide {
        base.flex()
            .items_center()
            .justify_between()
            .gap(spx(10.0))
            .child(div().flex_1().min_w_0().child(build_hint_pairs(hints)))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_BODY)
                    .text_color(pal.text_muted)
                    .child(persisted),
            )
    } else {
        base.flex()
            .flex_col()
            .justify_center()
            .gap(px(2.0))
            .child(build_hint_pairs(hints))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_BODY)
                    .text_color(pal.text_muted)
                    .truncate()
                    .child(persisted),
            )
    }
}
