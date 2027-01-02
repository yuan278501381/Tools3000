// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/detail_pane.rs — 剪贴板右侧详情预览与内联编辑面板
//
// 完整支持 4 类载荷：
//   - image：大图预览 + `#464` 「可编辑图层」徽章 + `"pencil"` 重新标注 / 看图 / 另存 / 贴图 / OCR / 翻译；
//   - color：大色块 + HEX / RGB / HSL 三格式一键复制；
//   - files：安全探测后的结构化文件卡片（缺失标红 + 打开目录 + 一键复制全部路径）；
//   - text：只读正文 + 内联多行编辑（`ui_primitives::t3k_textarea`）+ 拆行入队。
// 严守 `#464`：编辑备注芯片严格使用 `"file-pen-line"`，重新标注按钮严格使用 `"pencil"`。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, AnyElement, Context, ImageSource, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _,
};
use serde_json::json;
use t3k_clipboard_ui_core::domain::{
    count_split_lines, format_bytes_compact, parse_color_formats,
};
use t3k_clipboard_ui_core::pin_drag_out::{is_item_screen_pinnable, PinDragTrigger};
use t3k_clipboard_ui_core::protocol::ClipboardItemDto;

use crate::assets_icons::lucide_svg;
use crate::i18n::h_dir;
use crate::responsive_primitives::ContainerMetrics;
use crate::theme_bridge::cached_mono_font_family;
use crate::typography::{
    fpx, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEAD, WEIGHT_BODY, WEIGHT_STRONG,
};
use crate::ui_primitives::{t3k_textarea, R_CARD, R_CHIP, R_CONTROL};

use super::role_host::emit_clipboard_action;
use super::{hex_to_hsla, ClipPalette, ClipboardAppView, PendingCardDrag};

#[allow(clippy::too_many_arguments)]
fn detail_action_pill(
    id: impl Into<SharedString>,
    icon: &str,
    label: &str,
    primary: bool,
    danger: bool,
    compact_icon_only: bool,
    pal: ClipPalette,
    h_px: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    detail_action_pill_with_shortcut(
        id,
        icon,
        label,
        None,
        primary,
        danger,
        compact_icon_only,
        pal,
        h_px,
    )
}

#[allow(clippy::too_many_arguments)]
fn detail_action_pill_with_shortcut(
    id: impl Into<SharedString>,
    icon: &str,
    label: &str,
    shortcut: Option<&str>,
    primary: bool,
    danger: bool,
    compact_icon_only: bool,
    pal: ClipPalette,
    h_px: f32,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let bg = if primary {
        pal.accent
    } else if danger {
        pal.danger_soft
    } else {
        pal.bg_elevated
    };
    let fg = if primary {
        pal.text_on_accent
    } else if danger {
        pal.danger
    } else {
        pal.text_primary
    };
    let lbl = label.to_string();
    let tip = match shortcut.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sc) if !lbl.is_empty() => format!("{lbl} ({sc})"),
        Some(sc) => sc.to_string(),
        None => lbl.clone(),
    };
    let show_tip = (compact_icon_only || shortcut.is_some()) && !tip.is_empty();
    div()
        .id(id.into())
        .h(px(h_px))
        .px(spx(if compact_icon_only { 7.0 } else { 9.0 }))
        .gap(spx(5.0))
        .rounded(px(R_CONTROL))
        .bg(bg)
        .border_1()
        .border_color(if primary {
            pal.accent
        } else if danger {
            pal.danger
        } else {
            pal.border_subtle
        })
        .text_color(fg)
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(if primary { WEIGHT_STRONG } else { WEIGHT_BODY })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| {
            s.bg(if primary {
                pal.accent
            } else if danger {
                pal.danger_soft
            } else {
                pal.card_hover_bg
            })
        })
        .when(show_tip, |el| {
            el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        })
        .child(lucide_svg(icon, (h_px * 0.50).round()).text_color(fg))
        .when(!compact_icon_only && !lbl.is_empty(), |el| el.child(lbl))
}

pub fn render_detail_pane(
    view: &ClipboardAppView,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let Some(item) = view.detail_item.as_ref() else {
        return v_flex()
            .id("clip-detail-empty")
            .size_full()
            .items_center()
            .justify_center()
            .gap(spx(10.0))
            .px(spx(20.0))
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
                    .child(lucide_svg("clipboard-list", view.sc(22.0)).text_color(pal.text_muted)),
            )
            .child(
                div()
                    .text_size(fpx(TYPE_BODY))
                    .font_weight(WEIGHT_BODY)
                    .text_color(pal.text_muted)
                    .text_center()
                    .child(view.tr("selectItemHint")),
            )
            .into_any_element();
    };

    let detail_w = (view.window_width * (1.0 - view.split_ratio)).max(200.0);
    let detail_metrics = ContainerMetrics::from_logical(detail_w, view.effective_ui_scale);
    let compact_footer = detail_metrics.is_ultra_compact();
    let flex_text_body =
        item.kind == "text" || (item.kind == "color" && view.detail_is_editing);

    v_flex()
        .id("clip-detail-pane")
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(render_detail_header(view, item, pal, cx))
        .child(if flex_text_body {
            // 文本预览/编辑态使用纯弹性 flex_1().min_h_0() 吃满可用高度，消灭硬编码 window_height 误差
            v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .px(spx(12.0))
                .py(spx(10.0))
                .child(render_detail_body(view, item, pal, cx))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_y_scrollbar()
                .px(spx(12.0))
                .py(spx(10.0))
                .child(render_detail_body(view, item, pal, cx))
                .into_any_element()
        })
        .child(render_detail_footer(view, item, compact_footer, pal, cx))
        .into_any_element()
}

fn render_detail_header(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let rtl = view.is_rtl();
    let app_name = view.app_display_name(&item.source_app);
    let app_icon = view.image_handles.get_cached_app_icon(&item.source_app);
    let item_id = item.id;
    let note_trimmed = item.note.trim().to_string();

    v_flex()
        .w_full()
        .px(spx(12.0))
        .py(spx(8.0))
        .gap(spx(6.0))
        .border_b_1()
        .border_color(pal.border_subtle)
        .bg(pal.bg_surface)
        .child(
            h_dir()
                .w_full()
                .gap(spx(6.0))
                .items_center()
                .when(rtl, |r| r.flex_row_reverse())
                .when_some(app_icon, |r, icon_h| {
                    r.child(
                        img(ImageSource::Render(icon_h))
                            .size(px(view.sc(15.0)))
                            .flex_shrink_0()
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(fpx(TYPE_BODY))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_primary)
                        .child(if app_name.is_empty() {
                            view.tr("popupTitle")
                        } else {
                            app_name
                        }),
                ),
        )
        // 备注芯片（#464 严格使用 "file-pen-line"，悬停展示完整备注或编辑备注快捷键）
        .when(!view.trash.trash_mode, |col| {
            let has_note = !note_trimmed.is_empty();
            let note_tip = if has_note {
                format!("{} · {}", note_trimmed, view.tr("actionEditNote"))
            } else {
                view.tr("actionEditNote")
            };
            let note_label = if has_note {
                note_trimmed
            } else {
                view.tr("addNoteHint")
            };
            col.child(
                h_dir()
                    .id("clip-detail-note-chip")
                    .w_full()
                    .min_h(px(view.sc(24.0)))
                    .px(spx(8.0))
                    .py(px(3.0))
                    .gap(spx(6.0))
                    .items_center()
                    .rounded(px(R_CONTROL))
                    .bg(if has_note {
                        pal.accent_soft
                    } else {
                        pal.bg_elevated
                    })
                    .border_1()
                    .border_color(if has_note {
                        pal.accent
                    } else {
                        pal.border_subtle
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.card_hover_bg))
                    .tooltip(move |w, cx| Tooltip::new(note_tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        this.open_note_editor_for_item(item_id, win, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if has_note {
                                pal.accent
                            } else {
                                pal.text_muted
                            })
                            .child(
                                lucide_svg("file-pen-line", view.sc(13.0)).text_color(if has_note {
                                    pal.accent
                                } else {
                                    pal.text_muted
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(WEIGHT_BODY)
                            .text_color(if has_note {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            })
                            .child(note_label),
                    ),
            )
        })
}

fn render_detail_body(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    if view.detail_is_editing && (item.kind == "text" || item.kind == "color") {
        return render_text_detail(view, item, pal, cx);
    }
    match item.kind.as_str() {
        "image" => render_image_detail(view, item, pal, cx),
        "color" => render_color_detail(view, item, pal, cx),
        "files" => render_files_detail(view, item, pal, cx),
        _ => render_text_detail(view, item, pal, cx),
    }
}

fn render_image_detail(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let item_id = item.id;
    let active_row = view.selection.active_index;
    let is_pinnable = is_item_screen_pinnable(item);
    let preview_handle = view
        .image_handles
        .get_preview_for_item_file(item_id, &item.image_file);
    let btn_h = view.sc(26.0);
    // 根据动态内容区可用高度自适应图片预览盒，避免不同横幅组合下裁切底部 6 枚操作按钮
    let avail_body_h = (view.list_viewport_h - view.sc(150.0)).max(view.sc(140.0));
    let preview_h = (avail_body_h * 0.56).clamp(view.sc(132.0), view.sc(280.0));
    let pin_img_lbl = if view.settings.pin_paste_hotkey.trim().is_empty() {
        view.tr("actionPinImage")
    } else {
        format!(
            "{} ({})",
            view.tr("actionPinImage"),
            view.settings.pin_paste_hotkey.trim()
        )
    };
    let meta = format!(
        "{} x {} px · {}",
        item.image_width,
        item.image_height,
        format_bytes_compact(item.byte_size)
    );
    let viewer_tip = format!("{} (Space)", view.tr("openViewerBtn"));

    v_flex()
        .w_full()
        .gap(spx(8.0))
        .pb(spx(6.0))
        .child(
            div()
                .id("clip-detail-img-box")
                .relative()
                .w_full()
                .h(px(preview_h))
                .rounded(px(R_CARD))
                .bg(pal.bg_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .overflow_hidden()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |w, cx| Tooltip::new(viewer_tip.clone()).build(w, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                        if ev.click_count >= 2 {
                            this.pending_card_drag = None;
                            emit_clipboard_action("openImageViewer", json!({ "id": item_id }));
                        } else if !this.trash.trash_mode {
                            let trigger = if ev.modifiers.alt && is_pinnable {
                                Some(PinDragTrigger::CardAltLeft)
                            } else {
                                None
                            };
                            this.pending_card_drag = Some(PendingCardDrag {
                                row: active_row,
                                item_id,
                                start_x: f32::from(ev.position.x),
                                start_y: f32::from(ev.position.y),
                                trigger,
                            });
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                        if is_pinnable && !this.trash.trash_mode {
                            this.pending_card_drag = Some(PendingCardDrag {
                                row: active_row,
                                item_id,
                                start_x: f32::from(ev.position.x),
                                start_y: f32::from(ev.position.y),
                                trigger: Some(PinDragTrigger::CardMiddleButton),
                            });
                        }
                    }),
                )
                .child(if let Some(handle) = preview_handle {
                    img(ImageSource::Render(handle))
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                } else {
                    div()
                        .text_color(pal.text_muted)
                        .child(lucide_svg("image", view.sc(28.0)).text_color(pal.text_muted))
                        .into_any_element()
                })
                // #464 可编辑图层徽章
                .when(item.has_sidecar, |box_el| {
                    box_el.child(
                        h_dir()
                            .absolute()
                            .top(spx(8.0))
                            .right(spx(8.0))
                            .px(spx(7.0))
                            .py(px(3.0))
                            .gap(spx(4.0))
                            .items_center()
                            .rounded(px(R_CHIP))
                            .bg(pal.accent)
                            .text_color(pal.text_on_accent)
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(WEIGHT_STRONG)
                            .child(lucide_svg("layers", view.sc(11.0)).text_color(pal.text_on_accent))
                            .child(view.tr("editableLayersBadge")),
                    )
                }),
        )
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(WEIGHT_BODY)
                .text_color(pal.text_muted)
                .tabular_nums()
                .child(meta),
        )
        .when(!view.trash.trash_mode, |col| {
            col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(spx(6.0))
                    // #464 重新标注入口：严格使用 "pencil"
                    .child(
                        detail_action_pill(
                            "clip-img-reannotate",
                            "pencil",
                            &view.tr("reannotateImageBtn"),
                            item.has_sidecar,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action("editImage", json!({ "id": item_id }));
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-img-viewer",
                            "eye",
                            &view.tr("openViewerBtn"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action("openImageViewer", json!({ "id": item_id }));
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-img-save",
                            "download",
                            &view.tr("saveImageAsBtn"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action("saveImageAs", json!({ "id": item_id }));
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-img-pinscreen",
                            "sticky-note",
                            &pin_img_lbl,
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action(
                                "pinItem",
                                json!({ "id": item_id, "autoOcr": false, "autoTranslate": false }),
                            );
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-img-ocr",
                            "scan-text",
                            &view.tr("actionOcrImage"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action(
                                "pinItem",
                                json!({ "id": item_id, "autoOcr": true, "autoTranslate": false }),
                            );
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-img-translate",
                            "languages",
                            &view.tr("actionTranslateImage"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action(
                                "pinItem",
                                json!({ "id": item_id, "autoOcr": false, "autoTranslate": true }),
                            );
                        })),
                    ),
            )
        })
        .into_any_element()
}

fn render_color_detail(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let parsed = parse_color_formats(&item.color_hex);
    let swatch = parsed
        .as_ref()
        .map(|c| {
            let rgb_hex = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
            hex_to_hsla(rgb_hex, (c.a as f32) / 255.0)
        })
        .unwrap_or(pal.accent);
    let formats: Vec<(&str, String)> = if let Some(c) = parsed {
        vec![("HEX", c.hex), ("RGB", c.rgb), ("HSL", c.hsl)]
    } else {
        vec![("HEX", item.color_hex.clone())]
    };
    let mono = cached_mono_font_family();
    let btn_h = view.sc(24.0);

    v_flex()
        .w_full()
        .gap(spx(10.0))
        .when(!view.trash.trash_mode, |col| {
            col.child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .child(
                        detail_action_pill(
                            "clip-color-edit",
                            "edit",
                            &view.tr("actionEdit"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.begin_detail_text_edit(win, cx);
                        })),
                    ),
            )
        })
        .child(
            div()
                .w_full()
                .h(px(view.sc(104.0)))
                .rounded(px(R_CARD))
                .bg(swatch)
                .border_1()
                .border_color(pal.border_strong),
        )
        .children(formats.into_iter().enumerate().map(|(idx, (tag, val))| {
            let copy_val = val.clone();
            let toast_tpl = view.tr_fmt("colorCopied", &[("value", &val)]);
            let copy_tip = format!("{} · {}", view.tr("actionCopyOnly"), val);
            h_dir()
                .id(SharedString::from(format!("clip-color-fmt-{idx}")))
                .w_full()
                .h(px(view.sc(34.0)))
                .px(spx(10.0))
                .gap(spx(8.0))
                .items_center()
                .rounded(px(R_CONTROL))
                .bg(pal.bg_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(pal.card_hover_bg).border_color(pal.accent))
                .tooltip(move |w, cx| Tooltip::new(copy_tip.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    emit_clipboard_action("copyRawText", json!({ "text": copy_val }));
                    this.show_toast(toast_tpl.clone(), cx);
                }))
                .child(
                    div()
                        .w(spx(34.0))
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_muted)
                        .child(tag),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone())
                        .text_size(fpx(TYPE_BODY))
                        .font_weight(WEIGHT_BODY)
                        .tabular_nums()
                        .text_color(pal.text_primary)
                        .child(val),
                )
                .child(
                    div()
                        .text_color(pal.text_muted)
                        .child(lucide_svg("copy", view.sc(13.0)).text_color(pal.text_muted)),
                )
        }))
        .into_any_element()
}

fn render_files_detail(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let entries = &view.detail_file_entries;
    let all_paths: String = entries
        .iter()
        .map(|e| e.full_path.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let first_path = entries
        .first()
        .map(|e| e.full_path.clone())
        .unwrap_or_default();
    let count_badge = view.tr_fmt(
        "filesCountBadge",
        &[("count", &entries.len().max(item.line_count as usize).max(1).to_string())],
    );
    let btn_h = view.sc(24.0);

    v_flex()
        .w_full()
        .gap(spx(8.0))
        .child(
            h_dir()
                .w_full()
                .gap(spx(6.0))
                .items_center()
                .child(
                    div()
                        .text_size(fpx(TYPE_SUBHEAD))
                        .font_weight(WEIGHT_STRONG)
                        .text_color(pal.text_primary)
                        .child(count_badge),
                )
                .child(div().flex_1())
                .when(!first_path.is_empty(), |r| {
                    let p = first_path.clone();
                    r.child(
                        detail_action_pill(
                            "clip-files-open-dir",
                            "folder",
                            &view.tr("openFolderBtn"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            emit_clipboard_action("openFolder", json!({ "path": p }));
                        })),
                    )
                })
                .when(!all_paths.is_empty(), |r| {
                    let txt = all_paths.clone();
                    let toast = view.tr("copiedToast");
                    r.child(
                        detail_action_pill(
                            "clip-files-copy-paths",
                            "copy",
                            &view.tr("copyPathsBtn"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            emit_clipboard_action("copyRawText", json!({ "text": txt }));
                            this.show_toast(toast.clone(), cx);
                        })),
                    )
                }),
        )
        .children(entries.iter().enumerate().map(|(idx, f)| {
            let f_path = f.full_path.clone();
            let f_tip = f.full_path.clone();
            let missing = !f.exists;
            h_dir()
                .id(SharedString::from(format!("clip-file-entry-{idx}")))
                .w_full()
                .px(spx(9.0))
                .py(spx(6.0))
                .gap(spx(8.0))
                .items_center()
                .rounded(px(R_CONTROL))
                .bg(pal.bg_elevated)
                .border_1()
                .border_color(if missing {
                    pal.danger
                } else {
                    pal.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(pal.card_hover_bg))
                .tooltip(move |w, cx| Tooltip::new(f_tip.clone()).build(w, cx))
                .on_click(cx.listener(move |_, _, _, _| {
                    emit_clipboard_action("openFolder", json!({ "path": f_path }));
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(
                            lucide_svg(
                                if f.is_dir { "folder" } else { "file-text" },
                                view.sc(14.0),
                            )
                            .text_color(if missing {
                                pal.danger
                            } else if f.is_dir {
                                pal.accent
                            } else {
                                pal.text_secondary
                            }),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(WEIGHT_BODY)
                                .text_color(if missing {
                                    pal.danger
                                } else {
                                    pal.text_primary
                                })
                                .child(f.file_name.clone()),
                        )
                        .when(!f.parent_dir.is_empty(), |col| {
                            col.child(
                                div()
                                    .truncate()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(WEIGHT_BODY)
                                    .text_color(pal.text_muted)
                                    .child(f.parent_dir.clone()),
                            )
                        }),
                )
                .when(missing, |r| {
                    r.child(
                        div()
                            .px(spx(5.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.danger_soft)
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(WEIGHT_STRONG)
                            .text_color(pal.danger)
                            .child(view.tr("fileMissingTag")),
                    )
                })
        }))
        .into_any_element()
}

fn render_text_detail(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> AnyElement {
    let raw_text = item
        .text
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(item.preview.as_str())
        .to_string();
    let split_lines = count_split_lines(&raw_text);
    let btn_h = view.sc(24.0);
    let item_id = item.id;

    if view.detail_is_editing {
        return v_flex()
            .size_full()
            .min_h_0()
            .gap(spx(8.0))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(view.sc(140.0)))
                    .child(t3k_textarea(&view.detail_editor).size_full()),
            )
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .gap(spx(6.0))
                    .justify_end()
                    .child(
                        detail_action_pill(
                            "clip-edit-cancel",
                            "x",
                            &view.tr("actionCancelEdit"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.detail_is_editing = false;
                            if this.window_focused {
                                win.focus(&this.focus_handle, cx);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        detail_action_pill(
                            "clip-edit-save",
                            "check",
                            &view.tr("actionSaveEdit"),
                            true,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.commit_detail_text_edit(win, cx);
                        })),
                    ),
            )
            .into_any_element();
    }

    v_flex()
        .size_full()
        .min_h_0()
        .gap(spx(8.0))
        .when(!view.trash.trash_mode, |col| {
            col.child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .gap(spx(6.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(WEIGHT_BODY)
                            .text_color(pal.text_muted)
                            .tabular_nums()
                            .child(format!(
                                "{} {}",
                                item.char_count.max(raw_text.chars().count() as u64),
                                view.tr("charsUnit")
                            )),
                    )
                    .when(item.has_rich_text, |r| {
                        r.child(
                            div()
                                .px(spx(5.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.accent_soft)
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(WEIGHT_BODY)
                                .text_color(pal.accent)
                                .child(view.tr("richTextPreserved")),
                        )
                    })
                    .child(div().flex_1())
                    .when(split_lines >= 2, |r| {
                        let lbl = view.tr_fmt(
                            "actionSplitLinesQueue",
                            &[("count", &split_lines.to_string())],
                        );
                        let split_text = raw_text.clone();
                        r.child(
                            detail_action_pill(
                                "clip-text-split-queue",
                                "split",
                                &lbl,
                                false,
                                false,
                                false,
                                pal,
                                btn_h,
                            )
                            .on_click(cx.listener(move |_, _, _, _| {
                                emit_clipboard_action(
                                    "queueEnqueueSplitLines",
                                    json!({ "id": item_id, "text": split_text, "hideAfter": false }),
                                );
                            })),
                        )
                    })
                    .child(
                        detail_action_pill(
                            "clip-text-edit",
                            "edit",
                            &view.tr("actionEdit"),
                            false,
                            false,
                            false,
                            pal,
                            btn_h,
                        )
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.begin_detail_text_edit(win, cx);
                        })),
                    ),
            )
        })
        .child(
            div()
                .id("clip-detail-readonly-text")
                .w_full()
                .flex_1()
                .min_h(px(view.sc(120.0)))
                .p(spx(6.0))
                .rounded(px(R_CARD))
                .bg(pal.bg_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, win, cx| {
                    if ev.button == MouseButton::Left {
                        this.focus_detail_viewer_on_pointer_down(win, cx);
                    }
                }))
                .child(
                    t3k_textarea(&view.detail_viewer)
                        .readonly(true)
                        .appearance(false)
                        .bordered(false)
                        .size_full(),
                ),
        )
        .into_any_element()
}

fn render_detail_footer(
    view: &ClipboardAppView,
    item: &ClipboardItemDto,
    compact_icon_only: bool,
    pal: ClipPalette,
    cx: &mut Context<ClipboardAppView>,
) -> impl IntoElement {
    let item_id = item.id;
    let btn_h = view.sc(28.0);
    let is_pinnable = is_item_screen_pinnable(item);

    div()
        .w_full()
        .px(spx(12.0))
        .py(spx(8.0))
        .border_t_1()
        .border_color(pal.border_subtle)
        .bg(pal.bg_surface)
        .flex()
        .flex_wrap()
        .gap(spx(6.0))
        .items_center()
        .when(view.trash.trash_mode, |row| {
            row.child(
                detail_action_pill(
                    "clip-foot-restore",
                    "rotate-ccw",
                    &view.tr("trashRestoreBtn"),
                    true,
                    false,
                    false,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    emit_clipboard_action("restoreTrashItems", json!({ "ids": [item_id] }));
                    let msg = this.tr_fmt("trashRestoredToast", &[("count", "1")]);
                    this.show_toast(msg, cx);
                })),
            )
            .child(
                detail_action_pill(
                    "clip-foot-purge",
                    "trash-2",
                    &view.tr("trashPurgeBtn"),
                    false,
                    true,
                    false,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    emit_clipboard_action("purgeTrashItems", json!({ "ids": [item_id] }));
                    let msg = this.tr("trashPurgedToast");
                    this.show_toast(msg, cx);
                })),
            )
        })
        .when(!view.trash.trash_mode, |row| {
            row.child(
                detail_action_pill_with_shortcut(
                    "clip-foot-paste",
                    "clipboard",
                    &view.tr("actionPaste"),
                    Some("Enter"),
                    true,
                    false,
                    false,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_item_by_id(item_id, Some(false), None, cx);
                })),
            )
            .when(item.has_rich_text, |r| {
                r.child(
                    detail_action_pill_with_shortcut(
                        "clip-foot-plain",
                        "file-text",
                        &view.tr("actionPastePlain"),
                        Some("Shift+Enter"),
                        false,
                        false,
                        compact_icon_only,
                        pal,
                        btn_h,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_item_by_id(item_id, Some(true), None, cx);
                    })),
                )
            })
            .child(
                detail_action_pill_with_shortcut(
                    "clip-foot-copy",
                    "copy",
                    &view.tr("actionCopyOnly"),
                    Some("Ctrl+C"),
                    false,
                    false,
                    compact_icon_only,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_item_by_id(item_id, None, Some(false), cx);
                })),
            )
            .when(is_pinnable && item.kind != "image", |r| {
                r.child(
                    detail_action_pill(
                        "clip-foot-pinscreen",
                        "sticky-note",
                        &view.tr("actionPinToScreen"),
                        false,
                        false,
                        compact_icon_only,
                        pal,
                        btn_h,
                    )
                    .on_click(cx.listener(move |_, _, _, _| {
                        emit_clipboard_action(
                            "pinItem",
                            json!({ "id": item_id, "autoOcr": false, "autoTranslate": false }),
                        );
                    })),
                )
            })
            .child(
                detail_action_pill_with_shortcut(
                    "clip-foot-queue",
                    "list-ordered",
                    &view.tr("actionAddToQueue"),
                    Some("Q"),
                    false,
                    false,
                    compact_icon_only,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |_, _, _, _| {
                    emit_clipboard_action(
                        "queueEnqueueIds",
                        json!({ "ids": [item_id], "append": true, "hideAfter": false }),
                    );
                })),
            )
            .child(
                detail_action_pill(
                    "clip-foot-pin",
                    if item.pinned { "pin-off" } else { "pin" },
                    &view.tr(if item.pinned {
                        "actionUnpin"
                    } else {
                        "actionPin"
                    }),
                    false,
                    false,
                    compact_icon_only,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |_, _, _, _| {
                    emit_clipboard_action("togglePin", json!({ "id": item_id }));
                })),
            )
            .child({
                let sel_cnt = view.selection.selected_ids.len();
                let del_lbl = if sel_cnt > 0 {
                    view.tr_fmt("batchDelete", &[("count", &sel_cnt.to_string())])
                } else {
                    view.tr("actionDelete")
                };
                detail_action_pill_with_shortcut(
                    "clip-foot-del",
                    "trash-2",
                    &del_lbl,
                    Some("Del"),
                    false,
                    true,
                    compact_icon_only,
                    pal,
                    btn_h,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.selection.selected_ids.is_empty() {
                        this.batch_delete_selected(cx);
                    } else {
                        emit_clipboard_action("deleteItem", json!({ "id": item_id }));
                    }
                }))
            })
        })
}
