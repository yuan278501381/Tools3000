//! 双行微晶工具栏 + 选区侧边 4 颗圆钮 D2D 渲染与命中测试 (`toolbar_render.rs`)。
//!
//! 1:1 对照 `main:CaptureRendererToolbar.cpp`：
//! - 渲染主工具栏、2x3 握把、二级属性栏与选区外侧 4 颗自适应悬浮圆钮（自定义弹窗展开时自动暂隐防重叠）；
//! - 渲染 Figma/Keynote 独立属性色卡（带当前颜色底部色条 + 关闭态斜杠指示 + 下拉小三角）；
//! - 渲染 Apple Segmented Control 内凹轨道分组、按压下沉反馈与悬停微晶 Tooltip（分离快捷键键帽）。

use std::cell::RefCell;

use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, LineStyle, MarkupPreferences, SubmenuKind,
};
use t3k_graphics::seasonal::{
    SeasonalDate, SeasonalResolveInput, SeasonalTheme, SeasonalToolbarDecorator,
    resolve_seasonal_theme_with_capabilities,
};
use t3k_graphics::{
    ButtonPillState, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle,
    MonitorWorkArea, PointF, RectF, RectI, SizeF, SurfaceMaterial, ThemePalette, VectorIconId,
    draw_button_pill, draw_glass_panel, draw_separator,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    ID2D1Layer, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::binding_popup::live_shortcut_override_label;
use crate::capture::live_window::drag_sprite::compute_toolbar_fade_bounds_local;
use crate::capture::live_window::hover_menu::resolve_non_overlapping_tooltip_rect;
use crate::capture::live_window::popover_dropdown::layout_submenu_popup;
use crate::capture::live_window::popover_style::{
    draw_active_button_chrome_d2d, draw_high_contrast_custom_palette_d2d,
    draw_high_contrast_swatch_d2d, layout_style_popover,
};
use crate::capture::live_window::popover_types::PopoverHitAction;
use crate::capture::live_window::popover_widgets::{
    draw_beauty_bg_swatch_d2d, draw_beauty_style_preview_d2d, draw_color_swatch_bar_d2d,
    draw_dropdown_chevron_d2d, draw_line_cap_preview_d2d, draw_segmented_active_card_themed_d2d,
    draw_segmented_track_themed_d2d, render_vector_icon_with_accent_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    AltInlineDragState, CaptureToolbarLayoutResult, ToolbarButtonItem, ToolbarCommand,
    calculate_tooltip_rect,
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

/// 完整双行工具栏 + 侧边 4 颗圆钮 + 按压态 + 季节装饰 + 防重叠 Tooltip 渲染器（兼容旧签名）。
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
    draw_dual_toolbar_full_d2d(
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
        pressed_command,
        suppress_side_bar,
        suppress_side_bar, // 自定义器/弹层互斥展开时同步暂隐二级副栏（[3.16]）
        suppress_tooltip,
        1.0,
        RectF::default(),
        None,
    );
}

thread_local! {
    /// 复用工具栏碰撞淡出 `ID2D1Layer`（绑定当前 RenderTarget 指针，会话关闭立即释放，杜绝每帧新建/销毁层）。
    static CACHED_TOOLBAR_FADE_LAYER: RefCell<Option<(usize, ID2D1Layer)>> = const { RefCell::new(None) };
}

/// 冷路径释放工具栏缓存的 D2D `ID2D1Layer`（覆盖层关闭或销毁时调用）。
pub fn clear_toolbar_render_cache() {
    CACHED_TOOLBAR_FADE_LAYER.with(|c| *c.borrow_mut() = None);
}

fn acquire_cached_toolbar_fade_layer(rt: &ID2D1RenderTarget) -> Option<ID2D1Layer> {
    let rt_ptr = rt.as_raw() as usize;
    CACHED_TOOLBAR_FADE_LAYER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some((cached_ptr, ref layer)) = *slot
            && cached_ptr == rt_ptr
        {
            return Some(layer.clone());
        }
        let layer = unsafe { rt.CreateLayer(None) }.ok()?;
        *slot = Some((rt_ptr, layer.clone()));
        Some(layer)
    })
}

/// 完整扩展版双行工具栏渲染器（兼容旧调用签名，默认 `fast_interactive_mode = false`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_dual_toolbar_full_d2d(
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
    suppress_secondary_bar: bool,
    suppress_tooltip: bool,
    toolbar_alpha: f32,
    selection_local: RectF,
    alt_inline_drag: Option<&AltInlineDragState>,
) {
    draw_dual_toolbar_full_ex_d2d(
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
        pressed_command,
        suppress_side_bar,
        suppress_secondary_bar,
        suppress_tooltip,
        toolbar_alpha,
        selection_local,
        alt_inline_drag,
        false,
    );
}

/// 高性能扩展版双行工具栏渲染器：
/// - 淡出层严格按工具栏局部外扩阴影矩形裁剪并复用 `ID2D1Layer`（淘汰每帧 30~50MB 全屏 `CreateLayer`）；
/// - `fast_interactive_mode == true` 时在拖拽工具栏期间跳过 7 层投影与实时折射重算，锁定 144Hz 跟手。
#[allow(clippy::too_many_arguments)]
pub fn draw_dual_toolbar_full_ex_d2d(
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
    suppress_secondary_bar: bool,
    suppress_tooltip: bool,
    toolbar_alpha: f32,
    selection_local: RectF,
    alt_inline_drag: Option<&AltInlineDragState>,
    fast_interactive_mode: bool,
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

    let primary_local = to_local(layout.primary_rect);
    let secondary_local = if !suppress_secondary_bar {
        to_local(layout.secondary_rect)
    } else {
        RectF::default()
    };
    let side_local = if !suppress_side_bar {
        to_local(layout.side_bar_rect)
    } else {
        RectF::default()
    };

    let alpha_clamped = toolbar_alpha.clamp(0.05, 1.0);
    let mut fade_layer_params: Option<D2D1_LAYER_PARAMETERS> = None;
    if alpha_clamped < 0.99 {
        let rt_sz = unsafe { rt.GetSize() };
        if let Some(fade_bounds) = compute_toolbar_fade_bounds_local(
            primary_local,
            secondary_local,
            side_local,
            scale,
            rt_sz.width,
            rt_sz.height,
        ) && let Some(layer) = acquire_cached_toolbar_fade_layer(rt)
        {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect_f_to_d2d(fade_bounds),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: alpha_clamped,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            unsafe {
                rt.PushLayer(&params, &layer);
            }
            fade_layer_params = Some(params);
        }
    }

    let eff_backdrop = if fast_interactive_mode { None } else { backdrop };
    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: scale,
        fast_interactive_mode: caps.is_software_adapter || fast_interactive_mode,
        overlay_style: floating_style,
        material,
    };

    draw_glass_panel(
        rt,
        primary_local,
        12.5 * scale,
        &gp_style,
        palette,
        eff_backdrop,
        caps.transparency_enabled,
    );

    // 1:1 接入 SeasonalToolbarDecorator（自动按系统日历/语言与无障碍开关决策，0 硬编码调试态）
    let seasonal_theme = resolve_current_seasonal_theme(caps);
    if seasonal_theme != SeasonalTheme::None {
        let rt_sz = unsafe { rt.GetSize() };
        SeasonalToolbarDecorator::draw_primary_toolbar_accent(
            rt,
            &gfx.d2d_factory,
            seasonal_theme,
            primary_local,
            selection_local,
            SizeF::new(rt_sz.width.max(1.0), rt_sz.height.max(1.0)),
            palette.is_dark,
            scale,
            12.5 * scale,
            caps,
        );
    }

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

    let mut hovered_tip: Option<(RectF, String, bool, Option<&'static str>)> = None;
    if grip_hover && !suppress_tooltip {
        let i18n = OverlayI18n::global();
        hovered_tip = Some((
            grip_local,
            i18n.tr(
                "拖拽移动工具栏 · 双击恢复自动跟随",
                "Drag to move toolbar · Double-click to reset",
            ),
            false,
            None,
        ));
    }

    let draw_buttons =
        |buttons: &[ToolbarButtonItem],
         is_side_vertical: bool,
         hovered_tip: &mut Option<(RectF, String, bool, Option<&'static str>)>| {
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
                        draw_segmented_track_themed_d2d(rt, track, 7.8 * scale, scale, palette);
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
                    draw_segmented_track_themed_d2d(rt, track, 7.8 * scale, scale, palette);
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
                    *hovered_tip = Some((
                        local_rc,
                        btn.tooltip.clone(),
                        is_side_vertical,
                        Some(btn.custom_id),
                    ));
                }

                if btn.icon.is_none() && btn.label.is_empty() && btn.is_palette_indicator {
                    let ind_col = btn.swatch_color.unwrap_or(prefs.current_color).to_color_f();
                    draw_high_contrast_custom_palette_d2d(
                        gfx,
                        rt,
                        local_rc,
                        ind_col,
                        scale,
                        btn.is_active,
                        is_hovered,
                        false,
                        palette,
                    );
                    continue;
                }
                if btn.icon.is_none()
                    && btn.label.is_empty()
                    && let Some(swatch) = btn.swatch_color
                {
                    draw_high_contrast_swatch_d2d(
                        gfx,
                        rt,
                        local_rc,
                        swatch.to_color_f(),
                        scale,
                        btn.is_active,
                        is_hovered,
                        false,
                        palette,
                    );
                    continue;
                }

                if btn.in_segmented_group && btn.is_active {
                    draw_segmented_active_card_themed_d2d(
                        rt,
                        local_rc,
                        6.5 * scale,
                        scale,
                        palette,
                    );
                } else if btn.is_active && !btn.is_confirm && !btn.is_danger && !btn.is_disabled {
                    draw_active_button_chrome_d2d(
                        rt,
                        local_rc,
                        7.5 * scale,
                        scale,
                        is_hovered || is_pressed,
                        btn.swatch_color.is_some(),
                        palette,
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
                    if palette.is_high_contrast {
                        palette.muted_text
                    } else {
                        palette.muted_text.scale_alpha(0.42)
                    }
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
                } else if btn.custom_id == "sec_beauty_style"
                    && let Ok(g) = crate::capture::capture_overlay::CaptureOverlayMultiMonitor::global().try_lock()
                {
                    // 1:1 补齐美化外壳二级栏 4 枚动态微缩图（画布/macOS/极简/撕裂）
                    let thumb_rc = RectF::from_xywh(
                        local_rc.left + 5.5 * scale,
                        local_rc.top + 5.0 * scale,
                        16.5 * scale,
                        (local_rc.height() - 10.0 * scale).max(12.0 * scale),
                    );
                    draw_beauty_style_preview_d2d(rt, thumb_rc, g.beauty_shell.style, scale, fg);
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
                            | VectorIconId::ToolHighlight
                            | VectorIconId::PropTextBackground
                            | VectorIconId::ActionStudioClapper
                    );
                    if uses_accent_layer {
                        let dec_col = match icon {
                            VectorIconId::TextReplaceEdit | VectorIconId::ActionStudioClapper => {
                                palette.accent
                            }
                            VectorIconId::PropTextBackground => {
                                btn.swatch_color
                                    .unwrap_or(prefs.current_text_box_fill_color)
                                    .to_color_f()
                            }
                            _ => prefs.current_color.to_color_f(),
                        };
                        render_vector_icon_with_accent_d2d(gfx, rt, icon, icon_rc, fg, dec_col, None);
                    } else {
                        render_vector_icon_d2d(gfx, rt, icon, icon_rc, fg, None);
                    }
                    // 窄屏溢出折叠或发现圆点：在「更多工具 (...)」右上角呈现强调微晶指示点（[3.16]）
                    if btn.custom_id == "customizer" && layout.overflow_count > 0
                        && let Ok(dot_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                    {
                        let r = 2.6 * scale;
                        unsafe {
                            rt.FillEllipse(
                                &t3k_graphics::d2d_ellipse(
                                    PointF::new(local_rc.right - 5.5 * scale, local_rc.top + 5.5 * scale),
                                    r,
                                    r,
                                ),
                                &dot_br,
                            );
                        }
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
                    } else if btn.custom_id == "rec_mic_src" {
                        local_rc
                    } else {
                        RectF::new(
                            local_rc.left + 3.5 * scale,
                            local_rc.top,
                            local_rc.right - right_pad,
                            local_rc.bottom,
                        )
                    };
                    let btn_font_px = (12.5 * scale).max(11.8);
                    draw_themed_text_with_options_d2d(
                        gfx,
                        rt,
                        &btn.label,
                        text_rc,
                        fg,
                        btn_font_px,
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

    if !suppress_secondary_bar
        && layout.secondary_rect.is_valid()
        && !layout.secondary_buttons.is_empty()
    {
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

    // Alt 栏内直拖视觉反馈：3px 强调蓝插入线 / Y 轴拖出红色「松手隐藏」微浮卡（[3.14]）
    if let Some(drag) = alt_inline_drag
        && drag.moved_past_threshold(scale)
    {
        render_inline_toolbar_drag_feedback_d2d(
            gfx,
            rt,
            origin_offset,
            layout,
            drag,
            scale,
            palette,
            &gp_style,
            backdrop,
            caps.transparency_enabled,
        );
    }

    if let Some(mut params) = fade_layer_params {
        unsafe {
            rt.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    // 悬停微晶 Tooltip 气泡（仅供 visual_snapshot 等直接调用 draw_dual_toolbar_d2d 场景；
    // 主渲染管线在弹层之后调用 `draw_capture_overlay_tooltip_d2d` 并传 `suppress_tooltip = true`）
    if let Some((btn_rc, tip, is_side_vertical, custom_id)) = hovered_tip {
        let rt_sz = unsafe { rt.GetSize() };
        let surface_size = (rt_sz.width.max(1.0), rt_sz.height.max(1.0));
        let _ = draw_tooltip_bubble_d2d(
            gfx,
            rt,
            btn_rc,
            &tip,
            custom_id,
            is_side_vertical,
            false,
            &[],
            RectF::default(),
            to_local(layout.secondary_rect),
            to_local(layout.primary_rect),
            surface_size,
            None,
            scale,
            palette,
            &gp_style,
            backdrop,
            caps.transparency_enabled,
        );
    }
}

/// 解析当前系统日期与文化/无障碍开关对应的节日主题（受 `high_contrast` / `reduced_motion` 静默保护）。
fn resolve_current_seasonal_theme(caps: &RuntimeCapabilitiesSnapshot) -> SeasonalTheme {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st: SYSTEMTIME = unsafe { GetLocalTime() };
    let i18n = OverlayI18n::global();
    let lang = i18n.dwrite_locale();
    let region = if lang.contains("CN") || lang.contains("HK") || lang.contains("TW") {
        "CN"
    } else {
        "global"
    };
    let input = SeasonalResolveInput::new(
        SeasonalDate::new(st.wYear as i32, st.wMonth as i32, st.wDay as i32),
        lang,
        region,
    );
    resolve_seasonal_theme_with_capabilities(&input, caps)
}

/// 1:1 复刻 `main:CaptureToolbarCustomizer.cpp::renderInlineToolbarDragFeedback`：
/// Alt 栏内直拖时绘制强调蓝插入指示线，或 Y 轴拖出主栏 `+/-32*scale` 时绘制红色「松手隐藏」微浮卡。
#[allow(clippy::too_many_arguments)]
pub fn render_inline_toolbar_drag_feedback_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    layout: &CaptureToolbarLayoutResult,
    drag: &AltInlineDragState,
    scale: f32,
    palette: &ThemePalette,
    gp_style: &GlassPanelStyle,
    backdrop: Option<&GlassBackdropContext>,
    transparency_enabled: bool,
) {
    if !drag.moved_past_threshold(scale) {
        return;
    }
    let will_hide = drag.dragged_outside || drag.is_outside_hide_zone(layout.primary_rect, scale);
    if will_hide {
        let i18n = OverlayI18n::global();
        let badge_w = 96.0 * scale;
        let badge_h = 26.0 * scale;
        let cx = drag.cur_pt.0 as f32 + origin_offset.0;
        let cy = drag.cur_pt.1 as f32 + origin_offset.1;
        let rc = RectF::from_xywh(cx - badge_w * 0.5, cy - badge_h - 10.0 * scale, badge_w, badge_h);
        draw_glass_panel(rt, rc, 8.0 * scale, gp_style, palette, backdrop, transparency_enabled);
        if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.danger_soft_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(rc), 8.0 * scale), &bg);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &i18n.tr("松手隐藏", "Drop to hide"),
            rc,
            palette.danger_text,
            (12.0 * scale).max(11.8),
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ..Default::default()
            },
        );
    } else if let Some((_, drop_x)) = drag.compute_drop_indicator_x(&layout.primary_buttons)
        && let Ok(accent_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
    {
        let lx = drop_x + origin_offset.0;
        let top = layout.primary_rect.top + origin_offset.1 + 5.0 * scale;
        let bot = layout.primary_rect.bottom + origin_offset.1 - 5.0 * scale;
        let bar = RectF::new(lx - 1.5 * scale, top, lx + 1.5 * scale, bot);
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar), 1.5 * scale), &accent_br);
        }
    }
}

/// 1:1 复刻 `main:src/capture/CaptureRendererToolbar.cpp:886-922` 严苛快捷键键帽启发式识别。
///
/// 精准区分真正的键盘快捷键（`Ctrl+Z`、`Esc`、`Enter`、`Shift+B`、`[ / ]`）与中文/英文括号注释
/// （如 `(滚轮可调)`、`(自动运镜 / 倒计时 / 降噪)`、`(Keycast)`、`(Scroll to adjust)`）。
pub fn looks_like_shortcut_keycap(cand: &str) -> bool {
    if cand.is_empty() || cand.chars().count() > 22 {
        return false;
    }
    let mut space_count = 0usize;
    let mut has_alpha = false;
    let mut has_modifier_or_special = false;
    let mut has_multi_lower_word = false;
    let mut cur_lower_run = 0usize;

    for (i, ch) in cand.chars().enumerate() {
        // 拒绝任意非 ASCII 字符（涵盖中文字符及全角括号 `（`/`）`）
        if !ch.is_ascii() {
            return false;
        }
        if ch == ' ' {
            space_count += 1;
            cur_lower_run = 0;
            continue;
        }
        if matches!(ch, '+' | '/' | '[' | ']') {
            has_modifier_or_special = true;
            cur_lower_run = 0;
            continue;
        }
        if ch.is_ascii_lowercase() {
            has_alpha = true;
            cur_lower_run += 1;
            if cur_lower_run >= 5 && i > 0 {
                has_multi_lower_word = true;
            }
        } else if ch.is_ascii_uppercase() {
            has_alpha = true;
            cur_lower_run = 0;
        } else {
            cur_lower_run = 0;
        }
    }
    if space_count >= 3 {
        return false;
    }
    if has_multi_lower_word
        && !has_modifier_or_special
        && cand != "Enter"
        && cand != "Escape"
        && cand != "Space"
    {
        return false;
    }
    has_alpha || has_modifier_or_special
}

/// 已知主工具栏按钮 ID 对应的快捷键标签（对齐 `toolbar_layout.rs` 与 `main:bindings::label`）。
#[inline]
fn known_shortcut_label_for_button_id(id: &str) -> Option<&'static str> {
    match id {
        "rect" => Some("1"),
        "ellipse" => Some("2"),
        "line" => Some("3"),
        "arrow" => Some("4"),
        "pen" => Some("5"),
        "text" => Some("6"),
        "number" => Some("7"),
        "mosaic" => Some("8"),
        "magnifier" => Some("9"),
        "spotlight" => Some("0"),
        "undo" => Some("Ctrl+Z"),
        "redo" => Some("Ctrl+Y"),
        "ocr" => Some("O"),
        "translate" => Some("T"),
        "qrcode" => Some("Q"),
        "pin" => Some("P"),
        "scroll" => Some("L"),
        "beauty" => Some("B"),
        "copy" => Some("Ctrl+C"),
        "save" => Some("Ctrl+S"),
        "cancel" => Some("Esc"),
        "confirm" | "rec_start" => Some("Enter"),
        _ => None,
    }
}

/// 1:1 复刻 `main:CaptureRendererToolbar.cpp:930-946` 拆分 Tooltip 主说明文案与右侧快捷键键帽。
///
/// 包含 `save` 按钮专属文案与快捷键分离规则：
/// - 中文：`另存为 · 右键快速保存` + `[Ctrl+S]`；
/// - 英文：`Save As · Right-click to quick save` + `[Ctrl+S]`。
pub fn split_tooltip_label_and_keycap(
    tip: &str,
    custom_id: Option<&str>,
    is_zh: bool,
) -> (String, Option<String>) {
    if custom_id == Some("save") {
        let label = if is_zh {
            "另存为 · 右键快速保存"
        } else {
            "Save As · Right-click to quick save"
        };
        let kbd = live_shortcut_override_label("save")
            .or_else(|| known_shortcut_label_for_button_id("save").map(String::from));
        return (label.to_string(), kbd);
    }

    if let Some(open) = tip.rfind('(')
        && let Some(close) = tip.rfind(')')
        && close > open
        && close + 1 == tip.len()
    {
        let cand = &tip[open + 1..close];
        let matched = if let Some(id) = custom_id
            && let Some(expected) = known_shortcut_label_for_button_id(id)
        {
            cand == expected
        } else {
            looks_like_shortcut_keycap(cand)
        };
        if matched {
            let label = tip[..open].trim_end();
            let live_kbd = custom_id
                .and_then(live_shortcut_override_label)
                .unwrap_or_else(|| cand.to_string());
            return (label.to_string(), Some(live_kbd));
        }
    }

    if let Some(id) = custom_id
        && let Some(live_kbd) = live_shortcut_override_label(id)
    {
        return (tip.to_string(), Some(live_kbd));
    }

    (tip.to_string(), None)
}

/// 1:1 复刻 `main:CaptureToolbarLayout.cpp` 箭头样式（8 种）与线条样式（5 种）子菜单项操作指引文案。
pub fn submenu_action_tooltip(action: &PopoverHitAction, is_zh: bool) -> Option<&'static str> {
    match action {
        PopoverHitAction::DropdownLineStyle(ls) => Some(match ls {
            LineStyle::Dashed => {
                if is_zh {
                    "长虚线 · 端点自适应对齐，收尾不残缺"
                } else {
                    "Dashed · Phase-locked crisp ends"
                }
            }
            LineStyle::Dotted => {
                if is_zh {
                    "点虚线 · 等距圆点阵列，缩放不粘连"
                } else {
                    "Dotted · Even round dots at any size"
                }
            }
            LineStyle::DashDot => {
                if is_zh {
                    "点划线 · 工程标注交替节拍"
                } else {
                    "Dash-Dot · Technical alternating rhythm"
                }
            }
            LineStyle::Wavy => {
                if is_zh {
                    "波浪线 · 自由缩放等幅流畅波形"
                } else {
                    "Wavy · Smooth phase-locked wave"
                }
            }
            LineStyle::Solid => {
                if is_zh {
                    "实线 · 连续锐利矢量线条"
                } else {
                    "Solid · Clean continuous vector line"
                }
            }
        }),
        PopoverHitAction::DropdownArrowStyle(st) => Some(match st {
            ArrowStyle::Thin => {
                if is_zh {
                    "细线箭头 · 轻盈开放翼尖，适合精细指引"
                } else {
                    "Thin Arrow · Crisp open-wing pointer"
                }
            }
            ArrowStyle::Tech => {
                if is_zh {
                    "燕尾箭头 · 锐利内凹尾翼，现代科技质感"
                } else {
                    "Stealth Arrow · Sharp notched tail wing"
                }
            }
            ArrowStyle::DoubleEnded => {
                if is_zh {
                    "双向箭头 · 两端对称标尺与区间对比"
                } else {
                    "Double Arrow · Dual-ended range indicator"
                }
            }
            ArrowStyle::SweepFade => {
                if is_zh {
                    "渐隐弧箭 · 拖绿柄指哪弯哪，尾端自然渐隐"
                } else {
                    "Sweep Fade · Drag green handle to bend, soft fading tail"
                }
            }
            ArrowStyle::CubicRibbon => {
                if is_zh {
                    "丝带曲线 · 双绿柄调 S 弯，按住 Shift 切线对齐"
                } else {
                    "S-Curve Ribbon · Dual green handles, hold Shift to align"
                }
            }
            ArrowStyle::HollowTapered => {
                if is_zh {
                    "空心锥形 · 尖尾渐宽倒钩轮廓，内部完全镂空"
                } else {
                    "Hollow Tapered · Sharp tapered hollow outline"
                }
            }
            ArrowStyle::SolidTapered => {
                if is_zh {
                    "实心锥形 · 尖尾渐宽倒钩实心箭头，醒目利落"
                } else {
                    "Solid Tapered · Sharp tapered solid arrow"
                }
            }
            ArrowStyle::Standard => {
                if is_zh {
                    "标准箭头 · 经典实心三角箭头"
                } else {
                    "Standard Arrow · Classic solid triangle tip"
                }
            }
        }),
        _ => None,
    }
}

/// 使用真实 DirectWrite `IDWriteFactory::CreateTextLayout` + `GetMetrics()` 精确度量 Tooltip 文案宽高。
fn measure_tooltip_text_dwrite(
    gfx: &SharedGraphics,
    text: &str,
    font_px: f32,
    weight: TextWeight,
    max_width: f32,
    max_height: f32,
    allow_rtl: bool,
) -> Option<(f32, f32)> {
    if text.is_empty() {
        return Some((0.0, 0.0));
    }
    let i18n = OverlayI18n::global();
    let family = i18n.preferred_font_family();
    let locale = i18n.dwrite_locale();
    let rtl = allow_rtl && i18n.is_rtl();
    let safe_px = font_px.max(11.8);
    let fmt = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            safe_px,
            weight,
            TextAlign::Leading,
            TextParaAlign::Center,
            rtl,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                safe_px,
                weight,
                TextAlign::Leading,
                TextParaAlign::Center,
                rtl,
                false,
                false,
            )
        })
        .ok()?;
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let layout = gfx
            .dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_width.max(16.0), max_height.max(16.0))
            .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics).ok()?;
        Some((metrics.width, metrics.height))
    }
}

/// 渲染单枚微晶玻璃悬停 Tooltip 气泡，并返回局部画布坐标矩形（若因严苛防重叠被隐藏则返回 `None`）。
#[allow(clippy::too_many_arguments)]
fn draw_tooltip_bubble_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    anchor_local: RectF,
    tip: &str,
    custom_id: Option<&str>,
    is_vertical_side_bar: bool,
    strict_non_overlapping: bool,
    obstacles_local: &[RectF],
    sel_local: RectF,
    avoid_a_local: RectF,
    avoid_b_local: RectF,
    surface_size: (f32, f32),
    viewport_local: Option<RectF>,
    scale: f32,
    palette: &ThemePalette,
    gp_style: &GlassPanelStyle,
    backdrop: Option<&GlassBackdropContext>,
    transparency_enabled: bool,
) -> Option<RectF> {
    if tip.is_empty() {
        return None;
    }
    let i18n = OverlayI18n::global();
    let is_zh = matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let (label_part, kbd_part) = split_tooltip_label_and_keycap(tip, custom_id, is_zh);
    if label_part.is_empty() && kbd_part.is_none() {
        return None;
    }

    let font_px = (12.0 * scale).max(11.8);
    let mut label_w = measure_tooltip_text_dwrite(
        gfx,
        &label_part,
        font_px,
        TextWeight::Medium,
        800.0 * scale,
        100.0 * scale,
        true,
    )
    .map(|(w, _)| w)
    .unwrap_or(0.0);
    if label_w <= 0.0 && !label_part.is_empty() {
        label_w = (label_part.chars().count() as f32) * 11.5 * scale;
    }

    let kbd_w = if let Some(ref kbd) = kbd_part {
        let mut kw = measure_tooltip_text_dwrite(
            gfx,
            kbd,
            font_px,
            TextWeight::Medium,
            400.0 * scale,
            100.0 * scale,
            false,
        )
        .map(|(w, _)| w + 10.0 * scale)
        .unwrap_or(0.0);
        if kw <= 0.0 {
            kw = ((kbd.chars().count() as f32) * 7.5 + 10.0) * scale;
        }
        kw
    } else {
        0.0
    };

    let pad_x = 10.0 * scale;
    let kbd_gap = if kbd_part.is_some() { 8.0 * scale } else { 0.0 };
    let tw = pad_x * 2.0 + label_w + kbd_gap + kbd_w;
    let th = 26.0 * scale;

    let tip_local = if strict_non_overlapping {
        resolve_non_overlapping_tooltip_rect(
            anchor_local,
            tw,
            th,
            scale,
            surface_size,
            obstacles_local,
            viewport_local,
        )?
    } else {
        calculate_tooltip_rect(
            anchor_local,
            tw,
            th,
            scale,
            surface_size,
            sel_local,
            avoid_a_local,
            avoid_b_local,
            is_vertical_side_bar,
            viewport_local,
        )
    };
    if !tip_local.is_valid() {
        return None;
    }

    // 1:1 复刻 main:FloatingGlassBar::drawGlassPanel(rt, tipRect, 8.5f * scale, tipDark, scale)
    draw_glass_panel(
        rt,
        tip_local,
        8.5 * scale,
        gp_style,
        palette,
        backdrop,
        transparency_enabled,
    );

    let cur_left = tip_local.left + pad_x;
    if !label_part.is_empty() {
        let lbl_rc = RectF::new(
            cur_left,
            tip_local.top,
            (cur_left + label_w + 2.0 * scale).min(tip_local.right - pad_x + 2.0 * scale),
            tip_local.bottom,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &label_part,
            lbl_rc,
            palette.primary_text,
            font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: false,
                ..Default::default()
            },
        );
    }

    if let Some(ref kbd) = kbd_part {
        let kx = cur_left + label_w + kbd_gap;
        let kh = 18.0 * scale;
        let ky = tip_local.top + (th - kh) * 0.5;
        let krc = RectF::from_xywh(kx, ky, kbd_w, kh);
        let kbd_bg_col = if palette.is_dark {
            ColorF::from_hex(0x373B46, 1.0)
        } else {
            ColorF::WHITE
        };
        let kbd_border_col = if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.18)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.12)
        };
        if let Ok(kbg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(kbd_bg_col), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(krc), 4.5 * scale), &kbg);
            }
        }
        if let Ok(krim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(kbd_border_col), None) } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(krc), 4.5 * scale),
                    &krim,
                    0.9 * scale,
                    None,
                );
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            kbd,
            krc,
            palette.primary_text,
            font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: false,
                allow_rtl: false,
                ..Default::default()
            },
        );
    }

    Some(tip_local)
}

/// 顶层悬停 Tooltip 统一绘制入口（1:1 对齐 `main:CaptureRendererToolbar.cpp:1067-1119`）。
///
/// 必须在 `draw_active_popup_d2d` 之后调用以覆盖一切子菜单与属性微面板，并返回虚拟屏幕绝对坐标
/// `Option<RectF>` 供调用方写回 `scene.active_popups.last_tooltip_rect` 脏区。
#[allow(clippy::too_many_arguments)]
pub fn draw_capture_overlay_tooltip_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    bounds: RectI,
    sel: Option<RectI>,
    sel_mon: MonitorWorkArea,
    layout: &CaptureToolbarLayoutResult,
    active_popup_ov: Option<&CaptureOverlayMultiMonitor>,
    popup_anchor: RectF,
    cursor_screen: (i32, i32),
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> Option<RectF> {
    if !layout.primary_rect.is_valid() {
        return None;
    }
    let scale = layout.ui_scale.max(1.0);
    let surface_size = (bounds.width().max(1) as f32, bounds.height().max(1) as f32);
    let to_local = |r: RectF| -> RectF {
        if !r.is_valid() {
            return RectF::default();
        }
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let to_screen = |r: RectF| -> RectF {
        RectF::new(
            r.left - origin_offset.0,
            r.top - origin_offset.1,
            r.right - origin_offset.0,
            r.bottom - origin_offset.1,
        )
    };
    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: scale,
        fast_interactive_mode: caps.is_software_adapter,
        overlay_style: floating_style,
        material,
    };

    let cursor_pt = PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);
    let sel_local = sel.map(|s| to_local(s.to_rect_f())).unwrap_or_default();
    let vp_local = Some(to_local(sel_mon.bounds));
    let primary_local = to_local(layout.primary_rect);
    let secondary_local = to_local(layout.secondary_rect);
    let i18n = OverlayI18n::global();
    let is_zh = matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );

    if let Some(ov) = active_popup_ov {
        match &ov.active_popup {
            // 1. 展开 ArrowStyle / LineStyle 子菜单时，悬停子项在菜单侧向严格零重叠弹出操作指引
            ActiveCapturePopup::SubmenuPopup(st)
                if matches!(st.kind, SubmenuKind::ArrowStyle | SubmenuKind::LineStyle) =>
            {
                let eff_anchor = if ov.popup_anchor_rect.is_valid() {
                    ov.popup_anchor_rect
                } else {
                    popup_anchor
                };
                let (menu_pr, hits) = layout_submenu_popup(ov, st.kind, eff_anchor, sel_mon);
                let menu_local = to_local(menu_pr.into());
                for h in &hits {
                    if !h.rect.contains_point(cursor_pt) {
                        continue;
                    }
                    if let Some(sub_tip) = submenu_action_tooltip(&h.action, is_zh) {
                        let item_local = to_local(h.rect);
                        let side_anchor = RectF::new(
                            menu_local.left,
                            item_local.top,
                            menu_local.right,
                            item_local.bottom,
                        );
                        let obstacles = [menu_local, primary_local, secondary_local];
                        return draw_tooltip_bubble_d2d(
                            gfx,
                            rt,
                            side_anchor,
                            sub_tip,
                            None,
                            true,
                            true,
                            &obstacles,
                            sel_local,
                            menu_local,
                            secondary_local,
                            surface_size,
                            vp_local,
                            scale,
                            palette,
                            &gp_style,
                            backdrop,
                            caps.transparency_enabled,
                        )
                        .map(to_screen);
                    }
                    break;
                }
                return None;
            }
            // 2. 展开 StylePopover 属性微面板时，仅对第 10 格自定义色轮在安全侧向弹出「选择自定义颜色」，严格零重叠
            ActiveCapturePopup::StylePopover(st) => {
                let eff_anchor = if ov.popup_anchor_rect.is_valid() {
                    ov.popup_anchor_rect
                } else {
                    popup_anchor
                };
                let (pop_pr, hits) = layout_style_popover(ov, st.kind, eff_anchor, sel_mon);
                let pop_local = to_local(pop_pr.into());
                for h in &hits {
                    if !matches!(h.action, PopoverHitAction::StylePickCustomColor(_)) {
                        continue;
                    }
                    if h.rect.contains_point(cursor_pt) {
                        let custom_tip = i18n.tr("选择自定义颜色", "Choose Custom Color");
                        let item_local = to_local(h.rect);
                        let side_anchor = RectF::new(
                            pop_local.left,
                            item_local.top,
                            pop_local.right,
                            item_local.bottom,
                        );
                        let obstacles = [pop_local, primary_local, secondary_local];
                        return draw_tooltip_bubble_d2d(
                            gfx,
                            rt,
                            side_anchor,
                            &custom_tip,
                            None,
                            true,
                            true,
                            &obstacles,
                            sel_local,
                            pop_local,
                            secondary_local,
                            surface_size,
                            vp_local,
                            scale,
                            palette,
                            &gp_style,
                            backdrop,
                            caps.transparency_enabled,
                        )
                        .map(to_screen);
                    }
                }
                return None;
            }
            // 其他弹窗打开时抑制工具栏悬停提示（对齐 main:hasAnyCapturePopupOpen）
            other if other.is_open() => return None,
            _ => {}
        }
    }

    // 3. 无弹层打开时：依次检测主工具栏 -> 二级属性栏 -> 选区侧边栏 -> 2x3 拖拽握把
    let check_list = |buttons: &[ToolbarButtonItem], is_vertical_side: bool| -> Option<RectF> {
        for btn in buttons {
            if !btn.rect.contains_point(cursor_pt) || btn.tooltip.is_empty() {
                continue;
            }
            return draw_tooltip_bubble_d2d(
                gfx,
                rt,
                to_local(btn.rect),
                &btn.tooltip,
                Some(btn.custom_id),
                is_vertical_side,
                false,
                &[],
                sel_local,
                secondary_local,
                primary_local,
                surface_size,
                vp_local,
                scale,
                palette,
                &gp_style,
                backdrop,
                caps.transparency_enabled,
            )
            .map(to_screen);
        }
        None
    };

    if let Some(rc) = check_list(&layout.primary_buttons, false) {
        return Some(rc);
    }
    if let Some(rc) = check_list(&layout.secondary_buttons, false) {
        return Some(rc);
    }
    if let Some(rc) = check_list(&layout.side_buttons, !layout.side_bar_horizontal) {
        return Some(rc);
    }
    if layout.grip_rect.is_valid() && layout.grip_rect.contains_point(cursor_pt) {
        let grip_tip = i18n.tr(
            "拖拽移动工具栏 · 双击恢复自动跟随",
            "Drag to move toolbar · Double-click to reset",
        );
        return draw_tooltip_bubble_d2d(
            gfx,
            rt,
            to_local(layout.grip_rect),
            &grip_tip,
            None,
            false,
            false,
            &[],
            sel_local,
            secondary_local,
            primary_local,
            surface_size,
            vp_local,
            scale,
            palette,
            &gp_style,
            backdrop,
            caps.transparency_enabled,
        )
        .map(to_screen);
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_like_shortcut_keycap_matches_main_heuristics() {
        assert!(looks_like_shortcut_keycap("Ctrl+Z"));
        assert!(looks_like_shortcut_keycap("Ctrl+S"));
        assert!(looks_like_shortcut_keycap("Esc"));
        assert!(looks_like_shortcut_keycap("Enter"));
        assert!(looks_like_shortcut_keycap("Escape"));
        assert!(looks_like_shortcut_keycap("Space"));
        assert!(looks_like_shortcut_keycap("[ / ]"));
        assert!(looks_like_shortcut_keycap("Shift+B"));

        // 中文括号说明与长英文注释必须严格拒绝
        assert!(!looks_like_shortcut_keycap(""));
        assert!(!looks_like_shortcut_keycap("滚轮可调"));
        assert!(!looks_like_shortcut_keycap("8种"));
        assert!(!looks_like_shortcut_keycap("Keycast"));
        assert!(!looks_like_shortcut_keycap("Scroll to adjust"));
        assert!(!looks_like_shortcut_keycap("Auto Zoom / Countdown / Noise Suppression"));
    }

    #[test]
    fn split_tooltip_handles_save_special_rule_and_button_shortcuts() {
        let (lbl_zh, kbd_zh) = split_tooltip_label_and_keycap(
            "另存为 (Ctrl+S，右键快速保存)",
            Some("save"),
            true,
        );
        assert_eq!(lbl_zh, "另存为 · 右键快速保存");
        assert_eq!(kbd_zh.as_deref(), Some("Ctrl+S"));

        let (lbl_en, kbd_en) = split_tooltip_label_and_keycap(
            "Save As (Ctrl+S, Right-click Quick Save)",
            Some("save"),
            false,
        );
        assert_eq!(lbl_en, "Save As · Right-click to quick save");
        assert_eq!(kbd_en.as_deref(), Some("Ctrl+S"));

        // 数字快捷键通过已知 button id 精确拆出键帽
        let (r_lbl, r_kbd) = split_tooltip_label_and_keycap("矩形框 (1)", Some("rect"), true);
        assert_eq!(r_lbl, "矩形框");
        assert_eq!(r_kbd.as_deref(), Some("1"));

        // 非快捷键注释不被错误拆成键帽
        let (kc_lbl, kc_kbd) =
            split_tooltip_label_and_keycap("按键回显 (Keycast)", Some("rec_keycast"), true);
        assert_eq!(kc_lbl, "按键回显 (Keycast)");
        assert!(kc_kbd.is_none());

        // 子菜单操作指引全量覆盖
        assert!(
            submenu_action_tooltip(
                &PopoverHitAction::DropdownArrowStyle(ArrowStyle::SweepFade),
                true
            )
            .is_some_and(|s| s.contains("渐隐弧箭"))
        );
        assert!(
            submenu_action_tooltip(
                &PopoverHitAction::DropdownLineStyle(LineStyle::Wavy),
                true
            )
            .is_some_and(|s| s.contains("波浪线"))
        );
    }
}
