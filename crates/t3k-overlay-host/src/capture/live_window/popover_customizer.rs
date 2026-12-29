//! 工具栏「更多工具 (More tools)」2 列快捷面板与 3 列分组卡片自定义面板 (`popover_customizer.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureToolbarCustomizer.cpp`：
//! - 模式 A (`more_mode == true`)：点击主栏 `...` 首先展示 2 列「更多工具」快捷面板，列出当前主栏隐藏的工具
//!   并恒定提供「多区拼图 (`collage`)」，点击某项**直接执行/激活**该工具并收起；底部带「自定义工具栏 ->」按钮进入模式 B；
//! - 模式 B (`more_mode == false`)：3 列分组卡片自定义面板（绘图标注 / 强调与编辑 / 识别与输出），顶部
//!   Apple 分段预设条（精简 / 标准 / 全部），单击切换显隐 + 按住拖拽重排，底部「重置默认」按钮。

use std::cell::RefCell;

use t3k_capture_grab::OverlayModeKind;
use t3k_capture_markup::{PopupRect, ToolbarCustomizerPopupState};
use t3k_graphics::{
    ColorF, MonitorWorkArea, PointF, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1RenderTarget};
use windows_numerics::Vector2;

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
    reorder_toolbar_order, save_toolbar_custom_config, toggle_toolbar_hidden,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 自定义面板内拖拽排序状态机（1:1 对齐 `main:CaptureToolbarCustomizer.cpp:785-907`）。
#[derive(Debug, Clone, Default)]
pub struct CustomizerDragState {
    pub pointer_down: bool,
    pub dragging: bool,
    pub drag_tool_id: String,
    pub source_order_idx: Option<usize>,
    pub drop_target_order_idx: Option<usize>,
    pub drop_indicator_rect: RectF,
    pub start_pt: PointF,
    pub current_pt: PointF,
}

thread_local! {
    static CUSTOMIZER_DRAG_STATE: RefCell<CustomizerDragState> =
        RefCell::new(CustomizerDragState::default());
}

/// 查询当前自定义面板是否处于拖拽排序态（供光标策略与事件路由查询）。
pub fn is_customizer_dragging() -> bool {
    CUSTOMIZER_DRAG_STATE.with(|s| s.borrow().dragging)
}

/// 取消/复位自定义面板拖拽排序状态（关闭面板或失焦时调用）。
pub fn cancel_customizer_drag() {
    CUSTOMIZER_DRAG_STATE.with(|s| *s.borrow_mut() = CustomizerDragState::default());
}

/// 判断工具 ID 在当前模式下是否允许出现在「更多工具」面板（过滤录屏态与贴图二次编辑态不支持项，防误列 `collage`）。
pub fn is_tool_enabled_for_more_panel(
    id: &str,
    mode: OverlayModeKind,
    modeless_pin_edit: bool,
) -> bool {
    if mode == OverlayModeKind::RecordRegion {
        return false;
    }
    if modeless_pin_edit
        && matches!(
            id,
            "pin" | "scroll" | "record" | "collage" | "ocr" | "translate" | "qrcode" | "aspect_ratio"
        )
    {
        return false;
    }
    true
}

/// 纯函数：根据拖拽落点寻找最近工具行的全局顺序索引与插入指示线位置。
pub fn find_closest_customizer_drop_target(
    order: &[String],
    hits: &[PopoverHitItem],
    pt: PointF,
) -> Option<(usize, RectF)> {
    let mut best: Option<(f32, usize, RectF)> = None;
    for h in hits {
        let PopoverHitAction::CustomizerToggleTool(ref id) = h.action else {
            continue;
        };
        let Some(order_idx) = order.iter().position(|x| x == id) else {
            continue;
        };
        let cx = (h.rect.left + h.rect.right) * 0.5;
        let cy = (h.rect.top + h.rect.bottom) * 0.5;
        let dist = (pt.x - cx).hypot(pt.y - cy);
        if best.as_ref().is_none_or(|(bd, _, _)| dist < *bd) {
            let insert_after = pt.y > cy;
            let target_idx = if insert_after {
                (order_idx + 1).min(order.len())
            } else {
                order_idx
            };
            let line_y = if insert_after { h.rect.bottom + 1.0 } else { h.rect.top - 1.0 };
            let ind = RectF::new(h.rect.left + 4.0, line_y - 1.25, h.rect.right - 4.0, line_y + 1.25);
            best = Some((dist, target_idx, ind));
        }
    }
    best.map(|(_, idx, rc)| (idx, rc))
}

/// 自定义面板内按下左键：命中 3 列自定义行时启动候选拖拽排序（短按松手仍切显隐，超 `5*scale` 切拖拽排序）。
pub fn customizer_pointer_down(
    ov: &CaptureOverlayMultiMonitor,
    pt: (i32, i32),
    anchor: RectF,
    mon: MonitorWorkArea,
) -> bool {
    if ov.customizer_more_mode {
        cancel_customizer_drag();
        return false;
    }
    let state = match &ov.active_popup {
        t3k_capture_markup::ActiveCapturePopup::ToolbarCustomizer(st) => st.clone(),
        _ => return false,
    };
    let (_, hits) = layout_toolbar_customizer(ov, &state, anchor, mon);
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let order = normalize_toolbar_order(&ov.toolbar_order);
    for h in &hits {
        if let PopoverHitAction::CustomizerToggleTool(ref id) = h.action
            && h.rect.contains_point(p)
        {
            let src_idx = order.iter().position(|x| x == id);
            CUSTOMIZER_DRAG_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.pointer_down = true;
                st.dragging = false;
                st.drag_tool_id = id.clone();
                st.source_order_idx = src_idx;
                st.drop_target_order_idx = src_idx;
                st.drop_indicator_rect = RectF::default();
                st.start_pt = p;
                st.current_pt = p;
            });
            return true;
        }
    }
    false
}

/// 自定义面板内鼠标移动：超过 `5.0 * scale` 阈值激活拖拽排序并更新插入线与跟随浮影卡位置。
pub fn customizer_pointer_move(
    ov: &CaptureOverlayMultiMonitor,
    pt: (i32, i32),
    anchor: RectF,
    mon: MonitorWorkArea,
) -> bool {
    let is_down = CUSTOMIZER_DRAG_STATE.with(|s| s.borrow().pointer_down);
    if !is_down || ov.customizer_more_mode {
        return false;
    }
    let state = match &ov.active_popup {
        t3k_capture_markup::ActiveCapturePopup::ToolbarCustomizer(st) => st.clone(),
        _ => {
            cancel_customizer_drag();
            return false;
        }
    };
    let scale = mon.dpi_scale.clamp(1.0, 5.0);
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let (_, hits) = layout_toolbar_customizer(ov, &state, anchor, mon);
    let order = normalize_toolbar_order(&ov.toolbar_order);
    CUSTOMIZER_DRAG_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.current_pt = p;
        let dist = (p.x - st.start_pt.x).hypot(p.y - st.start_pt.y);
        if !st.dragging && dist >= 5.0 * scale {
            st.dragging = true;
        }
        if st.dragging
            && let Some((target_idx, ind_rc)) =
                find_closest_customizer_drop_target(&order, &hits, p)
        {
            st.drop_target_order_idx = Some(target_idx);
            st.drop_indicator_rect = ind_rc;
        }
    });
    true
}

/// 自定义面板内松开左键：若曾发生拖拽排序则落盘新顺序并清锁点；若未超阈值则返回 `false` 交由常规点击切显隐。
pub fn customizer_pointer_up(ov: &mut CaptureOverlayMultiMonitor) -> bool {
    let snapshot = CUSTOMIZER_DRAG_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        let copy = st.clone();
        *st = CustomizerDragState::default();
        copy
    });
    if !snapshot.pointer_down || !snapshot.dragging || snapshot.drag_tool_id.is_empty() {
        return false;
    }
    if let (Some(src), Some(dst)) = (snapshot.source_order_idx, snapshot.drop_target_order_idx) {
        let adjusted_dst = if dst > src { dst.saturating_sub(1) } else { dst };
        if adjusted_dst != src {
            ov.toolbar_order =
                reorder_toolbar_order(&ov.toolbar_order, &snapshot.drag_tool_id, adjusted_dst);
            ov.locked_toolbar_anchor = None;
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
        }
    }
    true
}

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
        // 模式 A：2 列「更多工具」快捷启动面板（严格按模式过滤禁用项，仅常规截图态追加多区拼图）
        let mut hidden_items: Vec<String> = order
            .iter()
            .filter(|id| {
                ov.toolbar_hidden.iter().any(|h| h == *id)
                    && is_tool_enabled_for_more_panel(id, ov.scene.mode, ov.scene.modeless_pin_edit)
            })
            .cloned()
            .collect();
        if is_tool_enabled_for_more_panel("collage", ov.scene.mode, ov.scene.modeless_pin_edit) {
            hidden_items.push("collage".to_string());
        }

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
        // 「更多工具」模式右上角补齐关闭 `×` 按钮
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(
                pr.right - pad - 22.0 * scale,
                pr.top + 6.0 * scale,
                22.0 * scale,
                22.0 * scale,
            ),
            PopoverHitAction::CustomizerClose,
            "x",
            false,
        ));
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

    // 底部左侧「编辑快捷键」入口 + 右侧「重置默认」按钮（1:1 对齐 CaptureToolbarCustomizer.cpp）
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(
            pr.left + pad,
            pr.bottom - 31.0 * scale,
            106.0 * scale,
            24.0 * scale,
        ),
        PopoverHitAction::CustomizerEditShortcuts,
        i18n.tr("编辑快捷键", "Edit Shortcuts"),
        false,
    ));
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
        // 底部中段极简操作提示（避让左侧「编辑快捷键」与右侧「重置默认」）
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &i18n.tr("拖拽排序 · 单击显隐", "Drag reorder · Click toggle"),
            RectF::new(
                panel_local.left + pad + 110.0 * scale,
                panel_local.bottom - 32.0 * scale,
                panel_local.right - pad - 92.0 * scale,
                panel_local.bottom - 6.0 * scale,
            ),
            palette.muted_text,
            sub_font_px,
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

    let drag_snap = CUSTOMIZER_DRAG_STATE.with(|c| c.borrow().clone());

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
                let is_drag_source = !is_more && drag_snap.dragging && drag_snap.drag_tool_id == *id;
                let alpha_mul = if is_drag_source { 0.35 } else { 1.0 };
                let bg = if hovered && !drag_snap.dragging {
                    palette.hover_bg
                } else if !is_more && h.is_selected {
                    palette.accent_soft_bg.with_alpha(0.55 * alpha_mul)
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
                let base_fg = if is_more || h.is_selected {
                    palette.primary_text
                } else {
                    palette.muted_text
                };
                let fg = base_fg.with_alpha(base_fg.a * alpha_mul);

                // 3 列自定义模式每行最左侧绘制 6 点拖拽抓手（2×3 小圆点，1:1 对齐 main）
                let grip_offset = if !is_more {
                    if let Ok(dot_br) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(palette.muted_text.with_alpha((if hovered { 0.72 } else { 0.38 }) * alpha_mul)),
                            None,
                        )
                    } {
                        let gx = local_rc.left + 6.5 * scale;
                        let gcy = (local_rc.top + local_rc.bottom) * 0.5;
                        let dr = 0.9 * scale;
                        for row in [-1, 0, 1] {
                            let dy = gcy + (row as f32) * 3.2 * scale;
                            for col in [-1.0f32, 1.0f32] {
                                unsafe {
                                    rt.FillEllipse(
                                        &D2D1_ELLIPSE {
                                            point: Vector2 { x: gx + col * 1.6 * scale, y: dy },
                                            radiusX: dr,
                                            radiusY: dr,
                                        },
                                        &dot_br,
                                    );
                                }
                            }
                        }
                    }
                    8.5 * scale
                } else {
                    0.0
                };

                let ic_center = PointF::new(
                    local_rc.left + grip_offset + 12.0 * scale,
                    (local_rc.top + local_rc.bottom) * 0.5,
                );
                let ic_slot = icon_slot_for_optical_size(ic_center, 14.5 * scale);
                render_vector_icon_d2d(gfx, rt, icon_for_tool_id(id), ic_slot, fg, None);

                let text_right = if is_more {
                    local_rc.right - 6.0 * scale
                } else {
                    local_rc.right - 18.0 * scale
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(
                        local_rc.left + grip_offset + 23.0 * scale,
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
                        local_rc.right - 10.0 * scale,
                        (local_rc.top + local_rc.bottom) * 0.5,
                        scale * 0.85,
                        palette.accent_text.with_alpha(palette.accent_text.a * alpha_mul),
                    );
                }
            }
            PopoverHitAction::CustomizerEnterFullMode
            | PopoverHitAction::CustomizerEditShortcuts
            | PopoverHitAction::CustomizerReset => {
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

    // 拖拽排序视觉反馈：目标强调蓝插入线 + 跟随光标浮影卡
    if !more_mode && drag_snap.dragging && !drag_snap.drag_tool_id.is_empty() {
        if drag_snap.drop_indicator_rect.is_valid()
            && let Ok(accent_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        {
            let ind_local = to_local(drag_snap.drop_indicator_rect);
            let cy = (ind_local.top + ind_local.bottom) * 0.5;
            unsafe {
                rt.FillRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(ind_local), 1.25 * scale),
                    &accent_br,
                );
                let r = 2.6 * scale;
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: ind_local.left, y: cy }, radiusX: r, radiusY: r }, &accent_br);
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: ind_local.right, y: cy }, radiusX: r, radiusY: r }, &accent_br);
            }
        }
        let gw = 132.0 * scale;
        let gh = 26.0 * scale;
        let ghost_local = RectF::from_xywh(
            drag_snap.current_pt.x + origin_offset.0 - gw * 0.5,
            drag_snap.current_pt.y + origin_offset.1 - gh * 0.5,
            gw,
            gh,
        );
        if let Ok(gbg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg.with_alpha(0.95)), None)
        } && let Ok(gbd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        {
            let rr = rounded_rect(rect_f_to_d2d(ghost_local), 7.5 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rr, &gbg);
                rt.DrawRoundedRectangle(&rr, &gbd, 1.2 * scale, None);
            }
        }
        let gic = icon_slot_for_optical_size(
            PointF::new(ghost_local.left + 15.0 * scale, (ghost_local.top + ghost_local.bottom) * 0.5),
            15.0 * scale,
        );
        render_vector_icon_d2d(
            gfx,
            rt,
            icon_for_tool_id(&drag_snap.drag_tool_id),
            gic,
            palette.primary_text,
            None,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &localized_label_for_tool_id(&drag_snap.drag_tool_id),
            RectF::new(ghost_local.left + 28.0 * scale, ghost_local.top, ghost_local.right - 6.0 * scale, ghost_local.bottom),
            palette.primary_text,
            body_font_px,
            TextWeight::SemiBold,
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
}

/// 处理「更多工具 / 自定义工具栏」点击事件。
pub fn apply_customizer_action(
    ov: &mut CaptureOverlayMultiMonitor,
    action: &PopoverHitAction,
) -> PopupClickOutcome {
    match action {
        PopoverHitAction::CustomizerInvokeMoreTool(id) => {
            cancel_customizer_drag();
            ov.close_all_popups(false);
            if let Some(cmd) = command_for_tool_id(id, &ov.preferences) {
                PopupClickOutcome::InvokeToolCommand(cmd)
            } else {
                PopupClickOutcome::Consumed
            }
        }
        PopoverHitAction::CustomizerEnterFullMode => {
            cancel_customizer_drag();
            ov.customizer_more_mode = false;
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerEditShortcuts => {
            cancel_customizer_drag();
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "capture.openShortcutSettings",
                    serde_json::json!({ "tab": "capture" }),
                );
            }
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerPreset(preset) => {
            ov.toolbar_hidden = hidden_ids_for_preset(*preset);
            ov.locked_toolbar_anchor = None;
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerToggleTool(id) => {
            ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, id);
            ov.locked_toolbar_anchor = None;
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerReset => {
            ov.toolbar_order = normalize_toolbar_order(&[]);
            ov.toolbar_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
            ov.locked_toolbar_anchor = None;
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::CustomizerClose => {
            cancel_customizer_drag();
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }
        _ => PopupClickOutcome::Consumed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::ActiveCapturePopup;

    #[test]
    fn customizer_drag_reorder_respects_5px_threshold_and_updates_order() {
        cancel_customizer_drag();
        let mut ov = CaptureOverlayMultiMonitor {
            customizer_more_mode: false,
            ..Default::default()
        };
        let anchor = RectF::from_xywh(600.0, 500.0, 32.0, 32.0);
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState::default()),
            anchor,
        );
        let (_, hits) = layout_toolbar_customizer(&ov, &ToolbarCustomizerPopupState::default(), anchor, mon);
        // 确认包含「编辑快捷键」入口
        assert!(hits.iter().any(|h| h.action == PopoverHitAction::CustomizerEditShortcuts));

        let rect_hit = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerToggleTool(id) if id == "rect"))
            .unwrap();
        let text_hit = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerToggleTool(id) if id == "text"))
            .unwrap();

        let sx = rect_hit.rect.center().x as i32;
        let sy = rect_hit.rect.center().y as i32;
        assert!(customizer_pointer_down(&ov, (sx, sy), anchor, mon));
        // 移动 2px (< 5px 阈值)：不进入拖拽态
        assert!(customizer_pointer_move(&ov, (sx + 2, sy), anchor, mon));
        assert!(!is_customizer_dragging());

        // 拖至 text 下方：激活拖拽态并重排顺序
        let tx = text_hit.rect.center().x as i32;
        let ty = (text_hit.rect.bottom - 2.0) as i32;
        assert!(customizer_pointer_move(&ov, (tx, ty), anchor, mon));
        assert!(is_customizer_dragging());
        assert!(customizer_pointer_up(&mut ov));
        assert!(!is_customizer_dragging());

        let norm = normalize_toolbar_order(&ov.toolbar_order);
        let pos_rect = norm.iter().position(|x| x == "rect").unwrap();
        let pos_text = norm.iter().position(|x| x == "text").unwrap();
        assert!(pos_rect > pos_text, "rect should have moved after text");
    }

    #[test]
    fn customizer_more_mode_filters_collage_in_pin_reedit_and_adds_close_button() {
        let mut ov = CaptureOverlayMultiMonitor {
            customizer_more_mode: true,
            ..Default::default()
        };
        ov.scene.modeless_pin_edit = true;
        ov.toolbar_hidden = vec!["pin".to_string(), "beauty".to_string()];
        let anchor = RectF::from_xywh(600.0, 500.0, 32.0, 32.0);
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let (_, hits) = layout_toolbar_customizer(&ov, &ToolbarCustomizerPopupState::default(), anchor, mon);
        // 贴图二次编辑态不得误列 collage 或 pin，但保留 beauty 且必须带关闭 × 按钮
        assert!(hits.iter().any(|h| h.action == PopoverHitAction::CustomizerClose));
        assert!(hits.iter().any(|h| matches!(&h.action, PopoverHitAction::CustomizerInvokeMoreTool(id) if id == "beauty")));
        assert!(!hits.iter().any(|h| matches!(&h.action, PopoverHitAction::CustomizerInvokeMoreTool(id) if id == "collage" || id == "pin")));
    }
}
