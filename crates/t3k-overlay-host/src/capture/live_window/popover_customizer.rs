//! 工具栏「更多工具 (More tools)」2 列快捷面板与 3 列分组卡片自定义面板 (`popover_customizer.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureToolbarCustomizer.cpp`：
//! - 模式 A (`more_mode == true`)：点击主栏 `...` 首先展示 2 列「更多工具」快捷面板，列出当前主栏隐藏的工具
//!   并恒定提供「多区拼图 (`collage`)」，点击某项**直接执行/激活**该工具并收起；底部带「自定义工具栏 ->」按钮进入模式 B；
//! - 模式 B (`more_mode == false`)：3 列分组卡片自定义面板（绘图标注 / 强调与编辑 / 识别与输出），顶部
//!   Apple 分段预设条（精简 / 标准 / 全部），单击切换显隐 + 按住拖拽重排，底部「重置默认」按钮。

use t3k_capture_markup::{PopupRect, ToolbarCustomizerPopupState};
use t3k_graphics::{
    ColorF, MonitorWorkArea, PointF, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::popover_types::{
    PopoverHitAction, PopoverHitItem, PopupClickOutcome, icon_slot_for_optical_size,
    resolve_anchored_popup_rect,
};
use crate::capture::live_window::popover_widgets::{
    draw_checkmark_d2d, draw_popover_divider_d2d, draw_segmented_active_card_d2d,
    draw_segmented_track_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarPreset, command_for_tool_id, customizer_card_group, hidden_ids_for_preset,
    icon_for_tool_id, localized_label_for_tool_id, normalize_toolbar_order,
    save_toolbar_custom_config, toggle_toolbar_hidden,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 计算 `ToolbarCustomizer`（自动适配 2 列 More tools 模式 或 3 列完整自定义模式）布局与热区。
pub fn layout_toolbar_customizer(
    ov: &CaptureOverlayMultiMonitor,
    _state: &ToolbarCustomizerPopupState,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let order = normalize_toolbar_order(&ov.toolbar_order);

    if ov.customizer_more_mode {
        // 模式 A：2 列「更多工具」快捷启动面板（列出所有隐藏工具 + 多区拼图）
        let mut hidden_items: Vec<String> = order
            .iter()
            .filter(|id| ov.toolbar_hidden.iter().any(|h| h == *id))
            .cloned()
            .collect();
        hidden_items.push("collage".to_string());

        let cols = 2usize;
        let rows = hidden_items.len().div_ceil(cols).max(1);
        let pad = 12.0 * scale;
        let cell_w = 124.0 * scale;
        let cell_h = 30.0 * scale;
        let gap_x = 6.0 * scale;
        let gap_y = 5.0 * scale;
        let header_h = 34.0 * scale;
        let footer_h = 38.0 * scale;
        let w = pad * 2.0 + (cols as f32) * cell_w + ((cols - 1) as f32) * gap_x;
        let h = header_h + pad * 0.5 + (rows as f32) * cell_h + ((rows - 1) as f32) * gap_y + footer_h;

        let pr = resolve_anchored_popup_rect(
            anchor,
            ov.scene.primary_toolbar_rect,
            ov.scene.secondary_toolbar_rect,
            mon,
            w,
            h,
            scale,
        );
        let mut hits = Vec::new();
        let grid_top = pr.top + header_h + 4.0 * scale;
        for (idx, id) in hidden_items.iter().enumerate() {
            let r = idx / cols;
            let c = idx % cols;
            let x = pr.left + pad + (c as f32) * (cell_w + gap_x);
            let y = grid_top + (r as f32) * (cell_h + gap_y);
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(x, y, cell_w, cell_h),
                PopoverHitAction::CustomizerInvokeMoreTool(id.clone()),
                localized_label_for_tool_id(id),
                false,
            ));
        }

        // 底部进入 3 列完整自定义工具栏按钮
        let foot_rc = RectF::from_xywh(
            pr.left + pad,
            pr.bottom - 32.0 * scale,
            w - pad * 2.0,
            26.0 * scale,
        );
        hits.push(PopoverHitItem::simple(
            foot_rc,
            PopoverHitAction::CustomizerEnterFullMode,
            i18n.tr("自定义工具栏与排序 ->", "Customize Toolbar & Order ->"),
            false,
        ));
        return (pr, hits);
    }

    // 模式 B：3 列分组卡片自定义面板（绘图标注 / 强调与编辑 / 识别与输出）
    let mut groups: [Vec<String>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for id in &order {
        groups[customizer_card_group(id).min(2)].push(id.clone());
    }
    let max_group_rows = groups.iter().map(Vec::len).max().unwrap_or(1);
    let pad = 12.0 * scale;
    let col_w = 114.0 * scale;
    let col_gap = 8.0 * scale;
    let row_h = 26.0 * scale;
    let row_gap = 4.0 * scale;
    let header_h = 68.0 * scale;
    let group_hdr_h = 22.0 * scale;
    let footer_h = 48.0 * scale;
    let w = pad * 2.0 + 3.0 * col_w + 2.0 * col_gap;
    let h = header_h
        + group_hdr_h
        + (max_group_rows as f32) * row_h
        + ((max_group_rows.saturating_sub(1)) as f32) * row_gap
        + footer_h
        + pad;

    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let mut hits = Vec::new();

    // 顶部右上角关闭按钮
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.right - pad - 22.0 * scale, pr.top + 8.0 * scale, 22.0 * scale, 22.0 * scale),
        PopoverHitAction::CustomizerClose,
        "x",
        false,
    ));

    // 顶部 Apple 3 档预设分段轨（精简 / 标准 / 全部）
    let presets = [
        (CaptureToolbarPreset::Minimal, i18n.tr("精简", "Minimal")),
        (CaptureToolbarPreset::Standard, i18n.tr("标准", "Standard")),
        (CaptureToolbarPreset::Full, i18n.tr("全部", "Full")),
    ];
    let seg_w = (w - pad * 2.0) / 3.0;
    let seg_y = pr.top + 36.0 * scale;
    for (i, (preset, lbl)) in presets.into_iter().enumerate() {
        let mut expected = hidden_ids_for_preset(preset);
        expected.sort();
        let mut cur_h = ov.toolbar_hidden.clone();
        cur_h.sort();
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(pr.left + pad + (i as f32) * seg_w, seg_y, seg_w, 24.0 * scale),
            PopoverHitAction::CustomizerPreset(preset),
            lbl,
            cur_h == expected,
        ));
    }

    // 3 列分组工具矩阵
    let rows_top = pr.top + header_h + group_hdr_h;
    for (g_idx, ids) in groups.iter().enumerate() {
        let gx = pr.left + pad + (g_idx as f32) * (col_w + col_gap);
        for (r_idx, id) in ids.iter().enumerate() {
            let ry = rows_top + (r_idx as f32) * (row_h + row_gap);
            let visible = !ov.toolbar_hidden.iter().any(|h| h == id);
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(gx, ry, col_w, row_h),
                PopoverHitAction::CustomizerToggleTool(id.clone()),
                localized_label_for_tool_id(id),
                visible,
            ));
        }
    }

    // 底部「重置默认」按钮
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(
            pr.right - pad - 88.0 * scale,
            pr.bottom - 31.0 * scale,
            88.0 * scale,
            24.0 * scale,
        ),
        PopoverHitAction::CustomizerReset,
        i18n.tr("重置默认", "Reset"),
        false,
    ));

    (pr, hits)
}

/// 绘制「更多工具」或「自定义工具栏」内容。
#[allow(clippy::too_many_arguments)]
pub fn draw_toolbar_customizer_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    more_mode: bool,
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let i18n = OverlayI18n::global();
    let pad = 12.0 * scale;
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };

    let title = if more_mode {
        i18n.tr("更多工具", "More Tools")
    } else {
        i18n.tr("自定义截图工具栏", "Customize Capture Toolbar")
    };
    let title_font_px = (12.5 * scale).max(11.8);
    let body_font_px = (12.0 * scale).max(11.8);
    let sub_font_px = (11.8 * scale).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &title,
        RectF::new(
            panel_local.left + pad,
            panel_local.top + 8.0 * scale,
            panel_local.right - pad - 26.0 * scale,
            panel_local.top + 30.0 * scale,
        ),
        palette.primary_text,
        title_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ..Default::default()
        },
    );

    if more_mode {
        draw_popover_divider_d2d(
            rt,
            panel_local.left + pad,
            panel_local.right - pad,
            panel_local.top + 34.0 * scale,
            scale,
            palette.is_dark,
        );
        draw_popover_divider_d2d(
            rt,
            panel_local.left + pad,
            panel_local.right - pad,
            panel_local.bottom - 38.0 * scale,
            scale,
            palette.is_dark,
        );
    } else {
        // 预设分段轨底槽
        let track = RectF::from_xywh(
            panel_local.left + pad,
            panel_local.top + 36.0 * scale,
            panel_local.width() - pad * 2.0,
            24.0 * scale,
        );
        draw_segmented_track_d2d(rt, track, 6.5 * scale, scale, palette.is_dark);

        // 3 组卡片标题
        let group_titles = [
            i18n.tr("绘图标注", "Drawing"),
            i18n.tr("强调与编辑", "Effects & Edit"),
            i18n.tr("识别与输出", "Output & AI"),
        ];
        let col_w = 114.0 * scale;
        let col_gap = 8.0 * scale;
        for (i, gt) in group_titles.iter().enumerate() {
            let gx = panel_local.left + pad + (i as f32) * (col_w + col_gap);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                gt,
                RectF::from_xywh(gx + 2.0 * scale, panel_local.top + 68.0 * scale, col_w, 18.0 * scale),
                palette.muted_text,
                sub_font_px,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    wrap: false,
                    ..Default::default()
                },
            );
        }
        draw_popover_divider_d2d(
            rt,
            panel_local.left + pad,
            panel_local.right - pad,
            panel_local.bottom - 37.0 * scale,
            scale,
            palette.is_dark,
        );
        // 左下角操作提示
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &i18n.tr("单击切换显隐 · Alt+拖主栏排序", "Click to toggle · Alt+Drag toolbar to reorder"),
            RectF::new(
                panel_local.left + pad,
                panel_local.bottom - 32.0 * scale,
                panel_local.right - pad - 96.0 * scale,
                panel_local.bottom - 6.0 * scale,
            ),
            palette.muted_text,
            sub_font_px,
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
    }

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        match &h.action {
            PopoverHitAction::CustomizerClose => {
                if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 5.0 * scale),
                            &br,
                        );
                    }
                }
                let slot = icon_slot_for_optical_size(
                    PointF::new(
                        (local_rc.left + local_rc.right) * 0.5,
                        (local_rc.top + local_rc.bottom) * 0.5,
                    ),
                    13.0 * scale,
                );
                render_vector_icon_d2d(gfx, rt, VectorIconId::ActionClose, slot, palette.secondary_text, None);
            }
            PopoverHitAction::CustomizerPreset(_) => {
                let inner = local_rc.inset(2.0 * scale, 2.0 * scale);
                if h.is_selected {
                    draw_segmented_active_card_d2d(rt, inner, 5.0 * scale, scale, palette.is_dark);
                } else if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(inner), 5.0 * scale),
                            &br,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    inner,
                    if h.is_selected {
                        palette.accent_text
                    } else {
                        palette.secondary_text
                    },
                    sub_font_px,
                    if h.is_selected {
                        TextWeight::SemiBold
                    } else {
                        TextWeight::Medium
                    },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ..Default::default()
                    },
                );
            }
            PopoverHitAction::CustomizerInvokeMoreTool(id)
            | PopoverHitAction::CustomizerToggleTool(id) => {
                let is_more = matches!(h.action, PopoverHitAction::CustomizerInvokeMoreTool(_));
                let bg = if hovered {
                    palette.hover_bg
                } else if !is_more && h.is_selected {
                    palette.accent_soft_bg.with_alpha(0.55)
                } else {
                    ColorF::rgba(0.0, 0.0, 0.0, 0.0)
                };
                if bg.a > 0.01
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 6.5 * scale),
                            &br,
                        );
                    }
                }
                let fg = if is_more || h.is_selected {
                    palette.primary_text
                } else {
                    palette.muted_text
                };
                let ic_center = PointF::new(
                    local_rc.left + 13.0 * scale,
                    (local_rc.top + local_rc.bottom) * 0.5,
                );
                let ic_slot = icon_slot_for_optical_size(ic_center, 15.0 * scale);
                render_vector_icon_d2d(gfx, rt, icon_for_tool_id(id), ic_slot, fg, None);

                let text_right = if is_more {
                    local_rc.right - 6.0 * scale
                } else {
                    local_rc.right - 20.0 * scale
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(
                        local_rc.left + 26.0 * scale,
                        local_rc.top,
                        text_right,
                        local_rc.bottom,
                    ),
                    fg,
                    body_font_px,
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
                if !is_more && h.is_selected {
                    draw_checkmark_d2d(
                        gfx,
                        rt,
                        local_rc.right - 11.0 * scale,
                        (local_rc.top + local_rc.bottom) * 0.5,
                        scale * 0.9,
                        palette.accent_text,
                    );
                }
            }
            PopoverHitAction::CustomizerEnterFullMode | PopoverHitAction::CustomizerReset => {
                if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale),
                            &br,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
                    palette.accent_text,
                    body_font_px,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ..Default::default()
                    },
                );
            }
            _ => {}
        }
    }
}

/// 处理「更多工具 / 自定义工具栏」点击事件。
pub fn apply_customizer_action(
    ov: &mut CaptureOverlayMultiMonitor,
    action: &PopoverHitAction,
) -> PopupClickOutcome {
    match action {
        PopoverHitAction::CustomizerInvokeMoreTool(id) => {
            ov.close_all_popups(false);
            if let Some(cmd) = command_for_tool_id(id, &ov.preferences) {
                PopupClickOutcome::InvokeToolCommand(cmd)
            } else {
                PopupClickOutcome::Consumed
            }
        }
        PopoverHitAction::CustomizerEnterFullMode => {
            ov.customizer_more_mode = false;
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerPreset(preset) => {
            ov.toolbar_hidden = hidden_ids_for_preset(*preset);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerToggleTool(id) => {
            ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, id);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerReset => {
            ov.toolbar_order = normalize_toolbar_order(&[]);
            ov.toolbar_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerClose => {
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }
        _ => PopupClickOutcome::Consumed,
    }
}
