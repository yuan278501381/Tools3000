// ─────────────────────────────────────────────────────────────────────────────
// ui_native/workspace_hub_paint.rs — WorkspaceHub 纯 Direct2D 帧渲染管线
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rgba};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::ui_native::WorkspaceHubViewState;
use crate::ui_native::text_input::NativeTextInput;
use crate::ui_native::theme::{ThemeFonts, ThemePalette, with_alpha};
use crate::ui_native::widgets::{
    RectF, ScrollState, draw_icon_label_button, draw_keycap_badge, draw_text, fill_rect,
    fill_rounded_rect, measure_ui_text_width, rtl_rect, stroke_rounded_rect,
};
use crate::ui_native::workspace_hub_win::{WsHubHit, WsHubLayout, compute_row_buttons_layout};
use t3k_window_manager::core::i18n::UiKey;
use windows::Foundation::Numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_ELLIPSE,
    ID2D1Bitmap, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

pub(crate) fn compute_ws_hub_layout(
    gfx: &SharedGraphics,
    state: &WorkspaceHubViewState,
    w: f32,
    h: f32,
    tabs_scroll: &mut ScrollState,
    list_scroll: &mut ScrollState,
) -> WsHubLayout {
    let mut lo = WsHubLayout::default();
    let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
    let s = fonts.ui_scale;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let root = RectF::new(0.0, 0.0, w, h);

    let mut cy = 0.0_f32;
    let title_h = 36.0 * s;
    lo.title_bar = RectF::new(0.0, cy, w, title_h);
    let btn_w = 34.0;
    let btn_h = 28.0;
    let btn_y = (title_h - btn_h) * 0.5;
    lo.btn_close = rtl_rect(root, RectF::new(w - 6.0 - btn_w, btn_y, btn_w, btn_h), is_rtl);
    lo.btn_max = rtl_rect(
        root,
        RectF::new(w - 6.0 - btn_w * 2.0 - 2.0, btn_y, btn_w, btn_h),
        is_rtl,
    );
    lo.btn_pin = rtl_rect(
        root,
        RectF::new(w - 6.0 - btn_w * 3.0 - 4.0, btn_y, btn_w, btn_h),
        is_rtl,
    );
    cy += title_h;

    if state.is_dialog_context {
        let bh = 36.0 * s;
        lo.dialog_banner = RectF::new(0.0, cy, w, bh);
        cy += bh;
    }

    let sb_h = 60.0 * s;
    lo.search_bar = RectF::new(0.0, cy, w, sb_h);
    let cap_lbl = lang.text(UiKey::WsHubCapture);
    let mng_lbl = lang.text(UiKey::WsHubManage);
    let btn_font = (12.5 * s).max(12.0);
    let cap_w =
        (measure_ui_text_width(gfx, cap_lbl, lang, btn_font, TextWeight::SemiBold) + 14.0 * s + 27.0)
            .max(76.0);
    let mng_w =
        (measure_ui_text_width(gfx, mng_lbl, lang, btn_font, TextWeight::SemiBold) + 14.0 * s + 27.0)
            .max(76.0);
    let act_h = 36.0 * s;
    let act_y = cy + (sb_h - act_h) * 0.5;
    let mng_ltr = RectF::new(w - 14.0 - mng_w, act_y, mng_w, act_h);
    let cap_ltr = RectF::new(mng_ltr.x - 10.0 - cap_w, act_y, cap_w, act_h);
    lo.manage_btn = rtl_rect(root, mng_ltr, is_rtl);
    lo.capture_btn = rtl_rect(root, cap_ltr, is_rtl);

    let search_h = 40.0 * s;
    let search_y = cy + (sb_h - search_h) * 0.5;
    let search_w = (cap_ltr.x - 16.0 - 10.0).max(120.0);
    lo.search_box = rtl_rect(root, RectF::new(16.0, search_y, search_w, search_h), is_rtl);
    let clr_sz = 22.0;
    lo.clear_btn = rtl_rect(
        lo.search_box,
        RectF::new(
            lo.search_box.right() - 10.0 - clr_sz,
            lo.search_box.y + (lo.search_box.h - clr_sz) * 0.5,
            clr_sz,
            clr_sz,
        ),
        is_rtl,
    );
    let s_ic = 15.0 * s;
    let right_pad = if !state.filter_text.is_empty() { 38.0 } else { 10.0 };
    lo.search_text = rtl_rect(
        lo.search_box,
        RectF::new(
            lo.search_box.x + 12.0 + s_ic + 8.0,
            lo.search_box.y,
            (lo.search_box.w - (12.0 + s_ic + 8.0 + right_pad)).max(24.0),
            lo.search_box.h,
        ),
        is_rtl,
    );
    cy += sb_h;

    if state.has_any_workspaces {
        let tb_h = 46.0 * s;
        lo.tabs_bar = RectF::new(0.0, cy, w, tb_h);
        let mut right_edge = w - 14.0;
        if !state.active_workspace_id.is_empty() {
            let la_lbl = lang.text(UiKey::WsHubLaunchAll);
            let la_w = (measure_ui_text_width(gfx, la_lbl, lang, btn_font, TextWeight::SemiBold)
                + 13.0 * s
                + 30.0)
                .max(110.0);
            let la_h = 32.0 * s;
            let la_ltr = RectF::new(right_edge - la_w, cy + (tb_h - la_h) * 0.5, la_w, la_h);
            lo.launch_all_btn = rtl_rect(root, la_ltr, is_rtl);
            right_edge = la_ltr.x - 8.0;
        }
        lo.tabs_vp = rtl_rect(
            root,
            RectF::new(16.0, cy, (right_edge - 16.0).max(60.0), tb_h),
            is_rtl,
        );
        let tab_h = 30.0 * s;
        let tab_y = cy + (tb_h - tab_h) * 0.5;
        let mut tx = 0.0_f32;
        let mut raw_tabs = Vec::with_capacity(state.tabs.len());
        for tab in &state.tabs {
            let lw = measure_ui_text_width(
                gfx,
                &tab.label,
                lang,
                btn_font,
                if tab.selected {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
            );
            let cw = measure_ui_text_width(
                gfx,
                &tab.count.to_string(),
                lang,
                fonts.caption,
                TextWeight::SemiBold,
            );
            let tw = (lw + cw + 26.0).max(52.0);
            raw_tabs.push((tx, tw));
            tx += tw + 6.0;
        }
        tabs_scroll.set_metrics(lo.tabs_vp.w, tx);
        for (rx, tw) in raw_tabs {
            let r_ltr = RectF::new(lo.tabs_vp.x + rx - tabs_scroll.offset, tab_y, tw, tab_h);
            lo.tab_rects.push(rtl_rect(lo.tabs_vp, r_ltr, is_rtl));
        }
        cy += tb_h;
    }

    let footer_h = 34.0 * s;
    lo.footer_bar = RectF::new(0.0, (h - footer_h).max(cy + 40.0), w, footer_h);
    lo.body_area = RectF::new(0.0, cy, w, (lo.footer_bar.y - cy).max(40.0));
    lo.list_vp = RectF::new(
        12.0,
        lo.body_area.y + 10.0,
        (w - 24.0).max(80.0),
        (lo.body_area.h - 20.0).max(24.0),
    );
    lo.row_h = 58.0 * s;
    lo.row_stride = 64.0 * s;
    list_scroll.set_metrics(lo.list_vp.h, state.items.len() as f32 * lo.row_stride);

    if !state.has_any_workspaces {
        let e_cap_w =
            (measure_ui_text_width(gfx, cap_lbl, lang, 13.0, TextWeight::SemiBold) + 48.0).max(100.0);
        let e_mng_w =
            (measure_ui_text_width(gfx, mng_lbl, lang, 13.0, TextWeight::SemiBold) + 48.0).max(100.0);
        let total_w = e_cap_w + 10.0 + e_mng_w;
        let bx = (w - total_w) * 0.5;
        let by = lo.body_area.y + lo.body_area.h * 0.5 + 48.0;
        lo.empty_cap_btn = rtl_rect(root, RectF::new(bx, by, e_cap_w, 36.0), is_rtl);
        lo.empty_mng_btn =
            rtl_rect(root, RectF::new(bx + e_cap_w + 10.0, by, e_mng_w, 36.0), is_rtl);
    }

    lo
}

pub(crate) struct WsHubPaintContext<'a> {
    pub state: &'a WorkspaceHubViewState,
    pub lo: &'a WsHubLayout,
    pub pal: &'a ThemePalette,
    pub fonts: &'a ThemeFonts,
    pub w: f32,
    pub h: f32,
    pub is_max: bool,
    pub hover: WsHubHit,
    pub scroll: ScrollState,
    pub row_bitmaps: &'a [Option<ID2D1Bitmap>],
}

pub(crate) fn paint_workspace_hub_frame(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &WsHubPaintContext<'_>,
    input: &mut NativeTextInput,
) {
    let state = ctx.state;
    let lo = ctx.lo;
    let pal = ctx.pal;
    let fonts = ctx.fonts;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let s = fonts.ui_scale;
    let (w, h) = (ctx.w, ctx.h);
    let root = RectF::new(0.0, 0.0, w, h);
    let outer_r = if ctx.is_max { 0.0 } else { 10.0 };

    let clear_col = if pal.translucent_backdrop {
        rgba(0.0, 0.0, 0.0, 0.0)
    } else {
        pal.qs_bg
    };
    unsafe {
        rt.Clear(Some(&clear_col));
    }
    fill_rounded_rect(rt, brush, root, outer_r, pal.qs_bg);

    fill_rect(rt, brush, lo.title_bar, pal.header_bg);
    fill_rect(
        rt,
        brush,
        RectF::new(0.0, lo.title_bar.bottom() - 1.0, w, 1.0),
        pal.border_subtle,
    );
    let ic_sz = 15.0 * s;
    let ic_r = rtl_rect(
        lo.title_bar,
        RectF::new(14.0, (lo.title_bar.h - ic_sz) * 0.5, ic_sz, ic_sz),
        is_rtl,
    );
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Layers,
        ic_r.x,
        ic_r.y,
        ic_sz,
        pal.accent,
        1.85,
        false,
    );

    let title_lbl = lang.text(UiKey::WsHubTitle);
    let title_w = measure_ui_text_width(gfx, title_lbl, lang, fonts.small, TextWeight::SemiBold);
    let title_r = rtl_rect(
        lo.title_bar,
        RectF::new(14.0 + ic_sz + 8.0, 0.0, title_w + 4.0, lo.title_bar.h),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        title_lbl,
        title_r,
        lang,
        fonts.small,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );

    if state.pinned {
        let pb_lbl = lang.text(UiKey::WsHubPinnedBadge);
        let pb_w =
            measure_ui_text_width(gfx, pb_lbl, lang, fonts.caption, TextWeight::SemiBold) + 11.0 * s + 18.0;
        let pb_h = 20.0 * s;
        let pb_r = rtl_rect(
            lo.title_bar,
            RectF::new(
                14.0 + ic_sz + 8.0 + title_w + 10.0,
                (lo.title_bar.h - pb_h) * 0.5,
                pb_w,
                pb_h,
            ),
            is_rtl,
        );
        fill_rounded_rect(rt, brush, pb_r, 5.0, pal.accent_pill_bg);
        stroke_rounded_rect(rt, brush, pb_r, 5.0, 1.0, pal.accent_subtle_border);
        let p_ic = 11.0 * s;
        let p_ic_r = rtl_rect(
            pb_r,
            RectF::new(pb_r.x + 6.0, pb_r.y + (pb_h - p_ic) * 0.5, p_ic, p_ic),
            is_rtl,
        );
        icons.draw_icon(
            gfx, rt, brush, LucideIcon::Pin, p_ic_r.x, p_ic_r.y, p_ic, pal.accent, 1.85, false,
        );
        let p_tx_r = rtl_rect(
            pb_r,
            RectF::new(
                pb_r.x + 6.0 + p_ic + 4.0,
                pb_r.y,
                (pb_w - p_ic - 14.0).max(16.0),
                pb_h,
            ),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            pb_lbl,
            p_tx_r,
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

    let pin_hov = ctx.hover == WsHubHit::TitlePin;
    let pin_bg = if state.pinned {
        if pin_hov {
            pal.accent_hover
        } else {
            pal.accent_pill_bg
        }
    } else if pin_hov {
        pal.btn_ghost_hover
    } else {
        with_alpha(pal.header_bg, 0.0)
    };
    fill_rounded_rect(rt, brush, lo.btn_pin, 6.0, pin_bg);
    if state.pinned {
        stroke_rounded_rect(rt, brush, lo.btn_pin, 6.0, 1.0, pal.accent_subtle_border);
    }
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Pin,
        lo.btn_pin.x + (lo.btn_pin.w - 13.5) * 0.5,
        lo.btn_pin.y + (lo.btn_pin.h - 13.5) * 0.5,
        13.5,
        if state.pinned {
            if pin_hov {
                pal.text_on_accent
            } else {
                pal.accent
            }
        } else {
            pal.text_secondary
        },
        1.85,
        false,
    );

    if ctx.hover == WsHubHit::TitleMax {
        fill_rounded_rect(rt, brush, lo.btn_max, 6.0, pal.btn_ghost_hover);
    }
    icons.draw_icon(
        gfx,
        rt,
        brush,
        if ctx.is_max {
            LucideIcon::Restore
        } else {
            LucideIcon::Maximize
        },
        lo.btn_max.x + (lo.btn_max.w - 12.5) * 0.5,
        lo.btn_max.y + (lo.btn_max.h - 12.5) * 0.5,
        12.5,
        pal.text_secondary,
        1.85,
        false,
    );

    let cls_hov = ctx.hover == WsHubHit::TitleClose;
    if cls_hov {
        fill_rounded_rect(rt, brush, lo.btn_close, 6.0, pal.danger);
    }
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Close,
        lo.btn_close.x + (lo.btn_close.w - 14.0) * 0.5,
        lo.btn_close.y + (lo.btn_close.h - 14.0) * 0.5,
        14.0,
        if cls_hov {
            pal.text_on_accent
        } else {
            pal.text_secondary
        },
        1.85,
        false,
    );

    if state.is_dialog_context {
        fill_rect(rt, brush, lo.dialog_banner, pal.accent_soft_bg);
        fill_rect(
            rt,
            brush,
            RectF::new(0.0, lo.dialog_banner.bottom() - 1.0, w, 1.0),
            pal.accent_subtle_border,
        );
        let bi_sz = 15.0 * s;
        let bi_r = rtl_rect(
            lo.dialog_banner,
            RectF::new(16.0, lo.dialog_banner.y + (lo.dialog_banner.h - bi_sz) * 0.5, bi_sz, bi_sz),
            is_rtl,
        );
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::ArrowRightCircle,
            bi_r.x,
            bi_r.y,
            bi_sz,
            pal.accent,
            1.85,
            false,
        );
        let bt_r = rtl_rect(
            lo.dialog_banner,
            RectF::new(
                16.0 + bi_sz + 8.0,
                lo.dialog_banner.y,
                (w - 32.0 - bi_sz - 8.0).max(40.0),
                lo.dialog_banner.h,
            ),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            &state.dialog_banner_text,
            bt_r,
            lang,
            (12.5 * s).max(12.0),
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            pal.accent,
            false,
            true,
        );
    }

    fill_rect(rt, brush, lo.search_bar, pal.header_bg);
    fill_rect(
        rt,
        brush,
        RectF::new(0.0, lo.search_bar.bottom() - 1.0, w, 1.0),
        pal.qs_divider,
    );
    fill_rounded_rect(rt, brush, lo.search_box, 8.0, pal.qs_search_bg);
    stroke_rounded_rect(
        rt,
        brush,
        lo.search_box,
        8.0,
        1.0,
        if input.focused {
            pal.accent
        } else {
            pal.border_strong
        },
    );
    let s_ic = 15.0 * s;
    let s_ic_r = rtl_rect(
        lo.search_box,
        RectF::new(
            lo.search_box.x + 12.0,
            lo.search_box.y + (lo.search_box.h - s_ic) * 0.5,
            s_ic,
            s_ic,
        ),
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
        if input.focused {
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
        lo.search_text,
        lang.text(UiKey::WsHubSearchPlaceholder),
        lang,
        (13.5 * s).max(12.0),
        pal,
    );
    if !state.filter_text.is_empty() {
        if ctx.hover == WsHubHit::ClearSearchBtn {
            fill_rounded_rect(rt, brush, lo.clear_btn, 5.0, pal.qs_close_hover);
        }
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Close,
            lo.clear_btn.x + (lo.clear_btn.w - 13.0) * 0.5,
            lo.clear_btn.y + (lo.clear_btn.h - 13.0) * 0.5,
            13.0,
            pal.text_secondary,
            1.85,
            false,
        );
    }

    let btn_font = (12.5 * s).max(12.0);
    draw_icon_label_button(
        gfx,
        icons,
        rt,
        brush,
        lo.capture_btn,
        8.0,
        if ctx.hover == WsHubHit::CaptureBtn {
            pal.btn_secondary_hover
        } else {
            pal.btn_secondary_bg
        },
        Some(pal.border_subtle),
        pal.text_primary,
        Some((LucideIcon::Camera, 14.0 * s, false)),
        lang.text(UiKey::WsHubCapture),
        lang,
        btn_font,
        TextWeight::SemiBold,
    );
    draw_icon_label_button(
        gfx,
        icons,
        rt,
        brush,
        lo.manage_btn,
        8.0,
        if ctx.hover == WsHubHit::ManageBtn {
            pal.btn_secondary_hover
        } else {
            pal.btn_secondary_bg
        },
        Some(pal.border_subtle),
        pal.text_primary,
        Some((LucideIcon::Sliders, 14.0 * s, false)),
        lang.text(UiKey::WsHubManage),
        lang,
        btn_font,
        TextWeight::SemiBold,
    );

    if state.has_any_workspaces {
        fill_rect(
            rt,
            brush,
            RectF::new(0.0, lo.tabs_bar.bottom() - 1.0, w, 1.0),
            pal.border_subtle,
        );
        unsafe {
            rt.PushAxisAlignedClip(&lo.tabs_vp.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for (i, tab) in state.tabs.iter().enumerate() {
            if let Some(&tr) = lo.tab_rects.get(i) {
                let hov = ctx.hover == WsHubHit::Tab(i);
                let bg = if tab.selected {
                    pal.accent_pill_bg
                } else if hov {
                    pal.qs_hover_bg
                } else {
                    pal.qs_keycap_bg
                };
                let bc = if tab.selected {
                    pal.accent_subtle_border
                } else {
                    pal.qs_keycap_border
                };
                fill_rounded_rect(rt, brush, tr, 7.0, bg);
                stroke_rounded_rect(rt, brush, tr, 7.0, 1.0, bc);

                let cnt_s = tab.count.to_string();
                let cw =
                    measure_ui_text_width(gfx, &cnt_s, lang, fonts.caption, TextWeight::SemiBold);
                let lbl_r = rtl_rect(
                    tr,
                    RectF::new(tr.x + 10.0, tr.y, (tr.w - 20.0 - cw - 6.0).max(12.0), tr.h),
                    is_rtl,
                );
                let cnt_r = rtl_rect(
                    tr,
                    RectF::new(tr.right() - 10.0 - cw, tr.y, cw + 2.0, tr.h),
                    is_rtl,
                );
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &tab.label,
                    lbl_r,
                    lang,
                    btn_font,
                    if tab.selected {
                        TextWeight::SemiBold
                    } else {
                        TextWeight::Medium
                    },
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    if tab.selected {
                        pal.accent
                    } else {
                        pal.text_primary
                    },
                    false,
                    true,
                );
                draw_text(
                    gfx,
                    rt,
                    brush,
                    &cnt_s,
                    cnt_r,
                    lang,
                    fonts.caption,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    if tab.selected {
                        pal.accent
                    } else {
                        pal.text_muted
                    },
                    false,
                    false,
                );
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }
        if !state.active_workspace_id.is_empty() {
            draw_icon_label_button(
                gfx,
                icons,
                rt,
                brush,
                lo.launch_all_btn,
                7.0,
                if ctx.hover == WsHubHit::LaunchAllBtn {
                    pal.accent_hover
                } else {
                    pal.accent
                },
                None,
                pal.text_on_accent,
                Some((LucideIcon::Play, 13.0 * s, true)),
                lang.text(UiKey::WsHubLaunchAll),
                lang,
                btn_font,
                TextWeight::SemiBold,
            );
        }
    }

    paint_body_area(gfx, icons, rt, brush, ctx);

    fill_rect(rt, brush, lo.footer_bar, pal.header_bg);
    fill_rect(
        rt,
        brush,
        RectF::new(0.0, lo.footer_bar.y, w, 1.0),
        pal.qs_divider,
    );
    let mut toast_reserve = 0.0_f32;
    if !state.status_toast.is_empty() {
        let tw = (measure_ui_text_width(
            gfx,
            &state.status_toast,
            lang,
            fonts.caption,
            TextWeight::SemiBold,
        ) + 12.5 * s
            + 24.0)
            .min(w * 0.42);
        let th = 22.0 * s;
        let tr = rtl_rect(
            lo.footer_bar,
            RectF::new(
                w - 14.0 - tw,
                lo.footer_bar.y + (lo.footer_bar.h - th) * 0.5,
                tw,
                th,
            ),
            is_rtl,
        );
        fill_rounded_rect(rt, brush, tr, 6.0, pal.accent_soft_bg);
        stroke_rounded_rect(rt, brush, tr, 6.0, 1.0, pal.accent_subtle_border);
        let ci_sz = 12.5 * s;
        let ci_r = rtl_rect(
            tr,
            RectF::new(tr.x + 8.0, tr.y + (th - ci_sz) * 0.5, ci_sz, ci_sz),
            is_rtl,
        );
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::CheckCircle,
            ci_r.x,
            ci_r.y,
            ci_sz,
            pal.accent,
            1.85,
            false,
        );
        let tx_r = rtl_rect(
            tr,
            RectF::new(tr.x + 8.0 + ci_sz + 5.0, tr.y, (tw - ci_sz - 20.0).max(12.0), th),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            &state.status_toast,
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
        toast_reserve = tw + 12.0;
    }
    let footer_key = match ctx.hover {
        WsHubHit::RowTerminal(_) => UiKey::WsHubTerminalTip,
        WsHubHit::RowCopy(_) => UiKey::WsHubCopyTip,
        _ => UiKey::WsHubFooterHint,
    };
    let hint_r = rtl_rect(
        lo.footer_bar,
        RectF::new(
            16.0,
            lo.footer_bar.y,
            (w - 30.0 - toast_reserve).max(40.0),
            lo.footer_bar.h,
        ),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        lang.text(footer_key),
        hint_r,
        lang,
        fonts.caption,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_secondary,
        false,
        true,
    );

    if !ctx.is_max {
        stroke_rounded_rect(rt, brush, root, 10.0, 1.0, pal.qs_border);
    }
}

fn paint_body_area(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &WsHubPaintContext<'_>,
) {
    let state = ctx.state;
    let lo = ctx.lo;
    let pal = ctx.pal;
    let fonts = ctx.fonts;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let s = fonts.ui_scale;
    let w = ctx.w;

    if !state.has_any_workspaces {
        let cx = w * 0.5;
        let cy_mid = lo.body_area.y + lo.body_area.h * 0.5 - 32.0;
        let box_r = RectF::new(cx - 24.0, cy_mid - 42.0, 48.0, 48.0);
        fill_rounded_rect(rt, brush, box_r, 12.0, pal.accent_soft_bg);
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Layers,
            box_r.x + 12.0,
            box_r.y + 12.0,
            24.0,
            pal.accent,
            1.85,
            false,
        );
        draw_text(
            gfx,
            rt,
            brush,
            lang.text(UiKey::WsHubEmptyTitle),
            RectF::new(36.0, box_r.bottom() + 12.0, (w - 72.0).max(80.0), 26.0),
            lang,
            16.0,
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
            lang.text(UiKey::WsHubEmptyDesc),
            RectF::new(48.0, box_r.bottom() + 42.0, (w - 96.0).max(80.0), 44.0),
            lang,
            13.0,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Near,
            pal.text_secondary,
            true,
            false,
        );
        draw_icon_label_button(
            gfx,
            icons,
            rt,
            brush,
            lo.empty_cap_btn,
            8.0,
            if ctx.hover == WsHubHit::EmptyCaptureBtn {
                pal.accent_hover
            } else {
                pal.accent
            },
            None,
            pal.text_on_accent,
            Some((LucideIcon::Camera, 14.0, false)),
            lang.text(UiKey::WsHubCapture),
            lang,
            13.0,
            TextWeight::SemiBold,
        );
        draw_icon_label_button(
            gfx,
            icons,
            rt,
            brush,
            lo.empty_mng_btn,
            8.0,
            if ctx.hover == WsHubHit::EmptyManageBtn {
                pal.btn_secondary_hover
            } else {
                pal.btn_secondary_bg
            },
            Some(pal.border_subtle),
            pal.text_primary,
            Some((LucideIcon::Sliders, 14.0, false)),
            lang.text(UiKey::WsHubManage),
            lang,
            13.0,
            TextWeight::SemiBold,
        );
        return;
    }

    if state.items.is_empty() {
        draw_text(
            gfx,
            rt,
            brush,
            lang.text(UiKey::WsHubNoMatch),
            lo.body_area,
            lang,
            14.0,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            pal.text_muted,
            false,
            true,
        );
        return;
    }

    let vp = lo.list_vp;
    unsafe {
        rt.PushAxisAlignedClip(&vp.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let first_vis = (ctx.scroll.offset / lo.row_stride.max(1.0))
        .floor()
        .max(0.0) as usize;
    let last_vis =
        (((ctx.scroll.offset + vp.h) / lo.row_stride.max(1.0)).ceil() as usize + 1)
            .min(state.items.len());

    for idx in first_vis..last_vis {
        let item = &state.items[idx];
        let ry = vp.y + (idx as f32) * lo.row_stride - ctx.scroll.offset;
        let row_r = RectF::new(vp.x, ry, vp.w, lo.row_h);
        let is_sel = idx as i32 == state.selected_index;
        let is_row_hov = matches!(
            ctx.hover,
            WsHubHit::Row(j) | WsHubHit::RowOpen(j) | WsHubHit::RowTerminal(j) | WsHubHit::RowCopy(j) if j == idx
        );

        if is_sel {
            fill_rounded_rect(rt, brush, row_r, 9.0, pal.qs_selected_bg);
            stroke_rounded_rect(rt, brush, row_r, 9.0, 1.0, pal.accent_subtle_border);
        } else if is_row_hov {
            fill_rounded_rect(rt, brush, row_r, 9.0, pal.qs_hover_bg);
        }

        let mut cur_x = row_r.x + 10.0;
        if !item.number_label.is_empty() {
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
                6.0,
                &item.number_label,
                is_sel,
                pal,
                fonts,
                lang,
            );
            cur_x += kc_sz + 10.0;
        }

        let slot_sz = 32.0 * s;
        let slot_r = rtl_rect(
            row_r,
            RectF::new(cur_x, row_r.y + (row_r.h - slot_sz) * 0.5, slot_sz, slot_sz),
            is_rtl,
        );
        if let Some(Some(bmp)) = ctx.row_bitmaps.get(idx) {
            let bmp_r = slot_r.inset(2.0 * s, 2.0 * s);
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&bmp_r.to_d2d()),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            fill_rounded_rect(rt, brush, slot_r, 7.0, pal.qs_badge_bg);
            let fi_sz = 18.0 * s;
            icons.draw_icon(
                gfx,
                rt,
                brush,
                if item.is_folder {
                    LucideIcon::Folder
                } else {
                    LucideIcon::Layers
                },
                slot_r.x + (slot_r.w - fi_sz) * 0.5,
                slot_r.y + (slot_r.h - fi_sz) * 0.5,
                fi_sz,
                if item.is_folder {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                1.85,
                false,
            );
        }
        cur_x += slot_sz + 10.0;

        let show_actions = is_sel || is_row_hov;
        let btns = compute_row_buttons_layout(
            gfx,
            row_r,
            item.has_directory,
            state.is_dialog_context,
            state.theme.ui_scale,
            lang,
        );
        let actions_reserve = if show_actions {
            let total_btns = btns.open.w
                + btns.copy.w
                + (if item.has_directory {
                    btns.terminal.w + 5.0
                } else {
                    0.0
                })
                + 24.0;
            total_btns.min(220.0 * s)
        } else {
            12.0
        };
        let text_w = (row_r.right() - cur_x - actions_reserve).max(40.0);

        let line1_y = row_r.y
            + if item.subtitle.is_empty() {
                (row_r.h - 22.0 * s) * 0.5
            } else {
                8.0 * s
            };
        let line1_h = 22.0 * s;
        let title_w = measure_ui_text_width(
            gfx,
            &item.title,
            lang,
            fonts.body,
            if is_sel {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
        )
        .min(text_w);
        let title_r = rtl_rect(
            row_r,
            RectF::new(cur_x, line1_y, title_w + 2.0, line1_h),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            &item.title,
            title_r,
            lang,
            fonts.body,
            if is_sel {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Leading,
            TextParaAlign::Center,
            pal.text_primary,
            false,
            true,
        );

        let mut badge_x = cur_x + title_w + 8.0;
        if item.is_running && badge_x + 10.0 < cur_x + text_w {
            let dot_r = rtl_rect(
                row_r,
                RectF::new(badge_x, line1_y + (line1_h - 7.0) * 0.5, 7.0, 7.0),
                is_rtl,
            );
            unsafe {
                brush.SetColor(&pal.running_dot);
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: dot_r.x + 3.5,
                            y: dot_r.y + 3.5,
                        },
                        radiusX: 3.5,
                        radiusY: 3.5,
                    },
                    brush,
                );
            }
            badge_x += 14.0;
        }
        if !item.kind_badge.is_empty() && badge_x + 28.0 < cur_x + text_w {
            let kw = (measure_ui_text_width(
                gfx,
                &item.kind_badge,
                lang,
                fonts.caption,
                TextWeight::Medium,
            ) + 12.0)
                .min((cur_x + text_w - badge_x).max(24.0));
            let kh = 20.0 * s;
            let kr = rtl_rect(
                row_r,
                RectF::new(badge_x, line1_y + (line1_h - kh) * 0.5, kw, kh),
                is_rtl,
            );
            fill_rounded_rect(
                rt,
                brush,
                kr,
                5.0,
                if item.is_folder {
                    pal.accent_soft_bg
                } else {
                    pal.qs_badge_bg
                },
            );
            draw_text(
                gfx,
                rt,
                brush,
                &item.kind_badge,
                kr,
                lang,
                fonts.caption,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                if item.is_folder {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                false,
                true,
            );
        }

        if !item.subtitle.is_empty() {
            let sub_r = rtl_rect(
                row_r,
                RectF::new(cur_x, line1_y + line1_h + 1.0, text_w, 18.0 * s),
                is_rtl,
            );
            draw_text(
                gfx,
                rt,
                brush,
                &item.subtitle,
                sub_r,
                lang,
                fonts.caption,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_secondary,
                false,
                true,
            );
        }

        if show_actions {
            let open_hov = ctx.hover == WsHubHit::RowOpen(idx);
            let open_bg = if open_hov {
                pal.accent_hover
            } else if is_sel {
                pal.accent
            } else {
                pal.btn_secondary_bg
            };
            let open_fg = if is_sel || open_hov {
                pal.text_on_accent
            } else {
                pal.text_primary
            };
            let jump_mode = state.is_dialog_context && item.has_directory;
            draw_icon_label_button(
                gfx,
                icons,
                rt,
                brush,
                btns.open,
                6.0,
                open_bg,
                None,
                open_fg,
                Some((
                    if jump_mode {
                        LucideIcon::ArrowRightCircle
                    } else {
                        LucideIcon::ExternalLink
                    },
                    12.5 * s,
                    false,
                )),
                if jump_mode {
                    lang.text(UiKey::WsHubJumpItem)
                } else {
                    lang.text(UiKey::WsHubOpenItem)
                },
                lang,
                fonts.caption,
                TextWeight::SemiBold,
            );

            if item.has_directory {
                let t_bg = if ctx.hover == WsHubHit::RowTerminal(idx) {
                    pal.btn_secondary_hover
                } else {
                    pal.qs_keycap_bg
                };
                fill_rounded_rect(rt, brush, btns.terminal, 6.0, t_bg);
                stroke_rounded_rect(rt, brush, btns.terminal, 6.0, 1.0, pal.qs_keycap_border);
                let t_ic = 13.5 * s;
                icons.draw_icon(
                    gfx,
                    rt,
                    brush,
                    LucideIcon::Terminal,
                    btns.terminal.x + (btns.terminal.w - t_ic) * 0.5,
                    btns.terminal.y + (btns.terminal.h - t_ic) * 0.5,
                    t_ic,
                    pal.text_primary,
                    1.85,
                    false,
                );
            }

            let c_bg = if ctx.hover == WsHubHit::RowCopy(idx) {
                pal.btn_secondary_hover
            } else {
                pal.qs_keycap_bg
            };
            fill_rounded_rect(rt, brush, btns.copy, 6.0, c_bg);
            stroke_rounded_rect(rt, brush, btns.copy, 6.0, 1.0, pal.qs_keycap_border);
            let c_ic = 13.5 * s;
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Copy,
                btns.copy.x + (btns.copy.w - c_ic) * 0.5,
                btns.copy.y + (btns.copy.h - c_ic) * 0.5,
                c_ic,
                pal.text_primary,
                1.85,
                false,
            );
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }
    ctx.scroll.draw_v_scrollbar(
        rt,
        brush,
        vp,
        pal,
        is_rtl,
        ctx.hover == WsHubHit::Scrollbar,
    );
}
