//! 对话框助手内嵌极速搜索浮层 Direct2D 渲染子模块 (`dialog_search_popup_render.rs`)。
//!
//! 严格对齐 `main:src/dialog/DialogRibbonOverlay.cpp:3050-3315`：
//! - 96-DPI D2D 目标下全字号经 `ribbon_dpi_font_px(base, s)` 按 `dpi_scale * text_scale` 缩放；
//! - 顶部搜索输入槽使用与 `WM_CTLCOLOREDIT` 完全一致的不透明合成底色，消除色块贴片；
//! - 列表选中行左 3px 强调竖条、右侧 `68x18` 来源标签胶囊、Recent 时钟图标、收藏书签图标、
//!   折角文件图标（次级灰而非强调色）与底栏服务预热/不可用/SaveFile 安全模式状态文案。

use t3k_dialog::DialogMode;
use t3k_graphics::{PointF, RectF, ThemePalette, VectorIconId};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, HDC, SRCCOPY,
    SelectObject,
};
use windows::core::Interface;

use super::super::dialog_ribbon::dialog_ribbon_menu::{
    draw_bookmark_icon_d2d, draw_clock_icon_d2d, draw_file_icon_d2d, ribbon_dpi_font_px,
};
use super::{
    DialogSearchPopupWindow, FOOTER_HEIGHT_DIP, HEADER_HEIGHT_DIP, InlineSearchEntry,
    InlineSearchSource, ROW_HEIGHT_DIP, SearchPopupHit, composite_opaque_color,
};
use crate::native_win::{color_to_d2d, rect_f_to_d2d, render_vector_icon_d2d, with_overlay_gfx};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_dwrite_text, draw_line, draw_rounded_rect, fill_rounded_rect,
    overlay_text_format, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

fn source_badge_label(entry: &InlineSearchEntry, i18n: &OverlayI18n) -> String {
    match entry.source {
        InlineSearchSource::ExplorerTab => i18n.tr("资源管理器", "Explorer"),
        InlineSearchSource::Favorite => i18n.tr("收藏", "Workspace"),
        InlineSearchSource::Workspace => i18n.tr("工作区", "Workspace"),
        InlineSearchSource::AppMemory => i18n.tr("应用记忆", "Memory"),
        InlineSearchSource::Recent => i18n.tr("最近目录", "Recent"),
        InlineSearchSource::FullDiskIndex => {
            if entry.is_dir {
                i18n.tr("目录", "Folder")
            } else {
                i18n.tr("文件", "File")
            }
        }
    }
}

fn footer_hint_text(popup: &DialogSearchPopupWindow, i18n: &OverlayI18n) -> (String, bool) {
    if popup.service_starting || popup.searching_remote {
        (
            i18n.tr(
                "正在按需启动全盘索引...",
                "Starting full-disk index on demand...",
            ),
            true,
        )
    } else if popup.remote_unavailable {
        (
            i18n.tr(
                "全盘索引服务暂不可用（仅显示本地候选）",
                "Index service unavailable (local candidates only)",
            ),
            false,
        )
    } else if popup.mode == DialogMode::SaveFile {
        (
            i18n.tr(
                "另存为安全模式：强制仅跳转父目录 · Tab 切换 · Esc 关闭",
                "Save As Safe Mode: Folder Only · Tab Scope · Esc Close",
            ),
            true,
        )
    } else if popup.mode == DialogMode::OpenFile
        && popup
            .results
            .get(popup.selected_index)
            .is_some_and(|e| !e.is_dir)
    {
        (
            i18n.tr(
                "Enter 填入文件名 · Shift+Enter 打开 · Ctrl+Enter 仅目录 · Esc 关闭",
                "Enter Fill Name · Shift+Enter Open · Ctrl+Enter Folder Only · Esc Close",
            ),
            false,
        )
    } else {
        (
            i18n.tr(
                "Enter 跳转 · Tab 切换范围 · Ctrl+Enter 仅目录 · Esc 关闭",
                "Enter Jump · Tab Scope · Ctrl+Enter Folder Only · Esc Close",
            ),
            false,
        )
    }
}

pub(super) fn paint_search_popup_to_dc(
    popup: &DialogSearchPopupWindow,
    hdc: HDC,
    client_w: i32,
    client_h: i32,
) {
    if client_w <= 0 || client_h <= 0 {
        return;
    }
    let palette = OverlayThemeHub::global().current_palette();
    let i18n = OverlayI18n::global();
    let s = popup.dpi_scale.clamp(0.75, 4.0);

    let _ = with_overlay_gfx(|gfx| {
        let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
        if mem_dc.is_invalid() {
            return;
        }
        let bmp = unsafe { CreateCompatibleBitmap(hdc, client_w, client_h) };
        if bmp.0.is_null() {
            unsafe {
                let _ = DeleteDC(mem_dc);
            }
            return;
        }
        let old = unsafe { SelectObject(mem_dc, bmp.into()) };

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        if let Ok(dc_rt) = unsafe { gfx.d2d_factory.CreateDCRenderTarget(&props) } {
            let sub = RECT {
                left: 0,
                top: 0,
                right: client_w,
                bottom: client_h,
            };
            if unsafe { dc_rt.BindDC(mem_dc, &sub) }.is_ok() {
                let rt: ID2D1RenderTarget = dc_rt.cast().unwrap();
                unsafe { rt.BeginDraw() };
                render_search_popup_content_d2d(
                    popup,
                    gfx,
                    &rt,
                    RectF::from_xywh(0.0, 0.0, client_w as f32, client_h as f32),
                    &palette,
                    i18n,
                    s,
                );
                let _ = unsafe { rt.EndDraw(None, None) };
                let _ = dc_rt;
            }
        }

        unsafe {
            let _ = BitBlt(hdc, 0, 0, client_w, client_h, Some(mem_dc), 0, 0, SRCCOPY);
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem_dc);
        }
    });
}

fn render_search_popup_content_d2d(
    popup: &DialogSearchPopupWindow,
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
    s: f32,
) {
    let is_rtl = i18n.is_rtl();
    let opaque_panel = palette.panel_bg.with_alpha(1.0);
    let (edit_bg_col, _) = popup.resolve_edit_colors(palette);
    unsafe {
        rt.Clear(Some(&color_to_d2d(opaque_panel)));
    }

    let header_h = HEADER_HEIGHT_DIP * s;
    let footer_h = FOOTER_HEIGHT_DIP * s;

    // 顶部搜索输入栏：使用与 WM_CTLCOLOREDIT 完全一致的不透明底色，杜绝色块贴片
    let pad = 8.0 * s;
    let search_box = RectF::new(pad, 6.0 * s, bounds.right - pad, header_h - 6.0 * s);
    fill_rounded_rect(rt, search_box, 7.0 * s, edit_bg_col);
    draw_rounded_rect(rt, search_box, 7.0 * s, (1.0 * s).max(1.0), palette.accent_border);
    draw_line(
        rt,
        PointF::new(0.0, header_h),
        PointF::new(bounds.right, header_h),
        (1.0 * s).max(1.0),
        palette.divider,
    );

    let search_icon_sz = 14.0 * s;
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionSearch,
        RectF::from_xywh(
            pad + 7.0 * s,
            (header_h - search_icon_sz) * 0.5,
            search_icon_sz,
            search_icon_sz,
        ),
        palette.accent,
        None,
    );

    let meta_font_sz = ribbon_dpi_font_px(11.8, s);
    let title_font_sz = ribbon_dpi_font_px(13.0, s);
    let path_font_sz = ribbon_dpi_font_px(11.8, s);
    let empty_font_sz = ribbon_dpi_font_px(12.5, s);

    // 右侧 Tab 过滤胶囊（[仅文件夹] / [全部]）
    let fp = popup.filter_pill_rect();
    let fp_pressed = popup.pressed_target == Some(SearchPopupHit::FilterPill);
    let fp_lbl = if popup.only_folders {
        i18n.tr("仅文件夹", "Folders")
    } else {
        i18n.tr("全部", "All")
    };
    let fp_bg = if fp_pressed {
        palette.press_bg
    } else if popup.only_folders {
        palette.accent_soft_bg
    } else if popup.filter_pill_hovered {
        palette.hover_bg
    } else {
        palette.panel_bg
    };
    let fp_border = if popup.only_folders || popup.filter_pill_hovered || fp_pressed {
        palette.accent_border
    } else {
        palette.panel_border
    };
    draw_badge_pill_d2d(
        gfx,
        rt,
        fp,
        6.0 * s,
        &fp_lbl,
        fp_bg,
        Some(fp_border),
        if popup.only_folders {
            palette.accent_text
        } else {
            resolve_wcag_accessible_fg(palette.primary_text, opaque_panel, palette)
        },
        meta_font_sz,
        i18n,
    );

    // 结果列表区
    let lr = popup.list_rect();
    unsafe {
        rt.PushAxisAlignedClip(&rect_f_to_d2d(lr), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let fg_pri = resolve_wcag_accessible_fg(palette.primary_text, opaque_panel, palette);
    let fg_sec = resolve_wcag_accessible_fg(palette.secondary_text, opaque_panel, palette);

    if popup.results.is_empty() {
        let empty_msg = if popup.service_starting || popup.searching_remote {
            i18n.tr(
                "正在按需启动全盘索引...",
                "Starting full-disk index on demand...",
            )
        } else {
            i18n.tr("未找到匹配项", "No matching items")
        };
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            empty_font_sz,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            draw_dwrite_text(rt, &empty_msg, &fmt, lr, fg_sec);
        }
    } else {
        let row_h = ROW_HEIGHT_DIP * s;
        let cap = popup.visible_row_capacity();
        let sb_reserve = if popup.results.len() > cap { 8.0 * s } else { 0.0 };
        let name_fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            title_font_sz,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        )
        .ok();
        let sub_fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            path_font_sz,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        )
        .ok();

        for (offset, entry) in popup
            .results
            .iter()
            .skip(popup.scroll_top)
            .take(cap)
            .enumerate()
        {
            let idx = popup.scroll_top + offset;
            let y0 = lr.top + (offset as f32) * row_h;
            let row_rc = RectF::new(
                lr.left,
                y0 + 1.0 * s,
                lr.right - sb_reserve,
                y0 + row_h - 1.0 * s,
            );
            let selected = idx == popup.selected_index;
            let hovered = popup.hovered_index == Some(idx);
            let pressed = popup.pressed_target == Some(SearchPopupHit::Row(idx));
            if pressed {
                fill_rounded_rect(rt, row_rc, 6.0 * s, palette.press_bg);
            } else if selected {
                fill_rounded_rect(rt, row_rc, 6.0 * s, palette.accent_soft_bg);
                let bar_rc = rtl_rect(
                    row_rc,
                    RectF::new(
                        row_rc.left + 2.0 * s,
                        row_rc.top + 7.0 * s,
                        row_rc.left + 5.0 * s,
                        row_rc.bottom - 7.0 * s,
                    ),
                    is_rtl,
                );
                fill_rounded_rect(rt, bar_rc, 1.5 * s, palette.accent);
            } else if hovered {
                fill_rounded_rect(rt, row_rc, 6.0 * s, palette.hover_bg);
            }

            let icon_sz = 15.0 * s;
            let icon_rc = rtl_rect(
                row_rc,
                RectF::from_xywh(
                    row_rc.left + 12.0 * s,
                    row_rc.top + (row_rc.height() - icon_sz) * 0.5,
                    icon_sz,
                    icon_sz,
                ),
                is_rtl,
            );
            let icon_col = if entry.is_dir { palette.accent } else { fg_sec };
            let stroke_w = (1.35 * s).max(1.0);
            match entry.source {
                InlineSearchSource::Favorite | InlineSearchSource::Workspace => {
                    draw_bookmark_icon_d2d(rt, icon_rc, icon_col, stroke_w);
                }
                InlineSearchSource::Recent => {
                    draw_clock_icon_d2d(rt, icon_rc, icon_col, stroke_w);
                }
                _ if entry.is_dir => {
                    render_vector_icon_d2d(
                        gfx,
                        rt,
                        VectorIconId::ActionFolder,
                        icon_rc,
                        icon_col,
                        Some(stroke_w),
                    );
                }
                _ => {
                    draw_file_icon_d2d(rt, icon_rc, icon_col, stroke_w);
                }
            }

            let tag_w = 68.0 * s;
            let tag_h = 18.0 * s;
            let tag_rc_ltr = RectF::from_xywh(
                row_rc.right - tag_w - 8.0 * s,
                row_rc.top + 5.0 * s,
                tag_w,
                tag_h,
            );
            let tag_rc = rtl_rect(row_rc, tag_rc_ltr, is_rtl);
            let tag_lbl = source_badge_label(entry, i18n);
            draw_badge_pill_d2d(
                gfx,
                rt,
                tag_rc,
                4.0 * s,
                &tag_lbl,
                palette.chip_bg,
                None,
                fg_sec,
                meta_font_sz,
                i18n,
            );

            let text_l = row_rc.left + 12.0 * s + icon_sz + 10.0 * s;
            let title_r = (tag_rc_ltr.left - 8.0 * s).max(text_l + 24.0);
            let path_r = (row_rc.right - 10.0 * s).max(text_l + 24.0);

            if let Some(ref nf) = name_fmt {
                let nrc = rtl_rect(
                    row_rc,
                    RectF::new(text_l, row_rc.top + 3.0 * s, title_r, row_rc.top + 22.0 * s),
                    is_rtl,
                );
                draw_dwrite_text(rt, &entry.display_name, nf, nrc, fg_pri);
            }
            if let Some(ref sf) = sub_fmt {
                let src = rtl_rect(
                    row_rc,
                    RectF::new(text_l, row_rc.top + 22.0 * s, path_r, row_rc.bottom - 2.0 * s),
                    is_rtl,
                );
                let sub_txt = if entry.is_dir || entry.parent_dir.is_empty() {
                    entry.path.as_str()
                } else {
                    entry.parent_dir.as_str()
                };
                draw_dwrite_text(rt, sub_txt, sf, src, fg_sec);
            }
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }

    // 滚动条指示器
    let cap_vis = popup.visible_row_capacity();
    if popup.results.len() > cap_vis {
        let sb_w = 4.0 * s;
        let sb_x = lr.right - sb_w;
        fill_rounded_rect(
            rt,
            RectF::from_xywh(sb_x, lr.top, sb_w, lr.height()),
            sb_w * 0.5,
            palette.divider.with_alpha(0.35),
        );
        let ratio = (cap_vis as f32 / popup.results.len() as f32).clamp(0.12, 1.0);
        let thumb_h = (lr.height() * ratio).max(20.0 * s);
        let max_top = popup.results.len().saturating_sub(cap_vis).max(1) as f32;
        let prog = (popup.scroll_top as f32 / max_top).clamp(0.0, 1.0);
        fill_rounded_rect(
            rt,
            RectF::from_xywh(sb_x, lr.top + (lr.height() - thumb_h) * prog, sb_w, thumb_h),
            sb_w * 0.5,
            palette.secondary_text.with_alpha(0.6),
        );
    }

    // 底部状态与安全提示栏
    let footer_top = bounds.bottom - footer_h;
    fill_rounded_rect(
        rt,
        RectF::new(0.0, footer_top, bounds.right, bounds.bottom),
        0.0,
        composite_opaque_color(palette.chip_bg.scale_alpha(0.65), opaque_panel),
    );
    draw_line(
        rt,
        PointF::new(0.0, footer_top),
        PointF::new(bounds.right, footer_top),
        (1.0 * s).max(1.0),
        palette.divider,
    );
    let (hint_text, accent_hint) = footer_hint_text(popup, i18n);
    if let Ok(ffmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        meta_font_sz,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let col = if accent_hint {
            palette.accent_text
        } else {
            fg_sec
        };
        draw_dwrite_text(
            rt,
            &hint_text,
            &ffmt,
            RectF::new(12.0 * s, footer_top, bounds.right - 12.0 * s, bounds.bottom),
            col,
        );
    }

    draw_rounded_rect(
        rt,
        bounds.inset(0.5, 0.5),
        10.0 * s,
        1.0,
        palette.panel_border,
    );
}
