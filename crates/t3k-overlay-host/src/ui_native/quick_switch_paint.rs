// ─────────────────────────────────────────────────────────────────────────────
// ui_native/quick_switch_paint.rs — QuickSwitch v2 纯 Direct2D 帧渲染管线
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rgba};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::ui_native::QuickSwitchViewState;
use crate::ui_native::quick_switch_win::{QsHit, QsLayout};
use crate::ui_native::text_input::NativeTextInput;
use crate::ui_native::theme::{ThemeFonts, ThemePalette, with_alpha};
use crate::ui_native::widgets::{
    RectF, ScrollState, draw_keycap_badge, draw_soft_shadow, draw_text, fill_rounded_rect,
    measure_ui_text_width, rtl_rect, stroke_rounded_rect,
};
use t3k_window_manager::core::geometry::clamp_finite_f32;
use t3k_window_manager::core::i18n::UiKey;
use windows::Win32::Foundation::{RECT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Dwm::DwmQueryThumbnailSourceSize;

pub(crate) fn compute_qs_layout(
    state: &QuickSwitchViewState,
    w: f32,
    h: f32,
    list_ratio: f32,
    scroll: &mut ScrollState,
) -> QsLayout {
    let s = ThemeFonts::from_ui_scale(state.theme.ui_scale).ui_scale;
    let is_rtl = state.theme.lang.is_rtl();

    let min_list_w = 230.0 * s;
    let max_list_w = (w - 280.0 * s).max(min_list_w);
    let list_w = clamp_finite_f32(w * list_ratio, min_list_w, max_list_w);
    let preview_x_ltr = list_w + 1.0;
    let preview_w = (w - preview_x_ltr).max(120.0);

    let pad = 14.0;
    let mut top_y = pad;
    if state.same_app_mode && !state.scope_title.is_empty() {
        top_y += 24.0 * s + 8.0;
    }
    let show_search = state.search_visible || state.search_locked || !state.filter_text.is_empty();
    let search_h = if show_search { 36.0 * s } else { 0.0 };
    let search_y = if show_search {
        (h - pad - search_h).max(top_y + 40.0)
    } else {
        h - pad
    };
    let list_h = (search_y - top_y - if show_search { 8.0 } else { 0.0 }).max(20.0);

    let root = RectF::new(0.0, 0.0, w, h);
    let list_vp_ltr = RectF::new(pad, top_y, (list_w - pad * 2.0).max(40.0), list_h);
    let search_box_ltr = RectF::new(pad, search_y, (list_w - pad * 2.0).max(40.0), search_h);
    let preview_ltr = RectF::new(preview_x_ltr, 0.0, preview_w, h);
    let split_ltr = RectF::new(list_w - 4.0, 0.0, 9.0, h);

    let list_viewport = rtl_rect(root, list_vp_ltr, is_rtl);
    let search_box = rtl_rect(root, search_box_ltr, is_rtl);
    let preview_pane = rtl_rect(root, preview_ltr, is_rtl);
    let splitter_hit = rtl_rect(root, split_ltr, is_rtl);

    let right_slot = if !state.filter_text.is_empty() {
        28.0
    } else if state.show_numbers {
        40.0 * s
    } else {
        8.0
    };
    let search_text_ltr = RectF::new(
        search_box.x + 10.0 + 14.0 * s + 8.0,
        search_box.y,
        (search_box.w - (10.0 + 14.0 * s + 8.0 + right_slot)).max(24.0),
        search_box.h,
    );
    let search_text = rtl_rect(search_box, search_text_ltr, is_rtl);
    let clear_ltr = RectF::new(
        search_box.right() - 8.0 - 24.0,
        search_box.y + (search_box.h - 24.0) * 0.5,
        24.0,
        24.0,
    );
    let clear_btn = rtl_rect(search_box, clear_ltr, is_rtl);

    let dock_w = 204.0;
    let dock_h = 36.0;
    let dock_bar = RectF::new(
        preview_pane.x + (preview_pane.w - dock_w) * 0.5,
        preview_pane.bottom() - 46.0,
        dock_w,
        dock_h,
    );
    let mut dock_btns = [RectF::default(); 5];
    for (i, slot_r) in dock_btns.iter_mut().enumerate() {
        let bx = dock_bar.x + 6.0 + (i as f32) * (34.0 + 4.0);
        *slot_r = RectF::new(bx, dock_bar.y + 4.0, 34.0, 28.0);
    }

    let row_h = (if state.compact_list { 40.0 } else { 48.0 }) * s;
    let row_stride = row_h + 5.0 * s;
    let content_h = (state.items.len() as f32) * row_stride;
    scroll.set_metrics(list_viewport.h, content_h);

    QsLayout {
        list_w,
        splitter_hit,
        list_viewport,
        row_h,
        row_stride,
        search_box,
        search_text,
        clear_btn,
        preview_pane,
        dock_bar,
        dock_btns,
    }
}

pub(crate) fn fit_thumbnail_centered(
    thumb: isize,
    slot_left: f32,
    slot_top: f32,
    slot_w: f32,
    slot_h: f32,
) -> RECT {
    let src_sz = unsafe { DwmQueryThumbnailSourceSize(thumb) }.unwrap_or(SIZE {
        cx: 1280,
        cy: 800,
    });
    let sw = src_sz.cx.max(1) as f32;
    let sh = src_sz.cy.max(1) as f32;
    let fit = (slot_w / sw).min(slot_h / sh).min(1.25);
    let dw = (sw * fit).max(48.0);
    let dh = (sh * fit).max(36.0);
    let l = (slot_left + (slot_w - dw) * 0.5).round() as i32;
    let t = (slot_top + (slot_h - dh) * 0.5).round() as i32;
    RECT {
        left: l,
        top: t,
        right: l + dw.round() as i32,
        bottom: t + dh.round() as i32,
    }
}

pub(crate) struct QsPaintContext<'a> {
    pub state: &'a QuickSwitchViewState,
    pub layout: &'a QsLayout,
    pub pal: &'a ThemePalette,
    pub fonts: &'a ThemeFonts,
    pub w: f32,
    pub h: f32,
    pub hover: QsHit,
    pub hover_in_preview: bool,
    pub dragging_splitter: bool,
    pub has_live_thumb: bool,
    pub scroll: ScrollState,
    pub anim_sel_y: Option<f32>,
    pub row_bitmaps: &'a [Option<ID2D1Bitmap>],
    pub selected_bitmap: &'a Option<ID2D1Bitmap>,
}

pub(crate) fn paint_quick_switch_frame(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &QsPaintContext<'_>,
    input: &mut NativeTextInput,
) {
    let state = ctx.state;
    let layout = ctx.layout;
    let pal = ctx.pal;
    let fonts = ctx.fonts;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let s = fonts.ui_scale;
    let (w, h) = (ctx.w, ctx.h);
    let root = RectF::new(0.0, 0.0, w, h);

    let clear_col = if pal.translucent_backdrop {
        rgba(0.0, 0.0, 0.0, 0.0)
    } else {
        pal.qs_bg
    };
    unsafe {
        rt.Clear(Some(&clear_col));
    }
    fill_rounded_rect(rt, brush, root, 8.0, pal.qs_bg);

    if state.same_app_mode && !state.scope_title.is_empty() {
        let cap_h = 22.0 * s;
        let tw =
            measure_ui_text_width(gfx, &state.scope_title, lang, fonts.caption, TextWeight::SemiBold);
        let cap_w = (tw + 16.0 + 13.0 * s + 5.0).min((layout.list_w - 28.0).max(60.0));
        let cap_r = rtl_rect(root, RectF::new(14.0, 14.0, cap_w, cap_h), is_rtl);
        fill_rounded_rect(rt, brush, cap_r, 6.0, pal.accent_soft_bg);
        let ic_sz = 13.0 * s;
        let ic_r = rtl_rect(
            cap_r,
            RectF::new(
                cap_r.x + 8.0,
                cap_r.y + (cap_h - ic_sz) * 0.5,
                ic_sz,
                ic_sz,
            ),
            is_rtl,
        );
        icons.draw_icon(
            gfx, rt, brush, LucideIcon::Layers, ic_r.x, ic_r.y, ic_sz, pal.accent, 1.85, false,
        );
        let tx_r = rtl_rect(
            cap_r,
            RectF::new(
                cap_r.x + 8.0 + ic_sz + 5.0,
                cap_r.y,
                (cap_r.w - 16.0 - ic_sz - 5.0).max(16.0),
                cap_h,
            ),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            &state.scope_title,
            tx_r,
            lang,
            fonts.caption,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            pal.accent,
            false,
            true,
        );
    }

    let vp = layout.list_viewport;
    if state.items.is_empty() {
        draw_text(
            gfx,
            rt,
            brush,
            lang.text(UiKey::QsEmptyLabel),
            vp,
            lang,
            fonts.body,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            pal.text_muted,
            false,
            true,
        );
    } else {
        unsafe {
            rt.PushAxisAlignedClip(&vp.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        let first_vis = (ctx.scroll.offset / layout.row_stride.max(1.0))
            .floor()
            .max(0.0) as usize;
        let last_vis =
            (((ctx.scroll.offset + vp.h) / layout.row_stride.max(1.0)).ceil() as usize + 1)
                .min(state.items.len());

        // 丝滑选中高亮胶囊（支持 120/144Hz 指数阻尼平滑滑移，静止即零 CPU）
        if state.selected_index >= 0 && (state.selected_index as usize) < state.items.len() {
            let content_y = ctx
                .anim_sel_y
                .unwrap_or((state.selected_index as f32) * layout.row_stride);
            let pill_r = RectF::new(vp.x, vp.y + content_y - ctx.scroll.offset, vp.w, layout.row_h);
            fill_rounded_rect(rt, brush, pill_r, 8.0, pal.qs_selected_bg);
            if pal.high_contrast {
                stroke_rounded_rect(rt, brush, pill_r, 8.0, 1.0, pal.accent);
            }
        }

        for idx in first_vis..last_vis {
            let item = &state.items[idx];
            let ry = vp.y + (idx as f32) * layout.row_stride - ctx.scroll.offset;
            let row_r = RectF::new(vp.x, ry, vp.w, layout.row_h);
            let is_sel = idx as i32 == state.selected_index;
            let is_row_hover =
                ctx.hover == QsHit::Row(idx) || ctx.hover == QsHit::RowClose(idx);
            if !is_sel && is_row_hover {
                fill_rounded_rect(rt, brush, row_r, 8.0, pal.qs_hover_bg);
            }

            let mut cur_x = row_r.x + 10.0;
            if state.show_numbers && !item.number_label.is_empty() {
                let kc_sz = 22.0 * s;
                let kc_r = rtl_rect(
                    row_r,
                    RectF::new(cur_x, row_r.y + (row_r.h - kc_sz) * 0.5, kc_sz, kc_sz),
                    is_rtl,
                );
                draw_keycap_badge(
                    gfx,
                    rt,
                    brush,
                    kc_r,
                    5.0,
                    &item.number_label,
                    is_sel,
                    pal,
                    fonts,
                    lang,
                );
                cur_x += kc_sz + 10.0;
            }

            let icon_sz = (if state.compact_list { 24.0 } else { 28.0 }) * s;
            let ic_r = rtl_rect(
                row_r,
                RectF::new(cur_x, row_r.y + (row_r.h - icon_sz) * 0.5, icon_sz, icon_sz),
                is_rtl,
            );
            if let Some(Some(bmp)) = ctx.row_bitmaps.get(idx) {
                unsafe {
                    rt.DrawBitmap(
                        bmp,
                        Some(&ic_r.to_d2d()),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            } else {
                fill_rounded_rect(rt, brush, ic_r, 6.0, pal.qs_badge_bg);
            }
            cur_x += icon_sz + 10.0;

            let close_sz = 26.0 * s;
            let mut right_edge = row_r.right() - 8.0 - close_sz - 6.0;
            if item.is_pinned {
                let pin_sz = 12.0 * s;
                let pin_r = rtl_rect(
                    row_r,
                    RectF::new(
                        right_edge - pin_sz,
                        row_r.y + (row_r.h - pin_sz) * 0.5,
                        pin_sz,
                        pin_sz,
                    ),
                    is_rtl,
                );
                icons.draw_icon(
                    gfx, rt, brush, LucideIcon::Pin, pin_r.x, pin_r.y, pin_sz, pal.accent, 1.85,
                    false,
                );
                right_edge -= pin_sz + 6.0;
            }
            if !item.state_badge.is_empty() {
                let bw = (measure_ui_text_width(
                    gfx,
                    &item.state_badge,
                    lang,
                    fonts.caption,
                    TextWeight::Medium,
                ) + 12.0)
                    .min(86.0 * s);
                let bh = 22.0 * s;
                let badge_r = rtl_rect(
                    row_r,
                    RectF::new(right_edge - bw, row_r.y + (row_r.h - bh) * 0.5, bw, bh),
                    is_rtl,
                );
                fill_rounded_rect(rt, brush, badge_r, 5.0, pal.qs_badge_bg);
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &item.state_badge,
                    badge_r,
                    lang,
                    fonts.caption,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    pal.text_secondary,
                    false,
                    true,
                );
                right_edge -= bw + 8.0;
            }

            let text_w = (right_edge - cur_x).max(24.0);
            let title_font = if state.compact_list {
                (13.5 * s).max(12.0)
            } else {
                fonts.row_title
            };
            let weight = if is_sel {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            };
            let title_color = if item.is_minimized && !is_sel {
                pal.text_secondary
            } else {
                pal.text_primary
            };
            if state.show_app_names && !item.app_name.is_empty() {
                let half_h = row_r.h * 0.5;
                let t_r = rtl_rect(row_r, RectF::new(cur_x, row_r.y + 3.0, text_w, half_h), is_rtl);
                let a_r = rtl_rect(
                    row_r,
                    RectF::new(cur_x, row_r.y + half_h - 1.0, text_w, half_h - 2.0),
                    is_rtl,
                );
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &item.title,
                    t_r,
                    lang,
                    title_font,
                    weight,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    title_color,
                    false,
                    true,
                );
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &item.app_name,
                    a_r,
                    lang,
                    fonts.caption,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    pal.text_secondary,
                    false,
                    true,
                );
            } else {
                let t_r = rtl_rect(row_r, RectF::new(cur_x, row_r.y, text_w, row_r.h), is_rtl);
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &item.title,
                    t_r,
                    lang,
                    title_font,
                    weight,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    title_color,
                    false,
                    true,
                );
            }

            if is_row_hover && !item.is_tray {
                let cls_r = rtl_rect(
                    row_r,
                    RectF::new(
                        row_r.right() - 8.0 - close_sz,
                        row_r.y + (row_r.h - close_sz) * 0.5,
                        close_sz,
                        close_sz,
                    ),
                    is_rtl,
                );
                if ctx.hover == QsHit::RowClose(idx) {
                    fill_rounded_rect(rt, brush, cls_r, 6.0, pal.qs_close_hover);
                }
                let x_sz = 14.0 * s;
                icons.draw_icon(
                    gfx,
                    rt,
                    brush,
                    LucideIcon::Close,
                    cls_r.x + (cls_r.w - x_sz) * 0.5,
                    cls_r.y + (cls_r.h - x_sz) * 0.5,
                    x_sz,
                    pal.text_secondary,
                    1.85,
                    false,
                );
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }
        ctx.scroll
            .draw_v_scrollbar(rt, brush, vp, pal, is_rtl, ctx.hover == QsHit::Scrollbar);
    }

    let sb = layout.search_box;
    if sb.h > 4.0 {
        let search_active = state.search_locked || !state.filter_text.is_empty() || input.focused;
        fill_rounded_rect(
            rt,
            brush,
            sb,
            8.0,
            if search_active {
                pal.qs_search_bg
            } else {
                pal.qs_search_idle_bg
            },
        );
        stroke_rounded_rect(
            rt,
            brush,
            sb,
            8.0,
            1.0,
            if state.search_locked || !state.filter_text.is_empty() {
                pal.accent_subtle_border
            } else {
                pal.border_strong
            },
        );
        let s_ic = 14.0 * s;
        let s_ic_r = rtl_rect(
            sb,
            RectF::new(sb.x + 10.0, sb.y + (sb.h - s_ic) * 0.5, s_ic, s_ic),
            is_rtl,
        );
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Search,
            s_ic_r.x,
            s_ic_r.y,
            s_ic,
            if state.search_locked || !state.filter_text.is_empty() {
                pal.accent
            } else {
                pal.text_muted
            },
            1.85,
            false,
        );
        input.draw(
            gfx,
            rt,
            brush,
            layout.search_text,
            lang.text(UiKey::QsSearchPlaceholder),
            lang,
            (13.5 * s).max(12.0),
            pal,
        );

        if !state.filter_text.is_empty() {
            if ctx.hover == QsHit::ClearSearchBtn {
                fill_rounded_rect(rt, brush, layout.clear_btn, 5.0, pal.btn_ghost_hover);
            }
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Close,
                layout.clear_btn.x + (layout.clear_btn.w - 13.0) * 0.5,
                layout.clear_btn.y + (layout.clear_btn.h - 13.0) * 0.5,
                13.0,
                pal.text_muted,
                1.85,
                false,
            );
        } else if state.show_numbers {
            let hint_w = 34.0 * s;
            let hint_h = 22.0 * s;
            let hint_r = rtl_rect(
                sb,
                RectF::new(
                    sb.right() - 8.0 - hint_w,
                    sb.y + (sb.h - hint_h) * 0.5,
                    hint_w,
                    hint_h,
                ),
                is_rtl,
            );
            fill_rounded_rect(rt, brush, hint_r, 5.0, pal.qs_keycap_bg);
            stroke_rounded_rect(rt, brush, hint_r, 5.0, 1.0, pal.qs_keycap_border);
            draw_text(
                gfx,
                rt,
                brush,
                "1-9",
                hint_r,
                lang,
                fonts.caption,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                pal.text_muted,
                false,
                false,
            );
        }
    }

    let split_hot = ctx.hover == QsHit::Splitter || ctx.dragging_splitter;
    let split_x = if is_rtl { w - layout.list_w } else { layout.list_w };
    let line_w = if split_hot { 2.0 } else { 1.0 };
    let line_x = if split_hot { split_x - 0.5 } else { split_x };
    fill_rounded_rect(
        rt,
        brush,
        RectF::new(line_x, 16.0, line_w, (h - 32.0).max(1.0)),
        1.0,
        if split_hot {
            pal.accent
        } else {
            pal.qs_divider
        },
    );

    let pp = layout.preview_pane;
    if !state.items.is_empty() && (ctx.has_live_thumb || pal.high_contrast) {
        let slot_r = RectF::new(
            pp.x + 22.0,
            pp.y + 20.0,
            (pp.w - 44.0).max(40.0),
            (pp.h - 68.0).max(40.0),
        );
        stroke_rounded_rect(rt, brush, slot_r, 8.0, 1.0, pal.qs_preview_border);
    }
    if !ctx.has_live_thumb && !state.items.is_empty() {
        let card_sz = 64.0;
        let cx = pp.x + pp.w * 0.5;
        let cy = pp.y + pp.h * 0.5 - 32.0;
        let card_r = RectF::new(cx - card_sz * 0.5, cy - card_sz * 0.5, card_sz, card_sz);
        draw_soft_shadow(rt, brush, card_r, 16.0, 4.0, 10.0, pal.card_shadow);
        fill_rounded_rect(rt, brush, card_r, 16.0, pal.card_bg);
        stroke_rounded_rect(rt, brush, card_r, 16.0, 1.0, pal.border_subtle);
        if let Some(bmp) = ctx.selected_bitmap {
            let img_r = RectF::new(card_r.x + 12.0, card_r.y + 12.0, 40.0, 40.0);
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&img_r.to_d2d()),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
        draw_text(
            gfx,
            rt,
            brush,
            &state.selected_title,
            RectF::new(
                pp.x + 36.0,
                card_r.bottom() + 14.0,
                (pp.w - 72.0).max(40.0),
                26.0 * s,
            ),
            lang,
            fonts.title,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            pal.text_primary,
            false,
            true,
        );
        draw_text(
            gfx,
            rt,
            brush,
            lang.text(UiKey::QsPreviewUnavailableHint),
            RectF::new(
                pp.x + 36.0,
                card_r.bottom() + 44.0,
                (pp.w - 72.0).max(40.0),
                64.0 * s,
            ),
            lang,
            fonts.small,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Near,
            pal.text_secondary,
            true,
            false,
        );
    }

    if !state.items.is_empty() && ctx.hover_in_preview {
        let db = layout.dock_bar;
        draw_soft_shadow(rt, brush, db, 10.0, 3.0, 10.0, pal.modal_shadow);
        fill_rounded_rect(rt, brush, db, 10.0, pal.card_bg);
        stroke_rounded_rect(rt, brush, db, 10.0, 1.0, pal.border_strong);

        let dock_icons = [
            (LucideIcon::Pin, 16.0),
            (LucideIcon::Minus, 16.0),
            (LucideIcon::Maximize, 14.0),
            (LucideIcon::Tray, 16.0),
            (LucideIcon::Close, 16.0),
        ];
        for (i, (ic, sz)) in dock_icons.iter().enumerate() {
            let br = layout.dock_btns[i];
            let is_disabled = i == 0 && !state.allow_pin_action;
            let is_hov = !is_disabled && ctx.hover == QsHit::DockBtn(i);
            let is_pin_on = i == 0 && state.selected_is_pinned;
            let bg = if i == 4 && is_hov {
                pal.danger_hover_bg
            } else if is_pin_on {
                pal.accent_soft_bg
            } else if is_hov {
                pal.btn_ghost_hover
            } else {
                with_alpha(pal.card_bg, 0.0)
            };
            fill_rounded_rect(rt, brush, br, 6.0, bg);
            let fg = if is_disabled {
                with_alpha(pal.text_muted, 0.35)
            } else if i == 4 && is_hov {
                pal.danger
            } else if is_pin_on {
                pal.accent
            } else {
                pal.text_secondary
            };
            icons.draw_icon(
                gfx,
                rt,
                brush,
                *ic,
                br.x + (br.w - *sz) * 0.5,
                br.y + (br.h - *sz) * 0.5,
                *sz,
                fg,
                1.85,
                false,
            );
        }
    }

    stroke_rounded_rect(rt, brush, root, 8.0, 1.0, pal.qs_border);
}
