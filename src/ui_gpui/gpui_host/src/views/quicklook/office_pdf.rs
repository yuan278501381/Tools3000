// ─────────────────────────────────────────────────────────────────────────────
// quicklook/office_pdf.rs — Excel 多 Sheet、CSV 表格、PPTX 幻灯片与无限页 PDF 视图
//
// 全面超越原版 WebView2：
//   - Excel / CSV：Sheet 标签栏、Excel 列字母 A..Z、表内实时搜索过滤、点击单元格即复制、
//     CSV 支持「表格 <-> 源码」一键切换；
//   - PPTX：左侧缩略导航栏 + 等比幻灯片主舞台（标题/要点/表格/内嵌图）+ 可折叠演讲者备注；
//   - PDF：突破原版 6 页硬上限！按需动态加载任意第 N 页（经 quicklook.renderPdfPage），
//     支持页码翻页、单页高清 / 连续滚览双模式、缩放 50%~250% 与加密 PDF 友好锁卡。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{
    div, img, px, FontWeight, Image, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _,
};
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, icon_chevron_back, icon_chevron_forward, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, GpuiPalette};
use crate::ui_primitives::{R_CARD, R_CHIP, R_CONTROL};
use crate::views::quicklook::scroll_view::{ql_scroll_frame, ql_scroll_overlay_box};
use crate::views::quicklook::types::{
    decode_data_uri_to_gpui_image, excel_col_name, PresentationData, SpreadsheetSheet,
};

/// 渲染 Excel 多 Sheet / CSV 交互式数据表（支持实时过滤与单元格点击复制）
#[allow(clippy::too_many_arguments)]
pub fn render_spreadsheet_table_view<FSelectSheet, FCopyCell>(
    sheets: &[SpreadsheetSheet],
    active_sheet: usize,
    total_sheet_count: usize,
    is_csv: bool,
    filter_query: &str,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_select_sheet: FSelectSheet,
    on_copy_cell: FCopyCell,
) -> impl IntoElement
where
    FSelectSheet: Fn(usize, &mut gpui_kit::App) + Clone + 'static,
    FCopyCell: Fn(String, &mut gpui_kit::App) + Clone + 'static,
{
    let cur = sheets.get(active_sheet).or_else(|| sheets.first());
    let q_low = filter_query.trim().to_ascii_lowercase();

    v_flex()
        .size_full()
        .overflow_hidden()
        // 多 Sheet 标签栏（Excel 模式显示）
        .when(!is_csv && sheets.len() > 1, |col| {
            col.child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .flex_wrap()
                    .px(px(12.0))
                    .py(px(6.0))
                    .gap(px(5.0))
                    .bg(pal.surface_elevated)
                    .border_b_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .overflow_hidden()
                    .children(sheets.iter().enumerate().map(|(i, sh)| {
                        let active = i == active_sheet;
                        let cb = on_select_sheet.clone();
                        h_dir()
                            .id(SharedString::from(format!("ql-sheet-tab-{i}")))
                            .h(px(26.0))
                            .px(px(10.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active { pal.accent_soft } else { pal.surface_bg })
                            .border_1()
                            .border_color(if active { pal.accent_border } else { pal.border_subtle })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(move |_, _, cx| cb(i, cx))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                    .child(sh.name.clone()),
                            )
                    }))
                    .when(total_sheet_count > sheets.len(), |r| {
                        r.child(
                            div()
                                .px(px(6.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_fmt(
                                    "共 {{count}} 个工作表",
                                    &[("count", &total_sheet_count.to_string())],
                                )),
                        )
                    }),
            )
        })
        .child(if let Some(sheet) = cur {
            let max_cols = sheet
                .rows
                .iter()
                .map(|r| r.len())
                .max()
                .unwrap_or(0)
                .clamp(1, 32);
            let mut filtered_rows: Vec<(usize, &Vec<String>)> = sheet
                .rows
                .iter()
                .enumerate()
                .filter(|(ri, row)| {
                    if q_low.is_empty() || (is_csv && *ri == 0) {
                        return true;
                    }
                    row.iter().any(|c| c.to_lowercase().contains(&q_low))
                })
                .collect();
            let total_matched = filtered_rows.len();
            if filtered_rows.len() > 260 {
                filtered_rows.truncate(260);
            }
            let csv_header: Option<&Vec<String>> = if is_csv { sheet.rows.first() } else { None };
            let body_rows: Vec<(usize, &Vec<String>)> = if is_csv {
                filtered_rows.into_iter().filter(|(ri, _)| *ri > 0).collect()
            } else {
                filtered_rows
            };

            let col_w = if max_cols <= 6 {
                168.0
            } else if max_cols <= 12 {
                136.0
            } else {
                114.0
            };

            ql_scroll_frame(
                "ql-sheet-scrollbar",
                scroll_handle,
                ScrollbarAxis::Both,
                pal,
                v_flex()
                    .id("ql-sheet-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(scroll_handle)
                    .pb(px(12.0))
                    .pr(px(12.0))
                    .child(
                    v_flex()
                        .min_w_full()
                        // 表头行
                        .child(
                            h_flex()
                                .h(px(30.0))
                                .bg(pal.surface_elevated)
                                .border_b_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .border_r_1()
                                        .border_color(pal.border_hairline)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child("#"),
                                )
                                .children((0..max_cols).map(|ci| {
                                    let title = csv_header
                                        .and_then(|h| h.get(ci))
                                        .filter(|s| !s.trim().is_empty())
                                        .cloned()
                                        .unwrap_or_else(|| excel_col_name(ci));
                                    div()
                                        .w(px(col_w))
                                        .h_full()
                                        .flex_shrink_0()
                                        .px(px(9.0))
                                        .flex()
                                        .items_center()
                                        .border_r_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(title)
                                })),
                        )
                        // 数据行
                        .children(body_rows.into_iter().enumerate().map(|(vis_i, (orig_ri, row))| {
                            let bg = if vis_i % 2 == 1 {
                                pal.surface_elevated
                            } else {
                                pal.surface_bg
                            };
                            h_flex()
                                .h(px(28.0))
                                .bg(bg)
                                .border_b_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .border_r_1()
                                        .border_color(pal.border_hairline)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(format!("{}", orig_ri + 1)),
                                )
                                .children((0..max_cols).map(|ci| {
                                    let val = row.get(ci).cloned().unwrap_or_default();
                                    let copy_v = val.clone();
                                    let cb = on_copy_cell.clone();
                                    div()
                                        .id(SharedString::from(format!("ql-cell-{orig_ri}-{ci}")))
                                        .w(px(col_w))
                                        .h_full()
                                        .flex_shrink_0()
                                        .px(px(9.0))
                                        .flex()
                                        .items_center()
                                        .border_r_1()
                                        .border_color(pal.border_hairline)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.accent_soft))
                                        .on_click(move |_, _, cx| {
                                            if !copy_v.is_empty() {
                                                cb(copy_v.clone(), cx);
                                            }
                                        })
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(val)
                                }))
                        }))
                        .when(total_matched > 260 || sheet.truncated_rows || sheet.truncated_cols, |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .p(px(12.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt(
                                        "当前已渲染前 260 行（匹配 {{count}} 行），按 Enter 使用 Excel/WPS 打开完整表格",
                                        &[("count", &total_matched.to_string())],
                                    )),
                            )
                        }),
                    ),
            )
            .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(16.0))
                .text_center()
                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                .text_color(pal.text_muted)
                .child(i18n::tr_zh("工作簿暂无可预览的单元格数据"))
                .into_any_element()
        })
}

/// 渲染 PPTX 幻灯片视图（缩略导航栏 + 等比主舞台 + 演讲者备注，支持 RTL 镜像）
#[allow(clippy::too_many_arguments)]
pub fn render_presentation_view<FSelectSlide, FToggleNotes>(
    pres: &PresentationData,
    active_slide: usize,
    show_notes: bool,
    sidebar_scroll: &ScrollHandle,
    stage_scroll: &ScrollHandle,
    pal: GpuiPalette,
    on_select_slide: FSelectSlide,
    on_toggle_notes: FToggleNotes,
) -> impl IntoElement
where
    FSelectSlide: Fn(usize, &mut gpui_kit::App) + Clone + 'static,
    FToggleNotes: Fn(&mut gpui_kit::App) + Clone + 'static,
{
    let cur = pres.slides.get(active_slide).or_else(|| pres.slides.first());
    h_dir()
        .size_full()
        .overflow_hidden()
        // 幻灯片缩略导航栏（LTR 靠左 / RTL 靠右）
        .child(
            div()
                .w(px(208.0))
                .h_full()
                .flex_shrink_0()
                .bg(pal.surface_elevated)
                .border_end_1()
                .border_color(pal.border_hairline)
                .child(ql_scroll_overlay_box(
                    "ql-ppt-sidebar-scrollbar",
                    sidebar_scroll,
                    ScrollbarAxis::Vertical,
                    pal,
                    v_flex()
                        .id("ql-ppt-sidebar")
                        .size_full()
                        .p(px(10.0))
                        .gap(px(7.0))
                        .overflow_y_scroll()
                        .track_scroll(sidebar_scroll)
                        .children(pres.slides.iter().enumerate().map(|(i, sl)| {
                    let active = i == active_slide;
                    let cb = on_select_slide.clone();
                    let title = if sl.title.trim().is_empty() {
                        i18n::tr_zh_fmt_str(
                            "幻灯片 {{num}}",
                            &[("num", &sl.slide_number.to_string())],
                        )
                    } else {
                        sl.title.clone()
                    };
                    v_flex()
                        .id(SharedString::from(format!("ql-ppt-thumb-{i}")))
                        .w_full()
                        .items_start_dir()
                        .p(px(8.0))
                        .gap(px(4.0))
                        .rounded(px(R_CONTROL))
                        .cursor_pointer()
                        .bg(if active { pal.accent_soft } else { pal.surface_bg })
                        .border_1()
                        .border_color(if active { pal.accent } else { pal.border_subtle })
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(move |_, _, cx| cb(i, cx))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if active { pal.accent_text } else { pal.text_muted })
                                        .child(ltr_isolate(&format!("#{:02}", sl.slide_number))),
                                )
                                .when(!sl.images.is_empty(), |r| {
                                    r.child(lucide_svg("image", 11.5).text_color(pal.text_muted))
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .truncate()
                                .child(title),
                        )
                        }))
                        .into_any_element(),
                )),
        )
        // 幻灯片主舞台 + 翻页条 + 备注
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(if let Some(slide) = cur {
                    ql_scroll_frame(
                        "ql-ppt-stage-scrollbar",
                        stage_scroll,
                        ScrollbarAxis::Vertical,
                        pal,
                        v_flex()
                            .id("ql-ppt-stage-scroll")
                            .size_full()
                            .p(px(20.0))
                            .overflow_y_scroll()
                            .track_scroll(stage_scroll)
                            .items_center()
                            .child(
                            v_flex()
                                .w_full()
                                .max_w(px(760.0))
                                .p(px(24.0))
                                .gap(px(14.0))
                                .rounded(px(12.0))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow_md()
                                .when(!slide.title.trim().is_empty(), |card| {
                                    card.child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .pb(px(10.0))
                                            .border_b_1()
                                            .border_color(pal.border_hairline)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child(slide.title.clone()),
                                    )
                                })
                                .children(slide.body_blocks.iter().map(|b| {
                                    h_dir()
                                        .w_full()
                                        .gap(px(9.0))
                                        .items_start()
                                        .child(
                                            div()
                                                .mt(px(8.0))
                                                .size(px(5.5))
                                                .flex_shrink_0()
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .line_height(crate::typography::spx(22.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(b.clone()),
                                        )
                                }))
                                .children(slide.tables.iter().map(|tb| {
                                    v_flex()
                                        .w_full()
                                        .rounded(px(R_CONTROL))
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .overflow_hidden()
                                        .children(tb.iter().enumerate().map(|(ri, row)| {
                                            h_dir()
                                                .w_full()
                                                .bg(if ri == 0 {
                                                    pal.surface_elevated
                                                } else {
                                                    pal.surface_bg
                                                })
                                                .border_t_1()
                                                .border_color(pal.border_hairline)
                                                .children(row.iter().map(|cell| {
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_start_dir()
                                                        .px(px(8.0))
                                                        .py(px(6.0))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if ri == 0 {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(pal.text_primary)
                                                        .child(cell.clone())
                                                }))
                                        }))
                                }))
                                .children(slide.images.iter().filter_map(|uri| {
                                    let arc = decode_data_uri_to_gpui_image(uri)?;
                                    Some(
                                        div()
                                            .w_full()
                                            .flex()
                                            .justify_center()
                                            .child(
                                                img(arc)
                                                    .max_w(px(680.0))
                                                    .max_h(px(360.0))
                                                    .rounded(px(6.0))
                                                    .object_fit(ObjectFit::Contain),
                                            ),
                                    )
                                })),
                        )
                        .when(show_notes && !slide.notes.trim().is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .mt(px(12.0))
                                    .w_full()
                                    .max_w(px(760.0))
                                    .items_start_dir()
                                    .p(px(12.0))
                                    .gap(px(5.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("演讲者备注")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(20.0))
                                            .text_color(pal.text_primary)
                                            .child(slide.notes.clone()),
                                    ),
                            )
                        }),
                    )
                    .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh("该演示文稿为空"))
                        .into_any_element()
                })
                // 底部幻灯片翻页控制栏
                .child({
                    let prev_cb = on_select_slide.clone();
                    let next_cb = on_select_slide.clone();
                    let notes_cb = on_toggle_notes.clone();
                    let has_notes = cur.map(|s| !s.notes.trim().is_empty()).unwrap_or(false);
                    let total = pres.slides.len();
                    let slide_counter = ltr_isolate(&format!(
                        "{} / {}",
                        (active_slide + 1).min(total),
                        pres.total_slide_count.max(total)
                    ));
                    h_dir()
                        .w_full()
                        .min_h(px(38.0))
                        .px(px(16.0))
                        .py(px(5.0))
                        .flex_shrink_0()
                        .flex_wrap()
                        .gap(px(8.0))
                        .bg(pal.surface_elevated)
                        .border_t_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_between()
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .flex_shrink_0()
                                .child(
                                    h_dir()
                                        .id("ql-ppt-prev")
                                        .h(px(26.0))
                                        .px(px(10.0))
                                        .gap(px(4.0))
                                        .rounded(px(R_CHIP))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(move |_, _, cx| {
                                            if active_slide > 0 {
                                                prev_cb(active_slide - 1, cx);
                                            }
                                        })
                                        .child(
                                            lucide_svg(icon_chevron_back(), 13.0)
                                                .flex_shrink_0()
                                                .text_color(pal.text_primary),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_primary)
                                                .whitespace_nowrap()
                                                .child(i18n::tr_zh("上一页")),
                                        ),
                                )
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .whitespace_nowrap()
                                        .child(slide_counter),
                                )
                                .child(
                                    h_dir()
                                        .id("ql-ppt-next")
                                        .h(px(26.0))
                                        .px(px(10.0))
                                        .gap(px(4.0))
                                        .rounded(px(R_CHIP))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(move |_, _, cx| {
                                            if active_slide + 1 < total {
                                                next_cb(active_slide + 1, cx);
                                            }
                                        })
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_primary)
                                                .whitespace_nowrap()
                                                .child(i18n::tr_zh("下一页")),
                                        )
                                        .child(
                                            lucide_svg(icon_chevron_forward(), 13.0)
                                                .flex_shrink_0()
                                                .text_color(pal.text_primary),
                                        ),
                                ),
                        )
                        .when(has_notes, |r| {
                            r.child(
                                h_dir()
                                    .id("ql-ppt-toggle-notes")
                                    .flex_shrink_0()
                                    .h(px(26.0))
                                    .px(px(10.0))
                                    .gap(px(5.0))
                                    .rounded(px(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if show_notes { pal.accent_soft } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if show_notes { pal.accent_border } else { pal.border_subtle })
                                    .on_click(move |_, _, cx| notes_cb(cx))
                                    .child(
                                        lucide_svg("message-square-text", 12.5)
                                            .flex_shrink_0()
                                            .text_color(if show_notes {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if show_notes { pal.accent_text } else { pal.text_secondary })
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("演讲者备注")),
                                    ),
                            )
                        })
                }),
        )
}

fn pdf_page_image(page: Arc<Image>, page_w: f32) -> gpui_kit::Img {
    // GPUI 仅在宽度为绝对值时按比例计算图片高度，左右边框各占 1px。
    img(page).w(px(page_w - 2.0)).object_fit(ObjectFit::Contain)
}

/// 渲染突破 6 页上限的无限页高清 PDF 查看器（支持按需渲染任意页 + 缩放重绘）
#[allow(clippy::too_many_arguments)]
pub fn render_pdf_pages_view<FGoPage, FOpenDefault>(
    total_pages: u32,
    active_page: u32,
    pdf_zoom: f32,
    password_protected: bool,
    page_cache: &HashMap<u32, Arc<Image>>,
    loading_pages: &HashSet<u32>,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_go_page: FGoPage,
    on_open_default: FOpenDefault,
) -> impl IntoElement
where
    FGoPage: Fn(u32, &mut gpui_kit::App) + Clone + 'static,
    FOpenDefault: Fn(&mut gpui_kit::App) + Clone + 'static,
{
    if password_protected {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .p(px(24.0))
            .child(
                div()
                    .size(px(52.0))
                    .rounded(px(14.0))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide_svg("lock", 24.0).text_color(pal.accent_text)),
            )
            .child(
                div()
                    .text_center()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text_primary)
                    .child(i18n::tr_zh("此 PDF 文档已启用密码加密保护")),
            )
            .child(
                div()
                    .text_center()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                    .text_color(pal.text_secondary)
                    .child(i18n::tr_zh("请使用系统默认 PDF 阅读器输入密码查看")),
            )
            .child(
                h_dir()
                    .id("ql-pdf-locked-open")
                    .h(px(32.0))
                    .px(px(16.0))
                    .gap(px(6.0))
                    .rounded(px(R_CONTROL))
                    .items_center()
                    .cursor_pointer()
                    .bg(pal.accent)
                    .on_click(move |_, _, cx| on_open_default(cx))
                    .child(lucide_svg("external-link", 13.5).flex_shrink_0().text_color(gpui_kit::white()))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui_kit::white())
                            .whitespace_nowrap()
                            .child(i18n::tr_zh("使用外部阅读器打开")),
                    ),
            )
            .into_any_element();
    }

    let safe_total = total_pages.max(1);
    let cur_idx = active_page.min(safe_total.saturating_sub(1));
    let cur_page_s = (cur_idx + 1).to_string();
    let total_pages_s = safe_total.to_string();
    let zoom_pct_s = format!("{:.0}", pdf_zoom * 100.0);
    let page_w = (760.0 * pdf_zoom.clamp(0.5, 2.5)).round();
    let prev_cb = on_go_page.clone();
    let next_cb = on_go_page.clone();
    let first_cb = on_go_page.clone();
    let last_cb = on_go_page.clone();

    v_flex()
        .size_full()
        .overflow_hidden()
        // 顶部无限页码直跳导航条
        .child(
            h_dir()
                .w_full()
                .min_h(px(38.0))
                .px(px(14.0))
                .py(px(5.0))
                .flex_shrink_0()
                .gap(px(10.0))
                .bg(pal.surface_elevated)
                .border_b_1()
                .border_color(pal.border_hairline)
                .items_center()
                .justify_between()
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(px(5.0))
                        .items_center()
                        .child(
                            h_dir()
                                .id("ql-pdf-first")
                                .h(px(25.0))
                                .px(px(8.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(move |_, _, cx| first_cb(0, cx))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("首页")),
                                ),
                        )
                        .child(
                            h_dir()
                                .id("ql-pdf-prev")
                                .h(px(25.0))
                                .px(px(8.0))
                                .gap(px(3.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(move |_, _, cx| {
                                    if cur_idx > 0 {
                                        prev_cb(cur_idx - 1, cx);
                                    }
                                })
                                .child(
                                    lucide_svg(icon_chevron_back(), 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.text_primary),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_primary)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("上一页")),
                                ),
                        )
                        .child(
                            div()
                                .px(px(10.0))
                                .font_family(cached_mono_font_family())
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .whitespace_nowrap()
                                .child(i18n::tr_zh_fmt(
                                    "第 {{page}} / {{total}} 页",
                                    &[
                                        ("page", cur_page_s.as_str()),
                                        ("total", total_pages_s.as_str()),
                                    ],
                                )),
                        )
                        .child(
                            h_dir()
                                .id("ql-pdf-next")
                                .h(px(25.0))
                                .px(px(8.0))
                                .gap(px(3.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(move |_, _, cx| {
                                    if cur_idx + 1 < safe_total {
                                        next_cb(cur_idx + 1, cx);
                                    }
                                })
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_primary)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("下一页")),
                                )
                                .child(
                                    lucide_svg(icon_chevron_forward(), 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.text_primary),
                                ),
                        )
                        .child(
                            h_dir()
                                .id("ql-pdf-last")
                                .h(px(25.0))
                                .px(px(8.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(move |_, _, cx| last_cb(safe_total.saturating_sub(1), cx))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("末页")),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_end_dir()
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh(
                            "WinRT 原生矢量渲染 · 支持全页按需加载与 PageUp/PageDown 翻页",
                        )),
                ),
        )
        // 中央高清渲染舞台
        .child(ql_scroll_frame(
            "ql-pdf-page-scrollbar",
            scroll_handle,
            ScrollbarAxis::Both,
            pal,
            v_flex()
                .id("ql-pdf-page-scroll")
                .size_full()
                .p(px(18.0))
                .items_center()
                .overflow_scroll()
                .track_scroll(scroll_handle)
                .child(if let Some(arc) = page_cache.get(&cur_idx) {
                    v_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(page_w))
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .bg(gpui_kit::white())
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow_md()
                                .child(pdf_page_image(arc.clone(), page_w)),
                        )
                        .child(
                            div()
                                .font_family(cached_mono_font_family())
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_fmt(
                                    "第 {{page}} / {{total}} 页 · {{zoom}}%",
                                    &[
                                        ("page", cur_page_s.as_str()),
                                        ("total", total_pages_s.as_str()),
                                        ("zoom", zoom_pct_s.as_str()),
                                    ],
                                )),
                        )
                        .into_any_element()
                } else if loading_pages.contains(&cur_idx) {
                    v_flex()
                        .w(px(page_w.min(680.0)))
                        .h(px(460.0))
                        .rounded(px(8.0))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(lucide_svg("loader-circle", 24.0).text_color(pal.accent_text))
                        .child(
                            div()
                                .text_center()
                                .px(px(16.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_fmt(
                                    "正在按需高清渲染第 {{page}} 页…",
                                    &[("page", cur_page_s.as_str())],
                                )),
                        )
                        .into_any_element()
                } else {
                    div()
                        .p(px(24.0))
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh(
                            "该 PDF 页暂无法光栅化，请按 Enter 使用系统默认阅读器查看",
                        ))
                        .into_any_element()
                }),
        ))
        .into_any_element()
}

#[cfg(test)]
#[path = "office_pdf_tests.rs"]
mod tests;
