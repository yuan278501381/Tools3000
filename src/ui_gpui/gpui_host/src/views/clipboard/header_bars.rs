// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/header_bars.rs — 剪贴板顶栏 / 6 分类过滤栏 / #450 密度微引导 /
//                                  分组栏 / 回收站横幅 / 粘贴队列条 / 批量栏 / 底栏
//
// 严格遵守：
//   - 全部输入框走 `ui_primitives::t3k_input_bare`（0 裸 `Input::new(`）；
//   - 全部文字字号走 `fpx(TYPE_*)`，字重 >= `WEIGHT_BODY`（0 `FontWeight::NORMAL`）；
//   - 0 原生 Unicode Emoji，100% Lucide 矢量图标；
//   - 严守 Rule-C2（绝不无保护组合 `.flex_shrink_0()` + `.whitespace_nowrap()`）。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Instant;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _,
};
use serde_json::json;
use t3k_clipboard_ui_core::protocol::should_show_group_bar;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::typography::{fpx, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, WEIGHT_BODY, WEIGHT_STRONG};
use crate::ui_primitives::{t3k_input_bare, R_CHIP, R_CONTROL};

use super::role_host::emit_clipboard_action;
use super::{win32_bridge, ClipPalette, ClipboardAppView, MERGE_SEPARATORS};

fn header_icon_btn(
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
    let bg = if danger {
        pal.danger_soft
    } else if active {
        pal.accent_soft
    } else {
        gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
    };
    div()
        .id(id.into())
        .size(px(size_px))
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| {
            s.bg(if danger {
                pal.danger_soft
            } else {
                pal.card_hover_bg
            })
            .text_color(if danger { pal.danger } else { pal.text_primary })
        })
        .child(lucide_svg(icon, (size_px * 0.56).round()).text_color(fg))
}

/// 48px 顶栏：拖拽区 + 搜索框 + 队列/多选/密度/清空/回收站/预览/简洁/固定/置顶/最大化/关闭
pub fn render_top_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    trash_badge: &str,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let bar_h = view.sc(48.0);
    let btn_sz = view.sc(28.0);
    let density = view.effective_density();
    let density_icon = match density {
        "compact" => "rows-4",
        "standard" => "rows-3",
        _ => "rows-2",
    };
    let show_preview = view.show_preview_pane_effective();
    let has_clearable = !view.trash.trash_mode && view.total_count > view.pinned_count;

    let tip_queue = view.tr(if view.queue_state.recording { "queueStopRecordTip" } else { "queueBtn" });
    let tip_multi = view.tr("multiSelectTip");
    let tip_density = view.tr("tooltipListDensity");
    let tip_clear = view.tr("clearHistoryBtn");
    let tip_trash = view.tr(if view.trash.trash_mode { "trashExitTooltip" } else { "trashTooltip" });
    let tip_preview = view.tr(if show_preview { "tipHidePreviewPane" } else { "tipShowPreviewPane" });
    let tip_minimal = view.tr(if view.settings.minimal_mode { "tipDisableMinimalMode" } else { "tipEnableMinimalMode" });
    let tip_fixed = view.tr(if view.fixed_locked { "unpinWindow" } else { "pinWindow" });
    let tip_pin = view.tr(if view.pinned { "unpinWindow" } else { "pinWindow" });
    let tip_max = view.tr("maximizeWindow");
    let tip_close = view.tr("closeWindow");

    h_dir()
        .w_full()
        .h(px(bar_h))
        .px(spx(10.0))
        .gap(spx(6.0))
        .items_center()
        .bg(pal.bg_surface)
        .border_b_1()
        .border_color(pal.border_subtle)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _w, _cx| {
                if ev.click_count >= 2 && !this.bounds_locked {
                    emit_clipboard_action("toggleMaximize", json!({}));
                } else if !this.bounds_locked {
                    win32_bridge::begin_window_drag_move(win32_bridge::active_hwnd());
                }
            }),
        )
        // 搜索框容器
        .child(
            h_dir()
                .id("clip-search-box")
                .flex_1()
                .min_w(spx(120.0))
                .h(px(view.sc(34.0)))
                .px(spx(10.0))
                .gap(spx(7.0))
                .items_center()
                .rounded(px(R_CONTROL))
                .bg(pal.bg_elevated)
                .border_1()
                .border_color(pal.border_strong)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_shrink_0()
                        .child(lucide_svg("search", view.sc(14.5)).text_color(pal.text_muted)),
                )
                .child(div().flex_1().min_w_0().h_full().child(t3k_input_bare(&view.search_input)))
                .when(!view.search_query.is_empty(), |row| {
                    row.child(
                        div()
                            .id("clip-search-clear")
                            .size(px(view.sc(18.0)))
                            .rounded(px(R_CHIP))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(pal.text_muted)
                            .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.text_primary))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.clear_search_query(win, cx);
                            }))
                            .child(lucide_svg("x", view.sc(12.0)).text_color(pal.text_muted)),
                    )
                }),
        )
        // 工具栏主动作簇
        .child(
            h_dir()
                .gap(spx(3.0))
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // 队列录制开关
                .when(!view.trash.trash_mode, |row| {
                    row.child(
                        header_icon_btn(
                            "clip-btn-queue",
                            if view.queue_state.recording { "square-stop" } else { "list-ordered" },
                            view.queue_state.active || view.queue_state.recording,
                            view.queue_state.recording,
                            pal,
                            btn_sz,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_queue.clone()).build(w, cx))
                        .on_click(cx.listener(|_, _, _, _| {
                            emit_clipboard_action(
                                "queueToggleRecord",
                                json!({ "hideAfter": false }),
                            );
                        })),
                    )
                    // 批量多选模式
                    .child(
                        header_icon_btn(
                            "clip-btn-multiselect",
                            "list-checks",
                            view.multi_select_mode || !view.selection.selected_ids.is_empty(),
                            false,
                            pal,
                            btn_sz,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_multi.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.multi_select_mode = !this.multi_select_mode;
                            if !this.multi_select_mode {
                                this.selection.selected_ids.clear();
                            }
                            cx.notify();
                        })),
                    )
                    // 三档列表密度轮切
                    .child(
                        header_icon_btn("clip-btn-density", density_icon, false, false, pal, btn_sz)
                            .tooltip(move |w, cx| Tooltip::new(tip_density.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cycle_list_density(cx);
                            })),
                    )
                })
                // 清空历史二段确认
                .when(has_clearable, |row| {
                    if view.clear_history_confirm {
                        let confirm_lbl = view.tr("confirmClearHistoryBtn");
                        row.child(
                            div()
                                .id("clip-btn-clear-confirm")
                                .h(px(btn_sz))
                                .px(spx(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.danger)
                                .text_color(pal.text_on_accent)
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(WEIGHT_STRONG)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.click_clear_history(cx);
                                }))
                                .child(confirm_lbl),
                        )
                    } else {
                        row.child(
                            header_icon_btn("clip-btn-clear", "trash-2", false, false, pal, btn_sz)
                                .tooltip(move |w, cx| Tooltip::new(tip_clear.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.click_clear_history(cx);
                                })),
                        )
                    }
                })
                // 回收站入口 + 角标
                .when(view.trash.retention_days > 0, |row| {
                    let badge = trash_badge.to_string();
                    let trash_fg = if view.trash.trash_mode {
                        pal.accent
                    } else {
                        pal.text_secondary
                    };
                    row.child(
                        div()
                            .id("clip-btn-trash")
                            .h(px(btn_sz))
                            .px(spx(if badge.is_empty() { 6.0 } else { 7.0 }))
                            .gap(spx(3.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if view.trash.trash_mode {
                                pal.accent_soft
                            } else {
                                gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                            })
                            .text_color(trash_fg)
                            .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.text_primary))
                            .tooltip(move |w, cx| Tooltip::new(tip_trash.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_trash_mode(cx);
                            }))
                            .child(
                                lucide_svg(
                                    if view.trash.trash_mode { "rotate-ccw" } else { "trash-2" },
                                    view.sc(14.5),
                                )
                                .text_color(trash_fg),
                            )
                            .when(!badge.is_empty(), |b| {
                                b.child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_STRONG)
                                        .tabular_nums()
                                        .child(badge),
                                )
                            }),
                    )
                })
                // 预览分栏开关
                .child(
                    header_icon_btn(
                        "clip-btn-preview-toggle",
                        if show_preview { "panel-right-close" } else { "panel-right" },
                        show_preview,
                        false,
                        pal,
                        btn_sz,
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_preview.clone()).build(w, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_preview_pane(cx);
                    })),
                )
                // 简洁模式开关
                .child(
                    header_icon_btn(
                        "clip-btn-minimal",
                        "layout-list",
                        view.settings.minimal_mode,
                        false,
                        pal,
                        btn_sz,
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_minimal.clone()).build(w, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_minimal_mode(cx);
                    })),
                )
                // 分隔竖线
                .child(div().w(px(1.0)).h(px(view.sc(14.0))).mx(spx(2.0)).bg(pal.border_strong))
                // 固定落位切换
                .child(
                    header_icon_btn(
                        "clip-btn-fixed",
                        "locate-fixed",
                        view.fixed_locked,
                        false,
                        pal,
                        btn_sz,
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_fixed.clone()).build(w, cx))
                    .on_click(cx.listener(|_, _, _, _| {
                        emit_clipboard_action("toggleFixedPlacement", json!({}));
                    })),
                )
                // 窗口置顶
                .child(
                    header_icon_btn(
                        "clip-btn-win-pin",
                        if view.pinned { "pin" } else { "pin-off" },
                        view.pinned,
                        false,
                        pal,
                        btn_sz,
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_pin.clone()).build(w, cx))
                    .on_click(cx.listener(|this, _, _, _| {
                        emit_clipboard_action("setWindowPinned", json!({ "pinned": !this.pinned }));
                    })),
                )
                // 最大化 / 还原
                .when(!view.size_locked, |row| {
                    row.child(
                        header_icon_btn(
                            "clip-btn-maximize",
                            if view.maximized { "minimize-2" } else { "maximize-2" },
                            view.maximized,
                            false,
                            pal,
                            btn_sz,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_max.clone()).build(w, cx))
                        .on_click(cx.listener(|_, _, _, _| {
                            emit_clipboard_action("toggleMaximize", json!({}));
                        })),
                    )
                })
                // 关闭 (0ms 隐藏)
                .child(
                    header_icon_btn("clip-btn-close", "x", false, false, pal, btn_sz)
                        .tooltip(move |w, cx| Tooltip::new(tip_close.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_hide_window(cx);
                        })),
                ),
        )
}

/// 6 分类过滤栏 + 「隐藏已置顶项」微胶囊 + 计数徽标
pub fn render_filter_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    show_hide_pinned: bool,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let filters: [(&str, &str, &str); 6] = [
        ("all", "filterAll", "clipboard-list"),
        ("pinned", "filterPinned", "pin"),
        ("text", "filterText", "file-text"),
        ("image", "filterImage", "image"),
        ("files", "filterFiles", "folder"),
        ("color", "filterColor", "palette"),
    ];
    let count_badge = view.tr_fmt(
        "totalCountBadge",
        &[("count", &view.matched_count.to_string())],
    );

    h_dir()
        .w_full()
        .min_h(px(view.sc(34.0)))
        .px(spx(10.0))
        .py(spx(4.0))
        .gap(spx(4.0))
        .items_center()
        .flex_wrap()
        .bg(pal.bg_surface)
        .border_b_1()
        .border_color(pal.border_subtle)
        .children(filters.into_iter().map(|(kind, key, icon)| {
            let active = view.filter_kind == kind;
            let label = view.tr(key);
            let k_owned = kind.to_string();
            h_dir()
                .id(SharedString::from(format!("clip-filter-{kind}")))
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .gap(spx(4.0))
                .items_center()
                .rounded(px(R_CHIP))
                .cursor_pointer()
                .bg(if active { pal.accent_soft } else { pal.bg_elevated })
                .text_color(if active { pal.accent } else { pal.text_secondary })
                .border_1()
                .border_color(if active { pal.accent } else { pal.border_subtle })
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(if active { WEIGHT_STRONG } else { WEIGHT_BODY })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_filter_kind(&k_owned, cx);
                }))
                .child(
                    lucide_svg(icon, view.sc(12.5)).text_color(if active {
                        pal.accent
                    } else {
                        pal.text_secondary
                    }),
                )
                .child(label)
        }))
        .child(div().flex_1())
        .when(show_hide_pinned, |row| {
            let active = view.settings.hide_pinned_in_other_categories;
            let label = view.tr("hidePinnedToggle");
            row.child(
                h_dir()
                    .id("clip-toggle-hide-pinned")
                    .h(px(view.sc(22.0)))
                    .px(spx(7.0))
                    .gap(spx(4.0))
                    .items_center()
                    .rounded(px(R_CHIP))
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { pal.bg_elevated })
                    .text_color(if active { pal.accent } else { pal.text_muted })
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_BODY)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_hide_pinned(cx);
                    }))
                    .child(
                        lucide_svg(if active { "eye-off" } else { "eye" }, view.sc(12.0))
                            .text_color(if active { pal.accent } else { pal.text_muted }),
                    )
                    .child(label),
            )
        })
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .text_color(pal.text_muted)
                .tabular_nums()
                .child(count_badge),
        )
}

/// #450 首次切换密度时的非阻塞「按分类记住密度」微引导条
pub fn render_density_scope_hint_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    h_dir()
        .w_full()
        .px(spx(10.0))
        .py(spx(6.0))
        .gap(spx(8.0))
        .items_center()
        .bg(pal.accent_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .child(lucide_svg("sparkles", view.sc(14.0)).text_color(pal.accent)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .text_color(pal.text_primary)
                .child(view.tr("densityScopeHintText")),
        )
        .child(
            div()
                .id("clip-density-hint-enable")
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
                    this.resolve_density_scope_hint(true, cx);
                }))
                .child(view.tr("densityScopeHintEnableBtn")),
        )
        .child(
            div()
                .id("clip-density-hint-keep")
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.resolve_density_scope_hint(false, cx);
                }))
                .child(view.tr("densityScopeHintKeepBtn")),
        )
}

/// 分组条（滚轮切组 / 全部 + 自定义分组 / 新建 / 行内重命名 / 删除）
pub fn render_group_bar_opt(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> Option<impl IntoElement> {
    if !should_show_group_bar(
        view.groups.len(),
        view.creating_group,
        &view.active_group_id,
    ) {
        return None;
    }

    let all_active = view.active_group_id.is_empty();
    let all_label = view.tr("groupAll");

    Some(
        h_dir()
            .id("clip-group-bar")
            .w_full()
            .min_h(px(view.sc(32.0)))
            .px(spx(10.0))
            .py(spx(4.0))
            .gap(spx(5.0))
            .items_center()
            .flex_wrap()
            .bg(pal.bg_base)
            .border_b_1()
            .border_color(pal.border_subtle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y * 28.0,
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                };
                if let Some(step) = this.group_wheel_acc.consume_delta(dy, Instant::now()) {
                    this.step_group(step, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("clip-group-all")
                    .h(px(view.sc(22.0)))
                    .px(spx(8.0))
                    .rounded(px(R_CHIP))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(if all_active { pal.accent_soft } else { pal.bg_surface })
                    .border_1()
                    .border_color(if all_active { pal.accent } else { pal.border_subtle })
                    .text_color(if all_active { pal.accent } else { pal.text_secondary })
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(if all_active { WEIGHT_STRONG } else { WEIGHT_BODY })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_group(String::new(), cx);
                    }))
                    .child(all_label),
            )
            .children(view.groups.iter().map(|g| {
                let gid = g.id.clone();
                let gid_rename = g.id.clone();
                let gid_del = g.id.clone();
                let active = view.active_group_id == g.id;
                let renaming = view.renaming_group_id == g.id;

                if renaming {
                    h_dir()
                        .id(SharedString::from(format!("clip-group-renaming-{}", g.id)))
                        .h(px(view.sc(24.0)))
                        .w(spx(130.0))
                        .px(spx(6.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.bg_surface)
                        .border_1()
                        .border_color(pal.accent)
                        .items_center()
                        .child(t3k_input_bare(&view.rename_group_input))
                        .into_any_element()
                } else {
                    h_dir()
                        .id(SharedString::from(format!("clip-group-{}", g.id)))
                        .h(px(view.sc(22.0)))
                        .px(spx(8.0))
                        .gap(spx(4.0))
                        .rounded(px(R_CHIP))
                        .items_center()
                        .cursor_pointer()
                        .bg(if active { pal.accent_soft } else { pal.bg_surface })
                        .border_1()
                        .border_color(if active { pal.accent } else { pal.border_subtle })
                        .text_color(if active { pal.accent } else { pal.text_secondary })
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(if active { WEIGHT_STRONG } else { WEIGHT_BODY })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_group(gid.clone(), cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, win, cx| {
                                if ev.click_count >= 2 {
                                    this.start_rename_group(gid_rename.clone(), win, cx);
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .child(g.name.clone())
                        .child(
                            div()
                                .text_color(pal.text_muted)
                                .tabular_nums()
                                .child(g.count.to_string()),
                        )
                        .when(active, |chip| {
                            chip.child(
                                div()
                                    .id(SharedString::from(format!("clip-group-del-{}", g.id)))
                                    .size(px(view.sc(14.0)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(3.0))
                                    .hover(move |s| s.bg(pal.danger_soft).text_color(pal.danger))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.stop_propagation();
                                        emit_clipboard_action(
                                            "deleteGroup",
                                            json!({ "id": gid_del }),
                                        );
                                    }))
                                    .child(lucide_svg("x", view.sc(10.0)).text_color(pal.accent)),
                            )
                        })
                        .into_any_element()
                }
            }))
            .when(view.creating_group, |bar| {
                bar.child(
                    h_dir()
                        .id("clip-group-new-box")
                        .h(px(view.sc(24.0)))
                        .w(spx(136.0))
                        .px(spx(6.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.bg_surface)
                        .border_1()
                        .border_color(pal.accent)
                        .items_center()
                        .child(t3k_input_bare(&view.new_group_input)),
                )
            })
            .child(
                div()
                    .id("clip-group-add-btn")
                    .size(px(view.sc(22.0)))
                    .rounded(px(R_CHIP))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(pal.bg_surface)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .text_color(pal.text_secondary)
                    .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.text_primary))
                    .on_click(cx.listener(|this, _, win, cx| {
                        this.creating_group = true;
                        this.request_interactive_focus();
                        this.new_group_input.update(cx, |s, cx| s.focus(win, cx));
                        cx.notify();
                    }))
                    .child(lucide_svg("folder-plus", view.sc(12.0)).text_color(pal.text_secondary)),
            ),
    )
}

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

    h_dir()
        .w_full()
        .min_h(px(view.sc(36.0)))
        .px(spx(10.0))
        .py(spx(5.0))
        .gap(spx(8.0))
        .items_center()
        .bg(pal.warning_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .child(lucide_svg("trash-2", view.sc(14.0)).text_color(pal.warning)),
        )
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
}

/// 粘贴队列状态与操作条
pub fn render_queue_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let q = &view.queue_state;
    let progress = format!("{}/{}", q.consumed_count, q.total_count);

    h_dir()
        .w_full()
        .min_h(px(view.sc(38.0)))
        .px(spx(10.0))
        .py(spx(5.0))
        .gap(spx(6.0))
        .items_center()
        .flex_wrap()
        .bg(pal.accent_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .child(
                    lucide_svg(
                        if q.recording { "circle-dot" } else { "list-ordered" },
                        view.sc(14.0),
                    )
                    .text_color(pal.accent),
                ),
        )
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .text_color(pal.text_primary)
                .tabular_nums()
                .child(progress),
        )
        .child(
            div()
                .id("clip-queue-paste-next")
                .h(px(view.sc(24.0)))
                .px(spx(8.0))
                .gap(spx(4.0))
                .rounded(px(R_CHIP))
                .bg(pal.accent)
                .text_color(pal.text_on_accent)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, _| {
                    emit_clipboard_action(
                        "queuePasteNext",
                        json!({ "hideAfter": !this.pinned, "wasFocused": this.window_focused }),
                    );
                }))
                .child(lucide_svg("play", view.sc(11.0)).text_color(pal.text_on_accent))
                .child(view.tr("queuePasteNext")),
        )
        .child(
            header_icon_btn(
                "clip-queue-autofill",
                if q.auto_filling { "square-stop" } else { "arrow-right-to-line" },
                q.auto_filling,
                false,
                pal,
                view.sc(24.0),
            )
            .on_click(cx.listener(|this, _, _, _| {
                if this.queue_state.auto_filling {
                    emit_clipboard_action("queueStopAutoFill", json!({}));
                } else {
                    emit_clipboard_action(
                        "queueAutoFillTab",
                        json!({ "hideAfter": !this.pinned, "wasFocused": this.window_focused }),
                    );
                }
            })),
        )
        .child(
            header_icon_btn("clip-queue-prev", "skip-back", false, false, pal, view.sc(24.0))
                .on_click(cx.listener(|_, _, _, _| {
                    emit_clipboard_action("queueStepBack", json!({}));
                })),
        )
        .child(
            header_icon_btn("clip-queue-skip", "skip-forward", false, false, pal, view.sc(24.0))
                .on_click(cx.listener(|_, _, _, _| {
                    emit_clipboard_action("queueSkipNext", json!({}));
                })),
        )
        .child(
            header_icon_btn(
                "clip-queue-loop",
                "repeat",
                q.loop_mode,
                false,
                pal,
                view.sc(24.0),
            )
            .on_click(cx.listener(|this, _, _, _| {
                emit_clipboard_action(
                    "queueSetLoopMode",
                    json!({ "loopMode": !this.queue_state.loop_mode }),
                );
            })),
        )
        .child(div().flex_1())
        .child(
            header_icon_btn("clip-queue-clear", "x", false, true, pal, view.sc(24.0)).on_click(
                cx.listener(|_, _, _, _| {
                    emit_clipboard_action("queueClear", json!({}));
                }),
            ),
        )
}

/// 多选批量操作条
pub fn render_batch_selection_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let count = view.selection.selected_ids.len();
    let count_lbl = view.tr_fmt("batchSelectedCount", &[("count", &count.to_string())]);
    let sep_lbl = match view.merge_sep_index % MERGE_SEPARATORS.len() {
        1 => "\\n\\n",
        2 => "Space",
        _ => "\\n",
    };

    h_dir()
        .w_full()
        .min_h(px(view.sc(36.0)))
        .px(spx(10.0))
        .py(spx(4.0))
        .gap(spx(6.0))
        .items_center()
        .flex_wrap()
        .bg(pal.bg_elevated)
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
        .child(
            div()
                .id("clip-batch-sep")
                .h(px(view.sc(24.0)))
                .px(spx(7.0))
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
                .child(view.tr("batchEnqueueQueue")),
        )
        .when(!view.groups.is_empty(), |row| {
            row.child(
                div()
                    .id("clip-batch-group")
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.group_picker_mode = 2;
                        cx.notify();
                    }))
                    .child(view.tr("actionSetGroup")),
            )
        })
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
                .child(view.tr("actionDelete")),
        )
        .child(
            header_icon_btn("clip-batch-cancel", "x", false, false, pal, view.sc(22.0)).on_click(
                cx.listener(|this, _, _, cx| {
                    this.selection.selected_ids.clear();
                    this.multi_select_mode = false;
                    cx.notify();
                }),
            ),
        )
}

/// 底部快捷键提示条
pub fn render_footer_hints(view: &ClipboardAppView, pal: ClipPalette) -> impl IntoElement {
    let hints: [(&str, String); 4] = [
        ("Enter", view.tr("hintPaste")),
        ("Alt+1-9", view.tr("hintQuickPaste")),
        ("F2", view.tr("actionEditNote")),
        ("Esc", view.tr("hintClose")),
    ];

    h_dir()
        .w_full()
        .h(px(view.sc(24.0)))
        .px(spx(10.0))
        .gap(spx(12.0))
        .items_center()
        .bg(pal.bg_surface)
        .border_t_1()
        .border_color(pal.border_subtle)
        .overflow_hidden()
        .children(hints.into_iter().map(|(k, desc)| {
            h_dir()
                .gap(spx(4.0))
                .items_center()
                .child(
                    div()
                        .px(spx(5.0))
                        .rounded(px(4.0))
                        .bg(pal.bg_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_secondary)
                        .child(k),
                )
                .child(
                    div()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_BODY)
                        .text_color(pal.text_muted)
                        .truncate()
                        .child(desc),
                )
        }))
}
