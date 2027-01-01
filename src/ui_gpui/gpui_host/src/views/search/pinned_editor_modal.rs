// ─────────────────────────────────────────────────────────────────────────────
// search/pinned_editor_modal.rs — 新建 / 编辑「本地启动与关键词」独立模态窗
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use super::pinned_items::switch_pill;
use crate::ui_primitives::TYPE_SUBHEAD;

impl SearchAppView {
    // ── 4. 新建 / 编辑「本地启动与关键词」模态窗 ─────────────────────────────

    pub(super) fn render_pinned_item_editor_modal(
        &self,
        modal: &PinnedItemEditorModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_edit = modal.editing_id.is_some();
        let show_on_home = modal.show_on_home;

        let modern_field_box = |p: GpuiPalette| {
            h_dir()
                .w_full()
                .h(spx(34.0))
                .px(spx(10.0))
                .rounded(px(8.0))
                .bg(p.surface_elevated)
                .border_1()
                .border_color(p.border_subtle)
                .items_center()
                .gap(px(6.0))
        };

        div()
            .id("pitem-editor-backdrop")
            .absolute()
            .inset_0()
            .bg(hex_alpha(
                if pal.dark { 0x000000 } else { 0x0F172A },
                if pal.dark { 0x73 } else { 0x38 },
            ))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_item_editor_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pitem-editor-card")
                    .w(px(540.0))
                    .max_w(gpui_kit::relative(0.92))
                    .min_w(px(0.0))
                    .rounded(px(14.0))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(if self.pending_external_drop.is_some() {
                        pal.accent
                    } else {
                        pal.overlay_border
                    })
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                        s.border_color(pal.accent)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                        this.consume_external_file_drop(Some(paths.paths()), None, window, cx);
                        cx.stop_propagation();
                    }))
                    // 1. 高定 Header（柔光图标徽章 + 主副标题 + 规范关闭钮）
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(18.0))
                            .py(px(14.0))
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(32.0))
                                            .flex_shrink_0()
                                            .rounded(px(9.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(hex_alpha(0x3B82F6, if pal.dark { 0x45 } else { 0x2E }))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("pin", 15.5).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(if is_edit {
                                                        i18n::tr_zh("编辑快速启动项与直达关键词")
                                                    } else {
                                                        i18n::tr_zh("添加本地启动项")
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh("支持直接拖入 .exe / .lnk / 文件夹，或点击浏览选择")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pitem-editor-close")
                                    .size(px(28.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_item_editor_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 2. 主体表单区（现代 8px 微圆角矩形输入槽 + 双列紧凑栅格）
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(18.0))
                            .py(px(14.0))
                            .gap(px(12.0))
                            // 目标路径 + 浏览
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("目标程序、快捷方式 (.lnk) 或文件夹")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                modern_field_box(pal)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        lucide_svg("file-code", 13.5)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .child(t3k_input_bare(&self.pitem_target_input)),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("pitem-editor-browse")
                                                    .h(spx(34.0))
                                                    .px(px(12.0))
                                                    .gap(px(5.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(8.0))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.browse_local_launch_target(None, cx);
                                                    }))
                                                    .child(lucide_svg("folder-open", 13.0).text_color(pal.text_secondary))
                                                    .child(i18n::tr_zh("浏览...")),
                                            ),
                                    ),
                            )
                            // 显示名称
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("显示名称（留空自动取文件名）")),
                                    )
                                    .child(
                                        modern_field_box(pal).child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(t3k_input_bare(&self.pitem_title_input)),
                                        ),
                                    ),
                            )
                            // 双列紧凑栅格：自定义直达关键词 + 启动参数
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("直达关键词（可选，逗号分隔）")),
                                            )
                                            .child(
                                                modern_field_box(pal).child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(t3k_input_bare(&self.pitem_keywords_input)),
                                                ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("启动参数（可选）")),
                                            )
                                            .child(
                                                modern_field_box(pal).child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(t3k_input_bare(&self.pitem_args_input)),
                                                ),
                                            ),
                                    ),
                            )
                            // 所属分类
                            .when(!self.settings.pinned_categories.is_empty(), |col| {
                                let sel_cat = modal.category_id.clone();
                                col.child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("所属分类")),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_wrap()
                                                .gap(px(6.0))
                                                .child({
                                                    let picked = sel_cat.is_empty();
                                                    div()
                                                        .id("pitem-ed-cat-none")
                                                        .px(px(10.0))
                                                        .py(px(4.5))
                                                        .rounded(px(8.0))
                                                        .cursor_pointer()
                                                        .bg(if picked {
                                                            pal.accent_soft
                                                        } else {
                                                            pal.surface_elevated
                                                        })
                                                        .border_1()
                                                        .border_color(if picked {
                                                            pal.accent
                                                        } else {
                                                            pal.border_subtle
                                                        })
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(if picked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                        .text_color(if picked {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ref mut m) = this.pinned_item_editor_modal {
                                                                m.category_id.clear();
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(i18n::tr_zh("未分类"))
                                                })
                                                .children(self.settings.pinned_categories.iter().enumerate().map(
                                                    |(ci, cat)| {
                                                        let cid = cat.id.clone();
                                                        let picked = sel_cat == cat.id;
                                                        let dot_c = super::pinned_categories::parse_hex_color_u32(&cat.color)
                                                            .map(|c| hex_alpha(c, 0xFF))
                                                            .unwrap_or(pal.accent);
                                                        h_dir()
                                                            .id(SharedString::from(format!("pitem-ed-cat-{ci}")))
                                                            .px(px(10.0))
                                                            .py(px(4.5))
                                                            .gap(px(5.5))
                                                            .items_center()
                                                            .rounded(px(8.0))
                                                            .cursor_pointer()
                                                            .bg(if picked {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_elevated
                                                            })
                                                            .border_1()
                                                            .border_color(if picked {
                                                                pal.accent
                                                            } else {
                                                                pal.border_subtle
                                                            })
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .font_weight(if picked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                            .text_color(if picked {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                if let Some(ref mut m) = this.pinned_item_editor_modal {
                                                                    m.category_id = cid.clone();
                                                                    cx.notify();
                                                                }
                                                            }))
                                                            .child(div().size(px(7.0)).rounded(px(99.0)).bg(dot_c))
                                                            .child(cat.name.clone())
                                                    },
                                                )),
                                        ),
                                )
                            })
                            // 在启动页显示开关（独立微晶浅底行）
                            .child(
                                h_dir()
                                    .id("pitem-editor-show-home")
                                    .w_full()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .rounded(px(9.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref mut m) = this.pinned_item_editor_modal {
                                            m.show_on_home = !m.show_on_home;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("在快捷启动页中显示此卡片")),
                                    )
                                    .child(switch_pill(show_on_home, pal)),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 3. 规范微灰 Footer 托盘（显式圆角贴合外层 14px 卡片内壁防直角穿帮）
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(18.0))
                            .py(px(12.0))
                            .bg(pal.surface_elevated)
                            .rounded_b(px(13.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("输入直达关键词时自动置顶第 1 位")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("pitem-editor-cancel")
                                            .h(px(32.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pinned_item_editor_modal = None;
                                                cx.notify();
                                            }))
                                            .child(i18n::t("common.cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("pitem-editor-save")
                                            .h(px(32.0))
                                            .px(px(18.0))
                                            .rounded(px(8.0))
                                            .bg(pal.accent)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(gpui_kit::white())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_pinned_item_editor(cx);
                                            }))
                                            .child(i18n::tr_zh("保存")),
                                    ),
                            ),
                    ),
            )
    }
}
