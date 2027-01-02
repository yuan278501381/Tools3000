// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/header_bars.rs — 剪贴板顶栏（8px 拖窗手柄带 + 标题 + 同心焦点环搜索框 + 精简窗控）
//                                  / 6 分类过滤栏（队列、多选、密度、回收站；白名单 #4 无分组入口）
//                                  / #450 密度微引导 / 回收站横幅 / 粘贴队列条 / 批量栏 / 6 组底栏
//
// 严格遵守：
//   - 全部输入框走 `ui_primitives::t3k_input_bare`（0 裸 `Input::new(`）；
//   - 全部文字字号走 `fpx(TYPE_*)`，字重 >= `WEIGHT_BODY`（0 `FontWeight::NORMAL`）；
//   - 0 原生 Unicode Emoji，0 视图层裸中文，100% Lucide 矢量图标与 16 语种词典；
//   - 严守 Rule-C2（绝不无保护组合 `.flex_shrink_0()` + `.whitespace_nowrap()`）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, Context, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use serde_json::json;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::responsive_primitives::ContainerMetrics;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{
    fpx, spx, TypographyExt, TYPE_CAPTION, TYPE_SUBHEAD, WEIGHT_BODY, WEIGHT_STRONG,
};
use crate::ui_primitives::{t3k_input_bare, R_CHIP, R_CONTROL};

use super::role_host::emit_clipboard_action;
use super::{win32_bridge, ClipPalette, ClipboardAppView};

#[path = "header_bars_secondary.rs"]
mod secondary;
pub use secondary::{render_batch_selection_bar, render_footer_hints, render_trash_banner};

pub(super) fn header_icon_btn(
    id: impl Into<SharedString>,
    icon: &str,
    active: bool,
    danger: bool,
    pal: ClipPalette,
    size_px: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    header_icon_btn_styled(id, icon, active, danger, danger, pal, size_px)
}

fn header_icon_btn_styled(
    id: impl Into<SharedString>,
    icon: &str,
    active: bool,
    danger: bool,
    hover_danger: bool,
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
            s.bg(if hover_danger {
                pal.danger_soft
            } else {
                pal.card_hover_bg
            })
            .text_color(if hover_danger {
                pal.danger
            } else {
                pal.text_primary
            })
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TopBarLayoutPlan {
    pub(crate) show_title_text: bool,
    pub(crate) title_max_w: f32,
    pub(crate) show_fixed_btn: bool,
    pub(crate) show_right_divider: bool,
    pub(crate) btn_sz: f32,
    pub(crate) pad_x: f32,
    pub(crate) row_gap: f32,
    pub(crate) btn_gap: f32,
    pub(crate) confirm_clear_max_w: f32,
    pub(crate) trash_pad_x: f32,
    pub(crate) trash_gap: f32,
    pub(crate) trash_icon_sz: f32,
    pub(crate) trash_btn_est_w: f32,
    pub(crate) search_box_pad_x: f32,
    pub(crate) search_box_gap: f32,
    pub(crate) search_icon_sz: f32,
    pub(crate) search_min_w: f32,
    pub(crate) search_slot_budget_px: f32,
    pub(crate) left_cluster_est_w: f32,
    pub(crate) right_cluster_est_w: f32,
    pub(crate) total_min_required_w: f32,
}

fn estimate_trash_badge_chars(trash_count: u64) -> usize {
    if trash_count == 0 {
        0
    } else if trash_count < 10 {
        1
    } else if trash_count <= 99 {
        2
    } else {
        3 // "99+"
    }
}

/// 纯函数计算顶栏弹性尺寸计划：确保高缩放 (`1.5x`) + 极窄 (`380px`) + 长标题 (`pt-BR`) +
/// `minimal_mode` 含回收站角标 (`"99"` / `"99+"`) + 确认清空状态下，右侧固定/关闭按钮 100% 不被裁切。
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_top_bar_layout_plan(
    window_width: f32,
    effective_scale: f32,
    show_preview_btn: bool,
    clear_confirm: bool,
    has_clearable: bool,
    show_minimal_trash: bool,
    trash_count: u64,
    size_locked: bool,
) -> TopBarLayoutPlan {
    let scale = effective_scale.max(1.0);
    let metrics = ContainerMetrics::from_logical(window_width, scale);
    let eff_logical_w = metrics.effective_width;
    let ultra_compact = metrics.is_ultra_compact();

    let pad_x = if eff_logical_w < 460.0 {
        if ultra_compact { 5.0 } else { 8.0 }
    } else {
        12.0 * scale
    };
    let row_gap = if eff_logical_w < 460.0 {
        if ultra_compact { 4.0 } else { 6.0 }
    } else {
        8.0 * scale
    };
    let btn_gap = if ultra_compact { 2.0 } else { 3.0 * scale };
    let btn_sz = if ultra_compact {
        if eff_logical_w < 300.0 {
            26.0
        } else {
            (26.0 * scale).min(28.0)
        }
    } else {
        (28.0 * scale).round()
    };

    let show_title_text = eff_logical_w >= 480.0 && !clear_confirm;
    let title_max_w = if eff_logical_w >= 640.0 {
        (132.0 * scale).round()
    } else {
        (92.0 * scale).round()
    };
    let show_fixed_btn = eff_logical_w >= 430.0;
    let confirm_clear_max_w = if ultra_compact && show_minimal_trash && trash_count > 0 {
        56.0
    } else if eff_logical_w < 460.0 {
        68.0
    } else {
        (108.0 * scale).round()
    };

    let icon_w = (16.0 * scale).round().min(22.0);
    let left_cluster_est_w = if show_title_text {
        icon_w + (6.0 * scale).round() + title_max_w
    } else {
        icon_w
    };

    let badge_chars = if show_minimal_trash {
        estimate_trash_badge_chars(trash_count)
    } else {
        0
    };
    let trash_pad_x = if ultra_compact {
        4.0
    } else if badge_chars == 0 {
        (6.0 * scale).round()
    } else {
        (7.0 * scale).round()
    };
    let trash_gap = if badge_chars == 0 {
        0.0
    } else if ultra_compact {
        2.0
    } else {
        (3.0 * scale).round()
    };
    let trash_icon_sz = if ultra_compact {
        (btn_sz * 0.50).round().max(12.0)
    } else {
        (14.0 * scale).round()
    };
    let badge_font_px = (TYPE_CAPTION * scale).round().max(TYPE_CAPTION);
    let trash_badge_w = if badge_chars == 0 {
        0.0
    } else {
        (badge_chars as f32) * (badge_font_px * 0.72).ceil() + 4.0
    };
    let trash_btn_est_w = if show_minimal_trash {
        (trash_pad_x * 2.0 + trash_icon_sz + trash_gap + trash_badge_w).max(btn_sz)
    } else {
        0.0
    };

    let show_right_divider = !ultra_compact && (has_clearable || show_minimal_trash);
    let search_box_pad_x = if ultra_compact {
        6.0
    } else {
        (9.0 * scale).round()
    };
    let search_box_gap = if ultra_compact {
        4.0
    } else {
        (6.0 * scale).round()
    };
    let search_icon_sz = if ultra_compact {
        14.0
    } else {
        (14.0 * scale).round()
    };

    let mut icon_btns = 3usize; // 简洁 + 置顶 + 关闭
    if !size_locked {
        icon_btns += 1; // 最大化
    }
    if show_preview_btn {
        icon_btns += 1;
    }
    if show_fixed_btn {
        icon_btns += 1;
    }
    if has_clearable && !clear_confirm {
        icon_btns += 1;
    }

    let mut right_elems = icon_btns;
    let mut right_cluster_est_w = (icon_btns as f32) * btn_sz;
    if has_clearable && clear_confirm {
        right_elems += 1;
        right_cluster_est_w += confirm_clear_max_w;
    }
    if show_minimal_trash {
        right_elems += 1;
        right_cluster_est_w += trash_btn_est_w;
    }
    if show_right_divider {
        right_elems += 1;
        right_cluster_est_w += 1.0 + 2.0 * (2.0 * scale).round();
    }
    right_cluster_est_w += (right_elems.saturating_sub(1) as f32) * btn_gap;

    let search_slot_budget_px =
        (window_width - pad_x * 2.0 - row_gap * 2.0 - left_cluster_est_w - right_cluster_est_w)
            .max(0.0);
    let base_search_min = (116.0 * scale).round();
    let search_min_w = if search_slot_budget_px < base_search_min {
        search_slot_budget_px.max(search_slot_budget_px.min(48.0))
    } else {
        base_search_min
    };
    let total_min_required_w =
        pad_x * 2.0 + row_gap * 2.0 + left_cluster_est_w + search_min_w + right_cluster_est_w;

    TopBarLayoutPlan {
        show_title_text,
        title_max_w,
        show_fixed_btn,
        show_right_divider,
        btn_sz,
        pad_x,
        row_gap,
        btn_gap,
        confirm_clear_max_w,
        trash_pad_x,
        trash_gap,
        trash_icon_sz,
        trash_btn_est_w,
        search_box_pad_x,
        search_box_gap,
        search_icon_sz,
        search_min_w,
        search_slot_budget_px,
        left_cluster_est_w,
        right_cluster_est_w,
        total_min_required_w,
    }
}

/// 纯函数：与 `render_top_bar` 同源计算顶栏搜索框客户区逻辑矩形 `(left, top, right, bottom)`，
/// 供 `WM_MOUSEACTIVATE` 在无焦悬浮态精准放行点击搜索框真激活（并自动适配 RTL 镜像与窄屏折叠）。
pub(crate) fn compute_top_bar_search_rect_logical(
    window_width: f32,
    effective_scale: f32,
    plan: &TopBarLayoutPlan,
    is_rtl: bool,
) -> (f32, f32, f32, f32) {
    let scale = effective_scale.max(1.0);
    let bar_h = (48.0 * scale).round().max(1.0);
    let icon_w = (16.0 * scale).round().min(22.0);
    // 标题实际渲染宽度通常短于 title_max_w（如中文「历史剪贴板」约 65px），取保守左缘防漏判搜索框左侧点击
    let title_min_w = if plan.show_title_text {
        (56.0 * scale).round()
    } else {
        0.0
    };
    let left_offset = plan.pad_x + icon_w + title_min_w + plan.row_gap;
    let right_margin = plan.pad_x + plan.right_cluster_est_w + plan.row_gap;
    let (l, r) = if is_rtl {
        let rtl_l = right_margin;
        let rtl_r = (window_width - left_offset).max(rtl_l + 48.0);
        (rtl_l, rtl_r)
    } else {
        let ltr_l = left_offset;
        let ltr_r = (window_width - right_margin).max(ltr_l + 48.0);
        (ltr_l, ltr_r)
    };
    (l.max(0.0), 8.0, r.min(window_width), bar_h)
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
    let show_preview = view.show_preview_pane_effective();
    let narrow_mode = view.window_width <= 540.0;
    let has_clearable = !view.trash.trash_mode && view.total_count > view.pinned_count;
    let search_focused = view.search_input.read(cx).focus_handle(cx).is_focused(window);
    let show_minimal_trash = view.settings.minimal_mode
        && (view.trash.retention_days > 0 || view.trash.trash_count > 0 || view.trash.trash_mode);
    let plan = resolve_top_bar_layout_plan(
        view.window_width,
        view.effective_ui_scale,
        !narrow_mode,
        view.clear_history_confirm,
        has_clearable,
        show_minimal_trash,
        view.trash.trash_count,
        view.size_locked,
    );
    let btn_sz = plan.btn_sz;
    let show_title_text = plan.show_title_text;
    let show_fixed_btn = plan.show_fixed_btn;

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
        .when(!view.bounds_locked && !view.maximized, |bar| bar.cursor_grab())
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
        // 顶部 10px 专有拖窗手柄带（配合 4 DIP 顶边缩放热区，留出完整 6+ DIP 纯抓手 + 整栏空白无焦直拖）
        .child(
            div()
                .id("clip-top-drag-strip")
                .w_full()
                .h(px(10.0))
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
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .px(px(plan.pad_x))
                .pb(px(1.0))
                .gap(px(plan.row_gap))
                .items_center()
                // 标题簇（窄屏/高缩放自动让位；长标题 max_w + truncate 防挤压右侧按钮）
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(spx(6.0))
                        .items_center()
                        .child(
                            lucide_svg("clipboard-list", view.sc(16.0).min(22.0))
                                .text_color(pal.text_primary),
                        )
                        .when(show_title_text, |row| {
                            row.child(
                                div()
                                    .max_w(px(plan.title_max_w))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(fpx(TYPE_SUBHEAD))
                                    .font_weight(WEIGHT_STRONG)
                                    .text_color(pal.text_primary)
                                    .child(view.tr("popupTitle")),
                            )
                        }),
                )
                // 同心焦点环搜索框（min_w + overflow_hidden 阻断内层 Input 按占位符固有宽度撑出覆盖右侧按钮）
                .child(
                    div()
                        .id("clip-search-focus-ring")
                        .flex_1()
                        .min_w(px(plan.search_min_w))
                        .overflow_hidden()
                        .p(px(2.0))
                        .rounded(px(R_CONTROL + 2.0))
                        .bg(if search_focused {
                            pal.accent_soft
                        } else {
                            hsla(0.0, 0.0, 0.0, 0.0)
                        })
                        .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, win, cx| {
                            if ev.button == MouseButton::Left {
                                this.focus_search_input_on_pointer_down(win, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _, _, cx| {
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            h_dir()
                                .id("clip-search-box")
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .h(px(view.sc(30.0)))
                                .px(px(plan.search_box_pad_x))
                                .gap(px(plan.search_box_gap))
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
                                        lucide_svg("search", plan.search_icon_sz).text_color(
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
                                        .overflow_hidden()
                                        .child(t3k_input_bare(&view.search_input)),
                                )
                                .when(!view.search_query.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .id("clip-search-clear")
                                            .size(px(view.sc(18.0)))
                                            .flex_shrink_0()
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
                // 右侧精简动作与窗口控制簇（flex_shrink_0 锁定不被搜索框首帧挤压遮挡）
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(px(plan.btn_gap))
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
                                        .max_w(px(plan.confirm_clear_max_w))
                                        .min_w_0()
                                        .truncate()
                                        .px(spx(6.0))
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
                                    .min_w(px(btn_sz))
                                    .px(px(plan.trash_pad_x))
                                    .gap(px(plan.trash_gap))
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
                                            plan.trash_icon_sz,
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
                        // 1px 分隔竖线（极窄高缩放自动折叠非核心装饰）
                        .when(plan.show_right_divider, |row| {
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
                        // 关闭 (0ms 隐藏，悬停 danger 态；单次 hover 严防 GPUI 0.3 `hover style already set` panic)
                        .child(
                            header_icon_btn_styled(
                                "clip-btn-close",
                                "x",
                                false,
                                false,
                                true,
                                pal,
                                btn_sz,
                            )
                            .tooltip(move |w, cx| Tooltip::new(tip_close.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.request_hide_window(cx);
                            })),
                        ),
                ),
        )
}

/// 6 分类过滤栏（回归 `main:clipboard.slint` 布局，白名单 #4 零分组入口）：
/// 左侧 6 分类胶囊 + 空白区拖窗 + 右侧隐藏置顶/队列/多选/密度/计数/回收站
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
    let tip_trash = view.tr(if view.trash.trash_mode {
        "trashExitTooltip"
    } else {
        "trashTooltip"
    });
    let count_badge = if !view.trash.trash_mode
        && view.filter_kind == "all"
        && view.search_query.trim().is_empty()
    {
        if view.settings.max_items == 0 {
            format!("{} / ∞", view.matched_count)
        } else {
            format!("{} / {}", view.matched_count, view.settings.max_items)
        }
    } else {
        view.tr_fmt(
            "totalCountBadge",
            &[("count", &view.matched_count.to_string())],
        )
    };
    let non_pinned_total = view.total_count.saturating_sub(view.pinned_count);
    let near_capacity = !view.trash.trash_mode
        && view.settings.max_items > 0
        && non_pinned_total.saturating_mul(10) >= (view.settings.max_items as u64).saturating_mul(9);
    let count_tooltip = if view.trash.trash_mode {
        count_badge.clone()
    } else if view.settings.max_items == 0 {
        view.tr_fmt(
            "capacityUnlimitedTip",
            &[
                ("total", &view.total_count.to_string()),
                ("pinned", &view.pinned_count.to_string()),
            ],
        )
    } else {
        view.tr_fmt(
            "capacityLimitTip",
            &[
                ("normal", &non_pinned_total.to_string()),
                ("max", &view.settings.max_items.to_string()),
                ("pinned", &view.pinned_count.to_string()),
            ],
        )
    };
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
                // 匹配总数 / 容量上限指示
                .child(
                    div()
                        .id("clip-count-capacity-badge")
                        .px(spx(3.0))
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(if near_capacity {
                            pal.warning
                        } else {
                            pal.text_secondary
                        })
                        .tabular_nums()
                        .tooltip(move |w, cx| Tooltip::new(count_tooltip.clone()).build(w, cx))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_search_input_containers_enforce_shrink_and_overflow_bounds() {
        let src = include_str!("header_bars.rs");
        // 1. 左侧标题簇与右侧按钮簇必须显式 .flex_shrink_0()
        let top_bar_start = src
            .find("pub fn render_top_bar(")
            .expect("render_top_bar exists");
        let filter_bar_start = src
            .find("pub fn render_filter_bar(")
            .expect("render_filter_bar exists");
        let top_bar_src = &src[top_bar_start..filter_bar_start];

        assert!(
            top_bar_src.matches(".flex_shrink_0()").count() >= 3,
            "left title cluster, search icon/clear, and right action cluster must declare flex_shrink_0"
        );
        // 2. 标题文本必须带 .max_w(...) 与 .truncate()，防止长语种（如 pt-BR）撑挤右侧按钮
        assert!(top_bar_src.contains(".max_w(px(plan.title_max_w))"));
        assert!(top_bar_src.contains(".truncate()"));

        // 3. clip-search-focus-ring 必须包含 min_w 与 overflow_hidden()
        let ring_idx = top_bar_src
            .find("\"clip-search-focus-ring\"")
            .expect("clip-search-focus-ring exists");
        let box_idx = top_bar_src
            .find("\"clip-search-box\"")
            .expect("clip-search-box exists");
        let ring_block = &top_bar_src[ring_idx..box_idx];
        assert!(ring_block.contains(".min_w(px(plan.search_min_w))"));
        assert!(ring_block.contains(".overflow_hidden()"));

        // 4. t3k_input_bare(&view.search_input) 包裹容器必须包含 flex_1().min_w_0() 与 overflow_hidden()
        let input_pos = top_bar_src
            .find("t3k_input_bare(&view.search_input)")
            .expect("t3k_input_bare(&view.search_input) exists");
        let input_host_slice = &top_bar_src[box_idx..input_pos];
        assert!(input_host_slice.contains(".flex_1()"));
        assert!(input_host_slice.contains(".min_w_0()"));
        assert!(input_host_slice.contains(".overflow_hidden()"));

        // 5. 常规宽度 (380..=1200 @ 1.0x) 搜索框槽位预算始终 >= 116px 且右侧按钮不溢出
        for w in [380.0_f32, 429.0, 430.0, 479.0, 480.0, 540.0, 760.0, 1200.0] {
            let plan =
                resolve_top_bar_layout_plan(w, 1.0, w > 540.0, false, true, false, 0, false);
            assert!(
                plan.search_slot_budget_px >= 116.0,
                "at window width {w}px search slot budget {}px must be >= 116px",
                plan.search_slot_budget_px
            );
            assert_eq!(plan.search_min_w, 116.0);
            assert!(plan.total_min_required_w <= w);
        }

        // 6. 极窄高缩放 (380px @ 1.5x + minimal_mode + trash_count=99 / 100("99+") + confirm_clear)
        // 右侧固定/最大化/关闭按钮总宽 + 搜索框最小宽 + 左侧标题宽严格 <= 380px 零裁切
        for trash_cnt in [0_u64, 9, 99, 100] {
            let extreme = resolve_top_bar_layout_plan(
                380.0, 1.5, false, true, true, true, trash_cnt, false,
            );
            assert!(!extreme.show_title_text);
            assert!(!extreme.show_right_divider);
            assert!(
                extreme.search_slot_budget_px >= extreme.search_min_w,
                "trash_count={trash_cnt}: budget {} < search_min_w {}",
                extreme.search_slot_budget_px,
                extreme.search_min_w
            );
            assert!(
                extreme.total_min_required_w <= 380.0,
                "trash_count={trash_cnt}: total_min_required_w {} exceeds 380px!",
                extreme.total_min_required_w
            );
            assert!(extreme.search_min_w >= 48.0);
        }
        // "99+" 角标宽度预算必须显著大于空角标（确保按真实角标字符宽度计入 right_cluster_est_w）
        let mini_empty =
            resolve_top_bar_layout_plan(380.0, 1.5, false, true, true, true, 0, false);
        let mini_99_plus =
            resolve_top_bar_layout_plan(380.0, 1.5, false, true, true, true, 100, false);
        assert!(mini_99_plus.trash_btn_est_w > mini_empty.trash_btn_est_w + 20.0);
        assert!(mini_99_plus.right_cluster_est_w > mini_empty.right_cluster_est_w + 15.0);

        // 7. 480px 长标题场景（如 pt-BR）标题被合理限宽，搜索框仍 >= 116px 且按钮零溢出
        let pt_br_narrow =
            resolve_top_bar_layout_plan(480.0, 1.0, false, false, true, false, 0, false);
        assert!(pt_br_narrow.show_title_text);
        assert!(pt_br_narrow.title_max_w <= 96.0);
        assert!(pt_br_narrow.search_slot_budget_px >= 116.0);
        assert!(pt_br_narrow.total_min_required_w <= 480.0);
    }
}
