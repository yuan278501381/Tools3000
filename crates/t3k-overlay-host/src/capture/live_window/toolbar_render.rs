//! 双行微晶工具栏 D2D 渲染与按钮命中测试 (`toolbar_render.rs`)。
//!
//! 从 `toolbar_layout.rs` 拆分独立渲染子模块以严控单文件行数上限（<= 2200 行），
//! 并修复图标矩形双重 `0.63` 缩水，1:1 对齐 `main:CaptureRendererToolbar.cpp` 与 `CaptureRendererMarkup.cpp`。

use t3k_capture_markup::MarkupPreferences;
use t3k_graphics::vector_icons::{draw_custom_color_indicator, draw_preset_color_swatch};
use t3k_graphics::{
    ButtonPillState, CaptureHudPalette, ColorF, FloatingOverlayStyle, GlassBackdropContext,
    GlassPanelStyle, PointF, RectF, SurfaceMaterial, ThemePalette, draw_button_pill,
    draw_glass_panel, draw_separator,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::live_window::popover_widgets::{
    draw_dropdown_chevron_d2d, draw_segmented_active_card_d2d, draw_segmented_track_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarLayoutResult, ToolbarButtonItem, ToolbarCommand,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

#[inline]
pub fn button_has_dropdown_indicator(cmd: &ToolbarCommand) -> bool {
    matches!(
        cmd,
        ToolbarCommand::OpenDropdown(_)
            | ToolbarCommand::OpenStylePopover(_)
            | ToolbarCommand::OpenSlider(_)
            | ToolbarCommand::ToggleAspectRatioPopup
    )
}

/// 计算送入 `render_vector_icon_d2d` 的完整未预缩按钮/槽位矩形。
///
/// `VectorIconGeometryCache::render_icon` 会对传入矩形执行一次 `ICON_OPTICAL_VIEWPORT_RATIO (0.63)`
/// 黄金光学内缩；因此此处严禁再次预缩到 `17.5 * scale`，避免 `17.5 * 0.63 = 11.0px` 糊块。
pub fn compute_toolbar_icon_target_rect(
    local_rc: RectF,
    has_label: bool,
    has_chevron: bool,
    scale: f32,
) -> RectF {
    let safe_scale = scale.clamp(0.85, 6.0);
    if !has_label {
        let side = local_rc
            .width()
            .min(local_rc.height())
            .max(26.0 * safe_scale);
        let shift_x = if has_chevron { -2.2 * safe_scale } else { 0.0 };
        let cx = (local_rc.left + local_rc.right) * 0.5 + shift_x;
        let cy = (local_rc.top + local_rc.bottom) * 0.5;
        RectF::from_xywh(cx - side * 0.5, cy - side * 0.5, side, side)
    } else {
        // 1:1 对齐 CaptureRendererMarkup.cpp::drawStepperIconAndLabel (0.90 * btnH, max 29 * scale)
        let side = (local_rc.height() * 0.90)
            .min(29.0 * safe_scale)
            .max(26.0 * safe_scale);
        let icx = local_rc.left + 13.5 * safe_scale;
        let cy = (local_rc.top + local_rc.bottom) * 0.5;
        RectF::from_xywh(icx - side * 0.5, cy - side * 0.5, side, side)
    }
}

/// 使用 `FloatingGlassBar` 与 `VectorIconGeometryCache` 在 D2D RenderTarget 上渲染双行微晶工具栏与悬停提示。
#[allow(clippy::too_many_arguments)]
pub fn draw_dual_toolbar_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    layout: &CaptureToolbarLayoutResult,
    cursor_screen: (i32, i32),
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
    prefs: &MarkupPreferences,
) {
    if !layout.primary_rect.is_valid() {
        return;
    }
    let scale = layout.ui_scale.max(1.0);
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };

    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: scale,
        fast_interactive_mode: caps.is_software_adapter,
        overlay_style: floating_style,
        material,
    };

    let primary_local = to_local(layout.primary_rect);
    draw_glass_panel(
        rt,
        primary_local,
        12.5 * scale,
        &gp_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    // 2x3 拖拽手柄六点
    let grip_local = to_local(layout.grip_rect);
    let cursor_pt = PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);
    let grip_hover = layout.grip_rect.contains_point(cursor_pt);
    let grip_col = if grip_hover {
        palette.grip_dot_hover
    } else {
        palette.grip_dot_idle
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(grip_col), None) } {
        let cx = (grip_local.left + grip_local.right) * 0.5;
        let cy = (grip_local.top + grip_local.bottom) * 0.5;
        let r = 1.15 * scale;
        for row in [-1, 0, 1] {
            let dy = cy + (row as f32) * 4.8 * scale;
            for col in [-1.0f32, 1.0f32] {
                unsafe {
                    rt.FillEllipse(
                        &t3k_graphics::d2d_ellipse(PointF::new(cx + col * 2.2 * scale, dy), r, r),
                        &br,
                    );
                }
            }
        }
    }

    let mut hovered_tip: Option<(RectF, String)> = None;
    let draw_buttons = |buttons: &[ToolbarButtonItem], hovered_tip: &mut Option<(RectF, String)>| {
        // 为连续的模式切换按钮（如画笔/荧光笔、马赛克/模糊、文本模式等）绘制 Apple Segmented Control 内凹轨道
        let mut seg_start: Option<usize> = None;
        for i in 0..=buttons.len() {
            let is_seg = i < buttons.len()
                && buttons[i].is_secondary
                && matches!(
                    buttons[i].command,
                    ToolbarCommand::SelectTool(_) | ToolbarCommand::SelectTextMarkupMode(_)
                );
            if is_seg {
                if seg_start.is_none() {
                    seg_start = Some(i);
                }
            } else if let Some(s) = seg_start.take()
                && i - s >= 2
            {
                let first = to_local(buttons[s].rect);
                let last = to_local(buttons[i - 1].rect);
                let track = RectF::new(
                    first.left.min(last.left) - 2.0 * scale,
                    first.top.min(last.top) - 1.5 * scale,
                    first.right.max(last.right) + 2.0 * scale,
                    first.bottom.max(last.bottom) + 1.5 * scale,
                );
                draw_segmented_track_d2d(rt, track, 7.8 * scale, scale, palette.is_dark);
            }
        }

        for (idx, btn) in buttons.iter().enumerate() {
            let local_rc = to_local(btn.rect);
            if btn.separator_before && idx > 0 {
                let sep_x = if OverlayI18n::global().is_rtl() {
                    local_rc.right + 4.0 * scale
                } else {
                    local_rc.left - 4.0 * scale
                };
                draw_separator(
                    rt,
                    sep_x,
                    local_rc.top + 5.5 * scale,
                    local_rc.bottom - 5.5 * scale,
                    1.0,
                    palette.is_dark,
                );
            }

            let is_hovered = !btn.is_disabled && btn.rect.contains_point(cursor_pt);
            if is_hovered && !btn.tooltip.is_empty() {
                *hovered_tip = Some((local_rc, btn.tooltip.clone()));
            }

            if btn.icon.is_none()
                && let Some(swatch) = btn.swatch_color
            {
                draw_preset_color_swatch(
                    rt,
                    local_rc,
                    swatch.to_color_f(),
                    scale * 0.88,
                    is_hovered || btn.is_active,
                    None,
                );
                continue;
            }
            if btn.is_palette_indicator {
                draw_custom_color_indicator(
                    rt,
                    local_rc,
                    prefs.current_color.to_color_f(),
                    scale * 0.92,
                    palette.is_dark,
                    prefs.has_custom_color,
                );
                continue;
            }

            let in_secondary_seg = btn.is_secondary
                && matches!(
                    btn.command,
                    ToolbarCommand::SelectTool(_) | ToolbarCommand::SelectTextMarkupMode(_)
                );
            if in_secondary_seg && btn.is_active {
                draw_segmented_active_card_d2d(rt, local_rc, 6.5 * scale, scale, palette.is_dark);
            } else {
                draw_button_pill(
                    rt,
                    local_rc,
                    7.5 * scale,
                    &ButtonPillState {
                        is_hovered,
                        is_active: btn.is_active,
                        is_danger: btn.is_danger,
                        is_confirm: btn.is_confirm,
                        alpha: if btn.is_disabled { 0.35 } else { 1.0 },
                    },
                    palette,
                );
            }

            let fg = if btn.is_disabled {
                palette.muted_text.with_alpha(0.42)
            } else if btn.is_confirm {
                palette.on_accent
            } else if btn.is_danger && is_hovered {
                palette.danger_text
            } else if btn.is_active {
                palette.accent_text
            } else if is_hovered {
                palette.icon_hover
            } else {
                palette.icon_default
            };

            let has_chevron = button_has_dropdown_indicator(&btn.command);
            if let Some(icon) = btn.icon {
                let icon_rc = compute_toolbar_icon_target_rect(
                    local_rc,
                    !btn.label.is_empty(),
                    has_chevron,
                    scale,
                );
                render_vector_icon_d2d(gfx, rt, icon, icon_rc, fg, None);
                if let Some(swatch) = btn.swatch_color {
                    let bar_rc = RectF::from_xywh(
                        local_rc.left + 7.0 * scale,
                        local_rc.bottom - 5.2 * scale,
                        (local_rc.width() - 14.0 * scale).max(6.0 * scale),
                        2.8 * scale,
                    );
                    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(swatch.to_color_f()), None) } {
                        unsafe {
                            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar_rc), 1.4 * scale), &br);
                        }
                    }
                }
            }
            if !btn.label.is_empty() {
                let right_pad = if has_chevron { 11.0 * scale } else { 4.5 * scale };
                let text_rc = if btn.icon.is_some() {
                    RectF::new(
                        local_rc.left + 22.0 * scale,
                        local_rc.top,
                        local_rc.right - right_pad,
                        local_rc.bottom,
                    )
                } else {
                    RectF::new(
                        local_rc.left + 4.0 * scale,
                        local_rc.top,
                        local_rc.right - right_pad,
                        local_rc.bottom,
                    )
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &btn.label,
                    text_rc,
                    fg,
                    11.8,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ellipsis: true,
                        ..Default::default()
                    },
                );
            }
            if has_chevron {
                let chev_col = if is_hovered || btn.is_active {
                    fg
                } else {
                    palette.muted_text
                };
                draw_dropdown_chevron_d2d(
                    gfx,
                    rt,
                    local_rc.right - 6.0 * scale,
                    (local_rc.top + local_rc.bottom) * 0.5 + 1.0 * scale,
                    scale,
                    chev_col,
                );
            }
        }
    };

    draw_buttons(&layout.primary_buttons, &mut hovered_tip);

    if layout.secondary_rect.is_valid() && !layout.secondary_buttons.is_empty() {
        let sec_local = to_local(layout.secondary_rect);
        draw_glass_panel(
            rt,
            sec_local,
            12.0 * scale,
            &gp_style,
            palette,
            backdrop,
            caps.transparency_enabled,
        );
        draw_buttons(&layout.secondary_buttons, &mut hovered_tip);
    }

    // 高定悬停气泡 Tooltip（1px 细高光边框 + 柔和底影 + 顶部不越界）
    if let Some((btn_rc, tip)) = hovered_tip {
        let tip_w = ((tip.chars().count() as f32) * 11.8 + 22.0).clamp(56.0, 240.0) * scale;
        let tip_h = 26.0 * scale;
        let tip_x = (btn_rc.left + btn_rc.right - tip_w) * 0.5;
        let tip_y = if btn_rc.top - tip_h - 9.0 * scale >= 6.0 * scale {
            btn_rc.top - tip_h - 9.0 * scale
        } else {
            btn_rc.bottom + 9.0 * scale
        };
        let tip_rc = RectF::from_xywh(tip_x.max(6.0 * scale), tip_y, tip_w, tip_h);
        if let Ok(sh) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.24)), None)
        } {
            let sh_rc = RectF::new(
                tip_rc.left - 1.0 * scale,
                tip_rc.top + 1.5 * scale,
                tip_rc.right + 1.0 * scale,
                tip_rc.bottom + 2.5 * scale,
            );
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), 7.5 * scale), &sh);
            }
        }
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SHORTCUT_PANEL_BG), None)
        } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(tip_rc), 7.0 * scale), &bg);
            }
            if let Ok(rim) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.16)), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f_to_d2d(tip_rc), 7.0 * scale),
                        &rim,
                        0.9 * scale,
                        None,
                    );
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &tip,
                tip_rc,
                ColorF::WHITE,
                11.8,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    wrap: false,
                    ellipsis: true,
                    ..Default::default()
                },
            );
        }
    }
}

/// 命中测试工具栏按钮索引（返回按钮的 `ToolbarCommand`）。
pub fn hit_test_toolbar_button(
    layout: &CaptureToolbarLayoutResult,
    pt_screen: (i32, i32),
) -> Option<(usize, ToolbarButtonItem)> {
    let p = PointF::new(pt_screen.0 as f32, pt_screen.1 as f32);
    for (idx, btn) in layout.primary_buttons.iter().enumerate() {
        if !btn.is_disabled && btn.rect.contains_point(p) {
            return Some((idx, btn.clone()));
        }
    }
    for (idx, btn) in layout.secondary_buttons.iter().enumerate() {
        if !btn.is_disabled && btn.rect.contains_point(p) {
            return Some((idx, btn.clone()));
        }
    }
    None
}
