//! 对话框丝带紧贴实宽布局与 Direct2D 渲染子模块 (`dialog_ribbon_render.rs`)。
//!
//! 统一单源驱动 `compute_preferred_ribbon_width_px`、`compute_dialog_ribbon_layout` 与
//! `render_dialog_ribbon_scene_d2d`：
//! - 按按钮实测宽度紧贴裁切（不再硬写 `460*s` 留空条），逐级收缩降级对齐 `main:1323-1501`；
//! - 5 按钮精简构型 (`[Search] [ExplorerSync] | [Recent N ▾] [Workspaces ▾] [Close]`)；
//! - 全部字号与角标走 `ribbon_dpi_font_px(base, s)`，图标按 `s` 自然缩放不截顶；
//! - `Recent` 用纯矢量时钟、`Workspaces` 用纯矢量书签并随主题前景色。

use t3k_graphics::{
    FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use super::dialog_ribbon_menu::{
    draw_bookmark_icon_d2d, draw_clock_icon_d2d, draw_small_down_chevron_d2d, ribbon_dpi_font_px,
};
use super::{
    DEFAULT_INLINE_SEARCH_HOTKEY_HINT, DialogRibbonSceneModel, RIBBON_TOP_HEIGHT_DIP,
    RibbonButtonId, RibbonButtonRect, folder_display_name,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, measure_text_width_dip, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 单源规划器：同步返回理想实宽与（当给定有效 `bounds` 时）全部可见按钮矩形。
fn plan_ribbon_buttons(
    gfx: Option<&SharedGraphics>,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    max_available_width: f32,
    hotkey_hint: &str,
    i18n: &OverlayI18n,
) -> (f32, Vec<RibbonButtonRect>) {
    let s = model.scale.clamp(0.75, 4.0);
    let pad_x = 4.5 * s;
    let gap = 3.5 * s;
    let sync_div_gap = 9.0 * s;
    let h = if bounds.height() > 1.0 {
        bounds.height()
    } else {
        RIBBON_TOP_HEIGHT_DIP * s
    };
    let btn_h = (h - 4.0 * s).clamp(18.0 * s, 48.0 * s);
    let btn_y = bounds.top + (h - btn_h) * 0.5;
    let search_w = (btn_h + 2.0 * s).max(22.0 * s);
    let close_w = btn_h.max(20.0 * s);
    let min_sync_w = 68.0 * s;
    let is_rtl = i18n.is_rtl();

    let main_font_sz = ribbon_dpi_font_px(12.0, s);
    let badge_font_sz = ribbon_dpi_font_px(11.8, s);
    let main_fmt = gfx.and_then(|g| {
        overlay_text_format(
            &g.dwrite_factory,
            None,
            main_font_sz,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        )
        .ok()
    });
    let badge_fmt = gfx.and_then(|g| {
        overlay_text_format(
            &g.dwrite_factory,
            None,
            badge_font_sz,
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        )
        .ok()
    });

    let measure_main = |txt: &str| -> f32 {
        if let (Some(g), Some(fmt)) = (gfx, main_fmt.as_ref()) {
            measure_text_width_dip(&g.dwrite_factory, txt, fmt) + 2.0 * s
        } else {
            (txt.chars().count() as f32) * main_font_sz * 0.72 + 2.0 * s
        }
    };
    let measure_badge = |txt: &str| -> f32 {
        if let (Some(g), Some(fmt)) = (gfx, badge_fmt.as_ref()) {
            measure_text_width_dip(&g.dwrite_factory, txt, fmt)
        } else {
            (txt.chars().count() as f32) * badge_font_sz * 0.65
        }
    };

    let mut items_ltr = Vec::<RibbonButtonRect>::new();

    if model.collapsed {
        let title = i18n.tr("快捷路径跳转", "Quick Jump");
        let natural_title_w = (measure_main(&title) + 28.0 * s).clamp(80.0 * s, 180.0 * s);
        let raw_w = pad_x * 2.0 + natural_title_w + gap + close_w;
        let final_w = if max_available_width > 0.0 {
            raw_w.min(max_available_width)
        } else {
            raw_w
        };
        let avail_title = (final_w - pad_x * 2.0 - close_w - gap).max(60.0 * s);
        let title_w = natural_title_w.min(avail_title);
        let mut cx = bounds.left + pad_x;
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::CollapseToggle,
            rect: RectF::from_xywh(cx, btn_y, title_w, btn_h),
            icon: Some(VectorIconId::ActionFolder),
            label: title,
            tooltip: i18n.tr("展开丝带", "Expand Ribbon"),
            accent_primary: true,
            active: true,
            badge_count: None,
        });
        cx += title_w + gap;
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::Close,
            rect: RectF::from_xywh(cx, btn_y, close_w, btn_h),
            icon: Some(VectorIconId::ActionClose),
            label: String::new(),
            tooltip: i18n.tr("关闭当前对话框快捷条", "Close ribbon for this dialog"),
            accent_primary: false,
            active: false,
            badge_count: None,
        });
        if is_rtl && bounds.is_valid() {
            for item in &mut items_ltr {
                item.rect = rtl_rect(bounds, item.rect, true);
            }
        }
        return (final_w, items_ltr);
    }

    let mut has_search = true;
    let first_exp = model.explorer_folders.first();
    let mut has_sync = first_exp.is_some();
    let sync_lbl = first_exp.map(|p| folder_display_name(p)).unwrap_or_default();
    let mut sync_w = if has_sync {
        (measure_main(&sync_lbl) + 33.0 * s).clamp(min_sync_w, 185.0 * s)
    } else {
        0.0
    };

    let recent_lbl = i18n.tr("最近", "Recent");
    let recent_count = model.recent_folders.len().min(99);
    let badge_w = (measure_badge(&recent_count.to_string()) + 8.0 * s).max(18.0 * s);
    let recent_w = (measure_main(&recent_lbl) + badge_w + 41.0 * s).max(84.0 * s);
    let mut has_recent = true;

    let ws_lbl = i18n.tr("工作区", "Workspaces");
    let ws_w = (measure_main(&ws_lbl) + 38.0 * s).max(72.0 * s);
    let mut has_ws = true;
    let mut has_close = true;

    let calc_total = |hs: bool, hsync: bool, sw: f32, hr: bool, hw: bool, hc: bool| -> f32 {
        let mut w = pad_x;
        let mut primary = 0usize;
        if hs {
            w += search_w;
            if hsync || hr || hw || hc {
                w += gap;
            }
            primary += 1;
        }
        if hsync {
            w += sw;
            if hr || hw || hc {
                w += sync_div_gap;
            }
            primary += 1;
        }
        if hr {
            w += recent_w;
            if hw || hc {
                w += gap;
            }
            primary += 1;
        }
        if hw {
            w += ws_w;
            if hc {
                w += gap;
            }
            primary += 1;
        }
        if primary == 0 {
            return 0.0;
        }
        if hc {
            w += close_w;
        }
        w + pad_x
    };

    let mut total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
    if max_available_width > 0.0 && total > max_available_width {
        if has_sync {
            let overflow = total - max_available_width;
            let shrinkable = sync_w - min_sync_w;
            if shrinkable >= overflow {
                sync_w -= overflow;
            } else {
                has_sync = false;
            }
            total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
        }
        if total > max_available_width && has_recent {
            has_recent = false;
            total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
        }
        if total > max_available_width && has_close {
            has_close = false;
            total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
        }
        if total > max_available_width && has_ws {
            has_ws = false;
            total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
        }
        if total > max_available_width && has_search {
            has_search = false;
            total = calc_total(has_search, has_sync, sync_w, has_recent, has_ws, has_close);
        }
        total = total.min(max_available_width);
    }

    let mut cx = bounds.left + pad_x;
    if has_search {
        let base_tip = i18n.tr("即搜即跳", "Quick Search & Jump");
        let search_tip = if hotkey_hint.trim().is_empty() {
            base_tip
        } else {
            format!("{base_tip} ({})", hotkey_hint.trim())
        };
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::SearchToggle,
            rect: RectF::from_xywh(cx, btn_y, search_w, btn_h),
            icon: Some(VectorIconId::ActionSearch),
            label: String::new(),
            tooltip: search_tip,
            accent_primary: false,
            active: model.search_open,
            badge_count: None,
        });
        cx += search_w + if has_sync || has_recent || has_ws || has_close { gap } else { 0.0 };
    }
    if has_sync && let Some(exp_path) = first_exp {
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::ExplorerFolder(0),
            rect: RectF::from_xywh(cx, btn_y, sync_w, btn_h),
            icon: Some(VectorIconId::ActionFolder),
            label: sync_lbl,
            tooltip: exp_path.clone(),
            accent_primary: true,
            active: true,
            badge_count: None,
        });
        cx += sync_w + if has_recent || has_ws || has_close { sync_div_gap } else { 0.0 };
    }
    if has_recent {
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::RecentFolder(0),
            rect: RectF::from_xywh(cx, btn_y, recent_w, btn_h),
            icon: None,
            label: recent_lbl,
            tooltip: i18n.tr("最近使用的文件夹（展开菜单）", "Recent folders menu"),
            accent_primary: false,
            active: false,
            badge_count: Some(recent_count),
        });
        cx += recent_w + if has_ws || has_close { gap } else { 0.0 };
    }
    if has_ws {
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::WorkspaceMenu,
            rect: RectF::from_xywh(cx, btn_y, ws_w, btn_h),
            icon: None,
            label: ws_lbl,
            tooltip: i18n.tr("收藏与常用工作区菜单", "Favorites & workspaces menu"),
            accent_primary: false,
            active: false,
            badge_count: None,
        });
        cx += ws_w + if has_close { gap } else { 0.0 };
    }
    if has_close && !items_ltr.is_empty() {
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::Close,
            rect: RectF::from_xywh(cx, btn_y, close_w, btn_h),
            icon: Some(VectorIconId::ActionClose),
            label: String::new(),
            tooltip: i18n.tr("关闭当前对话框快捷条", "Close ribbon for this dialog"),
            accent_primary: false,
            active: false,
            badge_count: None,
        });
    }

    if is_rtl && bounds.is_valid() {
        for item in &mut items_ltr {
            item.rect = rtl_rect(bounds, item.rect, true);
        }
    }
    (total, items_ltr)
}

/// 计算紧贴按钮实宽的理想丝带宽度（供 `recompute_rect_and_render` 与单测使用）。
pub fn compute_preferred_ribbon_width_px(
    gfx: Option<&SharedGraphics>,
    model: &DialogRibbonSceneModel,
    max_available_width: f32,
    i18n: &OverlayI18n,
) -> f32 {
    let s = model.scale.clamp(0.75, 4.0);
    let dummy = RectF::from_xywh(0.0, 0.0, max_available_width.max(1.0), RIBBON_TOP_HEIGHT_DIP * s);
    let (w, _) = plan_ribbon_buttons(
        gfx,
        dummy,
        model,
        max_available_width,
        DEFAULT_INLINE_SEARCH_HOTKEY_HINT,
        i18n,
    );
    w
}

/// 纯函数：计算紧凑丝带胶囊内所有可见交互按钮布局。
pub fn compute_dialog_ribbon_layout(
    gfx: &SharedGraphics,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    let (_, btns) = plan_ribbon_buttons(
        Some(gfx),
        bounds,
        model,
        bounds.width().max(1.0),
        DEFAULT_INLINE_SEARCH_HOTKEY_HINT,
        i18n,
    );
    btns
}

/// 纯 D2D 场景渲染函数：同时服务实机 `DialogRibbonOverlay` HWND 与 `--snapshot-phase4` 离线快照。
#[allow(clippy::too_many_arguments)]
pub fn render_dialog_ribbon_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    render_dialog_ribbon_scene_d2d_internal(
        gfx,
        rt,
        bounds,
        model,
        None,
        DEFAULT_INLINE_SEARCH_HOTKEY_HINT,
        palette,
        floating_style,
        backdrop,
        i18n,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_dialog_ribbon_scene_d2d_internal(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    pressed_button: Option<&RibbonButtonId>,
    hotkey_hint: &str,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    if !bounds.is_valid() {
        return Vec::new();
    }
    let radius = (bounds.height() * 0.5).max(8.0);
    draw_glass_capsule_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);

    let (_, buttons) = plan_ribbon_buttons(
        Some(gfx),
        bounds,
        model,
        bounds.width().max(1.0),
        hotkey_hint,
        i18n,
    );
    let s = model.scale.clamp(0.75, 4.0);
    let font_sz = ribbon_dpi_font_px(12.0, s);
    let badge_font_sz = ribbon_dpi_font_px(11.8, s);
    let is_rtl = i18n.is_rtl();

    for (idx, btn) in buttons.iter().enumerate() {
        let hovered = model.hovered_button.as_ref() == Some(&btn.id);
        let pressed = pressed_button == Some(&btn.id);
        let pill_r = (btn.rect.height() * 0.5).min(11.0 * s);

        if matches!(btn.id, RibbonButtonId::RecentFolder(_)) {
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: btn.rect,
                    radius: pill_r,
                    icon: None,
                    label: None,
                    hovered: hovered || pressed,
                    active: btn.active || pressed,
                    font_size_dip: font_sz,
                    icon_size_dip: 11.5 * s,
                    ..Default::default()
                },
                palette,
                i18n,
            );
            let count_str = btn.badge_count.unwrap_or(0).to_string();
            let badge_fmt_w = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                badge_font_sz,
                TextWeight::Bold,
                TextAlign::Center,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok()
            .map(|f| measure_text_width_dip(&gfx.dwrite_factory, &count_str, &f))
            .unwrap_or(10.0 * s);
            let badge_w = (badge_fmt_w + 8.0 * s).max(18.0 * s);
            let badge_h = (btn.rect.height() - 4.0 * s).max(14.0 * s);
            let chev_reserve = 12.0 * s;
            let badge_x_ltr = btn.rect.right - chev_reserve - badge_w - 3.0 * s;
            let badge_rc = rtl_rect(
                btn.rect,
                RectF::from_xywh(
                    badge_x_ltr,
                    btn.rect.top + (btn.rect.height() - badge_h) * 0.5,
                    badge_w,
                    badge_h,
                ),
                is_rtl,
            );
            let fg_raw = if hovered || pressed {
                palette.primary_text
            } else {
                palette.secondary_text
            };
            let fg = resolve_wcag_accessible_fg(fg_raw, palette.panel_bg, palette);
            let icon_sz = 11.5 * s;
            let icon_rc = rtl_rect(
                btn.rect,
                RectF::from_xywh(
                    btn.rect.left + 6.5 * s,
                    btn.rect.top + (btn.rect.height() - icon_sz) * 0.5,
                    icon_sz,
                    icon_sz,
                ),
                is_rtl,
            );
            draw_clock_icon_d2d(rt, icon_rc, fg, (1.15 * s).max(1.0));
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                font_sz,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let text_l = btn.rect.left + 6.5 * s + icon_sz + 4.5 * s;
                let text_rc = rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        text_l,
                        btn.rect.top,
                        (badge_x_ltr - text_l - 2.5 * s).max(12.0 * s),
                        btn.rect.height(),
                    ),
                    is_rtl,
                );
                draw_dwrite_text(rt, &btn.label, &fmt, text_rc, fg);
            }
            draw_badge_pill_d2d(
                gfx,
                rt,
                badge_rc,
                badge_h * 0.5,
                &count_str,
                palette.accent_soft_bg,
                Some(palette.accent_border),
                palette.accent_text,
                badge_font_sz,
                i18n,
            );
            let chev_cx = if is_rtl {
                btn.rect.left + 7.0 * s
            } else {
                btn.rect.right - 7.0 * s
            };
            draw_small_down_chevron_d2d(
                rt,
                chev_cx,
                btn.rect.top + btn.rect.height() * 0.5,
                2.8 * s,
                (1.2 * s).max(1.0),
                if hovered || pressed {
                    fg
                } else {
                    palette.secondary_text
                },
            );
            continue;
        }

        if matches!(btn.id, RibbonButtonId::WorkspaceMenu) {
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: btn.rect,
                    radius: pill_r,
                    icon: None,
                    label: None,
                    hovered: hovered || pressed,
                    active: btn.active || pressed,
                    font_size_dip: font_sz,
                    icon_size_dip: 11.0 * s,
                    ..Default::default()
                },
                palette,
                i18n,
            );
            let fg_raw = if hovered || pressed {
                palette.primary_text
            } else {
                palette.secondary_text
            };
            let fg = resolve_wcag_accessible_fg(fg_raw, palette.panel_bg, palette);
            let icon_sz = 11.0 * s;
            let icon_rc = rtl_rect(
                btn.rect,
                RectF::from_xywh(
                    btn.rect.left + 6.5 * s,
                    btn.rect.top + (btn.rect.height() - icon_sz) * 0.5,
                    icon_sz,
                    icon_sz,
                ),
                is_rtl,
            );
            draw_bookmark_icon_d2d(rt, icon_rc, fg, (1.15 * s).max(1.0));
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                font_sz,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let text_l = btn.rect.left + 6.5 * s + icon_sz + 4.5 * s;
                let text_rc = rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        text_l,
                        btn.rect.top,
                        (btn.rect.right - 13.0 * s - text_l).max(16.0 * s),
                        btn.rect.height(),
                    ),
                    is_rtl,
                );
                draw_dwrite_text(rt, &btn.label, &fmt, text_rc, fg);
            }
            let chev_cx = if is_rtl {
                btn.rect.left + 7.0 * s
            } else {
                btn.rect.right - 7.0 * s
            };
            draw_small_down_chevron_d2d(
                rt,
                chev_cx,
                btn.rect.top + btn.rect.height() * 0.5,
                2.8 * s,
                (1.2 * s).max(1.0),
                if hovered || pressed {
                    fg
                } else {
                    palette.secondary_text
                },
            );
            continue;
        }

        let accent_override = if btn.accent_primary
            || (matches!(btn.id, RibbonButtonId::SearchToggle) && btn.active)
        {
            Some(palette.accent)
        } else {
            None
        };

        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: btn.rect,
                radius: pill_r,
                icon: btn.icon,
                label: if btn.label.is_empty() {
                    None
                } else {
                    Some(btn.label.as_str())
                },
                hovered: hovered || pressed,
                active: btn.active || pressed,
                accent_override,
                font_size_dip: font_sz,
                icon_size_dip: 12.5 * s,
                ..Default::default()
            },
            palette,
            i18n,
        );

        if btn.accent_primary && idx + 1 < buttons.len() {
            let div_x = if is_rtl {
                btn.rect.left - 4.5 * s
            } else {
                btn.rect.right + 4.5 * s
            };
            draw_line(
                rt,
                PointF::new(div_x, bounds.top + 5.0 * s),
                PointF::new(div_x, bounds.bottom - 5.0 * s),
                (1.0 * s).max(1.0),
                palette.divider,
            );
        }
    }

    buttons
}
