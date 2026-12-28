// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/header_bars.rs — 剪贴板顶栏（8px 拖窗手柄带 + 标题 + 同心焦点环搜索框 + 精简窗控）
//                                  / 6 分类过滤栏（含 0 分组新建入口、队列、多选、密度、回收站）
//                                  / #450 密度微引导 / 单行可滚动分组栏（含显式重命名与删除）
//                                  / 回收站横幅 / 粘贴队列条（含横向队列芯片条） / 批量栏 / 6 组底栏
//
// 严格遵守：
//   - 全部输入框走 `ui_primitives::t3k_input_bare`（0 裸 `Input::new(`）；
//   - 全部文字字号走 `fpx(TYPE_*)`，字重 >= `WEIGHT_BODY`（0 `FontWeight::NORMAL`）；
//   - 0 原生 Unicode Emoji，0 视图层裸中文，100% Lucide 矢量图标与 16 语种词典；
//   - 严守 Rule-C2（绝不无保护组合 `.flex_shrink_0()` + `.whitespace_nowrap()`）。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Instant;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, Context, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::json;
use t3k_clipboard_ui_core::protocol::should_show_group_bar;
use t3k_clipboard_ui_core::selection::apply_select_all;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{
    fpx, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEAD, WEIGHT_BODY, WEIGHT_STRONG,
};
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
        hsla(0.0, 0.0, 0.0, 0.0)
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

#[allow(clippy::too_many_arguments)]
fn filter_tool_pill(
    id: impl Into<SharedString>,
    icon: &str,
    label: String,
    active: bool,
    recording: bool,
    pal: ClipPalette,
    h_px: f32,
    icon_sz: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let fg = if recording {
        pal.danger
    } else if active {
        pal.accent
    } else {
        pal.text_secondary
    };
    let bg = if recording {
        pal.danger_soft
    } else if active {
        pal.accent_soft
    } else {
        pal.bg_elevated
    };
    let border = if recording {
        pal.danger
    } else if active {
        pal.accent
    } else {
        pal.border_subtle
    };
    h_dir()
        .id(id.into())
        .h(px(h_px))
        .px(spx(8.0))
        .gap(spx(4.0))
        .items_center()
        .rounded(px(R_CHIP))
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(if active || recording {
            WEIGHT_STRONG
        } else {
            WEIGHT_BODY
        })
        .hover(move |s| {
            s.bg(if recording {
                pal.danger_soft
            } else if active {
                pal.accent_soft
            } else {
                pal.card_hover_bg
            })
        })
        .child(lucide_svg(icon, icon_sz).text_color(fg))
        .when(!label.is_empty(), |r| r.child(label))
}

/// 48px 顶栏（对齐 `main:clipboard.slint`）：
/// 顶部 8px 专有拖窗手柄带 + 左侧图标与标题 + 同心焦点环搜索框 + 精简窗控簇
pub fn render_top_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    trash_badge: &str,
    window: &Window,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let bar_h = view.sc(48.0);
    let btn_sz = view.sc(28.0);
    let show_preview = view.show_preview_pane_effective();
    let narrow_mode = view.window_width <= 540.0;
    let has_clearable = !view.trash.trash_mode && view.total_count > view.pinned_count;
    let search_focused = view.search_input.read(cx).focus_handle(cx).is_focused(window);
    let show_title_text = view.window_width >= 480.0;
    let show_fixed_btn = view.window_width >= 430.0;
    let show_minimal_trash = view.settings.minimal_mode
        && (view.trash.retention_days > 0 || view.trash.trash_count > 0 || view.trash.trash_mode);

    let tip_clear_search = view.tr("clearSearch");
    let tip_clear = view.tr("clearHistoryBtn");
    let tip_trash = view.tr(if view.trash.trash_mode {
        "trashExitTooltip"
    } else {
        "trashTooltip"
    });
    let tip_preview = view.tr(if show_preview {
        "tipHidePreviewPane"
    } else {
        "tipShowPreviewPane"
    });
    let tip_minimal = view.tr(if view.settings.minimal_mode {
        "tipDisableMinimalMode"
    } else {
        "tipEnableMinimalMode"
    });
    let tip_fixed = view.tr(if view.fixed_locked {
        "unfixPlacement"
    } else {
        "fixPlacement"
    });
    let tip_pin = view.tr(if view.pinned {
        "unpinWindow"
    } else {
        "pinWindow"
    });
    let tip_max = view.tr(if view.maximized {
        "restoreWindow"
    } else {
        "maximizeWindow"
    });
    let tip_close = view.tr("closeWindow");

    v_flex()
        .id("clip-top-bar")
        .w_full()
        .h(px(bar_h))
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
        // 顶部 8px 专有拖窗手柄带（中央极简拖动手柄胶囊）
        .child(
            div()
                .id("clip-top-drag-strip")
                .w_full()
                .h(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_grab()
                .when(!view.bounds_locked && !view.maximized, |strip| {
                    strip.child(
                        div()
                            .w(px(36.0))
                            .h(px(3.0))
                            .rounded_full()
                            .bg(pal.border_strong)
                            .hover(move |s| s.w(px(44.0)).bg(pal.text_muted)),
                    )
                }),
        )
        // 主控制行（图标+标题 | 同心焦点环搜索框 | 精简清空+视图+窗口控制）
        .child(
            h_dir()
                .flex_1()
                .w_full()
                .px(spx(if view.window_width < 460.0 { 8.0 } else { 12.0 }))
                .pb(px(3.0))
                .gap(spx(if view.window_width < 460.0 { 6.0 } else { 8.0 }))
                .items_center()
                // 标题簇（窄屏 <480px 仅留图标为搜索框腾空间）
                .child(
                    h_dir()
                        .gap(spx(6.0))
                        .items_center()
                        .child(
                            lucide_svg("clipboard-list", view.sc(16.0))
                                .text_color(pal.text_primary),
                        )
                        .when(show_title_text, |row| {
                            row.child(
                                div()
                                    .text_size(fpx(TYPE_SUBHEAD))
                                    .font_weight(WEIGHT_STRONG)
                                    .text_color(pal.text_primary)
                                    .child(view.tr("popupTitle")),
                            )
                        }),
                )
                // 同心焦点环搜索框
                .child(
                    div()
                        .id("clip-search-focus-ring")
                        .flex_1()
                        .min_w(spx(116.0))
                        .p(px(2.0))
                        .rounded(px(R_CONTROL + 2.0))
                        .bg(if search_focused {
                            pal.accent_soft
                        } else {
                            hsla(0.0, 0.0, 0.0, 0.0)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            h_dir()
                                .id("clip-search-box")
                                .w_full()
                                .h(px(view.sc(30.0)))
                                .px(spx(9.0))
                                .gap(spx(6.0))
                                .items_center()
                                .rounded(px(R_CONTROL))
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(if search_focused {
                                    pal.accent
                                } else {
                                    pal.border_strong
                                })
                                .child(
                                    div().flex_shrink_0().child(
                                        lucide_svg("search", view.sc(14.0)).text_color(
                                            if search_focused {
                                                pal.accent
                                            } else {
                                                pal.text_muted
                                            },
                                        ),
                                    ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .child(t3k_input_bare(&view.search_input)),
                                )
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
                                            .hover(move |s| {
                                                s.bg(pal.card_hover_bg).text_color(pal.text_primary)
                                            })
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(tip_clear_search.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.clear_search_query(win, cx);
                                            }))
                                            .child(
                                                lucide_svg("x", view.sc(12.0))
                                                    .text_color(pal.text_muted),
                                            ),
                                    )
                                }),
                        ),
                )
                // 右侧精简动作与窗口控制簇
                .child(
                    h_dir()
                        .gap(spx(3.0))
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                    header_icon_btn(
                                        "clip-btn-clear",
                                        "trash-2",
                                        false,
                                        false,
                                        pal,
                                        btn_sz,
                                    )
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_clear.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.click_clear_history(cx);
                                    })),
                                )
                            }
                        })
                        // 简洁模式下的紧凑回收站入口（完整模式下回收站位于筛选栏最右侧）
                        .when(show_minimal_trash, |row| {
                            let badge = trash_badge.to_string();
                            let trash_fg = if view.trash.trash_mode {
                                pal.accent
                            } else {
                                pal.text_secondary
                            };
                            row.child(
                                div()
                                    .id("clip-btn-trash-mini")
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
                                        hsla(0.0, 0.0, 0.0, 0.0)
                                    })
                                    .text_color(trash_fg)
                                    .hover(move |s| {
                                        s.bg(pal.card_hover_bg).text_color(pal.text_primary)
                                    })
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_trash.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_trash_mode(cx);
                                    }))
                                    .child(
                                        lucide_svg(
                                            if view.trash.trash_mode {
                                                "rotate-ccw"
                                            } else {
                                                "trash-2"
                                            },
                                            view.sc(14.0),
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
                        // 1px 分隔竖线
                        .when(has_clearable || show_minimal_trash, |row| {
                            row.child(
                                div()
                                    .w(px(1.0))
                                    .h(px(view.sc(14.0)))
                                    .mx(spx(2.0))
                                    .bg(pal.border_strong),
                            )
                        })
                        // 预览分栏开关（<=540px 窄窗自动隐藏）
                        .when(!narrow_mode, |row| {
                            row.child(
                                header_icon_btn(
                                    "clip-btn-preview-toggle",
                                    if show_preview {
                                        "panel-right-close"
                                    } else {
                                        "panel-right"
                                    },
                                    show_preview,
                                    false,
                                    pal,
                                    btn_sz,
                                )
                                .tooltip(move |w, cx| {
                                    Tooltip::new(tip_preview.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_preview_pane(cx);
                                })),
                            )
                        })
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
                        // 固定落位切换（修正 tooltip 为 fixPlacement/unfixPlacement）
                        .when(show_fixed_btn, |row| {
                            row.child(
                                header_icon_btn(
                                    "clip-btn-fixed",
                                    "locate-fixed",
                                    view.fixed_locked,
                                    false,
                                    pal,
                                    btn_sz,
                                )
                                .tooltip(move |w, cx| {
                                    Tooltip::new(tip_fixed.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(|_, _, _, _| {
                                    emit_clipboard_action("toggleFixedPlacement", json!({}));
                                })),
                            )
                        })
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
                                emit_clipboard_action(
                                    "setWindowPinned",
                                    json!({ "pinned": !this.pinned }),
                                );
                            })),
                        )
                        // 最大化 / 还原
                        .when(!view.size_locked, |row| {
                            row.child(
                                header_icon_btn(
                                    "clip-btn-maximize",
                                    if view.maximized {
                                        "minimize-2"
                                    } else {
                                        "maximize-2"
                                    },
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
                        // 关闭 (0ms 隐藏，悬停 danger 态)
                        .child(
                            header_icon_btn("clip-btn-close", "x", false, false, pal, btn_sz)
                                .hover(move |s| s.bg(pal.danger_soft).text_color(pal.danger))
                                .tooltip(move |w, cx| Tooltip::new(tip_close.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_hide_window(cx);
                                })),
                        ),
                ),
        )
}

/// 6 分类过滤栏（回归 `main:clipboard.slint` 布局）：
/// 左侧 6 分类胶囊 + 空白区拖窗 + 右侧隐藏置顶/队列/多选/密度/0分组新建入口/计数/回收站
pub fn render_filter_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    show_hide_pinned: bool,
    trash_badge: &str,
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
    let pill_h = view.sc(24.0);
    let icon_sz = view.sc(12.5);
    let density = view.effective_density();
    let density_icon = match density {
        "compact" => "rows-4",
        "standard" => "rows-3",
        _ => "rows-2",
    };
    let density_label = view.tr(match density {
        "compact" => "densityCompact",
        "standard" => "densityStandard",
        _ => "densityComfortable",
    });
    let cat_label = view.tr(match view.filter_kind.as_str() {
        "pinned" => "filterPinned",
        "text" => "filterText",
        "image" => "filterImage",
        "files" => "filterFiles",
        "color" => "filterColor",
        _ => "filterAll",
    });
    let tip_density = if view.settings.remember_density_per_category {
        format!(
            "{} ({}): {}",
            view.tr("tooltipListDensity"),
            cat_label,
            density_label
        )
    } else {
        format!("{}: {}", view.tr("tooltipListDensity"), density_label)
    };
    let queue_label = if view.queue_state.recording {
        view.tr_fmt(
            "queueRecordingBtn",
            &[("count", &view.queue_state.total_count.to_string())],
        )
    } else {
        view.tr("queueBtn")
    };
    let tip_queue = view.tr_fmt(
        if view.queue_state.recording {
            "queueStopRecordTip"
        } else {
            "queueStartRecordTip"
        },
        &[("hotkey", &view.settings.paste_queue_record_hotkey)],
    );
    let tip_multi = view.tr("multiSelectTip");
    let tip_new_group = view.tr("newGroupBtn");
    let tip_trash = view.tr(if view.trash.trash_mode {
        "trashExitTooltip"
    } else {
        "trashTooltip"
    });
    let count_badge = view.tr_fmt(
        "totalCountBadge",
        &[("count", &view.matched_count.to_string())],
    );
    let show_zero_group_new_btn =
        !view.trash.trash_mode && view.groups.is_empty() && !view.creating_group;
    let show_trash_btn =
        view.trash.retention_days > 0 || view.trash.trash_count > 0 || view.trash.trash_mode;
    let compact_tools = view.window_width < 600.0;

    h_dir()
        .id("clip-filter-bar")
        .w_full()
        .h(px(view.sc(38.0)))
        .px(spx(10.0))
        .gap(spx(5.0))
        .items_center()
        .overflow_hidden()
        .bg(pal.bg_surface)
        .border_b_1()
        .border_color(pal.border_subtle)
        // 空白区可拖移窗口 / 双击最大化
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
        // 左侧 6 分类胶囊（对齐 main:Flickable，窄窗横向滚动绝不挤出右侧工具簇，空白区透传拖窗）
        .child(
            h_dir()
                .id("clip-filter-pills-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .gap(spx(4.0))
                .items_center()
                .overflow_x_scrollbar()
                .cursor_grab()
                .children(filters.into_iter().map(|(kind, key, icon)| {
                    let active = !view.trash.trash_mode && view.filter_kind == kind;
                    let label = view.tr(key);
                    let k_owned = kind.to_string();
                    h_dir()
                        .id(SharedString::from(format!("clip-filter-{kind}")))
                        .h(px(pill_h))
                        .px(spx(7.0))
                        .gap(spx(3.5))
                        .items_center()
                        .flex_shrink_0()
                        .rounded(px(R_CHIP))
                        .cursor_pointer()
                        .bg(if active { pal.accent_soft } else { pal.bg_elevated })
                        .text_color(if active { pal.accent } else { pal.text_secondary })
                        .border_1()
                        .border_color(if active { pal.accent } else { pal.border_subtle })
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(if active { WEIGHT_STRONG } else { WEIGHT_BODY })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_filter_kind(&k_owned, cx);
                        }))
                        .child(
                            lucide_svg(icon, icon_sz).text_color(if active {
                                pal.accent
                            } else {
                                pal.text_secondary
                            }),
                        )
                        .child(label)
                })),
        )
        // 右侧工具簇（隐置顶 / 队列 / 多选 / 密度 / 0 分组新建入口 / 计数 / 回收站，单栏窄窗自动收敛为紧凑图标钮永不裁切）
        .child(
            h_dir()
                .flex_shrink_0()
                .gap(spx(4.0))
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(show_hide_pinned, |row| {
                    let active = view.settings.hide_pinned_in_other_categories;
                    let label = if compact_tools {
                        String::new()
                    } else {
                        view.tr(if active {
                            "showPinnedBtn"
                        } else {
                            "hidePinnedBtn"
                        })
                    };
                    let tip = view.tr(if active {
                        "showPinnedTip"
                    } else {
                        "hidePinnedTip"
                    });
                    row.child(
                        filter_tool_pill(
                            "clip-toggle-hide-pinned",
                            if active { "eye" } else { "eye-off" },
                            label,
                            active,
                            false,
                            pal,
                            pill_h,
                            icon_sz,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_hide_pinned(cx);
                        })),
                    )
                })
                // 粘贴队列录制入口
                .child(
                    filter_tool_pill(
                        "clip-btn-queue",
                        if view.queue_state.recording {
                            "square-stop"
                        } else {
                            "circle-dot"
                        },
                        if compact_tools && !view.queue_state.recording {
                            String::new()
                        } else {
                            queue_label
                        },
                        view.queue_state.active && !view.queue_state.recording,
                        view.queue_state.recording,
                        pal,
                        pill_h,
                        icon_sz,
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_queue.clone()).build(w, cx))
                    .on_click(cx.listener(|_, _, _, _| {
                        emit_clipboard_action("queueToggleRecord", json!({ "hideAfter": false }));
                    })),
                )
                // 批量多选模式
                .child(
                    filter_tool_pill(
                        "clip-btn-multiselect",
                        "list-checks",
                        if compact_tools {
                            String::new()
                        } else {
                            view.tr("multiSelectBtn")
                        },
                        view.multi_select_mode || !view.selection.selected_ids.is_empty(),
                        false,
                        pal,
                        pill_h,
                        icon_sz,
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
                // 三档列表密度轮切按钮
                .child(
                    div()
                        .id("clip-btn-density")
                        .size(px(pill_h))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .bg(if density != "comfortable" {
                            pal.accent_soft
                        } else {
                            pal.bg_elevated
                        })
                        .border_1()
                        .border_color(if density != "comfortable" {
                            pal.accent
                        } else {
                            pal.border_subtle
                        })
                        .hover(move |s| s.bg(pal.card_hover_bg))
                        .tooltip(move |w, cx| Tooltip::new(tip_density.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cycle_list_density(cx);
                        }))
                        .child(lucide_svg(density_icon, view.sc(13.0)).text_color(
                            if density != "comfortable" {
                                pal.accent
                            } else {
                                pal.text_secondary
                            },
                        )),
                )
                // P0 根治 0 分组死锁：无分组时在筛选栏常驻紧凑「新建分组 (folder-plus)」快捷入口
                .when(show_zero_group_new_btn, |row| {
                    row.child(
                        div()
                            .id("clip-filter-new-group")
                            .size(px(pill_h))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(pal.bg_elevated)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .text_color(pal.text_secondary)
                            .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.accent))
                            .tooltip(move |w, cx| {
                                Tooltip::new(tip_new_group.clone()).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.creating_group = true;
                                this.request_interactive_focus();
                                this.new_group_input.update(cx, |s, cx| {
                                    s.set_value("", win, cx);
                                    s.focus(win, cx);
                                });
                                cx.notify();
                            }))
                            .child(
                                lucide_svg("folder-plus", view.sc(13.0))
                                    .text_color(pal.text_secondary),
                            ),
                    )
                })
                // 匹配总数
                .child(
                    div()
                        .px(spx(3.0))
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_secondary)
                        .tabular_nums()
                        .child(count_badge),
                )
                // 回收站图标入口 + 角标
                .when(show_trash_btn, |row| {
                    let badge = trash_badge.to_string();
                    let trash_fg = if view.trash.trash_mode {
                        pal.accent
                    } else if view.trash.trash_count > 0 {
                        pal.text_secondary
                    } else {
                        pal.text_muted
                    };
                    row.child(
                        h_dir()
                            .id("clip-btn-trash")
                            .h(px(pill_h))
                            .px(spx(if badge.is_empty() { 6.0 } else { 7.0 }))
                            .gap(spx(3.0))
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .bg(if view.trash.trash_mode {
                                pal.accent_soft
                            } else {
                                pal.bg_elevated
                            })
                            .border_1()
                            .border_color(if view.trash.trash_mode {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .text_color(trash_fg)
                            .hover(move |s| s.bg(pal.card_hover_bg).text_color(pal.text_primary))
                            .tooltip(move |w, cx| Tooltip::new(tip_trash.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_trash_mode(cx);
                            }))
                            .child(
                                lucide_svg(
                                    if view.trash.trash_mode {
                                        "rotate-ccw"
                                    } else {
                                        "trash-2"
                                    },
                                    view.sc(12.5),
                                )
                                .text_color(trash_fg),
                            )
                            .when(!badge.is_empty(), |b| {
                                b.child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(WEIGHT_STRONG)
                                        .tabular_nums()
                                        .child(badge),
                                )
                            }),
                    )
                }),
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
        .h(px(view.sc(34.0)))
        .px(spx(10.0))
        .gap(spx(8.0))
        .items_center()
        .bg(pal.accent_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(div().child(lucide_svg("rows-3", view.sc(13.5)).text_color(pal.accent)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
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

/// 单行横向分组条（滚轮切组 / 全部 + 自定义分组 / 显式重命名与删除按钮 / 行内新建确认）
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

    let compact = view.settings.minimal_mode;
    let editing_inline = view.creating_group || !view.renaming_group_id.is_empty();
    let bar_h = view.sc(if compact {
        if editing_inline { 34.0 } else { 28.0 }
    } else {
        38.0
    });
    let chip_h = view.sc(if compact { 22.0 } else { 26.0 });
    let all_active = view.active_group_id.is_empty();
    let all_label = view.tr("groupAll");
    let tip_rename = view.tr("renameGroup");
    let tip_delete = view.tr("deleteGroup");
    let tip_new = view.tr("newGroupBtn");
    let tip_confirm_new = view.tr("confirmCreateGroup");

    Some(
        div()
            .id("clip-group-bar")
            .w_full()
            .h(px(bar_h))
            .bg(pal.bg_surface)
            .border_b_1()
            .border_color(pal.border_subtle)
            .overflow_hidden()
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
            .child(
                h_dir()
                    .id("clip-group-scroll-row")
                    .w_full()
                    .h_full()
                    .px(spx(10.0))
                    .gap(spx(if compact { 4.0 } else { 6.0 }))
                    .items_center()
                    .overflow_x_scrollbar()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 全部分组
                    .child(
                        h_dir()
                            .id("clip-group-all")
                            .h(px(chip_h))
                            .px(spx(8.0))
                            .gap(spx(4.0))
                            .items_center()
                            .rounded(px(R_CHIP))
                            .cursor_pointer()
                            .bg(if all_active {
                                pal.accent_soft
                            } else {
                                pal.bg_elevated
                            })
                            .border_1()
                            .border_color(if all_active {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .text_color(if all_active {
                                pal.accent
                            } else {
                                pal.text_secondary
                            })
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(if all_active {
                                WEIGHT_STRONG
                            } else {
                                WEIGHT_BODY
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_group(String::new(), cx);
                            }))
                            .child(lucide_svg("folder", view.sc(12.0)).text_color(
                                if all_active {
                                    pal.accent
                                } else {
                                    pal.text_secondary
                                },
                            ))
                            .child(all_label),
                    )
                    // 自定义分组芯片（带显式重命名与删除按钮）
                    .children(view.groups.iter().map(|g| {
                        let gid = g.id.clone();
                        let gid_rename = g.id.clone();
                        let gid_rename_btn = g.id.clone();
                        let gid_del = g.id.clone();
                        let active = view.active_group_id == g.id;
                        let renaming = view.renaming_group_id == g.id;
                        let tip_r = tip_rename.clone();
                        let tip_d = tip_delete.clone();

                        if renaming {
                            h_dir()
                                .id(SharedString::from(format!("clip-group-renaming-{}", g.id)))
                                .gap(spx(4.0))
                                .items_center()
                                .child(
                                    h_dir()
                                        .h(px(chip_h))
                                        .w(spx(132.0))
                                        .px(spx(6.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.bg_elevated)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .items_center()
                                        .child(t3k_input_bare(&view.rename_group_input)),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "clip-group-rename-ok-{}",
                                            g.id
                                        )))
                                        .size(px(chip_h))
                                        .rounded_full()
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            let val =
                                                this.rename_group_input.read(cx).value().to_string();
                                            this.submit_rename_group(val, win, cx);
                                        }))
                                        .child(
                                            lucide_svg("check", view.sc(12.0))
                                                .text_color(pal.accent),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            h_dir()
                                .id(SharedString::from(format!("clip-group-{}", g.id)))
                                .h(px(chip_h))
                                .px(spx(8.0))
                                .gap(spx(4.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(if active {
                                    pal.accent_soft
                                } else {
                                    pal.bg_elevated
                                })
                                .border_1()
                                .border_color(if active {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .text_color(if active {
                                    pal.accent
                                } else {
                                    pal.text_secondary
                                })
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(if active {
                                    WEIGHT_STRONG
                                } else {
                                    WEIGHT_BODY
                                })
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
                                // 显式重命名微按钮
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "clip-group-ren-btn-{}",
                                            g.id
                                        )))
                                        .size(px(view.sc(16.0)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .hover(move |s| {
                                            s.bg(pal.card_hover_bg).text_color(pal.accent)
                                        })
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip_r.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, win, cx| {
                                            cx.stop_propagation();
                                            this.start_rename_group(
                                                gid_rename_btn.clone(),
                                                win,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg("pencil", view.sc(10.5)).text_color(
                                                if active {
                                                    pal.accent
                                                } else {
                                                    pal.text_muted
                                                },
                                            ),
                                        ),
                                )
                                // 显式删除微按钮
                                .child(
                                    div()
                                        .id(SharedString::from(format!("clip-group-del-{}", g.id)))
                                        .size(px(view.sc(16.0)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .hover(move |s| {
                                            s.bg(pal.danger_soft).text_color(pal.danger)
                                        })
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip_d.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            emit_clipboard_action(
                                                "deleteGroup",
                                                json!({ "id": gid_del }),
                                            );
                                        }))
                                        .child(
                                            lucide_svg("x", view.sc(10.5)).text_color(if active {
                                                pal.accent
                                            } else {
                                                pal.text_muted
                                            }),
                                        ),
                                )
                                .into_any_element()
                        }
                    }))
                    // 新建分组内联输入 + 确认圆钮
                    .when(view.creating_group, |bar| {
                        let tip_ok = tip_confirm_new.clone();
                        bar.child(
                            h_dir()
                                .id("clip-group-new-wrap")
                                .gap(spx(4.0))
                                .items_center()
                                .child(
                                    h_dir()
                                        .id("clip-group-new-box")
                                        .h(px(chip_h))
                                        .w(spx(138.0))
                                        .px(spx(7.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.bg_elevated)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .items_center()
                                        .child(t3k_input_bare(&view.new_group_input)),
                                )
                                .child(
                                    div()
                                        .id("clip-group-new-confirm")
                                        .size(px(chip_h))
                                        .rounded_full()
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip_ok.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            let val =
                                                this.new_group_input.read(cx).value().to_string();
                                            this.submit_create_group(val, win, cx);
                                        }))
                                        .child(
                                            lucide_svg("check", view.sc(12.5))
                                                .text_color(pal.accent),
                                        ),
                                ),
                        )
                    })
                    .when(!view.creating_group, |bar| {
                        let tip_n = tip_new.clone();
                        bar.child(
                            h_dir()
                                .id("clip-group-add-btn")
                                .h(px(chip_h))
                                .px(spx(if compact { 6.0 } else { 8.0 }))
                                .gap(spx(4.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(pal.bg_elevated)
                                .border_1()
                                .border_color(pal.border_strong)
                                .text_color(pal.text_secondary)
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(WEIGHT_BODY)
                                .hover(move |s| {
                                    s.bg(pal.card_hover_bg).text_color(pal.text_primary)
                                })
                                .tooltip(move |w, cx| Tooltip::new(tip_n.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.creating_group = true;
                                    this.request_interactive_focus();
                                    this.new_group_input.update(cx, |s, cx| {
                                        s.set_value("", win, cx);
                                        s.focus(win, cx);
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    lucide_svg("folder-plus", view.sc(12.0))
                                        .text_color(pal.text_secondary),
                                )
                                .when(!compact, |b| b.child(view.tr("newGroupBtn"))),
                        )
                    }),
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

/// 粘贴队列状态与操作条 + 横向可滚动队列芯片条（点击跳转/前移/后移/删项）
pub fn render_queue_bar(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let q = &view.queue_state;
    let status_lbl = if q.recording {
        view.tr_fmt(
            "queueStatusRecording",
            &[("count", &q.total_count.to_string())],
        )
    } else {
        let cur = if q.total_count == 0 {
            0
        } else {
            (q.current_index + 1).min(q.total_count)
        };
        view.tr_fmt(
            "queueStatusProgress",
            &[
                ("current", &cur.to_string()),
                ("total", &q.total_count.to_string()),
            ],
        )
    };
    let tip_paste_next = view.tr_fmt(
        "queuePasteNextTip",
        &[("hotkey", &view.settings.paste_queue_paste_hotkey)],
    );
    let tip_autofill = view.tr("queueAutoFillTip");
    let tip_step_back = view.tr("queueStepBackTip");
    let tip_skip = view.tr("queueSkipTip");
    let tip_loop = view.tr("queueLoopTip");
    let tip_clear = view.tr("queueClearTip");
    let tip_move_up = view.tr("queueMoveUpTip");
    let tip_move_down = view.tr("queueMoveDownTip");
    let tip_remove = view.tr("queueRemoveItemAria");
    let mono = cached_mono_font_family();
    let total_items = q.items.len();

    v_flex()
        .id("clip-queue-bar")
        .w_full()
        .bg(pal.accent_soft)
        .border_b_1()
        .border_color(pal.border_subtle)
        // Row 1: 状态徽标与主操作簇
        .child(
            h_dir()
                .w_full()
                .h(px(view.sc(38.0)))
                .px(spx(10.0))
                .gap(spx(5.0))
                .items_center()
                .overflow_hidden()
                .child(
                    div().child(
                        lucide_svg(
                            if q.recording {
                                "circle-dot"
                            } else {
                                "list-ordered"
                            },
                            view.sc(14.0),
                        )
                        .text_color(if q.recording { pal.danger } else { pal.accent }),
                    ),
                )
                .child(
                    div()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_primary)
                        .tabular_nums()
                        .child(status_lbl),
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
                        .tooltip(move |w, cx| {
                            Tooltip::new(tip_paste_next.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(|this, _, _, _| {
                            emit_clipboard_action(
                                "queuePasteNext",
                                json!({
                                    "hideAfter": !this.pinned,
                                    "wasFocused": this.window_focused,
                                }),
                            );
                        }))
                        .child(lucide_svg("play", view.sc(11.0)).text_color(pal.text_on_accent))
                        .child(view.tr("queuePasteNextBtn")),
                )
                .child(
                    filter_tool_pill(
                        "clip-queue-autofill",
                        if q.auto_filling {
                            "square-stop"
                        } else {
                            "arrow-right-to-line"
                        },
                        view.tr(if q.auto_filling {
                            "queueStopAutoFillBtn"
                        } else {
                            "queueAutoFillBtn"
                        }),
                        q.auto_filling,
                        false,
                        pal,
                        view.sc(24.0),
                        view.sc(11.5),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_autofill.clone()).build(w, cx))
                    .on_click(cx.listener(|this, _, _, _| {
                        if this.queue_state.auto_filling {
                            emit_clipboard_action("queueStopAutoFill", json!({}));
                        } else {
                            emit_clipboard_action(
                                "queueAutoFillTab",
                                json!({
                                    "hideAfter": !this.pinned,
                                    "wasFocused": this.window_focused,
                                }),
                            );
                        }
                    })),
                )
                .child(
                    header_icon_btn(
                        "clip-queue-prev",
                        "skip-back",
                        false,
                        false,
                        pal,
                        view.sc(24.0),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_step_back.clone()).build(w, cx))
                    .on_click(cx.listener(|_, _, _, _| {
                        emit_clipboard_action("queueStepBack", json!({}));
                    })),
                )
                .child(
                    header_icon_btn(
                        "clip-queue-skip",
                        "skip-forward",
                        false,
                        false,
                        pal,
                        view.sc(24.0),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip_skip.clone()).build(w, cx))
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
                    .tooltip(move |w, cx| Tooltip::new(tip_loop.clone()).build(w, cx))
                    .on_click(cx.listener(|this, _, _, _| {
                        emit_clipboard_action(
                            "queueSetLoopMode",
                            json!({ "loopMode": !this.queue_state.loop_mode }),
                        );
                    })),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id("clip-queue-clear")
                        .h(px(view.sc(24.0)))
                        .px(spx(8.0))
                        .gap(spx(4.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.danger_soft)
                        .text_color(pal.danger)
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .tooltip(move |w, cx| Tooltip::new(tip_clear.clone()).build(w, cx))
                        .on_click(cx.listener(|_, _, _, _| {
                            emit_clipboard_action("queueClear", json!({}));
                        }))
                        .child(lucide_svg("trash-2", view.sc(11.5)).text_color(pal.danger))
                        .child(view.tr("queueClearBtn")),
                ),
        )
        // Row 2: 横向可滚动队列芯片条（点击跳转 / 前移 / 后移 / 移除）
        .when(!q.items.is_empty(), |col| {
            col.child(
                h_dir()
                    .id("clip-queue-chips-strip")
                    .w_full()
                    .h(px(view.sc(34.0)))
                    .px(spx(10.0))
                    .pb(px(5.0))
                    .gap(spx(5.0))
                    .items_center()
                    .overflow_x_scrollbar()
                    .children(q.items.iter().map(|qi| {
                        let idx = qi.index;
                        let qid = qi.queue_item_id;
                        let tip_l = tip_move_up.clone();
                        let tip_r = tip_move_down.clone();
                        let tip_x = tip_remove.clone();
                        let label = if qi.preview.trim().is_empty() {
                            format!("#{}", idx + 1)
                        } else {
                            qi.preview.clone()
                        };
                        h_dir()
                            .id(SharedString::from(format!("clip-qchip-{qid}")))
                            .h(px(view.sc(24.0)))
                            .pl(spx(7.0))
                            .pr(spx(4.0))
                            .gap(spx(4.0))
                            .items_center()
                            .rounded(px(R_CHIP))
                            .bg(if qi.is_current {
                                pal.bg_elevated
                            } else {
                                pal.bg_surface
                            })
                            .border_1()
                            .border_color(if qi.is_current {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .when(qi.is_done, |el| el.opacity(0.55))
                            // 点击主体跳转至此队列位置
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("clip-qchip-jump-{qid}")))
                                    .gap(spx(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |_, _, _, _| {
                                        emit_clipboard_action(
                                            "queueJumpTo",
                                            json!({ "index": idx }),
                                        );
                                    }))
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_STRONG)
                                            .tabular_nums()
                                            .text_color(if qi.is_current {
                                                pal.accent
                                            } else {
                                                pal.text_muted
                                            })
                                            .child((idx + 1).to_string()),
                                    )
                                    .child(
                                        div()
                                            .max_w(spx(130.0))
                                            .truncate()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(WEIGHT_BODY)
                                            .text_color(pal.text_primary)
                                            .child(label),
                                    ),
                            )
                            // 前移
                            .when(idx > 0, |chip| {
                                chip.child(
                                    div()
                                        .id(SharedString::from(format!("clip-qchip-l-{qid}")))
                                        .size(px(view.sc(16.0)))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(pal.card_hover_bg))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip_l.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            emit_clipboard_action(
                                                "queueMoveItem",
                                                json!({ "fromIndex": idx, "toIndex": idx - 1 }),
                                            );
                                        }))
                                        .child(
                                            lucide_svg("chevron-left", view.sc(11.0))
                                                .text_color(pal.text_muted),
                                        ),
                                )
                            })
                            // 后移
                            .when(idx + 1 < total_items, |chip| {
                                chip.child(
                                    div()
                                        .id(SharedString::from(format!("clip-qchip-r-{qid}")))
                                        .size(px(view.sc(16.0)))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(pal.card_hover_bg))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip_r.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            emit_clipboard_action(
                                                "queueMoveItem",
                                                json!({ "fromIndex": idx, "toIndex": idx + 1 }),
                                            );
                                        }))
                                        .child(
                                            lucide_svg("chevron-right", view.sc(11.0))
                                                .text_color(pal.text_muted),
                                        ),
                                )
                            })
                            // 移除
                            .child(
                                div()
                                    .id(SharedString::from(format!("clip-qchip-x-{qid}")))
                                    .size(px(view.sc(16.0)))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.danger_soft).text_color(pal.danger))
                                    .tooltip(move |w, cx| Tooltip::new(tip_x.clone()).build(w, cx))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.stop_propagation();
                                        emit_clipboard_action(
                                            "queueRemoveItem",
                                            json!({ "queueItemId": qid }),
                                        );
                                    }))
                                    .child(lucide_svg("x", view.sc(10.5)).text_color(pal.text_muted)),
                            )
                    })),
            )
        })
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
                    let ordered: Vec<u64> = this.items.iter().map(|i| i.id).collect();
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
                    .hover(move |s| s.bg(pal.card_hover_bg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.group_picker_mode = 2;
                        cx.notify();
                    }))
                    .child(view.tr("batchMoveToGroup")),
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

/// 底栏（还原 `main:clipboard.slint` 全 6 组快捷键提示 + 右侧持久保留徽章 + 空白区拖窗）
pub fn render_footer_hints(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let wide = view.window_width >= 660.0;
    let show_multi_hint = view.window_width >= 900.0;
    let footer_h = view.compute_footer_height_px();
    let mono = cached_mono_font_family();

    let mut hints: Vec<(String, String)> = vec![
        ("Alt+1..9".to_string(), view.tr("hintQuickPaste")),
        ("Enter".to_string(), view.tr("hintPaste")),
        ("Shift+Enter".to_string(), view.tr("hintPlainText")),
    ];
    if show_multi_hint {
        hints.push(("Ctrl/Shift+Click".to_string(), view.tr("hintMultiSelect")));
    }
    hints.push((view.tr("hintDragKey"), view.tr("hintDragPaste")));
    hints.push(("Esc".to_string(), view.tr("hintClose")));

    let persisted = view.tr("persistedBadge");
    let build_hint_pairs = |items: Vec<(String, String)>| {
        h_dir()
            .gap(spx(if wide { 8.0 } else { 5.0 }))
            .items_center()
            .overflow_hidden()
            .children(items.into_iter().map(|(k, desc)| {
                h_dir()
                    .gap(spx(4.0))
                    .items_center()
                    .child(
                        div()
                            .px(spx(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(pal.bg_elevated)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .font_family(mono.clone())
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
