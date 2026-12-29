// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/overlays.rs — 剪贴板全部浮层与弹窗层
//
// 组成：
//   1. 右键上下文菜单（含 #464 图标分化：`file-pen-line` 编辑备注 / `pencil` 重新标注 + 置顶四元调序；
//      白名单 #4 无分组入口；支持单次右键跨卡片瞬切菜单与滚轮透传收起）；
//   2. 备注编辑弹窗（严格走 `ui_primitives::t3k_input`，标题图标 `"file-pen-line"`）；
//   3. 5 秒即时撤销条（回收站软删撤销 + Ctrl+Z）；
//   4. 瞬态微晶 Toast 与悬浮 Tooltip；
//   5. 8 向无边框缩放边缘热区（N/S/W/E/NW/NE/SW/SE）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{
    fpx, spx, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEAD, WEIGHT_BODY, WEIGHT_STRONG,
};
use crate::ui_primitives::{
    floating_shadows, t3k_input, BTN_H_STANDARD, R_CARD, R_CONTROL, R_OVERLAY,
};

use super::{win32_bridge, ClipPalette, ClipboardAppView};

pub fn render_all_overlays(
    view: &ClipboardAppView,
    pal: ClipPalette,
    undo_text: &str,
    cx: &mut Context<ClipboardAppView>,
) -> Vec<AnyElement> {
    let mut layers: Vec<AnyElement> = Vec::new();

    if !view.maximized && !view.size_locked && !view.bounds_locked {
        layers.extend(render_resize_edge_hotzones(cx));
    }

    if view.ctx_menu.open {
        layers.push(render_context_menu(view, pal, cx));
    }

    if view.editing_note_item_id != 0 {
        layers.push(render_note_editor_modal(view, pal, cx));
    }

    if view.trash.undo_toast_visible && !view.trash.trash_mode {
        layers.push(render_undo_toast(view, pal, undo_text, cx));
    }

    if !view.toast_text.is_empty() {
        layers.push(render_transient_toast(view, pal));
    }

    if let Some(tip) = view.tooltip.as_ref() {
        layers.push(render_hover_tooltip(view, tip.text.as_str(), tip.x, tip.y, pal));
    }

    layers
}

/// 若本地化菜单文案末尾已携带短快捷键括号（如 `"编辑备注 (F2)"` / `"移至最顶 (Alt+Home)"`），
/// 拆分为纯动作标题与右侧独立快捷键提示，消除双份重复并对齐专业桌面菜单秩序。
fn split_trailing_shortcut_hint(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    let Some(body) = trimmed.strip_suffix(')') else {
        return (trimmed.to_string(), None);
    };
    let Some(open_idx) = body.rfind('(') else {
        return (trimmed.to_string(), None);
    };
    let inside = body[open_idx + 1..].trim();
    let prefix = body[..open_idx].trim();
    if prefix.is_empty() || inside.is_empty() || inside.chars().count() > 16 {
        return (trimmed.to_string(), None);
    }
    let looks_like_shortcut = inside.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '/' | ' ' | '↑' | '↓' | '←' | '→')
    });
    if !looks_like_shortcut {
        return (trimmed.to_string(), None);
    }
    (prefix.to_string(), Some(inside.to_string()))
}

#[allow(clippy::too_many_arguments)]
fn ctx_menu_row(
    id: impl Into<SharedString>,
    icon: &str,
    label: String,
    shortcut: Option<&str>,
    danger: bool,
    disabled: bool,
    pal: ClipPalette,
    row_h: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let (display_label, extracted_kbd) = split_trailing_shortcut_hint(&label);
    let kbd_hint = shortcut
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(extracted_kbd);
    let fg = if disabled {
        pal.text_muted
    } else if danger {
        pal.danger
    } else {
        pal.text_primary
    };
    let kbd_fg = if !disabled && danger {
        pal.danger
    } else {
        pal.text_muted
    };
    h_dir()
        .id(id.into())
        .w_full()
        .h(px(row_h))
        .px(spx(10.0))
        .gap(spx(8.0))
        .items_center()
        .rounded(px(R_CONTROL))
        .text_color(fg)
        .text_size(fpx(TYPE_BODY))
        .font_weight(WEIGHT_BODY)
        .when(!disabled, |el| {
            el.cursor_pointer().hover(move |s| {
                s.bg(if danger {
                    pal.danger_soft
                } else {
                    pal.card_hover_bg
                })
            })
        })
        .child(
            div()
                .flex_shrink_0()
                .child(
                    lucide_svg(icon, (row_h * 0.50).round()).text_color(if disabled {
                        pal.text_muted
                    } else if danger {
                        pal.danger
                    } else {
                        pal.text_secondary
                    }),
                ),
        )
        .child(div().flex_1().min_w_0().truncate().child(display_label))
        .when_some(kbd_hint, |row, kbd| {
            row.child(
                div()
                    .flex_shrink_0()
                    .font_family(cached_mono_font_family())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(WEIGHT_STRONG)
                    .text_color(kbd_fg)
                    .child(kbd),
            )
        })
}

fn render_context_menu(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let cm = &view.ctx_menu;
    let menu_w = view.sc(236.0);
    let row_h = view.sc(29.0);

    div()
        .id("clip-ctx-backdrop")
        .absolute()
        .inset_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, win, cx| {
                this.ctx_menu.open = false;
                if this.window_focused {
                    win.focus(&this.focus_handle, cx);
                }
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, _win, cx| {
                // 对齐 main:clipboard.slint:2803：右键菜单展开期右键点中另一张卡片单次瞬切新菜单
                let mx = f32::from(ev.position.x);
                let my = f32::from(ev.position.y);
                if let Some(row) = this.hit_test_list_row_at_window_pos(mx, my) {
                    this.open_context_menu_for_row(row, mx, my, cx);
                } else {
                    this.ctx_menu.open = false;
                    cx.notify();
                }
            }),
        )
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _win, cx| {
            // 滚轮滚动时自动收起右键菜单并立即透传给列表平滑滚动
            this.ctx_menu.open = false;
            let rh = this.row_height_px();
            let dy = match ev.delta {
                ScrollDelta::Lines(pt) => pt.y * rh * 1.35,
                ScrollDelta::Pixels(pt) => f32::from(pt.y),
            };
            this.on_list_scroll_delta(dy, cx);
        }))
        .child(
            // 外层绝对定位外壳严禁与滚动条混用（Rule 5）
            div()
                .id("clip-ctx-shell")
                .absolute()
                .left(px(cm.x))
                .top(px(cm.y))
                .w(px(menu_w))
                .p(spx(5.0))
                .rounded(px(R_OVERLAY))
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.border_strong)
                .shadow(floating_shadows(pal.dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(2.0))
                        .when(view.trash.trash_mode, |col| {
                            col.child(
                                ctx_menu_row(
                                    "ctx-restore",
                                    "rotate-ccw",
                                    view.tr("trashRestoreBtn"),
                                    Some("Enter"),
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("restore", win, cx);
                                })),
                            )
                            .child(
                                ctx_menu_row(
                                    "ctx-purge",
                                    "trash-2",
                                    view.tr("trashPurgeBtn"),
                                    Some("Del"),
                                    true,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("purge", win, cx);
                                })),
                            )
                        })
                        .when(!view.trash.trash_mode, |col| {
                            col.child(
                                ctx_menu_row(
                                    "ctx-paste",
                                    "clipboard",
                                    view.tr("actionPaste"),
                                    Some("Enter"),
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("paste", win, cx);
                                })),
                            )
                            .when(cm.has_rich, |c| {
                                c.child(
                                    ctx_menu_row(
                                        "ctx-paste-plain",
                                        "file-text",
                                        view.tr("actionPastePlain"),
                                        Some("Shift+Enter"),
                                        false,
                                        false,
                                        pal,
                                        row_h,
                                    )
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.execute_context_menu_action("pastePlain", win, cx);
                                    })),
                                )
                            })
                            .child(
                                ctx_menu_row(
                                    "ctx-copy",
                                    "copy",
                                    view.tr("actionCopyOnly"),
                                    Some("Ctrl+C"),
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("copy", win, cx);
                                })),
                            )
                            .when(cm.can_pin_screen, |c| {
                                c.child(
                                    ctx_menu_row(
                                        "ctx-pin-screen",
                                        "sticky-note",
                                        view.tr("actionPinToScreen"),
                                        None,
                                        false,
                                        false,
                                        pal,
                                        row_h,
                                    )
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.execute_context_menu_action("pinScreen", win, cx);
                                    })),
                                )
                            })
                            // #464 重新标注入口：严格使用 "pencil"
                            .when(cm.is_image, |c| {
                                c.child(
                                    ctx_menu_row(
                                        "ctx-reannotate",
                                        "pencil",
                                        view.tr("reannotateImageBtn"),
                                        None,
                                        false,
                                        false,
                                        pal,
                                        row_h,
                                    )
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.execute_context_menu_action("reannotate", win, cx);
                                    })),
                                )
                            })
                            .child(
                                ctx_menu_row(
                                    "ctx-queue",
                                    "list-ordered",
                                    view.tr("actionAddToQueue"),
                                    Some("Q"),
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("queue", win, cx);
                                })),
                            )
                            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
                            // #464 编辑备注入口：严格使用 "file-pen-line"（自动从译文提取 F2 至右侧快捷键列）
                            .child(
                                ctx_menu_row(
                                    "ctx-edit-note",
                                    "file-pen-line",
                                    view.tr("actionEditNote"),
                                    None,
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("editNote", win, cx);
                                })),
                            )
                            .child(
                                ctx_menu_row(
                                    "ctx-pin",
                                    if cm.pinned { "pin-off" } else { "pin" },
                                    view.tr(if cm.pinned {
                                        "actionUnpin"
                                    } else {
                                        "actionPin"
                                    }),
                                    None,
                                    false,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("pin", win, cx);
                                })),
                            )
                            // 置顶调序三连项（自动从译文提取 Alt+Home / Alt+↑ / Alt+↓ 至右侧快捷键列）
                            .when(cm.show_pin_order, |c| {
                                c.child(
                                    ctx_menu_row(
                                        "ctx-pin-top",
                                        "arrow-up-to-line",
                                        view.tr("actionPinMoveTop"),
                                        None,
                                        false,
                                        !cm.can_pin_top,
                                        pal,
                                        row_h,
                                    )
                                    .when(cm.can_pin_top, |r| {
                                        r.on_click(cx.listener(|this, _, win, cx| {
                                            this.execute_context_menu_action("pinMoveTop", win, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    ctx_menu_row(
                                        "ctx-pin-up",
                                        "arrow-up",
                                        view.tr("actionPinMoveUp"),
                                        None,
                                        false,
                                        !cm.can_pin_up,
                                        pal,
                                        row_h,
                                    )
                                    .when(cm.can_pin_up, |r| {
                                        r.on_click(cx.listener(|this, _, win, cx| {
                                            this.execute_context_menu_action("pinMoveUp", win, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    ctx_menu_row(
                                        "ctx-pin-down",
                                        "arrow-down",
                                        view.tr("actionPinMoveDown"),
                                        None,
                                        false,
                                        !cm.can_pin_down,
                                        pal,
                                        row_h,
                                    )
                                    .when(cm.can_pin_down, |r| {
                                        r.on_click(cx.listener(|this, _, win, cx| {
                                            this.execute_context_menu_action(
                                                "pinMoveDown",
                                                win,
                                                cx,
                                            );
                                        }))
                                    }),
                                )
                            })
                            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
                            .child(
                                ctx_menu_row(
                                    "ctx-delete",
                                    "trash-2",
                                    view.tr("actionDelete"),
                                    Some("Del"),
                                    true,
                                    false,
                                    pal,
                                    row_h,
                                )
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.execute_context_menu_action("delete", win, cx);
                                })),
                            )
                        }),
                ),
        )
        .into_any_element()
}

/// 备注编辑弹窗（#464 标题图标严格使用 `"file-pen-line"`，输入框走 `ui_primitives::t3k_input`）
fn render_note_editor_modal(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let btn_h = view.sc(28.0);

    div()
        .id("clip-note-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, if pal.dark { 0.45 } else { 0.25 }))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, win, cx| {
                this.editing_note_item_id = 0;
                if this.window_focused {
                    win.focus(&this.focus_handle, cx);
                }
                cx.notify();
            }),
        )
        .child(
            div()
                .id("clip-note-modal-card")
                .w(px(view.sc(360.0)))
                .p(spx(14.0))
                .rounded(px(R_OVERLAY))
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.border_strong)
                .shadow(floating_shadows(pal.dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    v_flex()
                        .w_full()
                        .gap(spx(10.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .gap(spx(6.0))
                                .child(
                                    div()
                                        .child(lucide_svg("file-pen-line", view.sc(15.0)).text_color(pal.accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(fpx(TYPE_SUBHEAD))
                                        .font_weight(WEIGHT_STRONG)
                                        .text_color(pal.text_primary)
                                        .child(view.tr("actionEditNote")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .child(t3k_input(&view.note_input, BTN_H_STANDARD)),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .gap(spx(8.0))
                                .justify_end()
                                .child(
                                    div()
                                        .id("clip-note-cancel")
                                        .h(px(btn_h))
                                        .px(spx(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.bg_elevated)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(WEIGHT_BODY)
                                        .text_color(pal.text_primary)
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            this.editing_note_item_id = 0;
                                            if this.window_focused {
                                                win.focus(&this.focus_handle, cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child(view.tr("actionCancelEdit")),
                                )
                                .child(
                                    div()
                                        .id("clip-note-save")
                                        .h(px(btn_h))
                                        .px(spx(14.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(WEIGHT_STRONG)
                                        .text_color(pal.text_on_accent)
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            let note = this.note_input.read(cx).value().to_string();
                                            this.submit_editing_note(note, win, cx);
                                        }))
                                        .child(view.tr("actionSaveEdit")),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn render_undo_toast(
    view: &ClipboardAppView,
    pal: ClipPalette,
    undo_text: &str,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let text = undo_text.to_string();
    div()
        .id("clip-undo-toast-wrap")
        .absolute()
        .bottom(spx(30.0))
        .left(px(0.0))
        .right(px(0.0))
        .flex()
        .justify_center()
        .child(
            h_dir()
                .id("clip-undo-toast")
                .px(spx(12.0))
                .py(spx(6.0))
                .gap(spx(10.0))
                .items_center()
                .rounded(px(R_CARD))
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.accent)
                .shadow(floating_shadows(pal.dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(fpx(TYPE_BODY))
                        .font_weight(WEIGHT_BODY)
                        .text_color(pal.text_primary)
                        .child(text),
                )
                .child(
                    div()
                        .id("clip-undo-btn")
                        .px(spx(8.0))
                        .py(px(3.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.accent)
                        .text_color(pal.text_on_accent)
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_undo_trash(cx);
                        }))
                        .child(view.tr("undoActionBtn")),
                )
                .child(
                    div()
                        .id("clip-undo-dismiss")
                        .size(px(view.sc(18.0)))
                        .rounded(px(R_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(pal.text_muted)
                        .hover(move |s| s.bg(pal.card_hover_bg))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss_undo_toast(cx);
                        }))
                        .child(lucide_svg("x", view.sc(11.0)).text_color(pal.text_muted)),
                ),
        )
        .into_any_element()
}

fn render_transient_toast(view: &ClipboardAppView, pal: ClipPalette) -> AnyElement {
    let bottom_off = if view.trash.undo_toast_visible {
        view.sc(72.0)
    } else {
        view.sc(30.0)
    };
    div()
        .id("clip-toast-wrap")
        .absolute()
        .bottom(px(bottom_off))
        .left(px(0.0))
        .right(px(0.0))
        .flex()
        .justify_center()
        .child(
            div()
                .px(spx(12.0))
                .py(spx(5.0))
                .rounded(px(R_CARD))
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.border_strong)
                .shadow(floating_shadows(pal.dark))
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_STRONG)
                .text_color(pal.text_primary)
                .child(view.toast_text.clone()),
        )
        .into_any_element()
}

fn render_hover_tooltip(
    view: &ClipboardAppView,
    text: &str,
    x: f32,
    y: f32,
    pal: ClipPalette,
) -> AnyElement {
    let max_w = (view.window_width - 16.0).max(120.0);
    let est_chars = text.chars().count() as f32;
    let est_w = (est_chars * view.sc(8.0) + view.sc(24.0)).clamp(view.sc(64.0), max_w);
    let clamped_x = (x - est_w * 0.5).clamp(8.0, (view.window_width - est_w - 8.0).max(8.0));
    let clamped_y = y.clamp(8.0, (view.window_height - view.sc(34.0)).max(8.0));
    div()
        .id("clip-tooltip")
        .absolute()
        .left(px(clamped_x))
        .top(px(clamped_y))
        .max_w(px(max_w))
        .px(spx(10.0))
        .py(spx(5.0))
        .rounded(px(R_CONTROL))
        .bg(pal.overlay_bg)
        .border_1()
        .border_color(pal.border_strong)
        .shadow(floating_shadows(pal.dark))
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(WEIGHT_STRONG)
        .text_color(pal.text_primary)
        .truncate()
        .child(text.to_string())
        .into_any_element()
}

/// 8 向无边框缩放边缘热区（SC_SIZE 1=W, 2=E, 3=N, 4=NW, 5=NE, 6=S, 7=SW, 8=SE）
fn render_resize_edge_hotzones(cx: &mut Context<ClipboardAppView>) -> Vec<AnyElement> {
    let edge = px(5.0);
    let corner = px(10.0);
    let bind = |dir: i32| {
        cx.listener(move |this, _, _, cx| {
            if !this.maximized && !this.size_locked && !this.bounds_locked {
                cx.stop_propagation();
                win32_bridge::begin_window_drag_resize(win32_bridge::active_hwnd(), dir);
            }
        })
    };

    vec![
        div()
            .id("clip-rz-w")
            .absolute()
            .left(px(0.0))
            .top(corner)
            .bottom(corner)
            .w(edge)
            .cursor_ew_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_W))
            .into_any_element(),
        div()
            .id("clip-rz-e")
            .absolute()
            .right(px(0.0))
            .top(corner)
            .bottom(corner)
            .w(edge)
            .cursor_ew_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_E))
            .into_any_element(),
        div()
            .id("clip-rz-n")
            .absolute()
            .top(px(0.0))
            .left(corner)
            .right(corner)
            .h(edge)
            .cursor_ns_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_N))
            .into_any_element(),
        div()
            .id("clip-rz-s")
            .absolute()
            .bottom(px(0.0))
            .left(corner)
            .right(corner)
            .h(edge)
            .cursor_ns_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_S))
            .into_any_element(),
        div()
            .id("clip-rz-nw")
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size(corner)
            .cursor_nwse_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_NW))
            .into_any_element(),
        div()
            .id("clip-rz-ne")
            .absolute()
            .top(px(0.0))
            .right(px(0.0))
            .size(corner)
            .cursor_nesw_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_NE))
            .into_any_element(),
        div()
            .id("clip-rz-sw")
            .absolute()
            .bottom(px(0.0))
            .left(px(0.0))
            .size(corner)
            .cursor_nesw_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_SW))
            .into_any_element(),
        div()
            .id("clip-rz-se")
            .absolute()
            .bottom(px(0.0))
            .right(px(0.0))
            .size(corner)
            .cursor_nwse_resize()
            .on_mouse_down(MouseButton::Left, bind(win32_bridge::RESIZE_DIR_SE))
            .into_any_element(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_trailing_shortcut_hint_extracts_embedded_key_without_duplication() {
        assert_eq!(
            split_trailing_shortcut_hint("编辑备注 (F2)"),
            ("编辑备注".to_string(), Some("F2".to_string()))
        );
        assert_eq!(
            split_trailing_shortcut_hint("Move to Top (Alt+Home)"),
            ("Move to Top".to_string(), Some("Alt+Home".to_string()))
        );
        assert_eq!(
            split_trailing_shortcut_hint("上移一位 (Alt+↑)"),
            ("上移一位".to_string(), Some("Alt+↑".to_string()))
        );
        assert_eq!(
            split_trailing_shortcut_hint("粘贴"),
            ("粘贴".to_string(), None)
        );
        assert_eq!(
            split_trailing_shortcut_hint("备注 (包含中文说明)"),
            ("备注 (包含中文说明)".to_string(), None)
        );
    }
}
