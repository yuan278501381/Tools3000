//! 工具栏「更多工具 (More tools)」2 列快捷面板与 3 列分组卡片自定义面板 (`popover_customizer.rs`)。
//!
//! 像素级 1:1 复刻 `main:src/capture/CaptureToolbarCustomizer.cpp`：
//! - 模式 A (`more_mode == true`)：2 列「更多工具」快捷面板，列出当前主栏隐藏的工具与「多区拼图」，
//!   底部带图标 + 右箭头「自定义工具栏 & 快捷键」入口；
//! - 模式 B (`more_mode == false`)：外圆角 `14*s` 的 3 列微圆角轻卡分组面板（绘图标注 / 强调与编辑 / 识别与输出）：
//!   - 顶栏一行并置标题「自定义工具栏 & 快捷键」与 3 档 Apple 分段预设条（**全显 | 标准 | 精简**）与关闭 `×`；
//!   - 3 列独立轻卡容器（浅色 `white@0.84` + `slate900@0.068` 细边，深色 `white@0.052` + `white@0.085` 细边，
//!     高对比度 WCAG AAA 实底强边）；
//!   - 已开启工具行常态 **100% 透明底**（彻底清除刺眼饱和蓝底块），仅悬停呈现柔和 `hover_bg`；
//!   - 6 点拖拽抓手仅悬停时显示，右侧 `26*s` 勾选区按下不触发拖拽防手抖误排序；
//!   - 已开启项右侧仅绘利落主题蓝对勾（悬停轻浮柔晕），隐藏项绘制空心细圆环（悬停圈内显 `+` 号）；
//!   - 底栏左侧「编辑快捷键」精致纯白微浮胶囊就地打开原生 `CaptureBindingPopup`（**绝不退出截屏**），
//!     右侧「重置」保持轻量次级灰字。

use std::cell::RefCell;

use t3k_capture_grab::OverlayModeKind;
use t3k_capture_markup::{PopupRect, ToolbarCustomizerPopupState};
use t3k_graphics::{ColorF, MonitorWorkArea, PointF, RectF, RectI, ThemePalette, VectorIconId};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1RenderTarget};
use windows_numerics::Vector2;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::binding_popup::{BindingScope, schedule_open_binding_popup};
use crate::capture::live_window::popover_types::{
    PopoverHitAction, PopoverHitItem, PopupClickOutcome, icon_slot_for_optical_size,
    resolve_anchored_popup_rect,
};
use crate::capture::live_window::popover_widgets::{
    draw_popover_divider_themed_d2d, draw_segmented_active_card_themed_d2d,
    draw_segmented_track_themed_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarPreset, command_for_tool_id, customizer_card_group, hidden_ids_for_preset,
    icon_for_tool_id, localized_label_for_tool_id, normalize_toolbar_order, reorder_toolbar_order,
    save_toolbar_custom_config, toggle_toolbar_hidden,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 右侧独立勾选点击热区宽度（DIP，1:1 对齐 `main:CaptureToolbarCustomizer.cpp:200`）。
const CUSTOMIZER_TOGGLE_ZONE_WIDTH_DIP: f32 = 26.0;

/// 自定义面板内拖拽排序状态机（1:1 对齐 `main:CaptureToolbarCustomizer.cpp:785-907`）。
#[derive(Debug, Clone, Default)]
pub struct CustomizerDragState {
    pub pointer_down: bool,
    pub pressed_toggle: bool,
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

/// 纯函数（防回退契约）：计算自定义面板工具行背景色（1:1 对齐 `main:CaptureToolbarCustomizer.cpp:547-550`）。
/// 已开启项常态必须 100% 透明，仅在悬停且非拖拽态呈现柔和 `hover_bg`。
#[inline]
pub fn resolve_customizer_row_bg(hovered: bool, is_dragging: bool, palette: &ThemePalette) -> ColorF {
    if hovered && !is_dragging {
        palette.hover_bg
    } else {
        ColorF::rgba(0.0, 0.0, 0.0, 0.0)
    }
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

#[inline]
fn is_ui_compact_cjk() -> bool {
    matches!(
        OverlayI18n::global().current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    )
}

fn customizer_tool_display_label(id: &str, watermark_enabled: bool) -> String {
    if id == "watermark" && watermark_enabled {
        return OverlayI18n::global().tr("截图水印 · 开", "Watermark · On");
    }
    localized_label_for_tool_id(id)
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
            let line_y = if insert_after {
                h.rect.bottom + 0.5
            } else {
                h.rect.top - 0.5
            };
            let ind = RectF::new(h.rect.left + 6.0, line_y - 1.15, h.rect.right - 6.0, line_y + 1.15);
            best = Some((dist, target_idx, ind));
        }
    }
    best.map(|(_, idx, rc)| (idx, rc))
}

/// 自定义面板内按下左键：命中 3 列自定义行时启动候选拖拽排序。
/// 命中右侧 `26*s` 勾选圆环/对勾区时设置 `pressed_toggle = true` 严禁触发拖拽排序（1:1 对齐 `main`）。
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
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let order = normalize_toolbar_order(&ov.toolbar_order);
    let toggle_w = CUSTOMIZER_TOGGLE_ZONE_WIDTH_DIP * scale;
    for h in &hits {
        if let PopoverHitAction::CustomizerToggleTool(ref id) = h.action
            && h.rect.contains_point(p)
        {
            let pressed_toggle = p.x >= (h.rect.right - toggle_w);
            let src_idx = order.iter().position(|x| x == id);
            CUSTOMIZER_DRAG_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.pointer_down = true;
                st.pressed_toggle = pressed_toggle;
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
    let (is_down, pressed_toggle) =
        CUSTOMIZER_DRAG_STATE.with(|s| {
            let b = s.borrow();
            (b.pointer_down, b.pressed_toggle)
        });
    if !is_down || ov.customizer_more_mode {
        return false;
    }
    if pressed_toggle {
        return true;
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

/// 1:1 计算 `ToolbarCustomizer`（2 列 More tools 模式 或 3 列分组卡片完整自定义模式）布局与热区。
pub fn layout_toolbar_customizer(
    ov: &CaptureOverlayMultiMonitor,
    _state: &ToolbarCustomizerPopupState,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let compact = is_ui_compact_cjk();
    let i18n = OverlayI18n::global();
    let order = normalize_toolbar_order(&ov.toolbar_order);
    let base_scale = mon.dpi_scale.clamp(0.85, 5.0);

    if ov.customizer_more_mode {
        let mut hidden_items: Vec<String> = order
            .iter()
            .filter(|id| {
                ov.toolbar_hidden.iter().any(|h| h == *id)
                    && is_tool_enabled_for_more_panel(id, ov.scene.mode, ov.scene.modeless_pin_edit)
            })
            .cloned()
            .collect();
        if is_tool_enabled_for_more_panel("collage", ov.scene.mode, ov.scene.modeless_pin_edit) {
            hidden_items.insert(0, "collage".to_string());
        }

        let item_count = hidden_items.len();
        let cols = if item_count <= 12 { 2usize } else { 3usize };
        let rows = item_count.div_ceil(cols).max(1);
        let cell_w_dip = if compact { 122.0 } else { 166.0 };
        let cell_h_dip = 34.0;
        let panel_w_dip = 20.0 + (cols as f32) * cell_w_dip + ((cols - 1) as f32) * 6.0;
        let panel_h_dip = 8.0 + 30.0 + 8.0 + (rows as f32) * cell_h_dip + 8.0 + 32.0 + 6.0;
        let scale = base_scale
            .min((mon.bounds.width() - 16.0).max(120.0) / (panel_w_dip + 16.0))
            .min((mon.bounds.height() - 16.0).max(120.0) / (panel_h_dip + 16.0))
            .max(0.5);

        let pad_x = 10.0 * scale;
        let pad_y = 8.0 * scale;
        let header_h = 30.0 * scale;
        let col_w = cell_w_dip * scale;
        let col_gap = 6.0 * scale;
        let row_h = cell_h_dip * scale;
        let w = panel_w_dip * scale;
        let h = panel_h_dip * scale;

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
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(
                pr.right - pad_x - 26.0 * scale,
                pr.top + pad_y + 2.0 * scale,
                26.0 * scale,
                header_h - 4.0 * scale,
            ),
            PopoverHitAction::CustomizerClose,
            "x",
            false,
        ));
        let grid_top = pr.top + pad_y + header_h + 8.0 * scale;
        for (idx, id) in hidden_items.iter().enumerate() {
            let r = idx / cols;
            let c = idx % cols;
            let x = pr.left + pad_x + (c as f32) * (col_w + col_gap);
            let y = grid_top + (r as f32) * row_h;
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(x, y, col_w, row_h),
                PopoverHitAction::CustomizerInvokeMoreTool(id.clone()),
                customizer_tool_display_label(id, ov.watermark_enabled),
                false,
            ));
        }
        let footer_y = pr.bottom - 38.0 * scale;
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(pr.left + pad_x, footer_y, w - pad_x * 2.0, 32.0 * scale),
            PopoverHitAction::CustomizerEnterFullMode,
            i18n.tr("自定义工具栏 & 快捷键", "Customize Toolbar & Shortcuts"),
            false,
        ));
        return (pr, hits);
    }

    // 模式 B：1:1 复刻 `main:CaptureToolbarCustomizer.cpp:104-215` 3 列分组卡片自定义面板
    let mut groups: [Vec<String>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for id in &order {
        groups[customizer_card_group(id).min(2)].push(id.clone());
    }
    let max_group_rows = groups.iter().map(Vec::len).max().unwrap_or(1);
    let cell_w_dip = if compact { 138.0 } else { 175.0 };
    let cell_h_dip = 31.0;
    let group_h_dip = 22.0;
    let panel_w_dip = 20.0 + 3.0 * cell_w_dip + 2.0 * 6.0;
    let panel_h_dip =
        8.0 + 30.0 + 8.0 + group_h_dip + (max_group_rows as f32) * cell_h_dip + 8.0 + 32.0 + 6.0;
    let scale = base_scale
        .min((mon.bounds.width() - 16.0).max(200.0) / (panel_w_dip + 16.0))
        .min((mon.bounds.height() - 16.0).max(160.0) / (panel_h_dip + 16.0))
        .max(0.5);

    let pad_x = 10.0 * scale;
    let pad_y = 8.0 * scale;
    let header_h = 30.0 * scale;
    let col_w = cell_w_dip * scale;
    let col_gap = 6.0 * scale;
    let row_h = cell_h_dip * scale;
    let w = panel_w_dip * scale;
    let h = panel_h_dip * scale;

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
    let header_left = pr.left + pad_x;
    let header_right = pr.right - pad_x;
    let header_top = pr.top + pad_y;
    let header_bottom = header_top + header_h;
    let ctrl_y = header_top + 2.0 * scale;
    let ctrl_b = header_bottom - 2.0 * scale;

    // 1. 顶栏右上角关闭按钮
    let close_rc = RectF::new(header_right - 26.0 * scale, ctrl_y, header_right, ctrl_b);
    hits.push(PopoverHitItem::simple(
        close_rc,
        PopoverHitAction::CustomizerClose,
        "x",
        false,
    ));

    // 2. 顶栏同行 Apple 3 档分段预设条（严格 1:1 `main` 顺序：全显 | 标准 | 精简）
    let presets = [
        (CaptureToolbarPreset::Full, i18n.tr("全显", "All")),
        (CaptureToolbarPreset::Standard, i18n.tr("标准", "Std")),
        (CaptureToolbarPreset::Minimal, i18n.tr("精简", "Lite")),
    ];
    let seg_w = (if compact { 44.0 } else { 60.0 }) * scale;
    let seg_right = close_rc.left - 12.0 * scale;
    let seg_left = seg_right - 3.0 * seg_w;
    for (i, (preset, lbl)) in presets.into_iter().enumerate() {
        let mut expected = hidden_ids_for_preset(preset);
        expected.sort();
        let mut cur_h = ov.toolbar_hidden.clone();
        cur_h.sort();
        hits.push(PopoverHitItem::simple(
            RectF::new(
                seg_left + (i as f32) * seg_w,
                ctrl_y + scale,
                seg_left + ((i + 1) as f32) * seg_w,
                ctrl_b - scale,
            ),
            PopoverHitAction::CustomizerPreset(preset),
            lbl,
            cur_h == expected,
        ));
    }

    // 3. 3 列分组轻卡内工具矩阵（gridTop = headerBottom + (8 + 22) * s）
    let grid_top = header_bottom + (8.0 + group_h_dip) * scale;
    for (g_idx, ids) in groups.iter().enumerate() {
        let gx = header_left + (g_idx as f32) * (col_w + col_gap);
        for (r_idx, id) in ids.iter().enumerate() {
            let ry = grid_top + (r_idx as f32) * row_h;
            let visible = !ov.toolbar_hidden.iter().any(|h| h == id);
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(gx, ry, col_w, row_h),
                PopoverHitAction::CustomizerToggleTool(id.clone()),
                customizer_tool_display_label(id, ov.watermark_enabled),
                visible,
            ));
        }
    }

    // 4. 底栏左侧「编辑快捷键」微浮次级胶囊 + 右侧轻量「重置」按钮
    let footer_y = pr.bottom - 38.0 * scale;
    let edit_w = (if compact { 118.0 } else { 132.0 }) * scale;
    let reset_w = (if compact { 54.0 } else { 104.0 }) * scale;
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(header_left, footer_y, edit_w, 32.0 * scale),
        PopoverHitAction::CustomizerEditShortcuts,
        i18n.tr("编辑快捷键", "Edit shortcuts"),
        false,
    ));
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(header_right - reset_w, footer_y, reset_w, 32.0 * scale),
        PopoverHitAction::CustomizerReset,
        i18n.tr("重置", "Reset"),
        false,
    ));

    (pr, hits)
}

/// 绘制「更多工具」或「自定义工具栏 & 快捷键」内容（1:1 复刻 `main:CaptureToolbarCustomizer.cpp:400-630`）。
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
    let is_dark = palette.is_dark;
    let is_hc = palette.is_high_contrast;
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };

    let pad_x = 10.0 * scale;
    let pad_y = 8.0 * scale;
    let header_h = 30.0 * scale;
    let header_left = panel_local.left + pad_x;
    let header_right = panel_local.right - pad_x;
    let header_top = panel_local.top + pad_y;
    let header_bottom = header_top + header_h;
    let inset = 7.0 * scale;
    let footer_y = panel_local.bottom - 38.0 * scale;

    let title_font_px = (13.2 * scale).max(11.8);
    let body_font_px = (12.4 * scale).max(11.8);
    let sub_font_px = (11.8 * scale).max(11.8);

    // 解析顶栏分段条左界（供标题精准防截断）与底栏起止坐标
    let mut preset_bounds: Option<RectF> = None;
    let mut close_local = RectF::default();
    let mut edit_local = RectF::default();
    let mut reset_local = RectF::default();
    for h in hits {
        let lr = to_local(h.rect);
        match h.action {
            PopoverHitAction::CustomizerClose => close_local = lr,
            PopoverHitAction::CustomizerEditShortcuts | PopoverHitAction::CustomizerEnterFullMode => {
                edit_local = lr;
            }
            PopoverHitAction::CustomizerReset => reset_local = lr,
            PopoverHitAction::CustomizerPreset(_) => {
                preset_bounds = Some(match preset_bounds {
                    Some(prev) => RectF::new(
                        prev.left.min(lr.left),
                        prev.top.min(lr.top),
                        prev.right.max(lr.right),
                        prev.bottom.max(lr.bottom),
                    ),
                    None => lr,
                });
            }
            _ => {}
        }
    }

    // 1. 顶栏标题
    let title = if more_mode {
        i18n.tr("更多工具", "More tools")
    } else {
        i18n.tr("自定义工具栏 & 快捷键", "Customize Toolbar & Shortcuts")
    };
    let title_right = if more_mode {
        if close_local.is_valid() {
            close_local.left - 6.0 * scale
        } else {
            header_right - 28.0 * scale
        }
    } else if let Some(pb) = preset_bounds {
        pb.left - 10.0 * scale
    } else {
        header_right - 160.0 * scale
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &title,
        RectF::new(header_left + inset, header_top, title_right, header_bottom),
        palette.primary_text,
        title_font_px,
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

    // 底部分隔线
    draw_popover_divider_themed_d2d(
        rt,
        header_left + inset,
        header_right - inset,
        footer_y - 4.0 * scale,
        scale,
        palette,
    );

    if !more_mode {
        // 2. 顶部同行 Apple/Linear 风格微凹分段预设轨道
        if let Some(pb) = preset_bounds {
            let track_rc = RectF::new(
                pb.left - 2.5 * scale,
                pb.top - 2.0 * scale,
                pb.right + 2.5 * scale,
                pb.bottom + 2.0 * scale,
            );
            draw_segmented_track_themed_d2d(rt, track_rc, 8.5 * scale, scale, palette);
        }

        // 3. 三列现代微圆角轻卡底槽（正向提亮浅色雪白轻卡 / 深色轻透卡片 / 高对比度实底强边）
        let card_bg = if is_hc {
            palette.panel_bg
        } else if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.052)
        } else {
            ColorF::rgba(1.0, 1.0, 1.0, 0.84)
        };
        let card_rim = if is_hc {
            palette.panel_border
        } else if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.085)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.068)
        };
        let group_titles = [
            i18n.tr("绘图标注", "Annotate"),
            i18n.tr("强调与编辑", "Effects & edits"),
            i18n.tr("识别与输出", "Capture & share"),
        ];
        let col_gap = 6.0 * scale;
        let col_w = ((header_right - header_left) - 2.0 * col_gap) / 3.0;
        let card_top = header_bottom + 4.0 * scale;
        let card_bottom = footer_y - 8.0 * scale;
        let card_rim_w = if is_hc { (1.25 * scale).max(1.25) } else { 0.85 * scale };

        for (i, gt) in group_titles.iter().enumerate() {
            let left = header_left + (i as f32) * (col_w + col_gap);
            let card_rc = RectF::new(left, card_top, left + col_w, card_bottom);
            let rr = rounded_rect(rect_f_to_d2d(card_rc), 10.0 * scale);
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_bg), None) } {
                unsafe {
                    rt.FillRoundedRectangle(&rr, &br);
                }
            }
            if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_rim), None) } {
                unsafe {
                    rt.DrawRoundedRectangle(&rr, &rb, card_rim_w, None);
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                gt,
                RectF::new(
                    left + 10.0 * scale,
                    card_top + 3.0 * scale,
                    left + col_w - 6.0 * scale,
                    card_top + 24.0 * scale,
                ),
                palette.muted_text,
                sub_font_px,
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

        // 4. 底部中段极简提示（避让左右按钮）
        if edit_local.is_valid() && reset_local.is_valid() && reset_local.left > edit_local.right + 16.0 * scale {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &i18n.tr("点击显隐 · 拖动排序", "Click to toggle · Drag to reorder"),
                RectF::new(
                    edit_local.right + 4.0 * scale,
                    footer_y,
                    reset_local.left - 4.0 * scale,
                    reset_local.bottom,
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
    }

    let drag_snap = CUSTOMIZER_DRAG_STATE.with(|c| c.borrow().clone());
    let round_stroke = gfx.get_or_create_round_stroke_style();
    let check_hover_bg = if is_hc {
        palette.accent_soft_bg
    } else if is_dark {
        palette.accent.with_alpha(0.22)
    } else {
        palette.accent.with_alpha(0.12)
    };
    let hidden_ring_col = if is_hc {
        palette.muted_text
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.22)
    } else {
        ColorF::rgba(100.0 / 255.0, 116.0 / 255.0, 139.0 / 255.0, 0.30)
    };
    let pill_shadow = if is_dark {
        ColorF::rgba(0.0, 0.0, 0.0, 0.30)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.085)
    };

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
                            &rounded_rect(rect_f_to_d2d(local_rc), 7.0 * scale),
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
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionClose,
                    slot,
                    if hovered {
                        palette.icon_hover
                    } else {
                        palette.secondary_text
                    },
                    None,
                );
            }
            PopoverHitAction::CustomizerPreset(_) => {
                if h.is_selected {
                    draw_segmented_active_card_themed_d2d(rt, local_rc, 6.5 * scale, scale, palette);
                } else if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 6.5 * scale),
                            &br,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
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
                let is_hidden = !is_more && !h.is_selected;
                let hot = hovered && !drag_snap.dragging;
                let is_drag_source = !is_more && drag_snap.dragging && drag_snap.drag_tool_id == *id;
                let alpha_mul = if is_drag_source { 0.45 } else { 1.0 };

                // 1:1 复刻 `main:CaptureToolbarCustomizer.cpp:547-550`：已开启项常态 100% 透明底，仅悬停浮起 hoverBg
                let row_bg_rc = RectF::new(
                    local_rc.left + 3.0 * scale,
                    local_rc.top + 1.0 * scale,
                    local_rc.right - 3.0 * scale,
                    local_rc.bottom - 1.0 * scale,
                );
                let bg = resolve_customizer_row_bg(hovered, drag_snap.dragging, palette);
                if bg.a > 0.005
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
                {
                    let rr = rounded_rect(rect_f_to_d2d(row_bg_rc), 7.5 * scale);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                    }
                    if is_hc
                        && let Ok(rb) = unsafe {
                            rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_hover_border), None)
                        }
                    {
                        unsafe {
                            rt.DrawRoundedRectangle(&rr, &rb, (1.1 * scale).max(1.0), None);
                        }
                    }
                }

                // 6 点拖拽抓手：严格仅悬停交互时显现，常态 0 噪点（1:1 `main:L556-561`）
                let cy = (local_rc.top + local_rc.bottom) * 0.5;
                if !is_more && hot
                    && let Ok(dot_br) = unsafe {
                        rt.CreateSolidColorBrush(&color_to_d2d(palette.grip_dot_idle), None)
                    }
                {
                    let dr = 0.85 * scale;
                    for dy_i in [-1, 0, 1] {
                        let dy = cy + (dy_i as f32) * 3.2 * scale;
                        for dx_f in [-1.0f32, 1.0f32] {
                            unsafe {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 {
                                            x: local_rc.left + (7.5 + 1.4 * dx_f) * scale,
                                            y: dy,
                                        },
                                        radiusX: dr,
                                        radiusY: dr,
                                    },
                                    &dot_br,
                                );
                            }
                        }
                    }
                }

                let icon_base = if is_hidden && !hot {
                    palette.muted_text
                } else if hot {
                    palette.icon_hover
                } else {
                    palette.icon_default
                };
                let text_base = if is_hidden && !hot {
                    palette.secondary_text
                } else {
                    palette.primary_text
                };
                let icon_ink = icon_base.scale_alpha(alpha_mul);
                let text_ink = text_base.scale_alpha(alpha_mul);

                let icon_x = local_rc.left + (if is_more { 16.0 } else { 23.0 }) * scale;
                let ic_slot = icon_slot_for_optical_size(PointF::new(icon_x, cy), 15.0 * scale);
                render_vector_icon_d2d(gfx, rt, icon_for_tool_id(id), ic_slot, icon_ink, None);

                let toggle_left = local_rc.right - CUSTOMIZER_TOGGLE_ZONE_WIDTH_DIP * scale;
                let text_right = if is_more {
                    local_rc.right - 6.0 * scale
                } else {
                    toggle_left
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(icon_x + 15.0 * scale, local_rc.top, text_right, local_rc.bottom),
                    text_ink,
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

                // 右侧状态指示（1:1 `main:L575-593`）：
                // 已开启常态仅绘利落蓝对勾，悬停浮柔晕；隐藏态绘空心细圆环，悬停圈内显 `+` 号
                if !is_more {
                    let bx = (toggle_left + local_rc.right) * 0.5 - 2.0 * scale;
                    let badge_r = 7.8 * scale;
                    if !is_hidden {
                        if hot
                            && let Ok(hb) = unsafe {
                                rt.CreateSolidColorBrush(&color_to_d2d(check_hover_bg), None)
                            }
                        {
                            unsafe {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { x: bx, y: cy },
                                        radiusX: badge_r,
                                        radiusY: badge_r,
                                    },
                                    &hb,
                                );
                            }
                        }
                        if let Ok(ck) = unsafe {
                            rt.CreateSolidColorBrush(
                                &color_to_d2d(palette.accent_text.scale_alpha(alpha_mul)),
                                None,
                            )
                        } {
                            let p1 = Vector2 { x: bx - 3.6 * scale, y: cy + 0.2 * scale };
                            let p2 = Vector2 { x: bx - 1.0 * scale, y: cy + 2.8 * scale };
                            let p3 = Vector2 { x: bx + 3.9 * scale, y: cy - 2.6 * scale };
                            unsafe {
                                rt.DrawLine(p1, p2, &ck, 1.75 * scale, round_stroke.as_ref());
                                rt.DrawLine(p2, p3, &ck, 1.75 * scale, round_stroke.as_ref());
                            }
                        }
                    } else if hot {
                        if let Ok(rb) = unsafe {
                            rt.CreateSolidColorBrush(&color_to_d2d(hidden_ring_col), None)
                        } {
                            unsafe {
                                rt.DrawEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { x: bx, y: cy },
                                        radiusX: badge_r,
                                        radiusY: badge_r,
                                    },
                                    &rb,
                                    1.0 * scale,
                                    None,
                                );
                            }
                        }
                        let plus_col = if is_hc { palette.primary_text } else { palette.secondary_text };
                        if let Ok(pb) =
                            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(plus_col), None) }
                        {
                            unsafe {
                                rt.DrawLine(
                                    Vector2 { x: bx - 3.4 * scale, y: cy },
                                    Vector2 { x: bx + 3.4 * scale, y: cy },
                                    &pb,
                                    1.35 * scale,
                                    round_stroke.as_ref(),
                                );
                                rt.DrawLine(
                                    Vector2 { x: bx, y: cy - 3.4 * scale },
                                    Vector2 { x: bx, y: cy + 3.4 * scale },
                                    &pb,
                                    1.35 * scale,
                                    round_stroke.as_ref(),
                                );
                            }
                        }
                    } else if let Ok(rb) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(hidden_ring_col.scale_alpha(alpha_mul)),
                            None,
                        )
                    } {
                        let idle_r = badge_r - 0.8 * scale;
                        unsafe {
                            rt.DrawEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { x: bx, y: cy },
                                    radiusX: idle_r,
                                    radiusY: idle_r,
                                },
                                &rb,
                                1.0 * scale,
                                None,
                            );
                        }
                    }
                }
            }
            PopoverHitAction::CustomizerEnterFullMode => {
                if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 8.0 * scale),
                            &br,
                        );
                    }
                }
                let cy = (local_rc.top + local_rc.bottom) * 0.5;
                let ic = icon_slot_for_optical_size(
                    PointF::new(local_rc.left + 16.0 * scale, cy),
                    15.0 * scale,
                );
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::PropTextStyleMenu,
                    ic,
                    if hovered {
                        palette.accent_text
                    } else {
                        palette.icon_default
                    },
                    None,
                );
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(
                        local_rc.left + 33.0 * scale,
                        local_rc.top,
                        local_rc.right - 22.0 * scale,
                        local_rc.bottom,
                    ),
                    palette.primary_text,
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
                if let Ok(ch) = unsafe {
                    rt.CreateSolidColorBrush(&color_to_d2d(palette.secondary_text), None)
                } {
                    let cx = local_rc.right - 14.0 * scale;
                    unsafe {
                        rt.DrawLine(
                            Vector2 { x: cx - 2.0 * scale, y: cy - 3.0 * scale },
                            Vector2 { x: cx + scale, y: cy },
                            &ch,
                            1.25 * scale,
                            round_stroke.as_ref(),
                        );
                        rt.DrawLine(
                            Vector2 { x: cx + scale, y: cy },
                            Vector2 { x: cx - 2.0 * scale, y: cy + 3.0 * scale },
                            &ch,
                            1.25 * scale,
                            round_stroke.as_ref(),
                        );
                    }
                }
            }
            PopoverHitAction::CustomizerEditShortcuts => {
                // 1:1 `main:L498-518`：精致纯白微浮次级胶囊按钮
                let pill_rc = RectF::new(
                    local_rc.left,
                    local_rc.top + 2.0 * scale,
                    local_rc.right,
                    local_rc.bottom - 2.0 * scale,
                );
                if !is_hc
                    && let Ok(sh) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pill_shadow), None) }
                {
                    let sh_rc = RectF::new(
                        pill_rc.left,
                        pill_rc.top + 0.9 * scale,
                        pill_rc.right,
                        pill_rc.bottom + 1.1 * scale,
                    );
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), 8.0 * scale), &sh);
                    }
                }
                let fill_col = if is_hc {
                    if hovered { palette.chip_hover_bg } else { palette.chip_bg }
                } else if is_dark {
                    if hovered {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.145)
                    } else {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.085)
                    }
                } else if hovered {
                    ColorF::rgba(1.0, 1.0, 1.0, 1.0)
                } else {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.92)
                };
                let rim_col = if is_hc {
                    if hovered { palette.accent_border } else { palette.chip_border }
                } else if is_dark {
                    if hovered {
                        palette.accent_text.with_alpha(0.42)
                    } else {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.15)
                    }
                } else if hovered {
                    palette.accent.with_alpha(0.38)
                } else {
                    ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.11)
                };
                let rr = rounded_rect(rect_f_to_d2d(pill_rc), 8.0 * scale);
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fill_col), None) } {
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                    }
                }
                if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
                    unsafe {
                        rt.DrawRoundedRectangle(
                            &rr,
                            &rb,
                            if is_hc {
                                (1.25 * scale).max(1.25)
                            } else if hovered {
                                0.95 * scale
                            } else {
                                0.85 * scale
                            },
                            None,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    pill_rc,
                    if hovered {
                        palette.accent_text
                    } else {
                        palette.primary_text
                    },
                    body_font_px,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ..Default::default()
                    },
                );
            }
            PopoverHitAction::CustomizerReset => {
                // 1:1 `main:L494-496`：轻量次级文本按钮，常态灰字不抢戏，悬停轻浮底色并提亮
                if hovered
                    && let Ok(br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 7.5 * scale),
                            &br,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
                    if hovered {
                        palette.primary_text
                    } else {
                        palette.secondary_text
                    },
                    body_font_px,
                    TextWeight::Medium,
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

    // 拖拽排序视觉反馈：目标强调蓝插入线 + 跟随光标微晶浮影卡
    if !more_mode && drag_snap.dragging && !drag_snap.drag_tool_id.is_empty() {
        if drag_snap.drop_indicator_rect.is_valid()
            && let Ok(accent_br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        {
            let ind_local = to_local(drag_snap.drop_indicator_rect);
            let cy = (ind_local.top + ind_local.bottom) * 0.5;
            unsafe {
                rt.FillRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(ind_local), 1.15 * scale),
                    &accent_br,
                );
                let r = 2.4 * scale;
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: ind_local.left, y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &accent_br,
                );
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: ind_local.right, y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &accent_br,
                );
            }
        }
        let gw = 136.0 * scale;
        let gh = 26.0 * scale;
        let ghost_local = RectF::from_xywh(
            drag_snap.current_pt.x + origin_offset.0 - gw * 0.5,
            drag_snap.current_pt.y + origin_offset.1 - gh * 0.5,
            gw,
            gh,
        );
        if let Ok(gbg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg.with_alpha(0.96)), None)
        } && let Ok(gbd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        {
            let rr = rounded_rect(rect_f_to_d2d(ghost_local), 8.0 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rr, &gbg);
                rt.DrawRoundedRectangle(&rr, &gbd, 1.2 * scale, None);
            }
        }
        let gic = icon_slot_for_optical_size(
            PointF::new(
                ghost_local.left + 15.0 * scale,
                (ghost_local.top + ghost_local.bottom) * 0.5,
            ),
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
            RectF::new(
                ghost_local.left + 28.0 * scale,
                ghost_local.top,
                ghost_local.right - 6.0 * scale,
                ghost_local.bottom,
            ),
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
            // 1:1 复刻 `main:CaptureToolbarPanelInput.cpp:15-24`：
            // 绝不退出截屏，仅收起自定义面板并就地弹出原生 `CaptureBindingPopup` 快捷键编辑浮窗！
            cancel_customizer_drag();
            let owner = HWND(ov.hwnd_raw as *mut std::ffi::c_void);
            let anchor_f = if ov.popup_anchor_rect.is_valid() {
                ov.popup_anchor_rect
            } else {
                ov.scene.primary_toolbar_rect
            };
            let anchor_i = RectI::new(
                anchor_f.left.round() as i32,
                anchor_f.top.round() as i32,
                anchor_f.right.round() as i32,
                anchor_f.bottom.round() as i32,
            );
            let scope = if ov.scene.mode == OverlayModeKind::RecordRegion {
                BindingScope::Record
            } else if ov.collage.active() {
                BindingScope::Collage
            } else if ov.is_long_canvas_session {
                BindingScope::Scroll
            } else {
                BindingScope::Shot
            };
            ov.close_all_popups(false);
            if !owner.0.is_null() {
                schedule_open_binding_popup(owner, scope, anchor_i);
            }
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
    use t3k_graphics::SurfaceMaterial;

    #[test]
    fn customizer_enabled_row_idle_background_is_strictly_transparent() {
        for (dark, hc) in [(false, false), (true, false), (false, true), (true, true)] {
            let pal = ThemePalette::resolve_for_state(dark, hc, SurfaceMaterial::PurePorcelain, "blue");
            let idle = resolve_customizer_row_bg(false, false, &pal);
            assert_eq!(idle.a, 0.0, "idle row must be 100% transparent (dark={dark}, hc={hc})");
            let hover = resolve_customizer_row_bg(true, false, &pal);
            assert!(hover.a > 0.0, "hovered row should show hover_bg");
            let dragging = resolve_customizer_row_bg(true, true, &pal);
            assert_eq!(dragging.a, 0.0, "dragging state suppresses hover fill");
        }
    }

    #[test]
    fn customizer_header_presets_match_main_order_and_inline_with_close() {
        let ov = CaptureOverlayMultiMonitor {
            customizer_more_mode: false,
            ..Default::default()
        };
        let anchor = RectF::from_xywh(600.0, 500.0, 32.0, 32.0);
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let (_, hits) = layout_toolbar_customizer(&ov, &ToolbarCustomizerPopupState::default(), anchor, mon);

        let presets: Vec<CaptureToolbarPreset> = hits
            .iter()
            .filter_map(|h| match h.action {
                PopoverHitAction::CustomizerPreset(p) => Some(p),
                _ => None,
            })
            .collect();
        assert_eq!(
            presets,
            vec![
                CaptureToolbarPreset::Full,
                CaptureToolbarPreset::Standard,
                CaptureToolbarPreset::Minimal
            ],
            "preset order must match main: Full | Standard | Minimal"
        );
        let close_hit = hits
            .iter()
            .find(|h| h.action == PopoverHitAction::CustomizerClose)
            .unwrap();
        let first_preset = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::CustomizerPreset(_)))
            .unwrap();
        assert!(
            (first_preset.rect.top - close_hit.rect.top).abs() <= 4.0,
            "preset segmented bar must share the top header row with the close button"
        );
    }

    #[test]
    fn customizer_toggle_zone_blocks_accidental_drag_reorder() {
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
        let rect_hit = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerToggleTool(id) if id == "rect"))
            .unwrap();

        // 在右侧勾选区按下并小幅抖动 10px -> 不应进入拖拽排序态
        let tx = (rect_hit.rect.right - 8.0) as i32;
        let ty = rect_hit.rect.center().y as i32;
        assert!(customizer_pointer_down(&ov, (tx, ty), anchor, mon));
        assert!(customizer_pointer_move(&ov, (tx, ty + 12), anchor, mon));
        assert!(!is_customizer_dragging());
        assert!(!customizer_pointer_up(&mut ov));
    }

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
        assert!(hits.iter().any(|h| h.action == PopoverHitAction::CustomizerEditShortcuts));

        let rect_hit = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerToggleTool(id) if id == "rect"))
            .unwrap();
        let text_hit = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerToggleTool(id) if id == "text"))
            .unwrap();

        let sx = (rect_hit.rect.left + 40.0) as i32;
        let sy = rect_hit.rect.center().y as i32;
        assert!(customizer_pointer_down(&ov, (sx, sy), anchor, mon));
        assert!(customizer_pointer_move(&ov, (sx + 2, sy), anchor, mon));
        assert!(!is_customizer_dragging());

        let tx = (text_hit.rect.left + 40.0) as i32;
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
        assert!(hits.iter().any(|h| h.action == PopoverHitAction::CustomizerClose));
        assert!(hits.iter().any(|h| matches!(&h.action, PopoverHitAction::CustomizerInvokeMoreTool(id) if id == "beauty")));
        assert!(!hits.iter().any(|h| matches!(&h.action, PopoverHitAction::CustomizerInvokeMoreTool(id) if id == "collage" || id == "pin")));
    }

    #[test]
    fn customizer_edit_shortcuts_closes_only_popover_and_keeps_capture_active() {
        let mut ov = CaptureOverlayMultiMonitor {
            active: true,
            customizer_more_mode: false,
            ..Default::default()
        };
        ov.set_active_popup(ActiveCapturePopup::ToolbarCustomizer(
            ToolbarCustomizerPopupState::default(),
        ));
        let outcome = apply_customizer_action(&mut ov, &PopoverHitAction::CustomizerEditShortcuts);
        assert_eq!(outcome, PopupClickOutcome::Consumed);
        assert!(ov.active, "editing shortcuts must NOT exit active capture");
        assert!(!ov.active_popup.is_open(), "customizer popover should close");
    }
}
