// ─────────────────────────────────────────────────────────────────────────────
// search_column_modals.rs — 搜索表格列管理草稿弹窗 & 扩展属性选择器弹窗
//
// 分层职责（单向 DAG 零循环）：
//   search_properties (纯元数据与视口缓存) <- search_table (列模型与渲染)
//   <- search_column_modals (交互弹窗) <- search_view (宿主视图)
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, floating_shadows, spx, t3k_input, truncated_text_with_tooltip, BTN_H_STANDARD,
    R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
};

use super::search_properties::{
    find_extended_property_spec, is_valid_custom_system_property_id, EXTENDED_PROPERTY_SPECS,
    PROPERTY_CATEGORIES,
};
use super::search_table::TableColId;
use super::SearchAppView;

/// 弹窗状态：管理表格列（草稿事务）
#[derive(Debug, Clone)]
pub struct ColumnManagerModalState {
    pub draft: Vec<TableColId>,
    pub selected_idx: usize,
}

/// 弹窗状态：添加扩展属性列（9 分类 + 搜索 + 自定义 System.* 属性）
#[derive(Debug, Clone)]
pub struct PropertyPickerModalState {
    pub category: &'static str,
    pub filter_text: String,
    pub from_column_manager: bool,
}

impl SearchAppView {
    pub(super) fn open_column_manager_modal(&mut self, cx: &mut Context<Self>) {
        self.column_menu = None;
        self.context_menu = None;
        self.property_picker_modal = None;
        self.column_manager_modal = Some(ColumnManagerModalState {
            draft: self.columns_config.visible.clone(),
            selected_idx: 0,
        });
        cx.notify();
    }

    pub(super) fn open_property_picker_modal(
        &mut self,
        from_column_manager: bool,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        self.column_menu = None;
        self.context_menu = None;
        self.property_picker_modal = Some(PropertyPickerModalState {
            category: "all",
            filter_text: String::new(),
            from_column_manager,
        });
        self.prop_search_input.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    /// 渲染「管理表格列」草稿事务弹窗
    pub(super) fn render_column_manager_modal(
        &self,
        modal: &ColumnManagerModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let draft = modal.draft.clone();
        let sel_idx = modal.selected_idx.min(draft.len().saturating_sub(1));
        let sel_col = draft.get(sel_idx).cloned();
        let can_up = sel_idx > 0;
        let can_down = sel_idx + 1 < draft.len();
        let can_remove = sel_col
            .as_ref()
            .map(|c| !c.is_required())
            .unwrap_or(false);

        div()
            .id("col-mgr-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.column_manager_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("col-mgr-card")
                    .w(px(500.0))
                    .max_w(gpui_kit::relative(0.92))
                    .min_w(px(0.0))
                    .max_h(gpui_kit::relative(0.90))
                    .p(px(14.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg("columns-3", 15.0).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt(
                                                "管理表格列（当前 {{count}} 列）",
                                                &[("count", &draft.len().to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("col-mgr-close")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.column_manager_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_h(px(260.0))
                            .max_h(px(340.0))
                            .gap(px(10.0))
                            // 逻辑起始侧：已启用列清单
                            .child(
                                v_flex()
                                    .id("col-mgr-list")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .p(px(5.0))
                                    .gap(px(2.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_y_scrollbar()
                                    .children(draft.iter().enumerate().map(|(i, col)| {
                                        let is_sel = i == sel_idx;
                                        let label = col.label_zh();
                                        let req = col.is_required();
                                        let cid = col.id_str().to_string();
                                        h_dir()
                                            .id(SharedString::from(format!("col-mgr-row-{i}-{cid}")))
                                            .flex_shrink_0()
                                            .w_full()
                                            .h(px(28.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if is_sel {
                                                pal.accent_soft
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!is_sel, |el| el.hover(|s| s.bg(pal.wash)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref mut m) = this.column_manager_modal {
                                                    m.selected_idx = i;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .w(px(18.0))
                                                            .flex_shrink_0()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(ltr_isolate(&format!("{}", i + 1))),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("col-mgr-lbl-{i}-{cid}")),
                                                            label,
                                                            crate::typography::TYPE_CAPTION,
                                                            if is_sel {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            },
                                                            if is_sel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            },
                                                        )
                                                        .flex_1()
                                                        .text_start_dir(),
                                                    ),
                                            )
                                            .when(req, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh("必选")),
                                                )
                                            })
                                    })),
                            )
                            // 逻辑末端：操作按钮列（弹性宽度防德/俄/法语截断）
                            .child(
                                v_flex()
                                    .min_w(px(136.0))
                                    .max_w(px(180.0))
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .id("col-mgr-add")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_property_picker_modal(true, window, cx);
                                            }))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg("plus", 13.0).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(i18n::tr_zh("添加属性列…")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("col-mgr-up")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_up, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal
                                                            && m.selected_idx > 0 && m.selected_idx < m.draft.len() {
                                                                m.draft.swap(m.selected_idx, m.selected_idx - 1);
                                                                m.selected_idx -= 1;
                                                                cx.notify();
                                                            }
                                                    }))
                                            })
                                            .when(!can_up, |el| el.opacity(0.42))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg("arrow-up", 12.5).text_color(pal.text_secondary)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("上移一列")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("col-mgr-down")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_down, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal
                                                            && m.selected_idx + 1 < m.draft.len() {
                                                                m.draft.swap(m.selected_idx, m.selected_idx + 1);
                                                                m.selected_idx += 1;
                                                                cx.notify();
                                                            }
                                                    }))
                                            })
                                            .when(!can_down, |el| el.opacity(0.42))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg("arrow-down", 12.5).text_color(pal.text_secondary)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("下移一列")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("col-mgr-remove")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_remove, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal
                                                            && m.selected_idx < m.draft.len() && !m.draft[m.selected_idx].is_required() {
                                                                m.draft.remove(m.selected_idx);
                                                                if m.selected_idx >= m.draft.len() && !m.draft.is_empty() {
                                                                    m.selected_idx = m.draft.len() - 1;
                                                                }
                                                                cx.notify();
                                                            }
                                                    }))
                                            })
                                            .when(!can_remove, |el| el.opacity(0.42))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg("trash-2", 12.5).text_color(pal.text_secondary)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("移除选中列")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("col-mgr-reset")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(ref mut m) = this.column_manager_modal {
                                                    m.draft = super::search_table::default_visible_col_ids();
                                                    m.selected_idx = 0;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg("rotate-ccw", 12.5).text_color(pal.text_secondary)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("恢复默认 7 列")),
                                            ),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("col-mgr-cancel")
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .rounded(px(R_CONTROL))
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.column_manager_modal = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::t("common.cancel")),
                            )
                            .child(
                                div()
                                    .id("col-mgr-apply")
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = this.column_manager_modal.take() {
                                            this.columns_config.set_visible_order(m.draft);
                                            this.columns_config.save_to_default_path();
                                            this.action_notice =
                                                Some(i18n::tr_zh_str("已应用最新表格列布局"));
                                            cx.notify();
                                        }
                                    }))
                                    .child(i18n::tr_zh("应用更改")),
                            ),
                    ),
            )
    }

    /// 渲染「添加扩展属性列」9 分类弹窗（支持搜索过滤 + Tier 2 37 项 + Tier 3 任意 System.* 属性）
    pub(super) fn render_property_picker_modal(
        &self,
        modal: &PropertyPickerModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = modal.filter_text.trim().to_ascii_lowercase();
        let active_cat = modal.category;
        let from_mgr = modal.from_column_manager;

        let active_set: HashSet<TableColId> = if from_mgr {
            self.column_manager_modal
                .as_ref()
                .map(|m| m.draft.iter().cloned().collect())
                .unwrap_or_default()
        } else {
            self.columns_config.visible.iter().cloned().collect()
        };

        let mut candidates: Vec<(TableColId, String, String, SharedString)> = Vec::new();
        // 包含全部 Tier 1 基础列 + Tier 2 扩展属性列
        for &col in super::search_table::ALL_COLUMNS {
            let sp = col.spec();
            let sp_label = sp.label();
            if active_cat != "all" && active_cat != "file" {
                continue;
            }
            if !needle.is_empty()
                && !sp_label.to_lowercase().contains(&needle)
                && !sp.id.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            candidates.push((
                TableColId::Builtin(col),
                sp_label,
                sp.id.to_string(),
                i18n::tr_zh("Tier 1 基础"),
            ));
        }
        for spec in EXTENDED_PROPERTY_SPECS {
            let spec_label = spec.label();
            if active_cat != "all" && spec.category != active_cat {
                continue;
            }
            if !needle.is_empty()
                && !spec_label.to_lowercase().contains(&needle)
                && !spec.id.to_ascii_lowercase().contains(&needle)
                && !spec.canonical_name.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            candidates.push((
                TableColId::Extended(spec.id.to_string()),
                spec_label,
                spec.canonical_name.to_string(),
                if spec.requires_backend {
                    i18n::tr_zh("Shell 属性")
                } else {
                    i18n::tr_zh("本地计算")
                },
            ));
        }

        let custom_prop_trimmed = modal.filter_text.trim().to_string();
        let can_add_custom_sys = is_valid_custom_system_property_id(&custom_prop_trimmed)
            && find_extended_property_spec(&custom_prop_trimmed).is_none();

        div()
            .id("prop-picker-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.property_picker_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("prop-picker-card")
                    .w(px(640.0))
                    .max_w(gpui_kit::relative(0.92))
                    .min_w(px(0.0))
                    .h(px(520.0))
                    .max_h(gpui_kit::relative(0.90))
                    .p(px(14.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 顶栏
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg("columns-3", 15.0).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "prop-picker-title",
                                            i18n::tr_zh_str("选择与添加属性列（支持 48+ 媒体/EXIF/PE/哈希及任意 System.* 属性）"),
                                            crate::typography::TYPE_BODY,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .flex_1()
                                        .text_start_dir(),
                                    ),
                            )
                            .child(
                                div()
                                    .id("prop-picker-close")
                                    .size(px(24.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.property_picker_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                            ),
                    )
                    // 搜索过滤输入框（支持直接输入 System.Photo.Flash 等自定义属性名）
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .child(t3k_input(&self.prop_search_input, BTN_H_STANDARD).cleanable(true)),
                            )
                            .when(can_add_custom_sys, |row| {
                                let prop_name = custom_prop_trimmed.clone();
                                row.child(
                                    h_dir()
                                        .id("prop-picker-add-custom")
                                        .flex_shrink_0()
                                        .h(spx(BTN_H_STANDARD))
                                        .px(px(10.0))
                                        .gap(px(5.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent)
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cid = TableColId::Extended(prop_name.clone());
                                            this.toggle_column_from_picker(cid, from_mgr, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .child(lucide_svg("plus", 12.5).text_color(gpui_kit::white())),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(gpui_kit::white())
                                                .child(i18n::tr_zh_fmt(
                                                    "添加 {{prop}}",
                                                    &[("prop", &custom_prop_trimmed)],
                                                )),
                                        ),
                                )
                            }),
                    )
                    // 主体：逻辑起始 9 分类 + 逻辑末端属性清单
                    .child(
                        h_dir()
                            .flex_1()
                            .min_h_0()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .w(px(138.0))
                                    .flex_shrink_0()
                                    .gap(px(2.0))
                                    .children(PROPERTY_CATEGORIES.iter().map(|cat| {
                                        let is_cur = cat.id == active_cat;
                                        let cid = cat.id;
                                        let cat_label = cat.label();
                                        div()
                                            .id(SharedString::from(format!("prop-cat-{cid}")))
                                            .h(px(28.0))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if is_cur {
                                                pal.accent_soft
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!is_cur, |el| el.hover(|s| s.bg(pal.wash)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref mut m) = this.property_picker_modal {
                                                    m.category = cid;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("prop-cat-lbl-{cid}")),
                                                    cat_label,
                                                    crate::typography::TYPE_CAPTION,
                                                    if is_cur {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    },
                                                    if is_cur {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    },
                                                )
                                                .w_full()
                                                .text_start_dir(),
                                            )
                                    })),
                            )
                            .child(
                                v_flex()
                                    .id("prop-picker-list")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .p(px(5.0))
                                    .gap(px(2.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_y_scroll()
                                    .children(candidates.into_iter().map(|(cid, label, canon, tag)| {
                                        let checked = active_set.contains(&cid);
                                        let req = cid.is_required();
                                        let key = cid.id_str().to_string();
                                        h_dir()
                                            .id(SharedString::from(format!("prop-item-{key}")))
                                            .w_full()
                                            .h(px(30.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(8.0))
                                            .items_center()
                                            .justify_between()
                                            .when(!req, |el| {
                                                let cid_click = cid.clone();
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_column_from_picker(
                                                            cid_click.clone(),
                                                            from_mgr,
                                                            cx,
                                                        );
                                                    }))
                                            })
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .size(px(15.0))
                                                            .rounded(px(4.0))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .bg(if checked {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_elevated
                                                            })
                                                            .border_1()
                                                            .border_color(if checked {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_strong
                                                            })
                                                            .when(checked, |b| {
                                                                b.child(
                                                                    lucide_svg("check", 11.0)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(label),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(ltr_isolate(&canon)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(tag),
                                            )
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("提示：扩展属性仅针对当前可视区按需惰性读取，绝不拖慢百万级全盘搜索")),
                            )
                            .child(
                                div()
                                    .id("prop-picker-done")
                                    .flex_shrink_0()
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.property_picker_modal = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::t("common.done")),
                            ),
                    ),
            )
    }

    pub(super) fn toggle_column_from_picker(
        &mut self,
        col: TableColId,
        from_column_manager: bool,
        cx: &mut Context<Self>,
    ) {
        if col.is_required() {
            return;
        }
        if from_column_manager {
            if let Some(ref mut m) = self.column_manager_modal {
                if let Some(pos) = m.draft.iter().position(|c| c == &col) {
                    m.draft.remove(pos);
                } else {
                    m.draft.push(col);
                }
            }
        } else {
            self.columns_config.toggle_col(&col);
            self.columns_config.save_to_default_path();
        }
        cx.notify();
    }
}
