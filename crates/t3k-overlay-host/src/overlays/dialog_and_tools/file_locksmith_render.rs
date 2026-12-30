//! 文件占用检测与安全解锁窗纯 D2D 渲染子模块 (`file_locksmith_render.rs`)。
//!
//! 1:1 对齐 `main:src/ui/FileLocksmithWindow.cpp`：
//! - 全部字号走 `overlay_dpi_scaled_font_px(base, s)`，全部图标按 `base * s` 等比缩放（解除 `s.min(1.2)` 截顶）；
//! - 透传 `pressed_target` 呈现真实按压压暗底色 + `palette.accent` 高亮边框；
//! - 顶栏精简仅留 `[Pin]` + `[Close]`，底栏去重仅按需呈现 `[重新扫描]` + 非管理员 `[以管理员重新扫描]` + 有普通锁 `[一键解锁]`；
//! - `CriticalSystem` / `Explorer` 行在副行路径前缀标注风险说明、右侧按钮收窄至 `98*s`「受保护」/`106*s`「重启桌面」，彻底释放进程名展示空间；
//! - 空态居中绿色无占用提示 + 非管理员琥珀色提权提示。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, VectorIconId,
};
use t3k_overlays::LockProcessRisk;
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1RenderTarget};

use super::{FileLocksmithSceneModel, LocksmithHitBox, LocksmithHitTarget, lookup_cached_exe_icon};
use crate::native_win::{draw_image_buf_d2d, rect_f_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    FloatingTooltipSpec, IconPillButtonParams, draw_dwrite_text, draw_floating_tooltip_bubble_d2d,
    draw_icon_pill_button_d2d, draw_line, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, measure_text_width_dip, overlay_dpi_scaled_font_px, overlay_text_format,
    resolve_pill_button_colors, resolve_wcag_accessible_fg, rtl_rect, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

#[derive(Debug, Clone, Default)]
pub(crate) struct FileLocksmithRenderExtras {
    pub pressed_target: Option<LocksmithHitTarget>,
    pub inaccessible_process_count: usize,
}

#[allow(clippy::too_many_arguments)]
fn draw_locksmith_button_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    icon: Option<VectorIconId>,
    label: Option<&str>,
    hovered: bool,
    pressed: bool,
    active: bool,
    disabled: bool,
    danger: bool,
    accent_override: Option<ColorF>,
    font_size_px: f32,
    icon_size_px: f32,
    s: f32,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let draw_rc = if pressed && !disabled {
        rect.inset(0.8 * s, 0.8 * s)
    } else {
        rect
    };
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: draw_rc,
            radius,
            icon,
            label,
            hovered: (hovered || pressed) && !disabled,
            active: (active || pressed) && !disabled,
            disabled,
            danger,
            accent_override,
            font_size_dip: font_size_px,
            icon_size_dip: icon_size_px,
            ..Default::default()
        },
        palette,
        i18n,
    );
    // P0-FL-1: 按压态真实压暗底色并绘制主题强调色高亮边框（1:1 对齐 main:280-296）
    if pressed && !disabled {
        let safe_r = radius.clamp(0.0, draw_rc.width().min(draw_rc.height()) * 0.5);
        fill_rounded_rect(rt, draw_rc, safe_r, ColorF::rgba(0.0, 0.0, 0.0, 0.14));
        draw_rounded_rect(
            rt,
            draw_rc.inset(0.5, 0.5),
            (safe_r - 0.5).max(0.5),
            (1.35 * s).max(1.2),
            palette.accent,
        );
    }
}

/// 纯 D2D 场景渲染：完整呈现 `Tools3000_FileLocksmithWindow` 并返回可点击命中区（保持公开签名兼容）。
#[allow(clippy::too_many_arguments)]
pub fn render_file_locksmith_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &FileLocksmithSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<LocksmithHitBox> {
    render_file_locksmith_scene_with_scroll_d2d(
        gfx,
        rt,
        bounds,
        model,
        &FileLocksmithRenderExtras::default(),
        palette,
        floating_style,
        backdrop,
        i18n,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_file_locksmith_scene_with_scroll_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &FileLocksmithSceneModel,
    extras: &FileLocksmithRenderExtras,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> (Vec<LocksmithHitBox>, f32) {
    let mut hits = Vec::new();
    let mut max_scroll_y = 0.0f32;
    if !bounds.is_valid() {
        return (hits, max_scroll_y);
    }
    let s = model.scale.clamp(0.85, 3.0);
    let pad = 16.0 * s;
    let header_h = 74.0 * s;
    let footer_h = 56.0 * s;
    let is_rtl = i18n.is_rtl();

    let title_font_px = overlay_dpi_scaled_font_px(15.5, s);
    let path_font_px = overlay_dpi_scaled_font_px(12.0, s);
    let state_title_font_px = overlay_dpi_scaled_font_px(14.5, s);
    let state_hint_font_px = overlay_dpi_scaled_font_px(12.5, s);
    let name_font_px = overlay_dpi_scaled_font_px(13.5, s);
    let sub_font_px = overlay_dpi_scaled_font_px(11.8, s);
    let btn_font_px = overlay_dpi_scaled_font_px(11.8, s);
    let status_font_px = overlay_dpi_scaled_font_px(12.0, s);

    draw_themed_window_card_d2d(
        rt,
        bounds,
        12.0 * s,
        palette,
        floating_style,
        backdrop,
        false,
    );

    // 1. 顶栏：标题 + 目标路径胶囊 + 仅 [Pin] [Close]（P0-FL-2: 去重移除顶栏冗余 Refresh）
    let title_str = i18n.tr("文件占用检测与解锁", "File Locksmith");
    let icon_sz = 28.0 * s;
    let gap = 6.0 * s;
    let close_x = bounds.right - pad - icon_sz;
    let pin_x = close_x - gap - icon_sz;

    for (tx, target, icon, active) in [
        (pin_x, LocksmithHitTarget::Pin, VectorIconId::ActionPin, model.pinned),
        (close_x, LocksmithHitTarget::Close, VectorIconId::ActionClose, false),
    ] {
        let rc = rtl_rect(
            bounds,
            RectF::from_xywh(tx, bounds.top + 12.0 * s, icon_sz, icon_sz),
            is_rtl,
        );
        let hovered = model.hovered.as_ref() == Some(&target);
        let pressed = extras.pressed_target.as_ref() == Some(&target);
        draw_locksmith_button_d2d(
            gfx,
            rt,
            rc,
            7.0 * s,
            Some(icon),
            None,
            hovered,
            pressed,
            active,
            false,
            matches!(target, LocksmithHitTarget::Close) && hovered,
            None,
            btn_font_px,
            14.0 * s,
            s,
            palette,
            i18n,
        );
        hits.push(LocksmithHitBox {
            target,
            rect: rc,
            disabled: false,
        });
    }

    if let Ok(title_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        title_font_px,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let title_rc = rtl_rect(
            bounds,
            RectF::new(
                bounds.left + pad,
                bounds.top + 10.0 * s,
                (pin_x - 10.0 * s).max(bounds.left + pad + 60.0 * s),
                bounds.top + 38.0 * s,
            ),
            is_rtl,
        );
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &title_str, &title_fmt, title_rc, fg);
    }

    // 目标路径胶囊
    let path_pill = RectF::new(
        bounds.left + pad,
        bounds.top + 42.0 * s,
        bounds.right - pad,
        bounds.top + 66.0 * s,
    );
    fill_rounded_rect(rt, path_pill, 7.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, path_pill, 7.0 * s, (1.0 * s).max(1.0), palette.chip_border);
    if let Ok(path_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        Some("Cascadia Mono"),
        path_font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let target_lbl = format!(
            "{} {}",
            i18n.tr("目标路径:", "Target:"),
            if model.target_path.is_empty() {
                "-"
            } else {
                model.target_path.as_str()
            }
        );
        let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        draw_dwrite_text(
            rt,
            &target_lbl,
            &path_fmt,
            path_pill.inset(10.0 * s, 0.0),
            sec_fg,
        );
    }

    let div1_y = bounds.top + header_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, div1_y),
        PointF::new(bounds.right - pad, div1_y),
        (1.0 * s).max(1.0),
        palette.divider,
    );

    // 2. 主体进程列表区（严格 PushAxisAlignedClip 平滑滚屏 + 右侧圆角滚动条滑块）
    let list_top = div1_y + 10.0 * s;
    let list_bottom = (bounds.bottom - footer_h - 8.0 * s).max(list_top + 40.0 * s);
    let list_viewport_h = (list_bottom - list_top).max(1.0);
    let list_clip_rect = RectF::new(bounds.left + pad, list_top, bounds.right - pad, list_bottom);

    if model.scanning {
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            state_title_font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            true,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
            draw_dwrite_text(
                rt,
                &i18n.tr(
                    "正在深度扫描占用该目标的进程与句柄...",
                    "Scanning processes and open handles locking this path...",
                ),
                &fmt,
                list_clip_rect,
                fg,
            );
        }
    } else if model.scan_result.processes.is_empty() {
        // P1-FL-1: 居中绿色无占用提示 + 非管理员琥珀色管理员提权提示（1:1 对齐 main:324-339）
        let center_y = list_top + list_viewport_h * 0.44;
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            state_title_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            true,
            i18n,
        ) {
            let title_rc = RectF::new(
                list_clip_rect.left + 12.0 * s,
                (center_y - 24.0 * s).max(list_top),
                list_clip_rect.right - 12.0 * s,
                (center_y + 16.0 * s).min(list_bottom),
            );
            draw_dwrite_text(
                rt,
                &i18n.tr(
                    "未检测到占用该文件或目录的进程",
                    "No processes were found locking this file or folder",
                ),
                &fmt,
                title_rc,
                resolve_wcag_accessible_fg(
                    ColorF::rgb_u8(22, 163, 74, 1.0),
                    palette.panel_bg,
                    palette,
                ),
            );
        }
        if !model.is_elevated
            && let Ok(hfmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                state_hint_font_px,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Near,
                true,
                i18n,
            )
        {
            let hint_text = if extras.inaccessible_process_count > 0 {
                let n = extras.inaccessible_process_count.to_string();
                i18n.tr_fmt(
                    "提示：有 {0} 个系统或管理员进程无权读取，可点击下方「以管理员重新扫描」深度排查。",
                    "Hint: {0} elevated/system process(es) could not be inspected. Click 'Rescan as Admin' below.",
                    &[&n],
                )
            } else {
                i18n.tr(
                    "提示：当前非管理员权限，若仍无法删除，可点击下方「以管理员重新扫描」深度排查。",
                    "Hint: Running without elevation. If still locked, click 'Rescan as Admin' below.",
                )
            };
            let hint_rc = RectF::new(
                list_clip_rect.left + 20.0 * s,
                (center_y + 20.0 * s).min(list_bottom - 20.0 * s),
                list_clip_rect.right - 20.0 * s,
                list_bottom,
            );
            let hint_col = resolve_wcag_accessible_fg(
                ColorF::rgb_u8(217, 119, 6, 1.0),
                palette.panel_bg,
                palette,
            );
            draw_dwrite_text(rt, &hint_text, &hfmt, hint_rc, hint_col);
        }
    } else {
        let row_h = 64.0 * s;
        let row_gap = 8.0 * s;
        let total_rows = model.scan_result.processes.len();
        let total_content_h =
            (total_rows as f32) * row_h + (total_rows.saturating_sub(1) as f32) * row_gap;
        max_scroll_y = (total_content_h - list_viewport_h).max(0.0);
        let has_scrollbar = max_scroll_y > 0.5;
        let sb_reserve = if has_scrollbar { 10.0 * s } else { 0.0 };
        let card_left = if is_rtl {
            bounds.left + pad + sb_reserve
        } else {
            bounds.left + pad
        };
        let card_right = if is_rtl {
            bounds.right - pad
        } else {
            bounds.right - pad - sb_reserve
        };
        let clamped_scroll = model.scroll_y.clamp(0.0, max_scroll_y);

        unsafe {
            rt.PushAxisAlignedClip(
                &rect_f_to_d2d(list_clip_rect),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        for (idx, proc_info) in model.scan_result.processes.iter().enumerate() {
            let y0 = list_top + (idx as f32) * (row_h + row_gap) - clamped_scroll;
            let y1 = y0 + row_h;
            if y1 <= list_top || y0 >= list_bottom {
                continue;
            }
            let card = RectF::new(card_left, y0, card_right, y1);
            fill_rounded_rect(rt, card, 9.0 * s, palette.chip_bg);
            draw_rounded_rect(rt, card, 9.0 * s, (1.0 * s).max(1.0), palette.chip_border);

            let warn_col = resolve_wcag_accessible_fg(
                ColorF::rgb_u8(217, 119, 6, 1.0),
                palette.panel_bg,
                palette,
            );
            let (risk_col, risk_icon) = match proc_info.risk {
                LockProcessRisk::CriticalSystem => (warn_col, VectorIconId::ActionShield),
                LockProcessRisk::Explorer => (warn_col, VectorIconId::ActionAlertTriangle),
                LockProcessRisk::Normal => (palette.accent, VectorIconId::ActionCheck),
            };
            let stripe = rtl_rect(
                card,
                RectF::from_xywh(
                    card.left + 6.0 * s,
                    card.top + 12.0 * s,
                    3.5 * s,
                    row_h - 24.0 * s,
                ),
                is_rtl,
            );
            fill_rounded_rect(rt, stripe, 2.0, risk_col);

            // 优先绘制 .exe 真实图标，无图标时降级为分级矢量图标
            let icon_rc = rtl_rect(
                card,
                RectF::from_xywh(card.left + 16.0 * s, card.top + 12.0 * s, 18.0 * s, 18.0 * s),
                is_rtl,
            );
            if let Some(ref exe_img) = lookup_cached_exe_icon(&proc_info.exe_path) {
                draw_image_buf_d2d(rt, exe_img, icon_rc, 1.0);
            } else {
                render_vector_icon_d2d(gfx, rt, risk_icon, icon_rc, risk_col, None);
            }

            // P0-FL-2: 右侧按钮收窄对齐 main:371-389，彻底停止挤占进程名宽度
            let end_w = match proc_info.risk {
                LockProcessRisk::CriticalSystem => 98.0 * s,
                LockProcessRisk::Explorer => 106.0 * s,
                LockProcessRisk::Normal => 98.0 * s,
            };
            let loc_w = 76.0 * s;
            let end_rc = rtl_rect(
                card,
                RectF::from_xywh(
                    card.right - 10.0 * s - end_w,
                    card.top + 17.0 * s,
                    end_w,
                    30.0 * s,
                ),
                is_rtl,
            );
            let loc_rc = rtl_rect(
                card,
                RectF::from_xywh(
                    card.right - 10.0 * s - end_w - 6.0 * s - loc_w,
                    card.top + 17.0 * s,
                    loc_w,
                    30.0 * s,
                ),
                is_rtl,
            );

            let clip_hit = |rc: RectF| -> Option<RectF> {
                let top = rc.top.max(list_top);
                let bot = rc.bottom.min(list_bottom);
                if bot > top + 2.0 {
                    Some(RectF::new(rc.left, top, rc.right, bot))
                } else {
                    None
                }
            };

            let loc_lbl = i18n.tr("定位", "Locate");
            let loc_disabled = proc_info.exe_path.is_empty() && proc_info.exe_name.is_empty();
            let loc_target = LocksmithHitTarget::LocateProcess(proc_info.pid);
            draw_locksmith_button_d2d(
                gfx,
                rt,
                loc_rc,
                7.0 * s,
                Some(VectorIconId::ActionOpenFolder),
                Some(&loc_lbl),
                model.hovered.as_ref() == Some(&loc_target),
                extras.pressed_target.as_ref() == Some(&loc_target),
                false,
                loc_disabled,
                false,
                None,
                btn_font_px,
                13.0 * s,
                s,
                palette,
                i18n,
            );
            if let Some(cl_rc) = clip_hit(loc_rc) {
                hits.push(LocksmithHitBox {
                    target: loc_target,
                    rect: cl_rc,
                    disabled: loc_disabled,
                });
            }

            match proc_info.risk {
                LockProcessRisk::CriticalSystem => {
                    let prot_lbl = i18n.tr("受保护", "Protected");
                    let (bg, border, fg) =
                        resolve_pill_button_colors(false, false, true, false, None, palette);
                    let r_pill = (7.0 * s).clamp(0.0, end_rc.width().min(end_rc.height()) * 0.5);
                    fill_rounded_rect(rt, end_rc, r_pill, bg);
                    if let Some(bc) = border {
                        draw_rounded_rect(
                            rt,
                            end_rc.inset(0.5, 0.5),
                            (r_pill - 0.5).max(0.5),
                            1.0,
                            bc,
                        );
                    }
                    let icon_sz_p = 13.0 * s;
                    let gap_px = 5.0 * s;
                    if let Ok(fmt) = overlay_text_format(
                        &gfx.dwrite_factory,
                        None,
                        btn_font_px,
                        TextWeight::Medium,
                        TextAlign::Center,
                        TextParaAlign::Center,
                        false,
                        i18n,
                    ) {
                        let measured_w =
                            measure_text_width_dip(&gfx.dwrite_factory, &prot_lbl, &fmt);
                        let max_lbl_w = (end_rc.width() - 10.0 * s - icon_sz_p - gap_px).max(20.0);
                        let lbl_w = (measured_w + 8.0 * s).min(max_lbl_w);
                        let total_w = (icon_sz_p + gap_px + lbl_w)
                            .min((end_rc.width() - 6.0 * s).max(icon_sz_p));
                        let group_left = end_rc.left + (end_rc.width() - total_w) * 0.5;
                        let icon_y = end_rc.top + (end_rc.height() - icon_sz_p) * 0.5;
                        let icon_x =
                            rtl_x(end_rc.left, end_rc.width(), group_left, icon_sz_p, is_rtl);
                        let text_x = rtl_x(
                            end_rc.left,
                            end_rc.width(),
                            group_left + icon_sz_p + gap_px,
                            lbl_w,
                            is_rtl,
                        );
                        render_vector_icon_d2d(
                            gfx,
                            rt,
                            VectorIconId::ActionShield,
                            RectF::from_xywh(icon_x, icon_y, icon_sz_p, icon_sz_p),
                            fg,
                            None,
                        );
                        draw_dwrite_text(
                            rt,
                            &prot_lbl,
                            &fmt,
                            RectF::from_xywh(text_x, end_rc.top, lbl_w, end_rc.height()),
                            fg,
                        );
                    }
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target: LocksmithHitTarget::EndProcess(proc_info.pid),
                            rect: cl_rc,
                            disabled: true,
                        });
                    }
                }
                LockProcessRisk::Explorer => {
                    let re_lbl = i18n.tr("重启桌面", "Restart");
                    let target = LocksmithHitTarget::RestartExplorer;
                    draw_locksmith_button_d2d(
                        gfx,
                        rt,
                        end_rc,
                        7.0 * s,
                        Some(VectorIconId::ActionRefresh),
                        Some(&re_lbl),
                        model.hovered.as_ref() == Some(&target),
                        extras.pressed_target.as_ref() == Some(&target),
                        true,
                        false,
                        false,
                        Some(warn_col),
                        btn_font_px,
                        13.0 * s,
                        s,
                        palette,
                        i18n,
                    );
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target,
                            rect: cl_rc,
                            disabled: false,
                        });
                    }
                }
                LockProcessRisk::Normal => {
                    let end_lbl = i18n.tr("结束进程", "End Task");
                    let target = LocksmithHitTarget::EndProcess(proc_info.pid);
                    draw_locksmith_button_d2d(
                        gfx,
                        rt,
                        end_rc,
                        7.0 * s,
                        Some(VectorIconId::ActionClose),
                        Some(&end_lbl),
                        model.hovered.as_ref() == Some(&target),
                        extras.pressed_target.as_ref() == Some(&target),
                        false,
                        false,
                        true,
                        None,
                        btn_font_px,
                        13.0 * s,
                        s,
                        palette,
                        i18n,
                    );
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target,
                            rect: cl_rc,
                            disabled: false,
                        });
                    }
                }
            }

            // 进程名占据整条左侧宽度（去除同屏冗余大风险徽章，风险说明下沉至副行路径前缀）
            let text_left = card.left + 40.0 * s;
            let text_right =
                (card.right - 10.0 * s - end_w - 6.0 * s - loc_w - 10.0 * s).max(text_left + 80.0);
            if let Ok(name_fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                name_font_px,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let title = format!("{}  (PID {})", proc_info.display_name, proc_info.pid);
                let title_rc = rtl_rect(
                    card,
                    RectF::new(text_left, card.top + 8.0 * s, text_right, card.top + 32.0 * s),
                    is_rtl,
                );
                let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &title, &name_fmt, title_rc, fg);
            }
            if let Ok(sub_fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                Some("Cascadia Mono"),
                sub_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let base_path = if proc_info.exe_path.is_empty() {
                    proc_info.exe_name.as_str()
                } else {
                    proc_info.exe_path.as_str()
                };
                let sub_line = match proc_info.risk {
                    LockProcessRisk::CriticalSystem => format!(
                        "{}{}",
                        i18n.tr("[系统关键进程 - 禁止强杀] ", "[System Critical - Protected] "),
                        base_path
                    ),
                    LockProcessRisk::Explorer => format!(
                        "{}{}",
                        i18n.tr("[资源管理器 - 建议安全重启] ", "[File Explorer - Safe Restart] "),
                        base_path
                    ),
                    LockProcessRisk::Normal => base_path.to_string(),
                };
                let sub_rc = rtl_rect(
                    card,
                    RectF::new(text_left, card.top + 34.0 * s, text_right, card.top + 56.0 * s),
                    is_rtl,
                );
                let sec_fg = resolve_wcag_accessible_fg(
                    if proc_info.risk == LockProcessRisk::Normal {
                        palette.secondary_text
                    } else {
                        warn_col
                    },
                    palette.panel_bg,
                    palette,
                );
                draw_dwrite_text(rt, &sub_line, &sub_fmt, sub_rc, sec_fg);
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }

        // 右侧圆角滚动条指示器
        if has_scrollbar {
            let sb_w = 4.5 * s;
            let sb_x = if is_rtl {
                bounds.left + pad + 1.5 * s
            } else {
                bounds.right - pad - sb_w - 1.0 * s
            };
            let track_rc = RectF::from_xywh(sb_x, list_top, sb_w, list_viewport_h);
            fill_rounded_rect(rt, track_rc, sb_w * 0.5, palette.divider.with_alpha(0.35));

            let ratio = (list_viewport_h / total_content_h.max(1.0)).clamp(0.12, 1.0);
            let thumb_h = (list_viewport_h * ratio).max(24.0 * s);
            let travel = (list_viewport_h - thumb_h).max(0.0);
            let progress = (clamped_scroll / max_scroll_y.max(1.0)).clamp(0.0, 1.0);
            let thumb_rc = RectF::from_xywh(sb_x, list_top + travel * progress, sb_w, thumb_h);
            fill_rounded_rect(
                rt,
                thumb_rc,
                sb_w * 0.5,
                palette.secondary_text.with_alpha(0.55),
            );
        }
    }

    // 3. 底栏动作条（P0-FL-2: 精简去重，仅放 [重新扫描] + 非管理员 [以管理员重新扫描] + 有普通锁 [一键解锁]）
    let footer_top = bounds.bottom - footer_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, footer_top),
        PointF::new(bounds.right - pad, footer_top),
        (1.0 * s).max(1.0),
        palette.divider,
    );

    let btn_y = footer_top + (footer_h - 32.0 * s) * 0.5;
    let btn_h = 32.0 * s;
    let mut rx = bounds.right - pad;

    let refresh_lbl = i18n.tr("重新扫描", "Rescan");
    let uac_lbl = i18n.tr("以管理员重新扫描", "Rescan as Admin");
    let unlock_lbl = i18n.tr("一键解锁", "Unlock All");

    let mut push_footer_btn = |target: LocksmithHitTarget,
                               icon: VectorIconId,
                               lbl: String,
                               w: f32,
                               danger: bool,
                               active: bool,
                               disabled: bool| {
        let brc = rtl_rect(bounds, RectF::from_xywh(rx - w, btn_y, w, btn_h), is_rtl);
        let hovered = model.hovered.as_ref() == Some(&target);
        let pressed = extras.pressed_target.as_ref() == Some(&target);
        draw_locksmith_button_d2d(
            gfx,
            rt,
            brc,
            7.0 * s,
            Some(icon),
            Some(&lbl),
            hovered,
            pressed,
            active,
            disabled,
            danger,
            None,
            btn_font_px,
            13.0 * s,
            s,
            palette,
            i18n,
        );
        hits.push(LocksmithHitBox {
            target,
            rect: brc,
            disabled,
        });
        rx -= w + gap;
    };

    push_footer_btn(
        LocksmithHitTarget::Refresh,
        VectorIconId::ActionRefresh,
        refresh_lbl,
        96.0 * s,
        false,
        false,
        model.scanning,
    );
    if !model.is_elevated {
        push_footer_btn(
            LocksmithHitTarget::RestartElevated,
            VectorIconId::ActionShield,
            uac_lbl,
            148.0 * s,
            false,
            true,
            false,
        );
    }
    let has_normal_locks = model
        .scan_result
        .processes
        .iter()
        .any(|p| p.risk == LockProcessRisk::Normal);
    if has_normal_locks {
        push_footer_btn(
            LocksmithHitTarget::UnlockAll,
            VectorIconId::ActionAlertTriangle,
            unlock_lbl,
            96.0 * s,
            true,
            false,
            model.scanning,
        );
    }

    let banner = if !model.status_banner.is_empty() {
        model.status_banner.clone()
    } else if model.scanning {
        i18n.tr("正在扫描占用...", "Scanning...")
    } else {
        let ms_s = model.scan_result.elapsed_ms.to_string();
        let cnt_s = model.scan_result.processes.len().to_string();
        i18n.tr_fmt(
            "扫描耗时 {0} ms · {1} 个占用进程",
            "Scanned in {0} ms · {1} locking process(es)",
            &[&ms_s, &cnt_s],
        )
    };
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        status_font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        let status_rc = rtl_rect(
            bounds,
            RectF::new(
                bounds.left + pad,
                footer_top,
                (rx - 8.0 * s).max(bounds.left + pad + 40.0),
                bounds.bottom,
            ),
            is_rtl,
        );
        draw_dwrite_text(rt, &banner, &fmt, status_rc, sec_fg);
    }

    // 4. 顶栏图标钮与底栏刷新钮悬停微晶 Tooltip（分离 Esc / F5 快捷键键帽并钳位窗内防裁切）
    if extras.pressed_target.is_none()
        && let Some(ref hovered_target) = model.hovered
        && let Some(hb) = hits.iter().find(|h| !h.disabled && &h.target == hovered_target)
    {
        let tip_info: Option<(String, Option<&str>, bool)> = match hovered_target {
            LocksmithHitTarget::Pin => Some((
                if model.pinned {
                    i18n.tr("取消窗口置顶", "Unpin window")
                } else {
                    i18n.tr("窗口置顶", "Always on top")
                },
                None,
                false,
            )),
            LocksmithHitTarget::Close => Some((i18n.tr("关闭", "Close"), Some("Esc"), false)),
            LocksmithHitTarget::Refresh => {
                Some((i18n.tr("重新扫描", "Rescan"), Some("F5"), true))
            }
            _ => None,
        };
        if let Some((lbl, shortcut, prefer_above)) = tip_info {
            let tip_bounds = RectF::new(
                bounds.left + pad * 0.5,
                bounds.top + 4.0 * s,
                bounds.right - pad * 0.5,
                bounds.bottom - 4.0 * s,
            );
            let _ = draw_floating_tooltip_bubble_d2d(
                gfx,
                rt,
                &FloatingTooltipSpec::single_line(
                    &lbl,
                    shortcut,
                    hb.rect,
                    tip_bounds,
                    s,
                    prefer_above,
                ),
                palette,
                i18n,
            );
        }
    }

    (hits, max_scroll_y)
}
