//! 双行微晶工具栏 + 选区侧边 4 颗圆钮 D2D 渲染与命中测试 (`toolbar_render.rs`)。
//!
//! 1:1 对照 `main:CaptureRendererToolbar.cpp`：
//! - 渲染主工具栏、2x3 握把、二级属性栏与选区外侧 4 颗自适应悬浮圆钮（自定义弹窗展开时自动暂隐防重叠）；
//! - 渲染 Figma/Keynote 独立属性色卡（带当前颜色底部色条 + 关闭态斜杠指示 + 下拉小三角）；
//! - 渲染 Apple Segmented Control 内凹轨道分组、按压下沉反馈与悬停微晶 Tooltip（分离快捷键键帽）。

use t3k_capture_markup::MarkupPreferences;
use t3k_graphics::vector_icons::{draw_custom_color_indicator, draw_preset_color_swatch};
use t3k_graphics::{
    ButtonPillState, CaptureHudPalette, ColorF, FloatingOverlayStyle, GlassBackdropContext,
    GlassPanelStyle, PointF, RectF, SurfaceMaterial, ThemePalette, VectorIconId, draw_button_pill,
    draw_glass_panel, draw_separator,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::live_window::popover_widgets::{
    draw_beauty_bg_swatch_d2d, draw_color_swatch_bar_d2d, draw_dropdown_chevron_d2d,
    draw_line_cap_preview_d2d, draw_segmented_active_card_d2d, draw_segmented_track_d2d,
    render_vector_icon_with_accent_d2d,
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
            | ToolbarCommand::OpenSubmenu(_)
            | ToolbarCommand::OpenSlider(_)
            | ToolbarCommand::ToggleAspectRatioPopup
    )
}

/// 计算送入 `render_vector_icon_d2d` 的完整未预缩按钮/槽位矩形。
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
        let shift_x = if has_chevron { -2.4 * safe_scale } else { 0.0 };
        let cx = (local_rc.left + local_rc.right) * 0.5 + shift_x;
        let cy = (local_rc.top + local_rc.bottom) * 0.5;
        RectF::from_xywh(cx - side * 0.5, cy - side * 0.5, side, side)
    } else {
        let side = (local_rc.height() * 0.90)
            .min(29.0 * safe_scale)
            .max(26.0 * safe_scale);
        let icx = local_rc.left + 13.5 * safe_scale;
        let cy = (local_rc.top + local_rc.bottom) * 0.5;
        RectF::from_xywh(icx - side * 0.5, cy - side * 0.5, side, side)
    }
}

/// 向后兼容入口（供 `visual_snapshot.rs` 等直接调用）。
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
    draw_dual_toolbar_ex_d2d(
        gfx,
        rt,
        origin_offset,
        layout,
        cursor_screen,
        palette,
        floating_style,
        material,
        backdrop,
        caps,
        prefs,
        None,
        false,
        false,
    );
}

/// 完整双行工具栏 + 侧边 4 颗圆钮 + 按压态 + 防重叠 Tooltip 渲染器。
#[allow(clippy::too_many_arguments)]
pub fn draw_dual_toolbar_ex_d2d(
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
    pressed_command: Option<ToolbarCommand>,
    suppress_side_bar: bool,
    suppress_tooltip: bool,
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

    let mut hovered_tip: Option<(RectF, String, bool)> = None;
    if grip_hover && !suppress_tooltip {
        let i18n = OverlayI18n::global();
        hovered_tip = Some((
            grip_local,
            i18n.tr(
                "拖拽移动工具栏 · 双击恢复自动跟随 · 中键恢复全部按钮",
                "Drag to move · Double-click to reset · Middle-click to restore all",
            ),
            false,
        ));
    }

    let draw_buttons =
        |buttons: &[ToolbarButtonItem],
         is_side_vertical: bool,
         hovered_tip: &mut Option<(RectF, String, bool)>| {
            // 为连续 `in_segmented_group == true` 的按钮绘制 Apple Segmented Control 内凹轨道
            let mut seg_start: Option<usize> = None;
            for i in 0..=buttons.len() {
                let is_seg = i < buttons.len()
                    && buttons[i].in_segmented_group
                    && (i == 0 || !buttons[i].separator_before || seg_start.is_none());
                if i < buttons.len() && buttons[i].in_segmented_group && buttons[i].separator_before
                {
                    if let Some(s) = seg_start.take()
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
                    seg_start = Some(i);
                    continue;
                }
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
                let mut local_rc = to_local(btn.rect);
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
                let is_pressed = !btn.is_disabled
                    && pressed_command.is_some_and(|pc| pc == btn.command)
                    && is_hovered;
                if is_pressed {
                    // 按压微下沉 1px 物理触感反馈
                    local_rc.top += 1.0 * scale;
                    local_rc.bottom += 1.0 * scale;
                }
                if is_hovered && !suppress_tooltip && !btn.tooltip.is_empty() {
                    *hovered_tip = Some((local_rc, btn.tooltip.clone(), is_side_vertical));
                }

                if btn.icon.is_none() && btn.label.is_empty() && btn.is_palette_indicator {
                    let ind_col = btn.swatch_color.unwrap_or(prefs.current_color).to_color_f();
                    draw_custom_color_indicator(
                        rt,
                        local_rc,
                        ind_col,
                        scale * 0.92,
                        palette.is_dark,
                        prefs.has_custom_color || btn.is_active,
                    );
                    continue;
                }
                if btn.icon.is_none()
                    && btn.label.is_empty()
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

                if btn.in_segmented_group && btn.is_active {
                    draw_segmented_active_card_d2d(
                        rt,
                        local_rc,
                        6.5 * scale,
                        scale,
                        palette.is_dark,
                    );
                } else {
                    draw_button_pill(
                        rt,
                        local_rc,
                        7.5 * scale,
                        &ButtonPillState {
                            is_hovered: is_hovered || is_pressed,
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

                let has_chevron =
                    button_has_dropdown_indicator(&btn.command) && btn.custom_id != "rec_mic_src";
                let mut drew_beauty_bg_orb = false;
                if btn.custom_id == "sec_beauty_bg"
                    && let Ok(g) = crate::capture::capture_overlay::CaptureOverlayMultiMonitor::global().try_lock()
                {
                    let orb_r = 6.2 * scale;
                    draw_beauty_bg_swatch_d2d(
                        rt,
                        local_rc.left + 12.5 * scale,
                        (local_rc.top + local_rc.bottom) * 0.5,
                        orb_r,
                        g.beauty_shell.bg_type,
                        palette.is_dark,
                    );
                    drew_beauty_bg_orb = true;
                } else if matches!(
                    btn.command,
                    ToolbarCommand::OpenSubmenu(
                        t3k_capture_markup::SubmenuKind::StartCapStyle
                            | t3k_capture_markup::SubmenuKind::EndCapStyle
                    )
                ) {
                    let is_start = matches!(
                        btn.command,
                        ToolbarCommand::OpenSubmenu(t3k_capture_markup::SubmenuKind::StartCapStyle)
                    );
                    let cap = if is_start {
                        prefs.current_start_cap
                    } else {
                        prefs.current_end_cap
                    };
                    let cap_rc = RectF::new(
                        local_rc.left + 3.0 * scale,
                        local_rc.top + 2.0 * scale,
                        local_rc.right - if has_chevron { 10.5 } else { 3.0 } * scale,
                        local_rc.bottom - 2.0 * scale,
                    );
                    draw_line_cap_preview_d2d(gfx, rt, cap_rc, cap, is_start, scale, fg);
                } else if let Some(icon) = btn.icon {
                    let mut icon_rc = compute_toolbar_icon_target_rect(
                        local_rc,
                        !btn.label.is_empty(),
                        has_chevron,
                        scale,
                    );
                    if btn.swatch_color.is_some() {
                        // 属性色卡图标略上移 1.5px，为底部颜色条留出清爽呼吸空间
                        icon_rc.top -= 1.6 * scale;
                        icon_rc.bottom -= 1.6 * scale;
                    }
                    let uses_accent_layer = matches!(
                        icon,
                        VectorIconId::TextMarkupHighlight
                            | VectorIconId::TextMarkupWavy
                            | VectorIconId::TextMarkupUnderline
                            | VectorIconId::TextReplaceEdit
                            | VectorIconId::PropPalette
                    );
                    if uses_accent_layer {
                        let dec_col = if icon == VectorIconId::TextReplaceEdit {
                            palette.accent
                        } else {
                            prefs.current_color.to_color_f()
                        };
                        render_vector_icon_with_accent_d2d(gfx, rt, icon, icon_rc, fg, dec_col, None);
                    } else {
                        render_vector_icon_d2d(gfx, rt, icon, icon_rc, fg, None);
                    }
                    if let Some(swatch) = btn.swatch_color {
                        let bar_w = (local_rc.width() - if has_chevron { 16.0 } else { 12.0 } * scale)
                            .max(8.0 * scale);
                        let bar_x = local_rc.left + 5.5 * scale;
                        let bar_rc = RectF::from_xywh(
                            bar_x,
                            local_rc.bottom - 5.2 * scale,
                            bar_w,
                            3.0 * scale,
                        );
                        let auto_dual = btn.custom_id == "sec_text_outline_card"
                            && prefs.current_text_outline_color.a == 0
                            && !btn.swatch_disabled;
                        draw_color_swatch_bar_d2d(
                            rt,
                            bar_rc,
                            swatch,
                            btn.swatch_disabled,
                            auto_dual,
                            scale,
                            palette,
                        );
                    }
                }
                if !btn.label.is_empty() {
                    let right_pad = if has_chevron { 11.5 * scale } else { 4.0 * scale };
                    let text_rc = if btn.icon.is_some() || drew_beauty_bg_orb {
                        RectF::new(
                            local_rc.left + 22.0 * scale,
                            local_rc.top,
                            local_rc.right - right_pad,
                            local_rc.bottom,
                        )
                    } else {
                        RectF::new(
                            local_rc.left + 3.5 * scale,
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

    draw_buttons(&layout.primary_buttons, false, &mut hovered_tip);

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
        draw_buttons(&layout.secondary_buttons, false, &mut hovered_tip);
    }

    // 选区外侧 4 颗自适应悬浮圆钮（自定义器/弹窗展开时优雅暂隐防叠压）
    if !suppress_side_bar && layout.side_bar_rect.is_valid() && !layout.side_buttons.is_empty() {
        let side_local = to_local(layout.side_bar_rect);
        draw_glass_panel(
            rt,
            side_local,
            11.0 * scale,
            &gp_style,
            palette,
            backdrop,
            caps.transparency_enabled,
        );
        draw_buttons(
            &layout.side_buttons,
            !layout.side_bar_horizontal,
            &mut hovered_tip,
        );
    }

    // 悬停微晶 Tooltip 气泡（分离快捷键键帽 + 跨栏防遮挡）
    if let Some((btn_rc, tip, is_side_vertical)) = hovered_tip {
        draw_toolbar_tooltip_d2d(
            gfx,
            rt,
            btn_rc,
            &tip,
            is_side_vertical,
            to_local(layout.primary_rect),
            to_local(layout.secondary_rect),
            scale,
            palette,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_toolbar_tooltip_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    btn_rc: RectF,
    tip: &str,
    is_side_vertical: bool,
    primary_local: RectF,
    secondary_local: RectF,
    scale: f32,
    palette: &ThemePalette,
) {
    // 若末尾包含 (Ctrl+Z) / (1) 等快捷键标记，拆出独立键帽胶囊
    let (label_part, kbd_part) = if let Some(open) = tip.rfind('(')
        && tip.ends_with(')')
        && open > 0
    {
        let cand = &tip[open + 1..tip.len() - 1];
        if !cand.is_empty() && cand.len() <= 16 && cand.is_ascii() {
            (tip[..open].trim_end(), Some(cand))
        } else {
            (tip, None)
        }
    } else {
        (tip, None)
    };

    let label_w = label_part
        .chars()
        .map(|c| if c.is_ascii() { 7.2 } else { 12.2 })
        .sum::<f32>()
        .max(24.0)
        * scale;
    let kbd_w = kbd_part
        .map(|k| (k.len() as f32 * 7.2 + 12.0) * scale)
        .unwrap_or(0.0);
    let pad_x = 10.0 * scale;
    let kbd_gap = if kbd_part.is_some() { 7.0 * scale } else { 0.0 };
    let tip_w = (pad_x * 2.0 + label_w + kbd_gap + kbd_w).clamp(52.0 * scale, 340.0 * scale);
    let tip_h = 26.0 * scale;

    let (tip_x, tip_y) = if is_side_vertical {
        let tx = btn_rc.right + 10.0 * scale;
        let ty = (btn_rc.top + btn_rc.bottom - tip_h) * 0.5;
        (tx, ty.max(6.0 * scale))
    } else {
        let combined_top = if secondary_local.is_valid() {
            primary_local.top.min(secondary_local.top)
        } else {
            primary_local.top
        };
        let combined_bottom = if secondary_local.is_valid() {
            primary_local.bottom.max(secondary_local.bottom)
        } else {
            primary_local.bottom
        };
        let tx = ((btn_rc.left + btn_rc.right - tip_w) * 0.5).max(6.0 * scale);
        let up_y = combined_top - tip_h - 8.0 * scale;
        let down_y = combined_bottom + 8.0 * scale;
        let ty = if up_y >= 6.0 * scale { up_y } else { down_y };
        (tx, ty)
    };

    let tip_rc = RectF::from_xywh(tip_x, tip_y, tip_w, tip_h);
    if let Ok(sh) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.22)), None)
    } {
        let sh_rc = RectF::new(
            tip_rc.left - 1.0 * scale,
            tip_rc.top + 1.5 * scale,
            tip_rc.right + 1.0 * scale,
            tip_rc.bottom + 2.5 * scale,
        );
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), 8.0 * scale), &sh);
        }
    }
    let bg_col = if palette.is_dark {
        CaptureHudPalette::SHORTCUT_PANEL_BG
    } else {
        ColorF::rgba(0.985, 0.988, 0.996, 0.96)
    };
    let fg_col = if palette.is_dark {
        ColorF::WHITE
    } else {
        palette.primary_text
    };
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(tip_rc), 7.5 * scale), &bg);
        }
        if let Ok(rim) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(if palette.is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.16)
                } else {
                    ColorF::rgba(0.06, 0.09, 0.16, 0.12)
                }),
                None,
            )
        } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(tip_rc), 7.5 * scale),
                    &rim,
                    0.9 * scale,
                    None,
                );
            }
        }
        let lbl_rc = RectF::new(
            tip_rc.left + pad_x,
            tip_rc.top,
            tip_rc.left + pad_x + label_w + 4.0 * scale,
            tip_rc.bottom,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            label_part,
            lbl_rc,
            fg_col,
            11.8,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
        if let Some(kbd) = kbd_part {
            let kh = 18.0 * scale;
            let krc = RectF::from_xywh(
                tip_rc.right - pad_x - kbd_w,
                tip_rc.top + (tip_h - kh) * 0.5,
                kbd_w,
                kh,
            );
            if let Ok(kbg) = unsafe {
                rt.CreateSolidColorBrush(
                    &color_to_d2d(if palette.is_dark {
                        ColorF::from_hex(0x373B46, 1.0)
                    } else {
                        ColorF::WHITE
                    }),
                    None,
                )
            } {
                unsafe {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(krc), 4.5 * scale), &kbg);
                }
            }
            if let Ok(krim) = unsafe {
                rt.CreateSolidColorBrush(
                    &color_to_d2d(if palette.is_dark {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.18)
                    } else {
                        ColorF::rgba(0.06, 0.09, 0.16, 0.14)
                    }),
                    None,
                )
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f_to_d2d(krc), 4.5 * scale),
                        &krim,
                        0.85 * scale,
                        None,
                    );
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                kbd,
                krc,
                fg_col,
                11.8,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    wrap: false,
                    ellipsis: false,
                    ..Default::default()
                },
            );
        }
    }
}

/// 命中测试工具栏按钮（覆盖主栏 + 二级属性栏 + 选区侧边 4 颗圆钮）。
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
    for (idx, btn) in layout.side_buttons.iter().enumerate() {
        if !btn.is_disabled && btn.rect.contains_point(p) {
            return Some((idx, btn.clone()));
        }
    }
    None
}

/// 判断点是否落在主栏、副栏、握把或侧边栏玻璃面板外框内（含 1px 抗锯齿外沿容差，彻底阻断按钮缝隙透穿清空选区）。
#[inline]
pub fn is_point_on_any_toolbar_chrome(
    layout: &CaptureToolbarLayoutResult,
    pt_screen: (i32, i32),
) -> bool {
    let p = PointF::new(pt_screen.0 as f32, pt_screen.1 as f32);
    (layout.primary_rect.is_valid() && layout.primary_rect.expand(1.0, 1.0).contains_point(p))
        || (layout.secondary_rect.is_valid()
            && layout.secondary_rect.expand(1.0, 1.0).contains_point(p))
        || (layout.side_bar_rect.is_valid()
            && layout.side_bar_rect.expand(1.0, 1.0).contains_point(p))
        || (layout.grip_rect.is_valid() && layout.grip_rect.expand(1.0, 1.0).contains_point(p))
}
