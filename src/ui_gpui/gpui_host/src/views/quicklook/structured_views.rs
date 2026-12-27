// ─────────────────────────────────────────────────────────────────────────────
// quicklook/structured_views.rs — 文件夹钻取、压缩包浏览/解压、字体瀑布流、
//   原生音频播放、视频 5 帧胶片条与 PE/LNK/Hex 专业检视视图
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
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
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{R_CARD, R_CHIP, R_CONTROL};
use crate::views::quicklook::scroll_view::ql_scroll_frame;
use crate::views::quicklook::types::{
    format_duration_sec, ArchiveData, FolderChild, FontData, LnkInfo, MediaMeta, PeInfo,
    VideoProbeData,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSortBy {
    Name,
    Size,
    Modified,
}

/// 1. 文件夹增强浏览器（突破 50 项至 2000 项，支持排序、筛选与点击钻取预览）
#[allow(clippy::too_many_arguments)]
pub fn render_folder_browser_view<FOpenChild, FSort>(
    children: &[FolderChild],
    total_dirs: usize,
    total_files: usize,
    direct_size: &str,
    sort_by: FolderSortBy,
    filter_query: &str,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_open_child: FOpenChild,
    on_sort: FSort,
) -> impl IntoElement
where
    FOpenChild: Fn(String, &mut gpui_kit::App) + Clone + 'static,
    FSort: Fn(FolderSortBy, &mut gpui_kit::App) + Clone + 'static,
{
    let q_low = filter_query.trim().to_ascii_lowercase();
    let mut items: Vec<&FolderChild> = children
        .iter()
        .filter(|c| q_low.is_empty() || c.name.to_lowercase().contains(&q_low))
        .collect();
    items.sort_by(|a, b| {
        b.is_directory.cmp(&a.is_directory).then_with(|| match sort_by {
            FolderSortBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            FolderSortBy::Size => b.size.cmp(&a.size),
            FolderSortBy::Modified => b.modified.cmp(&a.modified),
        })
    });
    let matched_count = items.len();
    if items.len() > 300 {
        items.truncate(300);
    }

    let total_dirs_s = total_dirs.to_string();
    let total_files_s = total_files.to_string();
    let matched_s = matched_count.to_string();
    let direct_size_iso = ltr_isolate(direct_size);
    let summary_text = if direct_size.trim().is_empty() {
        i18n::tr_zh_fmt(
            "{{dirs}} 个文件夹 · {{files}} 个文件",
            &[
                ("dirs", total_dirs_s.as_str()),
                ("files", total_files_s.as_str()),
            ],
        )
    } else {
        i18n::tr_zh_fmt(
            "{{dirs}} 个文件夹 · {{files}} 个文件 · 直属 {{size}}",
            &[
                ("dirs", total_dirs_s.as_str()),
                ("files", total_files_s.as_str()),
                ("size", direct_size_iso.as_str()),
            ],
        )
    };

    v_flex()
        .size_full()
        .overflow_hidden()
        // 统计与排序顶条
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
                        .flex_1()
                        .min_w_0()
                        .gap(px(10.0))
                        .items_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .min_w_0()
                                .text_start_dir()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(summary_text),
                        )
                        .when(!q_low.is_empty(), |r| {
                            r.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.accent_text)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh_fmt(
                                        "筛选命中 {{count}} 项",
                                        &[("count", matched_s.as_str())],
                                    )),
                            )
                        }),
                )
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(px(5.0))
                        .items_center()
                        .children(
                            [
                                (FolderSortBy::Name, "name", i18n::tr_zh("名称")),
                                (FolderSortBy::Size, "size", i18n::tr_zh("大小")),
                                (FolderSortBy::Modified, "modified", i18n::tr_zh("修改日期")),
                            ]
                            .into_iter()
                            .map(|(sb, key, lbl)| {
                                let active = sort_by == sb;
                                let cb = on_sort.clone();
                                h_dir()
                                    .id(SharedString::from(format!("ql-dir-sort-{key}")))
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if active { pal.accent_border } else { pal.border_subtle })
                                    .on_click(move |_, _, cx| cb(sb, cx))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                            .whitespace_nowrap()
                                            .child(lbl),
                                    )
                            }),
                        ),
                ),
        )
        // 子项列表（点击任意子项直接钻取预览！）
        .child(ql_scroll_frame(
            "ql-dir-list-scrollbar",
            scroll_handle,
            ScrollbarAxis::Vertical,
            pal,
            v_flex()
                .id("ql-dir-list-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scroll_handle)
                .children(items.into_iter().enumerate().map(|(i, item)| {
                    let path_open = item.path.clone();
                    let cb = on_open_child.clone();
                    let ico = if item.is_directory { "folder" } else { "file" };
                    let ico_col = if item.is_directory {
                        pal.accent_text
                    } else {
                        pal.text_secondary
                    };
                    h_dir()
                        .id(SharedString::from(format!("ql-dir-item-{i}")))
                        .w_full()
                        .h(px(34.0))
                        .px(px(14.0))
                        .gap(px(10.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .bg(if i % 2 == 1 { pal.surface_elevated } else { pal.surface_bg })
                        .border_b_1()
                        .border_color(pal.border_hairline)
                        .hover(|s| s.bg(pal.accent_soft))
                        .on_click(move |_, _, cx| {
                            if !path_open.is_empty() {
                                cb(path_open.clone(), cx);
                            }
                        })
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(9.0))
                                .items_center()
                                .child(lucide_svg(ico, 14.5).flex_shrink_0().text_color(ico_col))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(item.name.clone()),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(14.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .text_end_dir()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&item.formatted_size)),
                                )
                                .child(
                                    div()
                                        .w(px(136.0))
                                        .text_end_dir()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&item.modified)),
                                )
                                .child(
                                    lucide_svg(icon_chevron_forward(), 12.5)
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted),
                                ),
                        )
                })),
        ))
}

/// 2. 压缩包结构化浏览器（统计 + 过滤 + 解压到同名目录 + 点击单条目免整包解压预览）
#[allow(clippy::too_many_arguments)]
pub fn render_archive_browser_view<FExtractAll, FPreviewEntry>(
    arch: &ArchiveData,
    archive_size: u64,
    filter_query: &str,
    extracting: bool,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_extract_all: FExtractAll,
    on_preview_entry: FPreviewEntry,
) -> impl IntoElement
where
    FExtractAll: Fn(&mut gpui_kit::App) + Clone + 'static,
    FPreviewEntry: Fn(String, &mut gpui_kit::App) + Clone + 'static,
{
    let rtl = is_rtl();
    let q_low = filter_query.trim().to_ascii_lowercase();
    let ratio_str: Option<SharedString> = if arch.total_uncompressed_bytes > 0 && archive_size > 0 {
        let saved = 100.0 * (1.0 - (archive_size as f64 / arch.total_uncompressed_bytes as f64));
        let pct_s = format!("{:.0}", saved.clamp(0.0, 99.0));
        Some(i18n::tr_zh_fmt("压缩率 {{pct}}%", &[("pct", pct_s.as_str())]))
    } else {
        None
    };

    let mut entries: Vec<_> = arch
        .entries
        .iter()
        .filter(|e| q_low.is_empty() || e.path.to_lowercase().contains(&q_low))
        .collect();
    if entries.len() > 350 {
        entries.truncate(350);
    }

    let files_s = arch.total_files.to_string();
    let folders_s = arch.total_folders.to_string();
    let uncomp_iso = ltr_isolate(&arch.formatted_uncompressed_size);

    v_flex()
        .size_full()
        .overflow_hidden()
        .child(
            h_dir()
                .w_full()
                .px(px(14.0))
                .py(px(8.0))
                .flex_shrink_0()
                .bg(pal.surface_elevated)
                .border_b_1()
                .border_color(pal.border_hairline)
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .font_family(cached_mono_font_family())
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .child(ltr_isolate(&arch.format)),
                        )
                        .child(
                            div()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt(
                                    "{{files}} 文件 · {{folders}} 目录 · 解压后 {{size}}",
                                    &[
                                        ("files", files_s.as_str()),
                                        ("folders", folders_s.as_str()),
                                        ("size", uncomp_iso.as_str()),
                                    ],
                                )),
                        )
                        .when_some(ratio_str, |r, ratio| {
                            r.child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(ratio),
                            )
                        })
                        .when(arch.encrypted, |r| {
                            r.child(
                                h_dir()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .gap(px(4.0))
                                    .rounded(px(4.0))
                                    .bg(hex_alpha(0xD97706, 0x22))
                                    .items_center()
                                    .child(lucide_svg("lock", 11.5).flex_shrink_0().text_color(pal.warning))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.warning)
                                            .child(i18n::tr_zh("含加密条目")),
                                    ),
                            )
                        }),
                )
                .child(
                    h_dir()
                        .id("ql-arch-extract-all")
                        .flex_shrink_0()
                        .h(px(27.0))
                        .px(px(11.0))
                        .gap(px(5.0))
                        .rounded(px(R_CHIP))
                        .items_center()
                        .cursor_pointer()
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(move |_, _, cx| {
                            if !extracting {
                                on_extract_all(cx);
                            }
                        })
                        .child(lucide_svg("folder-output", 12.5).flex_shrink_0().text_color(pal.accent_text))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .whitespace_nowrap()
                                .child(if extracting {
                                    i18n::tr_zh("正在解压…")
                                } else {
                                    i18n::tr_zh("解压到当前目录")
                                }),
                        ),
                ),
        )
        .child(if !arch.ok || entries.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(24.0))
                .child(lucide_svg("file-archive", 32.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(if !arch.detail_note.is_empty() {
                            arch.detail_note.clone()
                        } else {
                            i18n::tr_zh_str("无可匹配的压缩包条目")
                        }),
                )
                .into_any_element()
        } else {
            ql_scroll_frame(
                "ql-arch-list-scrollbar",
                scroll_handle,
                ScrollbarAxis::Vertical,
                pal,
                v_flex()
                    .id("ql-arch-list-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(scroll_handle)
                    .children(entries.into_iter().enumerate().map(|(i, e)| {
                    let clean = e.path.trim_end_matches('/');
                    let depth = clean.matches('/').count().min(6);
                    let file_name = clean.rsplit('/').next().unwrap_or(clean).to_string();
                    let can_preview = !e.is_directory && !e.encrypted && e.size <= 16 * 1024 * 1024;
                    let entry_path = e.path.clone();
                    let cb = on_preview_entry.clone();
                    let indent_px = 14.0 + depth as f32 * 14.0;
                    h_dir()
                        .id(SharedString::from(format!("ql-arch-row-{i}")))
                        .w_full()
                        .h(px(32.0))
                        .when(!rtl, |d| d.pl(px(indent_px)).pr(px(14.0)))
                        .when(rtl, |d| d.pr(px(indent_px)).pl(px(14.0)))
                        .gap(px(8.0))
                        .items_center()
                        .justify_between()
                        .when(can_preview, |el| el.cursor_pointer().hover(|s| s.bg(pal.accent_soft)))
                        .bg(if i % 2 == 1 { pal.surface_elevated } else { pal.surface_bg })
                        .border_b_1()
                        .border_color(pal.border_hairline)
                        .on_click(move |_, _, cx| {
                            if can_preview {
                                cb(entry_path.clone(), cx);
                            }
                        })
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(7.0))
                                .items_center()
                                .child(
                                    lucide_svg(
                                        if e.is_directory { "folder" } else { "file" },
                                        13.5,
                                    )
                                    .flex_shrink_0()
                                    .text_color(if e.is_directory {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(file_name),
                                )
                                .when(e.encrypted, |r| {
                                    r.child(lucide_svg("lock", 11.5).flex_shrink_0().text_color(pal.warning))
                                }),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(12.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(px(72.0))
                                        .text_end_dir()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&e.formatted_size)),
                                )
                                .child(
                                    div()
                                        .w(px(128.0))
                                        .text_end_dir()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&e.modified)),
                                ),
                        )
                    })),
            )
            .into_any_element()
        })
}

/// 3. 字体元数据与字号阶梯样张预览器
pub fn render_font_preview_view<FSelectFace>(
    font: &FontData,
    active_face: usize,
    sample_text: &str,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_select_face: FSelectFace,
) -> impl IntoElement
where
    FSelectFace: Fn(usize, &mut gpui_kit::App) + Clone + 'static,
{
    let title = if !font.full_name.is_empty() {
        font.full_name.clone()
    } else if !font.family_name.is_empty() {
        font.family_name.clone()
    } else {
        i18n::tr_zh_str("字体文件")
    };
    let specimen: String = if sample_text.trim().is_empty() {
        if font.has_cjk_support {
            i18n::tr_zh_str("永和九年岁在癸丑 · The quick brown fox jumps over 0123456789")
        } else {
            "The quick brown fox jumps over the lazy dog · 0123456789 !@#$".to_string()
        }
    } else {
        sample_text.to_string()
    };
    let cjk_val = if font.has_cjk_support {
        i18n::tr_zh_str("完整中文")
    } else {
        i18n::tr_zh_str("拉丁为主")
    };

    ql_scroll_frame(
        "ql-font-scrollbar",
        scroll_handle,
        ScrollbarAxis::Vertical,
        pal,
        v_flex()
            .id("ql-font-scroll")
            .size_full()
            .p(px(22.0))
            .gap(px(16.0))
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            // 头部元信息卡
        .child(
            v_flex()
                .p(px(16.0))
                .gap(px(10.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                .font_weight(FontWeight::BOLD)
                                .text_color(pal.text_primary)
                                .child(title),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(&font.format)),
                                )
                                .when(font.is_variable, |r| {
                                    r.child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .bg(pal.control_track)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("Variable 可变字体")),
                                    )
                                }),
                        ),
                )
                .child(
                    h_dir()
                        .flex_wrap()
                        .gap(px(14.0))
                        .child(meta_kv(i18n::tr_zh("样式"), &font.subfamily_name, pal))
                        .child(meta_kv(
                            i18n::tr_zh("字形数"),
                            &ltr_isolate(&font.glyph_count.to_string()),
                            pal,
                        ))
                        .child(meta_kv(
                            i18n::tr_zh("默认字重"),
                            &ltr_isolate(&font.weight_class.to_string()),
                            pal,
                        ))
                        .child(meta_kv(i18n::tr_zh("CJK 支持"), &cjk_val, pal))
                        .when(!font.version.is_empty(), |r| {
                            r.child(meta_kv(i18n::tr_zh("版本"), &ltr_isolate(&font.version), pal))
                        })
                        .when(!font.designer.is_empty(), |r| {
                            r.child(meta_kv(i18n::tr_zh("设计师"), &font.designer, pal))
                        }),
                )
                .when(!font.axes.is_empty(), |col| {
                    col.child(
                        h_dir()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(font.axes.iter().map(|ax| {
                                let min_s = format!("{:.0}", ax.min);
                                let max_s = format!("{:.0}", ax.max);
                                let def_s = format!("{:.0}", ax.default);
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_fmt(
                                        "{{tag}}: {{min}}..{{max}} (默认 {{default}})",
                                        &[
                                            ("tag", ax.tag.as_str()),
                                            ("min", min_s.as_str()),
                                            ("max", max_s.as_str()),
                                            ("default", def_s.as_str()),
                                        ],
                                    ))
                            })),
                    )
                }),
        )
        // TTC 多子字面 Tab
        .when(font.face_names.len() > 1, |col| {
            col.child(
                h_dir()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(font.face_names.iter().enumerate().map(|(i, nm)| {
                        let active = i == active_face;
                        let cb = on_select_face.clone();
                        h_dir()
                            .id(SharedString::from(format!("ql-font-face-{i}")))
                            .h(px(26.0))
                            .px(px(10.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                            .border_1()
                            .border_color(if active { pal.accent_border } else { pal.border_subtle })
                            .on_click(move |_, _, cx| cb(i, cx))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                    .child(nm.clone()),
                            )
                    })),
            )
        })
        // 字号阶梯瀑布流 (14 / 18 / 24 / 32 / 42px)
        .child(
            v_flex()
                .p(px(16.0))
                .gap(px(12.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.border_subtle)
                .children([14.0f32, 18.0, 24.0, 32.0, 42.0].into_iter().map(|sz| {
                    h_dir()
                        .w_full()
                        .gap(px(14.0))
                        .items_baseline()
                        .pb(px(8.0))
                        .border_b_1()
                        .border_color(pal.border_hairline)
                        .child(
                            div()
                                .w(px(42.0))
                                .flex_shrink_0()
                                .font_family(cached_mono_font_family())
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(ltr_isolate(&format!("{:.0}px", sz))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(sz))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .truncate()
                                .child(specimen.clone()),
                        )
                })),
        )
        // ASCII 字符集 + 版权声明
        .child(
            v_flex()
                .p(px(14.0))
                .gap(px(6.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .child(
                    div()
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .text_color(pal.text_primary)
                        .child("ABCDEFGHIJKLMNOPQRSTUVWXYZ  abcdefghijklmnopqrstuvwxyz"),
                )
                .child(
                    div()
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .text_color(pal.text_secondary)
                        .child("0123456789  !@#$%^&*()-_=+[]{}|;:',.<>/?"),
                )
                .when(!font.copyright.is_empty(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .pt(px(4.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(font.copyright.clone()),
                    )
                }),
            ),
    )
}

fn meta_kv(k: impl Into<SharedString>, v: &str, pal: GpuiPalette) -> impl IntoElement {
    let k_str = k.into();
    h_dir()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap(px(5.0))
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .text_color(pal.text_muted)
                .child(format!("{k_str}:")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_start_dir()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .truncate()
                .child(if v.is_empty() { "—".to_string() } else { v.to_string() }),
        )
}

/// 4. 原生零 WebView2 音频播放器舞台（真播放/暂停/进度条 Seek/音量静音/专辑元数据）
#[allow(clippy::too_many_arguments)]
pub fn render_audio_player_view<FToggle, FSeek, FMute, FVol>(
    file_name: &str,
    ext: &str,
    media_meta: Option<&MediaMeta>,
    is_opened: bool,
    is_playing: bool,
    pos_ms: u64,
    dur_ms: u64,
    volume_pct: u32,
    muted: bool,
    err_msg: Option<&str>,
    pal: GpuiPalette,
    on_toggle_play: FToggle,
    on_seek_ratio: FSeek,
    on_toggle_mute: FMute,
    on_set_volume: FVol,
) -> impl IntoElement
where
    FToggle: Fn(&mut gpui_kit::App) + Clone + 'static,
    FSeek: Fn(f32, &mut gpui_kit::App) + Clone + 'static,
    FMute: Fn(&mut gpui_kit::App) + Clone + 'static,
    FVol: Fn(u32, &mut gpui_kit::App) + Clone + 'static,
{
    let title = media_meta
        .filter(|m| !m.title.is_empty())
        .map(|m| m.title.as_str())
        .unwrap_or(file_name);
    let artist = media_meta
        .map(|m| {
            let mut parts = Vec::new();
            if !m.artist.is_empty() {
                parts.push(m.artist.as_str());
            }
            if !m.album.is_empty() {
                parts.push(m.album.as_str());
            }
            parts.join(" · ")
        })
        .unwrap_or_default();

    let effective_dur_sec = if dur_ms > 0 {
        dur_ms as f64 / 1000.0
    } else {
        media_meta.map(|m| m.duration_sec).unwrap_or(0.0)
    };
    let pos_sec = pos_ms as f64 / 1000.0;
    let progress = if dur_ms > 0 {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .p(px(28.0))
        .gap(px(18.0))
        .child(
            v_flex()
                .w_full()
                .max_w(px(520.0))
                .p(px(22.0))
                .gap(px(16.0))
                .rounded(px(16.0))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .shadow_md()
                // 头部唱片圆盘 + 曲目信息
                .child(
                    h_dir()
                        .gap(px(16.0))
                        .items_center()
                        .child(
                            div()
                                .size(px(64.0))
                                .flex_shrink_0()
                                .rounded(px(16.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    lucide_svg(if is_playing { "disc-3" } else { "music" }, 28.0)
                                        .text_color(pal.accent_text),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_start_dir()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(title.to_string()),
                                )
                                .when(!artist.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .truncate()
                                            .child(artist),
                                    )
                                })
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.control_track)
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&ext.to_ascii_uppercase())),
                                        )
                                        .when(media_meta.map(|m| m.bitrate_kbps > 0).unwrap_or(false), |r| {
                                            r.child(
                                                div()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(&format!(
                                                        "{} kbps",
                                                        media_meta.map(|m| m.bitrate_kbps).unwrap_or(0)
                                                    ))),
                                            )
                                        }),
                                ),
                        ),
                )
                // 分段可点击进度条与时间轴（遵循 Apple HIG / Fluent 媒体规范，严格保持 LTR 方向不镜像）
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            h_flex()
                                .w_full()
                                .h(px(12.0))
                                .rounded(px(99.0))
                                .bg(pal.control_track)
                                .overflow_hidden()
                                .children((0..20usize).map(|seg| {
                                    let seg_ratio = (seg as f32 + 0.5) / 20.0;
                                    let filled = seg_ratio <= progress + 0.01;
                                    let cb = on_seek_ratio.clone();
                                    div()
                                        .id(SharedString::from(format!("ql-aud-seek-{seg}")))
                                        .flex_1()
                                        .h_full()
                                        .cursor_pointer()
                                        .bg(if filled { pal.accent } else { pal.control_track })
                                        .on_click(move |_, _, cx| cb(seg as f32 / 20.0, cx))
                                })),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&format_duration_sec(pos_sec))),
                                )
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&format_duration_sec(effective_dur_sec))),
                                ),
                        ),
                )
                // 播放控制 + 音量步进（音量阶梯保持 LTR 由低到高）
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(px(10.0))
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    h_dir()
                                        .id("ql-aud-play-toggle")
                                        .h(px(36.0))
                                        .px(px(18.0))
                                        .gap(px(7.0))
                                        .rounded(px(99.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.accent)
                                        .on_click(move |_, _, cx| on_toggle_play(cx))
                                        .child(
                                            lucide_svg(if is_playing { "pause" } else { "play" }, 15.0)
                                                .flex_shrink_0()
                                                .text_color(gpui_kit::white()),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(gpui_kit::white())
                                                .whitespace_nowrap()
                                                .child(if is_playing {
                                                    i18n::tr_zh("暂停 (Space)")
                                                } else {
                                                    i18n::tr_zh("播放 (Space)")
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .id("ql-aud-mute")
                                        .size(px(28.0))
                                        .rounded(px(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(move |_, _, cx| on_toggle_mute(cx))
                                        .child(
                                            lucide_svg(
                                                if muted || volume_pct == 0 { "volume-x" } else { "volume-2" },
                                                14.5,
                                            )
                                            .text_color(pal.text_secondary),
                                        ),
                                )
                                .children([25u32, 50, 75, 100].into_iter().map(|v| {
                                    let active = !muted && volume_pct >= v;
                                    let cb = on_set_volume.clone();
                                    div()
                                        .id(SharedString::from(format!("ql-aud-vol-{v}")))
                                        .w(px(16.0))
                                        .h(px(10.0 + (v as f32 / 100.0) * 10.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent } else { pal.control_track })
                                        .on_click(move |_, _, cx| cb(v, cx))
                                })),
                        ),
                )
                .when(!is_opened || err_msg.is_some(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .p(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(
                                err_msg
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| {
                                        i18n::tr_zh_str("正在初始化 Windows 原生音频引擎…")
                                    }),
                            ),
                    )
                }),
        )
}

/// 5. 视频智能预览舞台（FFmpeg 5 帧关键帧胶片条 + 点击任意帧大图检视 + 编码参数）
#[allow(clippy::too_many_arguments)]
pub fn render_video_preview_view<FSelectFrame, FOpenDefault>(
    probe: Option<&VideoProbeData>,
    media_meta: Option<&MediaMeta>,
    poster: Option<Arc<Image>>,
    frame_images: &HashMap<usize, Arc<Image>>,
    selected_frame: usize,
    probing: bool,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_select_frame: FSelectFrame,
    on_open_default: FOpenDefault,
) -> impl IntoElement
where
    FSelectFrame: Fn(usize, &mut gpui_kit::App) + Clone + 'static,
    FOpenDefault: Fn(&mut gpui_kit::App) + Clone + 'static,
{
    let hero_img = frame_images
        .get(&selected_frame)
        .cloned()
        .or_else(|| frame_images.get(&0).cloned())
        .or(poster);

    let (w, h, dur, fps, vcodec, acodec, br) = if let Some(p) = probe.filter(|p| p.ok) {
        (
            p.width,
            p.height,
            p.duration_sec,
            p.fps,
            p.video_codec.as_str(),
            p.audio_codec.as_str(),
            p.bitrate_kbps,
        )
    } else if let Some(m) = media_meta {
        (m.width, m.height, m.duration_sec, 0.0, "", "", m.bitrate_kbps)
    } else {
        (0, 0, 0.0, 0.0, "", "", 0)
    };

    ql_scroll_frame(
        "ql-video-scrollbar",
        scroll_handle,
        ScrollbarAxis::Vertical,
        pal,
        v_flex()
            .id("ql-video-scroll")
            .size_full()
            .p(px(18.0))
            .gap(px(14.0))
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            // 主预览帧舞台
        .child(
            div()
                .w_full()
                .h(px(340.0))
                .rounded(px(12.0))
                .overflow_hidden()
                .bg(gpui_kit::black())
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_center()
                .child(if let Some(arc) = hero_img {
                    img(arc).size_full().object_fit(ObjectFit::Contain).into_any_element()
                } else {
                    v_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg(if probing { "loader-circle" } else { "film" }, 34.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_center()
                                .px(px(16.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .text_color(pal.text_muted)
                                .child(if probing {
                                    i18n::tr_zh("正在经 FFmpeg 探针抽取视频关键帧与编码参数…")
                                } else {
                                    i18n::tr_zh("按 Enter 使用系统播放器流畅播放")
                                }),
                        )
                        .into_any_element()
                }),
        )
        // 元数据胶囊 + 外部播放器主按钮
        .child(
            h_dir()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .flex_wrap()
                        .gap(px(6.0))
                        .when(w > 0 && h > 0, |r| r.child(video_chip(ltr_isolate(&format!("{w}×{h}")), pal)))
                        .when(dur > 0.0, |r| r.child(video_chip(ltr_isolate(&format_duration_sec(dur)), pal)))
                        .when(fps > 0.1, |r| r.child(video_chip(ltr_isolate(&format!("{fps:.1} fps")), pal)))
                        .when(!vcodec.is_empty(), |r| r.child(video_chip(ltr_isolate(&vcodec.to_ascii_uppercase()), pal)))
                        .when(!acodec.is_empty(), |r| r.child(video_chip(ltr_isolate(&acodec.to_ascii_uppercase()), pal)))
                        .when(br > 0, |r| r.child(video_chip(ltr_isolate(&format!("{br} kbps")), pal))),
                )
                .child(
                    h_dir()
                        .id("ql-vid-open-player")
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(14.0))
                        .gap(px(6.0))
                        .rounded(px(R_CONTROL))
                        .items_center()
                        .cursor_pointer()
                        .bg(pal.accent)
                        .on_click(move |_, _, cx| on_open_default(cx))
                        .child(lucide_svg("play", 13.0).flex_shrink_0().text_color(gpui_kit::white()))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui_kit::white())
                                .whitespace_nowrap()
                                .child(i18n::tr_zh("外部播放器播放 (Enter)")),
                        ),
                ),
        )
        // 5 帧关键帧故事板胶片条（时间轴顺序严格保持 LTR）
        .when(probe.map(|p| !p.frames.is_empty()).unwrap_or(false), |col| {
            let frames = &probe.unwrap().frames;
            let frames_cnt = frames.len().to_string();
            col.child(
                v_flex()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_fmt(
                                "关键帧预览胶片条（{{count}} 帧 · 点击切换大图）",
                                &[("count", frames_cnt.as_str())],
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.0))
                            .children(frames.iter().enumerate().map(|(i, fr)| {
                                let active = i == selected_frame;
                                let cb = on_select_frame.clone();
                                v_flex()
                                    .id(SharedString::from(format!("ql-vid-frame-{i}")))
                                    .flex_1()
                                    .min_w_0()
                                    .rounded(px(R_CONTROL))
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .bg(pal.surface_elevated)
                                    .border_2()
                                    .border_color(if active { pal.accent } else { pal.border_subtle })
                                    .on_click(move |_, _, cx| cb(i, cx))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(82.0))
                                            .bg(gpui_kit::black())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(if let Some(arc) = frame_images.get(&i) {
                                                img(arc.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element()
                                            } else {
                                                lucide_svg("image", 16.0).text_color(pal.text_muted).into_any_element()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .py(px(3.0))
                                            .text_center()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(if active { pal.accent_text } else { pal.text_muted })
                                            .child(ltr_isolate(&format_duration_sec(fr.timestamp_sec))),
                                    )
                            })),
                    ),
            )
            }),
    )
}

fn video_chip(text: impl Into<SharedString>, pal: GpuiPalette) -> impl IntoElement {
    let text = text.into();
    div()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(R_CHIP))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_subtle)
        .font_family(cached_mono_font_family())
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_secondary)
        .child(text)
}

/// 6. 二进制 / EXE / DLL / LNK 专业检视卡 + 4KB 三栏 Hex+ASCII 检视器 + 一键解锁占用
#[allow(clippy::too_many_arguments)]
pub fn render_binary_inspector_view<FToggleHex, FOpenTarget, FOpenDefault, FUnlock>(
    file_name: &str,
    ext: &str,
    formatted_size: &str,
    modified: &str,
    pe_info: Option<&PeInfo>,
    lnk_info: Option<&LnkInfo>,
    hex_dump_formatted: &str,
    hex_dump_raw: &str,
    show_hex: bool,
    scroll_handle: &ScrollHandle,
    pal: GpuiPalette,
    on_toggle_hex: FToggleHex,
    on_preview_lnk_target: FOpenTarget,
    on_open_default: FOpenDefault,
    on_open_locksmith: FUnlock,
) -> impl IntoElement
where
    FToggleHex: Fn(&mut gpui_kit::App) + Clone + 'static,
    FOpenTarget: Fn(String, &mut gpui_kit::App) + Clone + 'static,
    FOpenDefault: Fn(&mut gpui_kit::App) + Clone + 'static,
    FUnlock: Fn(&mut gpui_kit::App) + Clone + 'static,
{
    let hex_text = if !hex_dump_formatted.is_empty() {
        hex_dump_formatted
    } else {
        hex_dump_raw
    };

    ql_scroll_frame(
        "ql-binary-scrollbar",
        scroll_handle,
        ScrollbarAxis::Vertical,
        pal,
        v_flex()
            .id("ql-binary-scroll")
            .size_full()
            .p(px(22.0))
            .gap(px(14.0))
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            .items_center()
            // 概览卡片
        .child(
            v_flex()
                .w_full()
                .max_w(px(760.0))
                .p(px(18.0))
                .gap(px(14.0))
                .rounded(px(14.0))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    h_dir()
                        .gap(px(14.0))
                        .items_center()
                        .child(
                            div()
                                .size(px(48.0))
                                .flex_shrink_0()
                                .rounded(px(12.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    lucide_svg(
                                        if pe_info.is_some() {
                                            "cpu"
                                        } else if lnk_info.is_some() {
                                            "link-2"
                                        } else {
                                            "binary"
                                        },
                                        22.0,
                                    )
                                    .text_color(pal.accent_text),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_start_dir()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(file_name.to_string()),
                                )
                                .child({
                                    let kind_label = if ext.is_empty() {
                                        i18n::tr_zh_str("二进制文件")
                                    } else {
                                        let ext_up = ext.to_ascii_uppercase();
                                        i18n::tr_zh_fmt_str(
                                            ".{{ext}} 文件",
                                            &[("ext", ext_up.as_str())],
                                        )
                                    };
                                    let size_iso = ltr_isolate(formatted_size);
                                    let mod_iso = ltr_isolate(modified);
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt(
                                            "{{kind}} · {{size}} · 修改于 {{modified}}",
                                            &[
                                                ("kind", kind_label.as_str()),
                                                ("size", size_iso.as_str()),
                                                ("modified", mod_iso.as_str()),
                                            ],
                                        ))
                                }),
                        ),
                )
                // PE 可执行文件版本与架构信息
                .when(pe_info.is_some(), |col| {
                    let pe = pe_info.unwrap();
                    col.child(
                        v_flex()
                            .p(px(12.0))
                            .gap(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(i18n::tr_zh("PE 程序集元信息")),
                            )
                            .child(
                                h_dir()
                                    .flex_wrap()
                                    .gap(px(14.0))
                                    .when(!pe.arch.is_empty(), |r| {
                                        r.child(meta_kv(
                                            i18n::tr_zh("目标架构"),
                                            &ltr_isolate(&pe.arch),
                                            pal,
                                        ))
                                    })
                                    .when(!pe.file_version.is_empty(), |r| {
                                        r.child(meta_kv(
                                            i18n::tr_zh("文件版本"),
                                            &ltr_isolate(&pe.file_version),
                                            pal,
                                        ))
                                    })
                                    .when(!pe.product_name.is_empty(), |r| {
                                        r.child(meta_kv(i18n::tr_zh("产品名称"), &pe.product_name, pal))
                                    })
                                    .when(!pe.company_name.is_empty(), |r| {
                                        r.child(meta_kv(i18n::tr_zh("发布厂商"), &pe.company_name, pal))
                                    })
                                    .when(!pe.original_filename.is_empty(), |r| {
                                        r.child(meta_kv(
                                            i18n::tr_zh("原始文件名"),
                                            &ltr_isolate(&pe.original_filename),
                                            pal,
                                        ))
                                    })
                                    .when(!pe.file_description.is_empty(), |r| {
                                        r.child(meta_kv(i18n::tr_zh("描述"), &pe.file_description, pal))
                                    }),
                            ),
                    )
                })
                // LNK 快捷方式目标卡片
                .when(lnk_info.is_some(), |col| {
                    let lnk = lnk_info.unwrap();
                    let target_for_open = lnk.target_path.clone();
                    let cb = on_preview_lnk_target.clone();
                    col.child(
                        v_flex()
                            .p(px(12.0))
                            .gap(px(7.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(i18n::tr_zh("Windows 快捷方式目标")),
                                    )
                                    .when(!lnk.target_path.is_empty(), |r| {
                                        r.child(
                                            h_dir()
                                                .id("ql-lnk-preview-target")
                                                .flex_shrink_0()
                                                .h(px(24.0))
                                                .px(px(9.0))
                                                .gap(px(4.0))
                                                .rounded(px(R_CHIP))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .on_click(move |_, _, cx| cb(target_for_open.clone(), cx))
                                                .child(lucide_svg("eye", 11.5).flex_shrink_0().text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.accent_text)
                                                        .whitespace_nowrap()
                                                        .child(i18n::tr_zh("直接预览目标文件")),
                                                ),
                                        )
                                    }),
                            )
                            .when(!lnk.target_path.is_empty(), |c| {
                                c.child(meta_kv(
                                    i18n::tr_zh("目标路径"),
                                    &ltr_isolate(&lnk.target_path),
                                    pal,
                                ))
                            })
                            .when(!lnk.arguments.is_empty(), |c| {
                                c.child(meta_kv(
                                    i18n::tr_zh("启动参数"),
                                    &ltr_isolate(&lnk.arguments),
                                    pal,
                                ))
                            })
                            .when(!lnk.working_dir.is_empty(), |c| {
                                c.child(meta_kv(
                                    i18n::tr_zh("起始位置"),
                                    &ltr_isolate(&lnk.working_dir),
                                    pal,
                                ))
                            })
                            .when(!lnk.description.is_empty(), |c| {
                                c.child(meta_kv(i18n::tr_zh("快捷方式备注"), &lnk.description, pal))
                            }),
                    )
                })
                // 动作条
                .child(
                    h_dir()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .id("ql-bin-open")
                                .h(px(30.0))
                                .px(px(14.0))
                                .gap(px(6.0))
                                .rounded(px(R_CONTROL))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.accent)
                                .on_click(move |_, _, cx| on_open_default(cx))
                                .child(lucide_svg("external-link", 13.0).flex_shrink_0().text_color(gpui_kit::white()))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(gpui_kit::white())
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("默认程序打开 (Enter)")),
                                ),
                        )
                        .when(!hex_text.is_empty(), |r| {
                            r.child(
                                h_dir()
                                    .id("ql-bin-toggle-hex")
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if show_hex { pal.accent_soft } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if show_hex { pal.accent_border } else { pal.border_subtle })
                                    .on_click(move |_, _, cx| on_toggle_hex(cx))
                                    .child(lucide_svg("binary", 13.0).flex_shrink_0().text_color(pal.text_primary))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .child(if show_hex {
                                                i18n::tr_zh("收起十六进制视图 (M)")
                                            } else {
                                                i18n::tr_zh("展开 Hex 十六进制视图 (M)")
                                            }),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .id("ql-bin-locksmith")
                                .h(px(30.0))
                                .px(px(12.0))
                                .gap(px(6.0))
                                .rounded(px(R_CONTROL))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(move |_, _, cx| on_open_locksmith(cx))
                                .child(lucide_svg("lock-open", 13.0).flex_shrink_0().text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("检测文件占用解锁")),
                                ),
                        ),
                ),
        )
        // 4KB 三栏十六进制检视区（偏移 | 16 字节 Hex | ASCII）
        .when(show_hex && !hex_text.is_empty(), |col| {
            let lines: Vec<&str> = hex_text.lines().take(256).collect();
            col.child(
                v_flex()
                    .w_full()
                    .max_w(px(760.0))
                    .p(px(14.0))
                    .gap(px(2.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(
                        div()
                            .pb(px(6.0))
                            .mb(px(4.0))
                            .border_b_1()
                            .border_color(pal.border_hairline)
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child("OFFSET    00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F  |ASCII|"),
                    )
                    .children(lines.into_iter().map(|ln| {
                        div()
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .line_height(crate::typography::spx(18.0))
                            .text_color(pal.text_primary)
                            .child(ln.to_string())
                    })),
            )
            }),
    )
}
