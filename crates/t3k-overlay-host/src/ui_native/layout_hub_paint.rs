// ─────────────────────────────────────────────────────────────────────────────
// ui_native/layout_hub_paint.rs — SnapZones v2 LayoutHub 纯 Direct2D 渲染管线
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rgba};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::ui_native::layout_hub_win::{HubHit, HubLayout, HubSliderKind};
use crate::ui_native::text_input::NativeTextInput;
use crate::ui_native::theme::{ThemeFonts, ThemePalette};
use crate::ui_native::widgets::{
    RectF, ScrollState, draw_combo_box, draw_icon_label_button, draw_layout_thumbnail_well,
    draw_slider_rtl, draw_soft_shadow, draw_switch, draw_text, fill_rect, fill_rounded_rect,
    measure_ui_text_width, rtl_rect, stroke_rounded_rect,
};
use crate::ui_native::{LayoutCardData, LayoutHubViewState};
use t3k_window_manager::core::geometry::{clamp_finite_f32, clamp_i32_safe};
use t3k_window_manager::core::i18n::{UiKey, WindowKitLanguage};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_hub_layout(
    gfx: &SharedGraphics,
    state: &LayoutHubViewState,
    w: f32,
    h: f32,
    ctx_open: bool,
    ctx_card_index: usize,
    combo_open: bool,
    scroll: &mut ScrollState,
) -> HubLayout {
    let mut lo = HubLayout::default();
    let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
    let s = fonts.ui_scale;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let root = RectF::new(0.0, 0.0, w, h);

    let title_h = 38.0 * s;
    lo.title_bar = RectF::new(0.0, 0.0, w, title_h);
    let cb_w = 42.0;
    let cb_h = (title_h - 4.0).max(28.0);
    let cb_y = (title_h - cb_h) * 0.5;
    lo.btn_close = rtl_rect(root, RectF::new(w - 4.0 - cb_w, cb_y, cb_w, cb_h), is_rtl);
    lo.btn_max = rtl_rect(root, RectF::new(w - 4.0 - cb_w * 2.0, cb_y, cb_w, cb_h), is_rtl);
    lo.btn_min = rtl_rect(root, RectF::new(w - 4.0 - cb_w * 3.0, cb_y, cb_w, cb_h), is_rtl);

    let has_multi_vd = state.desktops.len() > 1;
    let band_h = (if has_multi_vd { 132.0 } else { 98.0 }) * s;
    lo.header_band = RectF::new(0.0, title_h, w, band_h);

    let mon_w = 116.0 * s;
    let mon_h = 76.0 * s;
    let mon_gap = 14.0;
    let mon_count = state.monitors.len();
    if mon_count > 0 {
        let total_w = mon_count as f32 * mon_w + (mon_count - 1) as f32 * mon_gap;
        let start_x = (w - total_w) * 0.5;
        let my = title_h + 10.0 * s;
        for i in 0..mon_count {
            let rx = start_x + i as f32 * (mon_w + mon_gap);
            lo.monitor_rects.push(RectF::new(rx, my, mon_w, mon_h));
        }
    }

    if has_multi_vd {
        let pill_h = 24.0 * s;
        let pill_y = title_h + 10.0 * s + mon_h + 8.0 * s;
        let mut widths = Vec::with_capacity(state.desktops.len());
        let mut total_w = 0.0_f32;
        for (i, vd) in state.desktops.iter().enumerate() {
            let pw =
                (measure_ui_text_width(gfx, &vd.label, lang, fonts.caption, TextWeight::SemiBold)
                    + 20.0)
                    .max(48.0);
            widths.push(pw);
            total_w += pw;
            if i > 0 {
                total_w += 6.0;
            }
        }
        let mut px = (w - total_w) * 0.5;
        for pw in widths {
            lo.desktop_rects.push(RectF::new(px, pill_y, pw, pill_h));
            px += pw + 6.0;
        }
    }

    let body_y = title_h + band_h;
    lo.body_vp = RectF::new(0.0, body_y, w, (h - body_y).max(60.0));
    let pad_x = 22.0;
    let grid_w = (w - pad_x * 2.0).max(200.0);
    let card_h = 158.0 * s;
    let card_gap = 12.0;
    let tpl_count = state.template_layouts.len().max(1);
    let tpl_card_w =
        ((grid_w - card_gap * (tpl_count.saturating_sub(1)) as f32) / tpl_count as f32).max(100.0);

    let mut cy = 16.0 + 24.0 * s + 10.0;
    for i in 0..state.template_layouts.len() {
        let cx_ltr = pad_x + i as f32 * (tpl_card_w + card_gap);
        let card_r = rtl_rect(
            root,
            RectF::new(cx_ltr, body_y + cy - scroll.offset, tpl_card_w, card_h),
            is_rtl,
        );
        let edit_sz = 24.0 * s;
        let edit_r = rtl_rect(
            card_r,
            RectF::new(card_r.right() - 11.0 - edit_sz, card_r.y + 10.0, edit_sz, edit_sz),
            is_rtl,
        );
        lo.tpl_card_rects.push((card_r, edit_r));
    }
    cy += card_h + 20.0 + 24.0 * s + 10.0;

    let cust_count = state.custom_layouts.len().min(12);
    if cust_count == 0 {
        cy += 68.0 * s;
    } else {
        let cust_card_w = ((grid_w - card_gap * 5.0) / 6.0).max(120.0);
        for i in 0..cust_count {
            let row = i / 6;
            let col = i % 6;
            let cx_ltr = pad_x + col as f32 * (cust_card_w + card_gap);
            let ry = cy + row as f32 * (card_h + 12.0);
            let card_r = rtl_rect(
                root,
                RectF::new(cx_ltr, body_y + ry - scroll.offset, cust_card_w, card_h),
                is_rtl,
            );
            let edit_sz = 24.0 * s;
            let edit_r = rtl_rect(
                card_r,
                RectF::new(card_r.right() - 11.0 - edit_sz, card_r.y + 10.0, edit_sz, edit_sz),
                is_rtl,
            );
            lo.cust_card_rects.push((card_r, edit_r));
        }
        let rows = cust_count.div_ceil(6);
        cy += rows as f32 * card_h + (rows.saturating_sub(1)) as f32 * 12.0;
    }
    cy += 72.0;
    scroll.set_metrics(lo.body_vp.h, cy);

    let fab_label = lang.text(UiKey::HubNewLayout);
    let fab_tw = measure_ui_text_width(gfx, fab_label, lang, 14.0, TextWeight::SemiBold);
    let fab_w = (fab_tw + 15.0 + 6.0 + 30.0).max(126.0);
    let fab_h = 36.0;
    let fab_x = if is_rtl { 22.0 } else { w - fab_w - 22.0 };
    lo.new_fab = RectF::new(fab_x, h - fab_h - 18.0, fab_w, fab_h);

    if ctx_open && state.modal_mode == 0 {
        let menu_labels = [
            lang.text(UiKey::HubEdit),
            lang.text(UiKey::HubEditZones),
            lang.text(UiKey::HubDuplicate),
            lang.text(UiKey::HubDelete),
        ];
        let max_lw = menu_labels
            .iter()
            .map(|t| measure_ui_text_width(gfx, t, lang, 13.5, TextWeight::Medium))
            .fold(0.0_f32, f32::max);
        let menu_w = (max_lw + 58.0).max(172.0);
        let menu_h = 154.0;
        let (anchor_x, anchor_y) =
            if let Some((card_r, edit_r)) = lo.cust_card_rects.get(ctx_card_index) {
                let ax = if is_rtl {
                    edit_r.x
                } else {
                    card_r.right() - 10.0
                };
                (ax, edit_r.bottom() + 4.0)
            } else {
                (pad_x + 120.0, body_y + 220.0)
            };
        let mx = clamp_finite_f32(anchor_x, 16.0, (w - menu_w - 16.0).max(16.0));
        let my = clamp_finite_f32(anchor_y, 80.0, (h - menu_h - 20.0).max(80.0));
        lo.ctx_panel = RectF::new(mx, my, menu_w, menu_h);
        let item_w = menu_w - 10.0;
        lo.ctx_items = [
            RectF::new(mx + 5.0, my + 5.0, item_w, 34.0),
            RectF::new(mx + 5.0, my + 41.0, item_w, 34.0),
            RectF::new(mx + 5.0, my + 77.0, item_w, 34.0),
            RectF::new(mx + 5.0, my + 115.0, item_w, 34.0),
        ];
    }

    if state.modal_mode != 0 {
        let mw = clamp_finite_f32(w - 32.0, 320.0, 472.0);
        let mh = clamp_finite_f32(
            h - 24.0,
            300.0,
            if state.modal_mode == 3 { 382.0 } else { 532.0 },
        );
        let mx = (w - mw) * 0.5;
        let my = (h - mh) * 0.5;
        lo.modal_card = RectF::new(mx, my, mw, mh);

        let pad = 22.0;
        let inner_w = mw - pad * 2.0;
        let top_y = my + pad;
        let del_ltr = RectF::new(mx + mw - pad - 30.0, top_y, 30.0, 30.0);
        let dup_ltr = if state.modal_mode == 2 {
            RectF::new(mx + mw - pad - 64.0, top_y, 30.0, 30.0)
        } else {
            del_ltr
        };
        lo.modal_dup = rtl_rect(lo.modal_card, dup_ltr, is_rtl);
        lo.modal_del = rtl_rect(lo.modal_card, del_ltr, is_rtl);

        let btn_h = 36.0;
        let btn_y = my + mh - pad - btn_h;
        let half_w = (inner_w - 10.0) * 0.5;
        lo.modal_save_btn =
            rtl_rect(lo.modal_card, RectF::new(mx + pad, btn_y, half_w, btn_h), is_rtl);
        lo.modal_cancel_btn = rtl_rect(
            lo.modal_card,
            RectF::new(mx + pad + half_w + 10.0, btn_y, half_w, btn_h),
            is_rtl,
        );

        let mut cur_y = top_y + 30.0 + 14.0;
        match state.modal_mode {
            1 => {
                cur_y += 112.0 + 14.0 + 20.0;
                lo.modal_slider_zones = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + pad + 26.0, cur_y, (inner_w - 26.0 - 88.0).max(80.0), 24.0),
                    is_rtl,
                );
                cur_y += 24.0 + 14.0 + 20.0;
                // 对齐 main:layout_hub.slint：[Icon 16 + 10] + [Slider] + [10 + Value 66 + 10] + [Switch 42]
                lo.modal_slider_spacing = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + pad + 26.0, cur_y, (inner_w - 26.0 - 134.0).max(60.0), 24.0),
                    is_rtl,
                );
                lo.modal_switch_spacing = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + mw - pad - 42.0, cur_y + 1.0, 42.0, 22.0),
                    is_rtl,
                );
                cur_y += 24.0 + 14.0 + 20.0;
                lo.modal_slider_dist = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + pad + 26.0, cur_y, (inner_w - 26.0 - 88.0).max(80.0), 24.0),
                    is_rtl,
                );
                cur_y += 24.0 + 14.0;
                lo.modal_star_horiz = RectF::new(mx + pad, cur_y, inner_w, 28.0);
                cur_y += 34.0;
                lo.modal_star_vert = RectF::new(mx + pad, cur_y, inner_w, 28.0);
            }
            2 => {
                cur_y += 20.0;
                lo.modal_name_box = RectF::new(mx + pad, cur_y, inner_w, 34.0);
                lo.modal_name_text = lo.modal_name_box.inset(10.0, 0.0);
                cur_y += 34.0 + 12.0 + 20.0;
                lo.modal_combo_box = RectF::new(mx + pad, cur_y, inner_w, 34.0);
                if combo_open {
                    let opt_h = 26.0;
                    let pop_h = opt_h * 11.0 + 8.0;
                    let pop_y = clamp_finite_f32(
                        lo.modal_combo_box.bottom() + 4.0,
                        8.0,
                        (h - pop_h - 8.0).max(8.0),
                    );
                    lo.modal_combo_popup = RectF::new(mx + pad, pop_y, inner_w, pop_h);
                    for i in 0..11 {
                        lo.modal_combo_opts.push(RectF::new(
                            mx + pad + 4.0,
                            pop_y + 4.0 + i as f32 * opt_h,
                            inner_w - 8.0,
                            opt_h,
                        ));
                    }
                }
                cur_y += 34.0 + 12.0;
                lo.modal_zones_fab = RectF::new(
                    mx + (mw - 36.0) * 0.5,
                    cur_y + (112.0 - 36.0) * 0.5,
                    36.0,
                    36.0,
                );
                cur_y += 112.0 + 12.0 + 20.0;
                lo.modal_slider_dist = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + pad + 26.0, cur_y, (inner_w - 26.0 - 88.0).max(80.0), 24.0),
                    is_rtl,
                );
                cur_y += 24.0 + 12.0;
                lo.modal_star_horiz = RectF::new(mx + pad, cur_y, inner_w, 26.0);
                cur_y += 30.0;
                lo.modal_star_vert = RectF::new(mx + pad, cur_y, inner_w, 26.0);
            }
            3 => {
                cur_y += 20.0;
                lo.modal_name_box = RectF::new(mx + pad, cur_y, inner_w, 34.0);
                lo.modal_name_text = lo.modal_name_box.inset(10.0, 0.0);
                cur_y += 34.0 + 16.0;
                let cw = (inner_w - 12.0) * 0.5;
                let ch = 148.0;
                lo.modal_grid_card =
                    rtl_rect(lo.modal_card, RectF::new(mx + pad, cur_y, cw, ch), is_rtl);
                lo.modal_canvas_card = rtl_rect(
                    lo.modal_card,
                    RectF::new(mx + pad + cw + 12.0, cur_y, cw, ch),
                    is_rtl,
                );
            }
            _ => {}
        }
    }

    lo
}

pub(crate) struct HubPaintContext<'a> {
    pub state: &'a LayoutHubViewState,
    pub lo: &'a HubLayout,
    pub pal: &'a ThemePalette,
    pub fonts: &'a ThemeFonts,
    pub w: f32,
    pub h: f32,
    pub is_max: bool,
    pub hover: HubHit,
    pub pressed: HubHit,
    pub dragging_slider: Option<HubSliderKind>,
    pub ctx_open: bool,
    pub combo_open: bool,
    pub scroll: ScrollState,
    pub draft_zc: i32,
    pub draft_ss: bool,
    pub draft_sp: i32,
    pub draft_hd: i32,
    pub draft_hk: i32,
    pub draft_dh: bool,
    pub draft_dv: bool,
    pub draft_cc: bool,
}

pub(crate) fn hotkey_options(lang: WindowKitLanguage) -> [&'static str; 11] {
    [
        lang.text(UiKey::HubHotkeyNone),
        "0",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "7",
        "8",
        "9",
    ]
}

pub(crate) fn paint_layout_hub_frame(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &HubPaintContext<'_>,
    name_input: &mut NativeTextInput,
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
    let outer_r = if ctx.is_max { 0.0 } else { 8.0 };

    let clear_col = if pal.translucent_backdrop {
        rgba(0.0, 0.0, 0.0, 0.0)
    } else {
        pal.canvas_bg
    };
    unsafe {
        rt.Clear(Some(&clear_col));
    }
    fill_rounded_rect(rt, brush, root, outer_r, pal.canvas_bg);

    fill_rect(rt, brush, lo.title_bar, pal.header_bg);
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
        LucideIcon::LayoutGrid,
        ic_r.x,
        ic_r.y,
        ic_sz,
        pal.accent,
        1.85,
        false,
    );
    let title_r = rtl_rect(
        lo.title_bar,
        RectF::new(14.0 + ic_sz + 8.0, 0.0, (w - 170.0).max(80.0), lo.title_bar.h),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        lang.text(UiKey::HubTitle),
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

    for (hit_tag, btn_r, ic, ic_s, is_close) in [
        (HubHit::TitleMin, lo.btn_min, LucideIcon::Minus, 14.0, false),
        (
            HubHit::TitleMax,
            lo.btn_max,
            if ctx.is_max {
                LucideIcon::Restore
            } else {
                LucideIcon::Maximize
            },
            12.0,
            false,
        ),
        (HubHit::TitleClose, lo.btn_close, LucideIcon::Close, 14.0, true),
    ] {
        let hov = ctx.hover == hit_tag;
        if hov {
            fill_rounded_rect(
                rt,
                brush,
                btn_r,
                6.0,
                if is_close {
                    pal.danger
                } else {
                    pal.btn_ghost_hover
                },
            );
        }
        let fg = if is_close && hov {
            pal.text_on_accent
        } else {
            pal.text_secondary
        };
        icons.draw_icon(
            gfx,
            rt,
            brush,
            ic,
            btn_r.x + (btn_r.w - ic_s) * 0.5,
            btn_r.y + (btn_r.h - ic_s) * 0.5,
            ic_s,
            fg,
            1.85,
            false,
        );
    }

    fill_rect(rt, brush, lo.header_band, pal.header_bg);
    for (i, mon) in state.monitors.iter().enumerate() {
        if let Some(&mr) = lo.monitor_rects.get(i) {
            draw_soft_shadow(
                rt,
                brush,
                mr,
                6.0,
                2.0,
                if mon.selected { 8.0 } else { 4.0 },
                pal.card_shadow,
            );
            fill_rounded_rect(rt, brush, mr, 6.0, pal.card_bg);
            stroke_rounded_rect(
                rt,
                brush,
                mr,
                6.0,
                if mon.selected { 2.0 } else { 1.0 },
                if mon.selected {
                    pal.accent
                } else {
                    pal.border_strong
                },
            );
            let top_h = mr.h * 0.42;
            let mid_h = mr.h * 0.28;
            draw_text(
                gfx,
                rt,
                brush,
                &mon.badge_num,
                RectF::new(mr.x, mr.y + 4.0, mr.w, top_h),
                lang,
                fonts.display,
                TextWeight::Bold,
                TextAlign::Center,
                TextParaAlign::Center,
                if mon.selected {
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
                &mon.resolution,
                RectF::new(mr.x, mr.y + top_h, mr.w, mid_h),
                lang,
                fonts.caption,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                if mon.selected {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                false,
                true,
            );
            draw_text(
                gfx,
                rt,
                brush,
                &mon.scale_text,
                RectF::new(mr.x, mr.y + top_h + mid_h - 2.0, mr.w, mid_h),
                lang,
                fonts.caption,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                if mon.selected {
                    pal.accent
                } else {
                    pal.text_muted
                },
                false,
                true,
            );
        }
    }
    for (i, vd) in state.desktops.iter().enumerate() {
        if let Some(&pr) = lo.desktop_rects.get(i) {
            fill_rounded_rect(
                rt,
                brush,
                pr,
                pr.h * 0.5,
                if vd.active {
                    pal.accent_soft_bg
                } else {
                    pal.card_bg
                },
            );
            stroke_rounded_rect(
                rt,
                brush,
                pr,
                pr.h * 0.5,
                1.0,
                if vd.active {
                    pal.accent
                } else {
                    pal.border_subtle
                },
            );
            draw_text(
                gfx,
                rt,
                brush,
                &vd.label,
                pr,
                lang,
                fonts.caption,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                if vd.active {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                false,
                true,
            );
        }
    }
    fill_rect(
        rt,
        brush,
        RectF::new(0.0, lo.header_band.bottom() - 1.0, w, 1.0),
        pal.divider,
    );

    unsafe {
        rt.PushAxisAlignedClip(&lo.body_vp.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let tpl_title_y = lo.body_vp.y + 16.0 - ctx.scroll.offset;
    draw_text(
        gfx,
        rt,
        brush,
        lang.text(UiKey::HubTemplates),
        RectF::new(22.0, tpl_title_y, (w - 44.0).max(80.0), 24.0 * s),
        lang,
        fonts.heading,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
    for (i, card) in state.template_layouts.iter().enumerate() {
        if let Some(&(card_r, edit_r)) = lo.tpl_card_rects.get(i) {
            draw_layout_card(
                gfx,
                icons,
                rt,
                brush,
                card,
                card_r,
                edit_r,
                ctx.hover == HubHit::TemplateCard(i),
                ctx.hover == HubHit::TemplateEdit(i),
                pal,
                fonts,
                lang,
            );
        }
    }

    let cust_title_y = tpl_title_y + 24.0 * s + 10.0 + 158.0 * s + 20.0;
    draw_text(
        gfx,
        rt,
        brush,
        lang.text(UiKey::HubCustom),
        RectF::new(22.0, cust_title_y, (w - 44.0).max(80.0), 24.0 * s),
        lang,
        fonts.heading,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
    if state.custom_layouts.is_empty() {
        let empty_r = RectF::new(
            22.0,
            cust_title_y + 24.0 * s + 10.0,
            (w - 44.0).max(80.0),
            68.0 * s,
        );
        fill_rounded_rect(rt, brush, empty_r, 8.0, pal.well_bg);
        stroke_rounded_rect(rt, brush, empty_r, 8.0, 1.0, pal.border_subtle);
        draw_text(
            gfx,
            rt,
            brush,
            lang.text(UiKey::HubNoCustom),
            empty_r.inset(16.0, 8.0),
            lang,
            fonts.small,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            pal.text_muted,
            true,
            false,
        );
    } else {
        for (i, card) in state.custom_layouts.iter().take(12).enumerate() {
            if let Some(&(card_r, edit_r)) = lo.cust_card_rects.get(i) {
                draw_layout_card(
                    gfx,
                    icons,
                    rt,
                    brush,
                    card,
                    card_r,
                    edit_r,
                    ctx.hover == HubHit::CustomCard(i),
                    ctx.hover == HubHit::CustomEdit(i),
                    pal,
                    fonts,
                    lang,
                );
            }
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }
    ctx.scroll.draw_v_scrollbar(
        rt,
        brush,
        lo.body_vp,
        pal,
        is_rtl,
        ctx.hover == HubHit::Scrollbar,
    );

    draw_soft_shadow(rt, brush, lo.new_fab, 6.0, 2.0, 8.0, pal.card_shadow);
    let fab_bg = if ctx.pressed == HubHit::NewLayoutFab {
        pal.accent_pressed
    } else if ctx.hover == HubHit::NewLayoutFab {
        pal.accent_hover
    } else {
        pal.accent
    };
    draw_icon_label_button(
        gfx,
        icons,
        rt,
        brush,
        lo.new_fab,
        6.0,
        fab_bg,
        None,
        pal.text_on_accent,
        Some((LucideIcon::Plus, 15.0, false)),
        lang.text(UiKey::HubNewLayout),
        lang,
        14.0,
        TextWeight::SemiBold,
    );

    if ctx.ctx_open && state.modal_mode == 0 {
        paint_context_menu(gfx, icons, rt, brush, ctx);
    }

    if state.modal_mode != 0 {
        paint_modal_dialog(gfx, icons, rt, brush, ctx, name_input);
    }

    if !ctx.is_max {
        stroke_rounded_rect(rt, brush, root, 8.0, 1.0, pal.border_strong);
    }
}

fn paint_context_menu(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &HubPaintContext<'_>,
) {
    let lo = ctx.lo;
    let pal = ctx.pal;
    let lang = ctx.state.theme.lang;
    let is_rtl = lang.is_rtl();

    draw_soft_shadow(rt, brush, lo.ctx_panel, 8.0, 6.0, 14.0, pal.modal_shadow);
    fill_rounded_rect(rt, brush, lo.ctx_panel, 8.0, pal.menu_bg);
    stroke_rounded_rect(rt, brush, lo.ctx_panel, 8.0, 1.0, pal.border_strong);

    let rows = [
        (LucideIcon::Pencil, lang.text(UiKey::HubEdit), false),
        (LucideIcon::EditZones, lang.text(UiKey::HubEditZones), false),
        (LucideIcon::Copy, lang.text(UiKey::HubDuplicate), false),
        (LucideIcon::Trash, lang.text(UiKey::HubDelete), true),
    ];
    for (i, (ic, label, danger)) in rows.iter().enumerate() {
        if i == 3 {
            fill_rect(
                rt,
                brush,
                RectF::new(
                    lo.ctx_panel.x + 5.0,
                    lo.ctx_items[3].y - 3.0,
                    lo.ctx_panel.w - 10.0,
                    1.0,
                ),
                pal.divider,
            );
        }
        let ir = lo.ctx_items[i];
        if ctx.hover == HubHit::CtxItem(i) {
            fill_rounded_rect(
                rt,
                brush,
                ir,
                5.0,
                if *danger {
                    pal.danger_hover_bg
                } else {
                    pal.btn_ghost_hover
                },
            );
        }
        let fg = if *danger {
            pal.danger
        } else {
            pal.text_primary
        };
        let ic_r = rtl_rect(ir, RectF::new(ir.x + 10.0, ir.y + 9.5, 15.0, 15.0), is_rtl);
        icons.draw_icon(gfx, rt, brush, *ic, ic_r.x, ic_r.y, 15.0, fg, 1.85, false);
        let tx_r = rtl_rect(
            ir,
            RectF::new(ir.x + 35.0, ir.y, (ir.w - 45.0).max(20.0), ir.h),
            is_rtl,
        );
        draw_text(
            gfx,
            rt,
            brush,
            label,
            tx_r,
            lang,
            13.5,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            fg,
            false,
            true,
        );
    }
}

fn paint_modal_dialog(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    ctx: &HubPaintContext<'_>,
    name_input: &mut NativeTextInput,
) {
    let state = ctx.state;
    let lo = ctx.lo;
    let pal = ctx.pal;
    let fonts = ctx.fonts;
    let lang = state.theme.lang;
    let is_rtl = lang.is_rtl();
    let root = RectF::new(0.0, 0.0, ctx.w, ctx.h);

    fill_rect(rt, brush, root, pal.modal_scrim);
    draw_soft_shadow(rt, brush, lo.modal_card, 10.0, 10.0, 20.0, pal.modal_shadow);
    fill_rounded_rect(rt, brush, lo.modal_card, 10.0, pal.modal_bg);
    stroke_rounded_rect(rt, brush, lo.modal_card, 10.0, 1.0, pal.border_strong);

    let pad = 22.0;
    let mc = lo.modal_card;
    let inner_w = mc.w - pad * 2.0;
    let top_y = mc.y + pad;

    let title_w = inner_w
        - if state.modal_mode == 2 {
            70.0
        } else if state.modal_mode == 1 {
            36.0
        } else {
            0.0
        };
    let title_r = rtl_rect(
        mc,
        RectF::new(mc.x + pad, top_y, title_w.max(80.0), 30.0),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        &state.modal_title,
        title_r,
        lang,
        18.0,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
    if matches!(state.modal_mode, 1 | 2) {
        if ctx.hover == HubHit::ModalDup {
            fill_rounded_rect(rt, brush, lo.modal_dup, 6.0, pal.btn_ghost_hover);
        }
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Copy,
            lo.modal_dup.x + 7.0,
            lo.modal_dup.y + 7.0,
            16.0,
            pal.text_secondary,
            1.85,
            false,
        );
    }
    if state.modal_mode == 2 {
        if ctx.hover == HubHit::ModalDel {
            fill_rounded_rect(rt, brush, lo.modal_del, 6.0, pal.danger_hover_bg);
        }
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Trash,
            lo.modal_del.x + 7.0,
            lo.modal_del.y + 7.0,
            16.0,
            pal.danger,
            1.85,
            false,
        );
    }

    let content_y = top_y + 44.0;
    match state.modal_mode {
        1 => {
            let well_r = RectF::new(mc.x + (mc.w - 196.0) * 0.5, content_y, 196.0, 112.0);
            draw_layout_thumbnail_well(
                gfx,
                rt,
                brush,
                well_r,
                &state.draft_thumbs,
                false,
                state.draft_is_layered,
                false,
                "",
                pal,
                fonts,
                lang,
            );
            draw_modal_slider_row(
                gfx,
                icons,
                rt,
                brush,
                mc,
                pad,
                lo.modal_slider_zones,
                76.0,
                lang.text(UiKey::HubZoneCount),
                LucideIcon::LayoutGrid,
                &format!("{} {}", ctx.draft_zc, lang.text(UiKey::HubZoneCountUnit)),
                1.0,
                12.0,
                ctx.draft_zc as f32,
                true,
                ctx.hover == HubHit::ModalSlider(HubSliderKind::ZoneCount),
                ctx.dragging_slider == Some(HubSliderKind::ZoneCount),
                pal,
                lang,
            );
            draw_modal_slider_row(
                gfx,
                icons,
                rt,
                brush,
                mc,
                pad,
                lo.modal_slider_spacing,
                66.0,
                lang.text(UiKey::HubSpacing),
                LucideIcon::Spacing,
                &format!("{} {}", ctx.draft_sp, lang.text(UiKey::HubPixels)),
                0.0,
                64.0,
                ctx.draft_sp as f32,
                ctx.draft_ss,
                ctx.hover == HubHit::ModalSlider(HubSliderKind::Spacing),
                ctx.dragging_slider == Some(HubSliderKind::Spacing),
                pal,
                lang,
            );
            draw_switch(
                rt,
                brush,
                lo.modal_switch_spacing,
                ctx.draft_ss,
                ctx.hover == HubHit::ModalSpacingSwitch,
                is_rtl,
                pal,
            );
            draw_modal_slider_row(
                gfx,
                icons,
                rt,
                brush,
                mc,
                pad,
                lo.modal_slider_dist,
                76.0,
                lang.text(UiKey::HubHighlightDist),
                LucideIcon::Distance,
                &format!("{} {}", ctx.draft_hd, lang.text(UiKey::HubPixels)),
                0.0,
                80.0,
                ctx.draft_hd as f32,
                true,
                ctx.hover == HubHit::ModalSlider(HubSliderKind::HighlightDist),
                ctx.dragging_slider == Some(HubSliderKind::HighlightDist),
                pal,
                lang,
            );
            draw_star_toggle_row(
                gfx,
                icons,
                rt,
                brush,
                lo.modal_star_horiz,
                lang.text(UiKey::HubDefaultHoriz),
                ctx.draft_dh,
                ctx.hover == HubHit::ModalDefaultHoriz,
                pal,
                lang,
            );
            draw_star_toggle_row(
                gfx,
                icons,
                rt,
                brush,
                lo.modal_star_vert,
                lang.text(UiKey::HubDefaultVert),
                ctx.draft_dv,
                ctx.hover == HubHit::ModalDefaultVert,
                pal,
                lang,
            );
        }
        2 => {
            draw_text(
                gfx,
                rt,
                brush,
                lang.text(UiKey::HubLayoutName),
                RectF::new(mc.x + pad, lo.modal_name_box.y - 20.0, inner_w, 18.0),
                lang,
                13.5,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_primary,
                false,
                true,
            );
            fill_rounded_rect(rt, brush, lo.modal_name_box, 6.0, pal.input_bg);
            stroke_rounded_rect(
                rt,
                brush,
                lo.modal_name_box,
                6.0,
                1.0,
                if name_input.focused {
                    pal.accent
                } else {
                    pal.border_strong
                },
            );
            name_input.draw(gfx, rt, brush, lo.modal_name_text, "", lang, 14.0, pal);

            draw_text(
                gfx,
                rt,
                brush,
                lang.text(UiKey::HubLayoutHotkey),
                RectF::new(mc.x + pad, lo.modal_combo_box.y - 20.0, inner_w, 18.0),
                lang,
                13.5,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_primary,
                false,
                true,
            );
            let opts = hotkey_options(lang);
            let cur_hk = opts[clamp_i32_safe(ctx.draft_hk, 0, 10) as usize];
            draw_combo_box(
                gfx,
                icons,
                rt,
                brush,
                lo.modal_combo_box,
                cur_hk,
                ctx.hover == HubHit::ModalHotkeyCombo,
                ctx.combo_open,
                pal,
                fonts,
                lang,
            );

            let well_y = lo.modal_combo_box.bottom() + 12.0;
            let well_r = RectF::new(mc.x + (mc.w - 196.0) * 0.5, well_y, 196.0, 112.0);
            draw_layout_thumbnail_well(
                gfx,
                rt,
                brush,
                well_r,
                &state.draft_thumbs,
                false,
                state.draft_is_layered,
                false,
                "",
                pal,
                fonts,
                lang,
            );
            draw_soft_shadow(rt, brush, lo.modal_zones_fab, 18.0, 3.0, 8.0, pal.modal_shadow);
            fill_rounded_rect(
                rt,
                brush,
                lo.modal_zones_fab,
                18.0,
                if ctx.hover == HubHit::ModalOpenZonesFab {
                    pal.accent_hover
                } else {
                    pal.accent
                },
            );
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Pencil,
                lo.modal_zones_fab.x + 10.0,
                lo.modal_zones_fab.y + 10.0,
                16.0,
                pal.text_on_accent,
                1.85,
                false,
            );

            draw_modal_slider_row(
                gfx,
                icons,
                rt,
                brush,
                mc,
                pad,
                lo.modal_slider_dist,
                76.0,
                lang.text(UiKey::HubHighlightDist),
                LucideIcon::Distance,
                &format!("{} {}", ctx.draft_hd, lang.text(UiKey::HubPixels)),
                0.0,
                80.0,
                ctx.draft_hd as f32,
                true,
                ctx.hover == HubHit::ModalSlider(HubSliderKind::HighlightDist),
                ctx.dragging_slider == Some(HubSliderKind::HighlightDist),
                pal,
                lang,
            );
            draw_star_toggle_row(
                gfx,
                icons,
                rt,
                brush,
                lo.modal_star_horiz,
                lang.text(UiKey::HubDefaultHoriz),
                ctx.draft_dh,
                ctx.hover == HubHit::ModalDefaultHoriz,
                pal,
                lang,
            );
            draw_star_toggle_row(
                gfx,
                icons,
                rt,
                brush,
                lo.modal_star_vert,
                lang.text(UiKey::HubDefaultVert),
                ctx.draft_dv,
                ctx.hover == HubHit::ModalDefaultVert,
                pal,
                lang,
            );
        }
        3 => {
            draw_text(
                gfx,
                rt,
                brush,
                lang.text(UiKey::HubLayoutName),
                RectF::new(mc.x + pad, lo.modal_name_box.y - 20.0, inner_w, 18.0),
                lang,
                13.5,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_primary,
                false,
                true,
            );
            fill_rounded_rect(rt, brush, lo.modal_name_box, 6.0, pal.input_bg);
            stroke_rounded_rect(
                rt,
                brush,
                lo.modal_name_box,
                6.0,
                1.0,
                if name_input.focused {
                    pal.accent
                } else {
                    pal.border_strong
                },
            );
            name_input.draw(gfx, rt, brush, lo.modal_name_text, "", lang, 14.0, pal);

            for (card_r, selected, ic, lbl, desc) in [
                (
                    lo.modal_grid_card,
                    !ctx.draft_cc,
                    LucideIcon::LayoutGrid,
                    lang.text(UiKey::HubGridLabel),
                    lang.text(UiKey::HubGridDesc),
                ),
                (
                    lo.modal_canvas_card,
                    ctx.draft_cc,
                    LucideIcon::EditZones,
                    lang.text(UiKey::HubCanvasLabel),
                    lang.text(UiKey::HubCanvasDesc),
                ),
            ] {
                fill_rounded_rect(
                    rt,
                    brush,
                    card_r,
                    8.0,
                    if selected {
                        pal.accent_soft_bg
                    } else {
                        pal.well_bg
                    },
                );
                stroke_rounded_rect(
                    rt,
                    brush,
                    card_r,
                    8.0,
                    if selected { 2.0 } else { 1.0 },
                    if selected {
                        pal.accent
                    } else {
                        pal.border_subtle
                    },
                );
                icons.draw_icon(
                    gfx,
                    rt,
                    brush,
                    ic,
                    card_r.x + (card_r.w - 24.0) * 0.5,
                    card_r.y + 24.0,
                    24.0,
                    if selected {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                    1.85,
                    false,
                );
                draw_text(
                    gfx,
                    rt,
                    brush,
                    lbl,
                    RectF::new(card_r.x + 10.0, card_r.y + 58.0, (card_r.w - 20.0).max(24.0), 22.0),
                    lang,
                    14.0,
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
                    desc,
                    RectF::new(card_r.x + 12.0, card_r.y + 84.0, (card_r.w - 24.0).max(24.0), 54.0),
                    lang,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Near,
                    pal.text_secondary,
                    true,
                    false,
                );
            }
        }
        _ => {}
    }

    let primary_lbl = if state.modal_mode == 3 {
        lang.text(UiKey::HubCreate)
    } else {
        lang.text(UiKey::HubSave)
    };
    let save_bg = if ctx.pressed == HubHit::ModalSaveBtn {
        pal.accent_pressed
    } else if ctx.hover == HubHit::ModalSaveBtn {
        pal.accent_hover
    } else {
        pal.accent
    };
    draw_icon_label_button(
        gfx,
        icons,
        rt,
        brush,
        lo.modal_save_btn,
        6.0,
        save_bg,
        None,
        pal.text_on_accent,
        None,
        primary_lbl,
        lang,
        14.0,
        TextWeight::SemiBold,
    );
    let cancel_bg = if ctx.hover == HubHit::ModalCancelBtn {
        pal.btn_secondary_hover
    } else {
        pal.btn_secondary_bg
    };
    draw_icon_label_button(
        gfx,
        icons,
        rt,
        brush,
        lo.modal_cancel_btn,
        6.0,
        cancel_bg,
        if pal.high_contrast {
            Some(pal.border_strong)
        } else {
            None
        },
        pal.text_primary,
        None,
        lang.text(UiKey::HubCancel),
        lang,
        14.0,
        TextWeight::SemiBold,
    );

    if ctx.combo_open && state.modal_mode == 2 {
        draw_soft_shadow(
            rt,
            brush,
            lo.modal_combo_popup,
            8.0,
            6.0,
            12.0,
            pal.modal_shadow,
        );
        fill_rounded_rect(rt, brush, lo.modal_combo_popup, 8.0, pal.menu_bg);
        stroke_rounded_rect(rt, brush, lo.modal_combo_popup, 8.0, 1.0, pal.border_strong);
        let opts = hotkey_options(lang);
        for (i, or) in lo.modal_combo_opts.iter().enumerate() {
            let sel = i as i32 == ctx.draft_hk;
            let hov = ctx.hover == HubHit::ModalHotkeyOption(i);
            if sel {
                fill_rounded_rect(rt, brush, *or, 4.0, pal.accent_soft_bg);
            } else if hov {
                fill_rounded_rect(rt, brush, *or, 4.0, pal.btn_ghost_hover);
            }
            draw_text(
                gfx,
                rt,
                brush,
                opts[i],
                or.inset(10.0, 0.0),
                lang,
                13.0,
                if sel {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                TextAlign::Leading,
                TextParaAlign::Center,
                if sel { pal.accent } else { pal.text_primary },
                false,
                true,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_layout_card(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    card: &LayoutCardData,
    card_r: RectF,
    edit_r: RectF,
    card_hover: bool,
    edit_hover: bool,
    pal: &ThemePalette,
    fonts: &ThemeFonts,
    lang: WindowKitLanguage,
) {
    let is_rtl = lang.is_rtl();
    let s = fonts.ui_scale;
    draw_soft_shadow(
        rt,
        brush,
        card_r,
        8.0,
        2.0,
        if card.is_active { 8.0 } else { 5.0 },
        pal.card_shadow,
    );
    let bg = if (card_hover || edit_hover) && !card.is_active {
        pal.card_hover_bg
    } else {
        pal.card_bg
    };
    fill_rounded_rect(rt, brush, card_r, 8.0, bg);
    stroke_rounded_rect(
        rt,
        brush,
        card_r,
        8.0,
        if card.is_active { 2.0 } else { 1.0 },
        if card.is_active {
            pal.accent
        } else {
            pal.border_subtle
        },
    );

    let title_w = (card_r.w - 22.0 - if card.is_no_layout { 0.0 } else { 28.0 * s }).max(24.0);
    let title_r = rtl_rect(
        card_r,
        RectF::new(card_r.x + 11.0, card_r.y + 10.0, title_w, 24.0 * s),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        &card.name,
        title_r,
        lang,
        (13.5 * s).max(12.0),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        if card.is_active {
            pal.accent
        } else {
            pal.text_primary
        },
        false,
        true,
    );

    if !card.is_no_layout {
        if edit_hover {
            fill_rounded_rect(rt, brush, edit_r, 5.0, pal.btn_ghost_hover);
        }
        let ic_sz = 14.0 * s;
        icons.draw_icon(
            gfx,
            rt,
            brush,
            LucideIcon::Pencil,
            edit_r.x + (edit_r.w - ic_sz) * 0.5,
            edit_r.y + (edit_r.h - ic_sz) * 0.5,
            ic_sz,
            if card.is_active {
                pal.accent
            } else {
                pal.text_secondary
            },
            1.85,
            false,
        );
    }

    let well_y = card_r.y + 10.0 + 24.0 * s + 8.0;
    let well_r = RectF::new(
        card_r.x + 11.0,
        well_y,
        (card_r.w - 22.0).max(24.0),
        (card_r.bottom() - 11.0 - well_y).max(24.0),
    );
    draw_layout_thumbnail_well(
        gfx,
        rt,
        brush,
        well_r,
        &card.thumbs,
        card.is_no_layout,
        card.is_layered,
        card.is_active,
        &card.hotkey_badge,
        pal,
        fonts,
        lang,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_modal_slider_row(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    modal_card: RectF,
    pad: f32,
    slider_r: RectF,
    val_width: f32,
    label: &str,
    icon: LucideIcon,
    val_text: &str,
    min: f32,
    max: f32,
    value: f32,
    enabled: bool,
    hovered: bool,
    dragging: bool,
    pal: &ThemePalette,
    lang: WindowKitLanguage,
) {
    let is_rtl = lang.is_rtl();
    let inner_w = modal_card.w - pad * 2.0;
    let slider_ltr = rtl_rect(modal_card, slider_r, is_rtl);
    let icon_r = rtl_rect(
        modal_card,
        RectF::new(modal_card.x + pad, slider_r.y + 4.0, 16.0, 16.0),
        is_rtl,
    );
    let val_r = rtl_rect(
        modal_card,
        RectF::new(slider_ltr.right() + 10.0, slider_r.y, val_width, slider_r.h),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        label,
        RectF::new(modal_card.x + pad, slider_r.y - 20.0, inner_w, 18.0),
        lang,
        13.5,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
    icons.draw_icon(
        gfx,
        rt,
        brush,
        icon,
        icon_r.x,
        icon_r.y,
        16.0,
        pal.text_secondary,
        1.85,
        false,
    );
    draw_slider_rtl(rt, brush, slider_r, min, max, value, enabled, hovered, dragging, is_rtl, pal);
    draw_text(
        gfx,
        rt,
        brush,
        val_text,
        val_r,
        lang,
        13.0,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_secondary,
        false,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_star_toggle_row(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    label: &str,
    checked: bool,
    hovered: bool,
    pal: &ThemePalette,
    lang: WindowKitLanguage,
) {
    let is_rtl = lang.is_rtl();
    if hovered {
        fill_rounded_rect(rt, brush, rect, 6.0, pal.btn_ghost_hover);
    }
    let st_r = rtl_rect(
        rect,
        RectF::new(rect.x + 4.0, rect.y + (rect.h - 16.0) * 0.5, 16.0, 16.0),
        is_rtl,
    );
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Star,
        st_r.x,
        st_r.y,
        16.0,
        if checked {
            pal.accent
        } else {
            pal.text_secondary
        },
        1.85,
        checked,
    );
    let tx_r = rtl_rect(
        rect,
        RectF::new(rect.x + 28.0, rect.y, (rect.w - 32.0).max(24.0), rect.h),
        is_rtl,
    );
    draw_text(
        gfx,
        rt,
        brush,
        label,
        tx_r,
        lang,
        13.5,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
}
