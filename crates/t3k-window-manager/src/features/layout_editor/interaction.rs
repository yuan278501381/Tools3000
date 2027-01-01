// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/interaction.rs — 全屏布局编辑器交互状态机（鼠标命中/分隔线拖拽/画布变换/快捷键）
// ─────────────────────────────────────────────────────────────────────────────

use super::state::{
    build_snap_targets, canvas_render_order, capture_zones_from_real_windows, clamp_canvas_zone,
    compute_grid_slicer_preview, grid_snapshot_to_canvas_zones, resolve_active_canvas_zone,
    snap_coord_to_targets, CanvasHandle, GridDividerHit, GridSlicerPreview,
    GRID_SLICER_SNAP_THRESHOLD_DIP, MAX_UNDO_STEPS, SNAP_THRESHOLD_DIP,
};
use super::win_host::{
    cursor_handle_for_kind, is_vk_down, ActiveDrag, DockButtonId, DockButtonRect, EditorSession,
    CURSOR_ARROW, CURSOR_HAND, CURSOR_SIZEALL, CURSOR_SIZENESW, CURSOR_SIZENS, CURSOR_SIZENWSE,
    CURSOR_SIZEWE, EDITOR_CURSOR_KIND, MIN_CANVAS_H, MIN_CANVAS_W,
};
use super::win_render::measure_dwrite_text_width;
use crate::core::config::ZoneLayoutType;
use crate::core::geometry::{clamp_finite_f32, clamp_finite_f64, clamp_i32_safe, NormalizedZone, RectI, ResolvedZone};
use crate::core::i18n::UiKey;
use std::sync::atomic::Ordering;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursor;
pub(super) enum ClickOutcome {
    None,
    Redraw,
    Save,
    Cancel,
}

impl EditorSession {
    pub(super) fn scale(&self) -> f32 {
        crate::core::ui_scale::effective_ui_scale_for_monitor(&self.ui_scale_pref, &self.monitor)
    }

    pub(super) fn work_w(&self) -> i32 {
        self.monitor.work_rect.width().max(1)
    }

    pub(super) fn work_h(&self) -> i32 {
        self.monitor.work_rect.height().max(1)
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(self.state.clone());
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.dirty = true;
    }

    fn show_toast(&mut self, msg: String) {
        self.status_toast = Some((msg, Instant::now()));
    }

    pub(super) fn resolved_zones(&self) -> Vec<ResolvedZone> {
        self.state.resolve(self.monitor.work_rect)
    }

    pub(super) fn local_rect(&self, screen_rect: RectI) -> RectI {
        let work = self.monitor.work_rect;
        RectI::new(
            screen_rect.left - work.left,
            screen_rect.top - work.top,
            screen_rect.right - work.left,
            screen_rect.bottom - work.top,
        )
    }

    /// 重建顶部可拖动玻璃悬浮控制舱按钮精确矩形（基于 DirectWrite 真实测宽自适应 16 种语言长度，永不裁切重叠）
    pub(super) fn rebuild_dock_geometry(&mut self, center_horizontally: bool) {
        let s = self.scale();
        let pad_x = (10.0 * s).round() as i32;
        let gap = (6.0 * s).round() as i32;
        let btn_h = (32.0 * s).round() as i32;
        let dock_h = (48.0 * s).round() as i32;
        let btn_top_off = (dock_h - btn_h) / 2;

        let lang = self.lang;
        let is_grid = self.state.mode == ZoneLayoutType::Grid;
        let measure_btn_w = |label: &str, bold: bool, min_dip: f32| -> i32 {
            let fmt_opt = if bold {
                self.surface.cache.dock_bold_fmt.as_ref()
            } else {
                self.surface.cache.dock_fmt.as_ref()
            };
            let measured = fmt_opt
                .and_then(|fmt| measure_dwrite_text_width(&self.surface.dwrite_factory, label, fmt))
                .unwrap_or_else(|| label.chars().count() as f32 * 8.2 * s);
            (measured + 22.0 * s).max(min_dip * s).ceil() as i32
        };

        let mut specs: Vec<(DockButtonId, String, i32, bool, bool, bool, bool)> = Vec::new();
        // (id, label, width_px, active, primary, accent_outline, disabled)
        specs.push((
            DockButtonId::DragGrip,
            String::new(),
            (22.0 * s).round() as i32,
            false,
            false,
            false,
            false,
        ));
        let lbl_grid = lang.text(UiKey::EdBtnGrid).to_string();
        specs.push((
            DockButtonId::ModeGrid,
            lbl_grid.clone(),
            measure_btn_w(&lbl_grid, is_grid, 56.0),
            is_grid,
            false,
            false,
            false,
        ));
        let lbl_canvas = lang.text(UiKey::EdBtnCanvas).to_string();
        specs.push((
            DockButtonId::ModeCanvas,
            lbl_canvas.clone(),
            measure_btn_w(&lbl_canvas, !is_grid, 68.0),
            !is_grid,
            false,
            false,
            false,
        ));
        let lbl_add_preset = if is_grid {
            lang.text(UiKey::EdBtnPreset)
        } else {
            lang.text(UiKey::EdBtnAddZone)
        }
        .to_string();
        specs.push((
            DockButtonId::AddOrPreset,
            lbl_add_preset.clone(),
            measure_btn_w(&lbl_add_preset, false, 68.0),
            false,
            false,
            false,
            false,
        ));
        let lbl_capture = lang.text(UiKey::EdBtnCaptureWins).to_string();
        specs.push((
            DockButtonId::CaptureWindows,
            lbl_capture.clone(),
            measure_btn_w(&lbl_capture, true, 102.0),
            false,
            false,
            true,
            false,
        ));
        specs.push((
            DockButtonId::GapMinus,
            "-".to_string(),
            (28.0 * s).round() as i32,
            false,
            false,
            false,
            self.state.zone_gap <= 0,
        ));
        specs.push((
            DockButtonId::GapPlus,
            "+".to_string(),
            (28.0 * s).round() as i32,
            false,
            false,
            false,
            self.state.zone_gap >= 48,
        ));
        let lbl_undo = lang.ed_btn_undo(self.undo_stack.len());
        specs.push((
            DockButtonId::Undo,
            lbl_undo.clone(),
            measure_btn_w(&lbl_undo, false, 74.0),
            false,
            false,
            false,
            self.undo_stack.is_empty(),
        ));
        let lbl_cancel = lang.text(UiKey::HubCancel).to_string();
        specs.push((
            DockButtonId::Cancel,
            lbl_cancel.clone(),
            measure_btn_w(&lbl_cancel, false, 58.0),
            false,
            false,
            false,
            false,
        ));
        let lbl_save = lang.text(UiKey::EdBtnSave).to_string();
        specs.push((
            DockButtonId::Save,
            lbl_save.clone(),
            measure_btn_w(&lbl_save, true, 72.0),
            false,
            true,
            false,
            false,
        ));

        let gap_label_w = (46.0 * s).round() as i32;
        let sep_w = (10.0 * s).round() as i32;
        let compute_total = |items: &[(DockButtonId, String, i32, bool, bool, bool, bool)]| -> i32 {
            let mut sum = pad_x * 2;
            for (i, sp) in items.iter().enumerate() {
                sum += sp.2;
                if sp.0 == DockButtonId::GapMinus {
                    sum += gap_label_w;
                }
                if matches!(
                    sp.0,
                    DockButtonId::DragGrip | DockButtonId::ModeCanvas | DockButtonId::Undo
                ) {
                    sum += sep_w;
                }
                if i + 1 < items.len() {
                    sum += gap;
                }
            }
            sum
        };

        let w = self.work_w();
        let h = self.work_h();
        let max_dock_w = (w - 24).max(320);
        let mut total_w = compute_total(&specs);
        // 极端窄屏 + 超长语种（如德语/俄语在 1024px 屏）兜底：按比例压缩文本按钮宽度保证整条 Dock 永不溢屏
        if total_w > max_dock_w {
            let fixed_w: i32 = specs
                .iter()
                .filter(|sp| matches!(sp.0, DockButtonId::DragGrip | DockButtonId::GapMinus | DockButtonId::GapPlus))
                .map(|sp| sp.2)
                .sum::<i32>()
                + (total_w - specs.iter().map(|sp| sp.2).sum::<i32>());
            let flex_w = (total_w - fixed_w).max(1);
            let avail_flex = (max_dock_w - fixed_w).max(120);
            let ratio = clamp_finite_f32(avail_flex as f32 / flex_w as f32, 0.55, 1.0);
            for sp in &mut specs {
                if !matches!(
                    sp.0,
                    DockButtonId::DragGrip | DockButtonId::GapMinus | DockButtonId::GapPlus
                ) {
                    sp.2 = ((sp.2 as f32) * ratio).floor().max(40.0 * s) as i32;
                }
            }
            total_w = compute_total(&specs);
        }
        if center_horizontally {
            self.dock_x = ((w - total_w) / 2).max(12);
        }
        self.dock_x = clamp_i32_safe(self.dock_x, 12, (w - total_w - 12).max(12));
        self.dock_y = clamp_i32_safe(self.dock_y, 12, (h - dock_h - 48).max(12));
        self.dock_rect = RectI::from_xywh(self.dock_x, self.dock_y, total_w, dock_h);

        let mut cursor_x = self.dock_x + pad_x;
        self.dock_buttons.clear();
        for (id, label, bw, active, primary, accent_outline, disabled) in specs {
            let rect = RectI::from_xywh(cursor_x, self.dock_y + btn_top_off, bw, btn_h);
            self.dock_buttons.push(DockButtonRect {
                id,
                rect,
                label,
                active,
                primary,
                accent_outline,
                disabled,
            });
            cursor_x += bw + gap;
            if id == DockButtonId::GapMinus {
                cursor_x += gap_label_w;
            }
            if matches!(
                id,
                DockButtonId::DragGrip | DockButtonId::ModeCanvas | DockButtonId::Undo
            ) {
                cursor_x += sep_w;
            }
        }
    }

    fn hit_test_dock_button(&self, lx: i32, ly: i32) -> Option<DockButtonId> {
        if !self.dock_rect.contains_point(lx, ly) {
            return None;
        }
        for btn in &self.dock_buttons {
            if btn.rect.contains_point(lx, ly) {
                return Some(btn.id);
            }
        }
        // 点击控制舱空白处也可拖动控制舱
        Some(DockButtonId::DragGrip)
    }

    /// 枚举当前 Grid 布局中所有真实可见的内部分割线（跨合并区的消除边不会返回）
    pub(super) fn compute_grid_dividers(&self) -> Vec<GridDividerHit> {
        if self.state.mode != ZoneLayoutType::Grid {
            return Vec::new();
        }
        let work = self.monitor.work_rect;
        let w = work.width().max(1) as f64;
        let h = work.height().max(1) as f64;
        let mut col_px = vec![0i32; self.state.columns + 1];
        let mut acc = 0.0f64;
        for c in 0..self.state.columns {
            acc += self.state.col_weights[c];
            col_px[c + 1] = ((acc / 100.0) * w).round() as i32;
        }
        let mut row_px = vec![0i32; self.state.rows + 1];
        let mut acc_r = 0.0f64;
        for r in 0..self.state.rows {
            acc_r += self.state.row_weights[r];
            row_px[r + 1] = ((acc_r / 100.0) * h).round() as i32;
        }

        let mut out = Vec::new();
        // 纵向分割线（列之间）
        for c in 0..self.state.columns.saturating_sub(1) {
            let mut r = 0usize;
            while r < self.state.rows {
                if self.state.cell_map[r][c] != self.state.cell_map[r][c + 1] {
                    let start_r = r;
                    while r < self.state.rows
                        && self.state.cell_map[r][c] != self.state.cell_map[r][c + 1]
                    {
                        r += 1;
                    }
                    out.push(GridDividerHit {
                        is_vertical: true,
                        track_index: c,
                        local_px: col_px[c + 1],
                        span_start_px: row_px[start_r],
                        span_end_px: row_px[r],
                    });
                } else {
                    r += 1;
                }
            }
        }
        // 横向分割线（行之间）
        for r in 0..self.state.rows.saturating_sub(1) {
            let mut c = 0usize;
            while c < self.state.columns {
                if self.state.cell_map[r][c] != self.state.cell_map[r + 1][c] {
                    let start_c = c;
                    while c < self.state.columns
                        && self.state.cell_map[r][c] != self.state.cell_map[r + 1][c]
                    {
                        c += 1;
                    }
                    out.push(GridDividerHit {
                        is_vertical: false,
                        track_index: r,
                        local_px: row_px[r + 1],
                        span_start_px: col_px[start_c],
                        span_end_px: col_px[c],
                    });
                } else {
                    c += 1;
                }
            }
        }
        out
    }

    fn hit_test_grid_divider(&self, lx: i32, ly: i32) -> Option<GridDividerHit> {
        let hit_r = ((10.0 * self.scale()).round() as i32).max(self.state.zone_gap / 2 + 6);
        for d in self.compute_grid_dividers() {
            if d.is_vertical {
                if (lx - d.local_px).abs() <= hit_r && ly >= d.span_start_px && ly <= d.span_end_px {
                    return Some(d);
                }
            } else if (ly - d.local_px).abs() <= hit_r && lx >= d.span_start_px && lx <= d.span_end_px {
                return Some(d);
            }
        }
        None
    }

    pub(super) fn active_canvas_zone(&self) -> Option<usize> {
        let drag_zone = match self.drag {
            Some(ActiveDrag::CanvasTransform { zone_idx, .. }) => Some(zone_idx),
            _ => None,
        };
        resolve_active_canvas_zone(
            self.state.mode,
            drag_zone,
            self.hovered_zone,
            self.selected_zone,
            self.state.canvas_zones.len(),
        )
    }

    fn hit_test_canvas_edge_or_corner(
        lr: RectI,
        lx: i32,
        ly: i32,
        edge_r: i32,
        corner_r: i32,
    ) -> Option<CanvasHandle> {
        if lx < lr.left - edge_r
            || lx > lr.right + edge_r
            || ly < lr.top - edge_r
            || ly > lr.bottom + edge_r
        {
            return None;
        }
        let near_l = (lx - lr.left).abs() <= corner_r;
        let near_r = (lx - lr.right).abs() <= corner_r;
        let near_t = (ly - lr.top).abs() <= corner_r;
        let near_b = (ly - lr.bottom).abs() <= corner_r;

        if near_l && near_t {
            return Some(CanvasHandle::NW);
        }
        if near_r && near_t {
            return Some(CanvasHandle::NE);
        }
        if near_l && near_b {
            return Some(CanvasHandle::SW);
        }
        if near_r && near_b {
            return Some(CanvasHandle::SE);
        }
        if (lx - lr.left).abs() <= edge_r && ly >= lr.top && ly <= lr.bottom {
            return Some(CanvasHandle::W);
        }
        if (lx - lr.right).abs() <= edge_r && ly >= lr.top && ly <= lr.bottom {
            return Some(CanvasHandle::E);
        }
        if (ly - lr.top).abs() <= edge_r && lx >= lr.left && lx <= lr.right {
            return Some(CanvasHandle::N);
        }
        if (ly - lr.bottom).abs() <= edge_r && lx >= lr.left && lx <= lr.right {
            return Some(CanvasHandle::S);
        }
        None
    }

    fn hit_test_canvas_handle(&self, lx: i32, ly: i32) -> Option<(usize, CanvasHandle)> {
        if self.state.mode != ZoneLayoutType::Canvas {
            return None;
        }
        let zones = self.resolved_zones();
        if zones.is_empty() {
            return None;
        }
        let edge_r = (11.0 * self.scale()).round() as i32;
        let corner_r = (16.0 * self.scale()).round() as i32;

        // 阶段 1：优先命中当前唯一激活区域的 8 向边角缩放手柄（避免重叠邻区抢走正在抓的手柄）
        if let Some(active) = self.active_canvas_zone()
            && let Some(z) = zones.get(active) {
                let lr = self.local_rect(z.rect);
                if let Some(handle) =
                    Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
                {
                    return Some((active, handle));
                }
            }

        // 阶段 2：按“面积从小到大优先（嵌套内区可达），同面积后建置顶”排序命中内部或边缘
        let mut candidates: Vec<(usize, RectI, i64)> = zones
            .iter()
            .enumerate()
            .map(|(i, z)| {
                let lr = self.local_rect(z.rect);
                (i, lr, lr.area())
            })
            .collect();
        candidates.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| b.0.cmp(&a.0)));

        // 先匹配鼠标指针明确落在内部的区域（确保光标所在区域 100% 成为唯一激活区）
        for &(idx, lr, _) in &candidates {
            if lr.contains_point(lx, ly) {
                if let Some(handle) =
                    Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
                {
                    return Some((idx, handle));
                }
                return Some((idx, CanvasHandle::Move));
            }
        }

        // 再兜底匹配落在区域外缘 edge_r 容差带上的缩放手柄
        for &(idx, lr, _) in &candidates {
            if let Some(handle) = Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
            {
                return Some((idx, handle));
            }
        }
        None
    }

    fn hit_test_zone_at(&self, lx: i32, ly: i32) -> Option<usize> {
        let zones = self.resolved_zones();
        let mut matches: Vec<&ResolvedZone> = zones
            .iter()
            .filter(|z| self.local_rect(z.rect).contains_point(lx, ly))
            .collect();
        matches.sort_by_key(|z| z.rect.area());
        matches.first().map(|z| z.index)
    }

    pub(super) fn compute_slicer_for_zone(
        &self,
        zone_local: RectI,
        cursor_local: (i32, i32),
        horizontal: bool,
    ) -> GridSlicerPreview {
        let base_thr = (GRID_SLICER_SNAP_THRESHOLD_DIP * self.scale()).round() as i32;
        // 横切/矮分区短轴动态收紧磁吸上限，避免相邻等分点与窗口边缘死区连片发粘
        let axis_len = if horizontal {
            zone_local.height().max(1)
        } else {
            zone_local.width().max(1)
        };
        let thr = base_thr.min(((axis_len as f32) * 0.018).round().max(3.0) as i32);
        compute_grid_slicer_preview(
            zone_local,
            self.monitor.work_rect,
            cursor_local,
            horizontal,
            self.alt_down,
            &self.real_windows,
            thr,
            self.lang,
        )
    }

    fn set_cursor_kind(&self, kind: u32) {
        let prev = EDITOR_CURSOR_KIND.swap(kind, Ordering::AcqRel);
        if prev != kind {
            unsafe {
                let _ = SetCursor(Some(cursor_handle_for_kind(kind)));
            }
        }
    }

    pub(super) fn on_mouse_move(&mut self, lx: i32, ly: i32) -> bool {
        if let Some(drag) = self.drag.clone() {
            match drag {
                ActiveDrag::DockMove { offset_x, offset_y } => {
                    self.dock_x = lx - offset_x;
                    self.dock_y = ly - offset_y;
                    self.rebuild_dock_geometry(false);
                    self.set_cursor_kind(CURSOR_SIZEALL);
                    return true;
                }
                ActiveDrag::GridDivider {
                    is_vertical,
                    track_index,
                } => {
                    let threshold = (SNAP_THRESHOLD_DIP * self.scale()).round() as i32;
                    let raw = if is_vertical { lx } else { ly };
                    let (snapped_px, guide) = if self.alt_down {
                        (raw, None)
                    } else {
                        let (xs, ys) = build_snap_targets(
                            self.monitor.work_rect,
                            &[],
                            &self.real_windows,
                            self.state.zone_gap,
                            self.lang,
                        );
                        snap_coord_to_targets(
                            raw,
                            if is_vertical { &xs } else { &ys },
                            threshold,
                            is_vertical,
                        )
                    };
                    self.active_guides = guide.into_iter().collect();
                    let denom = if is_vertical {
                        self.work_w() as f64
                    } else {
                        self.work_h() as f64
                    };
                    let frac = clamp_finite_f64(snapped_px as f64 / denom.max(1.0), 0.02, 0.98);
                    let _ = self
                        .state
                        .move_grid_divider(is_vertical, track_index, frac);
                    self.dirty = true;
                    self.set_cursor_kind(if is_vertical {
                        CURSOR_SIZEWE
                    } else {
                        CURSOR_SIZENS
                    });
                    return true;
                }
                ActiveDrag::GridMarquee {
                    start_x,
                    start_y,
                    start_zone,
                    ..
                } => {
                    self.drag = Some(ActiveDrag::GridMarquee {
                        start_x,
                        start_y,
                        cur_x: lx,
                        cur_y: ly,
                        start_zone,
                    });
                    return true;
                }
                ActiveDrag::CanvasTransform {
                    zone_idx,
                    handle,
                    start_x,
                    start_y,
                    orig_zone,
                    pushed_undo,
                } => {
                    if zone_idx >= self.state.canvas_zones.len() {
                        return false;
                    }
                    if !pushed_undo && ((lx - start_x).abs() >= 2 || (ly - start_y).abs() >= 2) {
                        self.push_undo();
                        if let Some(ActiveDrag::CanvasTransform { pushed_undo: pu, .. }) =
                            self.drag.as_mut()
                        {
                            *pu = true;
                        }
                    }
                    self.apply_canvas_transform(zone_idx, handle, start_x, start_y, lx, ly, &orig_zone);
                    return true;
                }
            }
        }

        // 悬停态光标与高亮更新
        let prev_btn = self.hovered_dock_btn;
        let prev_div = self.hovered_divider;
        let prev_zone = self.hovered_zone;

        if let Some(btn) = self.hit_test_dock_button(lx, ly) {
            self.hovered_dock_btn = Some(btn);
            self.hovered_divider = None;
            self.hovered_zone = None;
            self.set_cursor_kind(if btn == DockButtonId::DragGrip {
                CURSOR_SIZEALL
            } else {
                CURSOR_HAND
            });
            return prev_btn != self.hovered_dock_btn || prev_div.is_some() || prev_zone.is_some();
        }
        self.hovered_dock_btn = None;

        if self.state.mode == ZoneLayoutType::Grid {
            if let Some(div) = self.hit_test_grid_divider(lx, ly) {
                self.hovered_divider = Some(div);
                self.hovered_zone = None;
                self.set_cursor_kind(if div.is_vertical {
                    CURSOR_SIZEWE
                } else {
                    CURSOR_SIZENS
                });
                return prev_div != self.hovered_divider || prev_zone.is_some() || prev_btn.is_some();
            }
            self.hovered_divider = None;
            self.hovered_zone = self.hit_test_zone_at(lx, ly);
            self.set_cursor_kind(if self.hovered_zone.is_some() {
                CURSOR_HAND
            } else {
                CURSOR_ARROW
            });
            // Grid 模式下悬停在分区内部时，实时跟着光标绘制切分引导虚线，所以需要重绘
            self.hovered_zone.is_some() || prev_zone.is_some() || prev_div.is_some() || prev_btn.is_some()
        } else {
            self.hovered_divider = None;
            if let Some((idx, handle)) = self.hit_test_canvas_handle(lx, ly) {
                self.hovered_zone = Some(idx);
                let cur = match handle {
                    CanvasHandle::Move => CURSOR_SIZEALL,
                    CanvasHandle::N | CanvasHandle::S => CURSOR_SIZENS,
                    CanvasHandle::E | CanvasHandle::W => CURSOR_SIZEWE,
                    CanvasHandle::NW | CanvasHandle::SE => CURSOR_SIZENWSE,
                    CanvasHandle::NE | CanvasHandle::SW => CURSOR_SIZENESW,
                };
                self.set_cursor_kind(cur);
            } else {
                self.hovered_zone = None;
                self.set_cursor_kind(CURSOR_ARROW);
            }
            prev_zone != self.hovered_zone || prev_btn.is_some()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_canvas_transform(
        &mut self,
        zone_idx: usize,
        handle: CanvasHandle,
        start_x: i32,
        start_y: i32,
        lx: i32,
        ly: i32,
        orig: &NormalizedZone,
    ) {
        let w = self.work_w();
        let h = self.work_h();
        let dx = lx - start_x;
        let dy = ly - start_y;

        let orig_l = (orig.x * w as f64).round() as i32;
        let orig_t = (orig.y * h as f64).round() as i32;
        let orig_r = ((orig.x + orig.width) * w as f64).round() as i32;
        let orig_b = ((orig.y + orig.height) * h as f64).round() as i32;
        let min_w_px = ((MIN_CANVAS_W * w as f64).round() as i32).max(110);
        let min_h_px = ((MIN_CANVAS_H * h as f64).round() as i32).max(76);

        let all_resolved = self.resolved_zones();
        let others: Vec<ResolvedZone> = all_resolved
            .into_iter()
            .filter(|z| z.index != zone_idx)
            .collect();
        let (xs, ys) = if self.alt_down {
            (Vec::new(), Vec::new())
        } else {
            build_snap_targets(
                self.monitor.work_rect,
                &others,
                &self.real_windows,
                self.state.zone_gap,
                self.lang,
            )
        };
        let thr = (SNAP_THRESHOLD_DIP * self.scale()).round() as i32;

        let mut guides = Vec::new();
        let (mut nl, mut nt, mut nr, mut nb) = (orig_l, orig_t, orig_r, orig_b);

        match handle {
            CanvasHandle::Move => {
                let bw = orig_r - orig_l;
                let bh = orig_b - orig_t;
                let mut raw_l = clamp_i32_safe(orig_l + dx, 0, (w - bw).max(0));
                let mut raw_t = clamp_i32_safe(orig_t + dy, 0, (h - bh).max(0));
                if !self.alt_down {
                    // 优先尝试左边缘磁吸，否则右边缘磁吸
                    let (sl, gl) = snap_coord_to_targets(raw_l, &xs, thr, true);
                    if let Some(g) = gl {
                        raw_l = clamp_i32_safe(sl, 0, (w - bw).max(0));
                        guides.push(g);
                    } else {
                        let (sr, gr) = snap_coord_to_targets(raw_l + bw, &xs, thr, true);
                        if let Some(g) = gr {
                            raw_l = clamp_i32_safe(sr - bw, 0, (w - bw).max(0));
                            guides.push(g);
                        }
                    }
                    // 优先尝试上边缘磁吸，否则下边缘磁吸
                    let (st, gt) = snap_coord_to_targets(raw_t, &ys, thr, false);
                    if let Some(g) = gt {
                        raw_t = clamp_i32_safe(st, 0, (h - bh).max(0));
                        guides.push(g);
                    } else {
                        let (sb, gb) = snap_coord_to_targets(raw_t + bh, &ys, thr, false);
                        if let Some(g) = gb {
                            raw_t = clamp_i32_safe(sb - bh, 0, (h - bh).max(0));
                            guides.push(g);
                        }
                    }
                }
                nl = raw_l;
                nt = raw_t;
                nr = raw_l + bw;
                nb = raw_t + bh;
            }
            _ => {
                let adj_l = matches!(handle, CanvasHandle::W | CanvasHandle::NW | CanvasHandle::SW);
                let adj_r = matches!(handle, CanvasHandle::E | CanvasHandle::NE | CanvasHandle::SE);
                let adj_t = matches!(handle, CanvasHandle::N | CanvasHandle::NW | CanvasHandle::NE);
                let adj_b = matches!(handle, CanvasHandle::S | CanvasHandle::SW | CanvasHandle::SE);

                if adj_l {
                    let raw = clamp_i32_safe(orig_l + dx, 0, orig_r - min_w_px);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &xs, thr, true)
                    };
                    nl = clamp_i32_safe(sv, 0, orig_r - min_w_px);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_r {
                    let raw = clamp_i32_safe(orig_r + dx, orig_l + min_w_px, w);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &xs, thr, true)
                    };
                    nr = clamp_i32_safe(sv, orig_l + min_w_px, w);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_t {
                    let raw = clamp_i32_safe(orig_t + dy, 0, orig_b - min_h_px);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &ys, thr, false)
                    };
                    nt = clamp_i32_safe(sv, 0, orig_b - min_h_px);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_b {
                    let raw = clamp_i32_safe(orig_b + dy, orig_t + min_h_px, h);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &ys, thr, false)
                    };
                    nb = clamp_i32_safe(sv, orig_t + min_h_px, h);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
            }
        }

        self.active_guides = guides;
        let updated = clamp_canvas_zone(NormalizedZone {
            index: zone_idx,
            x: nl as f64 / w as f64,
            y: nt as f64 / h as f64,
            width: (nr - nl) as f64 / w as f64,
            height: (nb - nt) as f64 / h as f64,
        });
        self.state.canvas_zones[zone_idx] = updated;
        self.dirty = true;
    }

    pub(super) fn on_lbutton_down(&mut self, lx: i32, ly: i32) -> ClickOutcome {
        // 1. 优先响应悬浮控制舱点击
        if let Some(btn) = self.hit_test_dock_button(lx, ly) {
            return self.handle_dock_click(btn, lx, ly);
        }

        // 2. Grid 模式：拖分割线或起手框选/单击切分
        if self.state.mode == ZoneLayoutType::Grid {
            if let Some(div) = self.hit_test_grid_divider(lx, ly) {
                self.push_undo();
                self.drag = Some(ActiveDrag::GridDivider {
                    is_vertical: div.is_vertical,
                    track_index: div.track_index,
                });
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                return ClickOutcome::Redraw;
            }
            let hit_z = self.hit_test_zone_at(lx, ly);
            self.selected_zone = None;
            self.drag = Some(ActiveDrag::GridMarquee {
                start_x: lx,
                start_y: ly,
                cur_x: lx,
                cur_y: ly,
                start_zone: hit_z,
            });
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
            return ClickOutcome::Redraw;
        }

        // 3. Canvas 模式：先检查右上角圆形 x 快捷删除按钮（与视觉 Z-Order 一致：当前激活置顶区最优先），再检测 8 向缩放边/角或区内部移动
        if self.state.canvas_zones.len() > 1 {
            let zones = self.resolved_zones();
            let s = self.scale();
            let btn_sz = (24.0 * s).round() as i32;
            let pad = (8.0 * s).round() as i32;
            let active_z = self.active_canvas_zone();
            let render_ord = canvas_render_order(zones.len(), active_z);
            for &zi in render_ord.iter().rev() {
                let z = &zones[zi];
                let lr = self.local_rect(z.rect);
                if lr.width() >= btn_sz * 2 + pad && lr.height() >= btn_sz * 2 + pad {
                    let close_rc = RectI::from_xywh(lr.right - pad - btn_sz, lr.top + pad, btn_sz, btn_sz);
                    if close_rc.contains_point(lx, ly) {
                        self.selected_zone = Some(z.index);
                        self.hovered_zone = None;
                        let _ = self.delete_selected_zone();
                        return ClickOutcome::Redraw;
                    }
                }
            }
        }
        if let Some((idx, handle)) = self.hit_test_canvas_handle(lx, ly) {
            self.selected_zone = Some(idx);
            self.hovered_zone = Some(idx);
            let orig_zone = self.state.canvas_zones[idx].clone();
            self.drag = Some(ActiveDrag::CanvasTransform {
                zone_idx: idx,
                handle,
                start_x: lx,
                start_y: ly,
                orig_zone,
                pushed_undo: false,
            });
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
            return ClickOutcome::Redraw;
        }

        self.selected_zone = None;
        ClickOutcome::Redraw
    }

    pub(super) fn on_lbutton_up(&mut self, lx: i32, ly: i32) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.active_guides.clear();

        match drag {
            ActiveDrag::GridMarquee {
                start_x,
                start_y,
                start_zone,
                ..
            } => {
                let moved = (lx - start_x).abs().max((ly - start_y).abs());
                if moved >= 14 {
                    // 跨多区框选 -> 合并
                    let sel_rect = RectI::new(
                        start_x.min(lx),
                        start_y.min(ly),
                        start_x.max(lx),
                        start_y.max(ly),
                    );
                    let zones = self.resolved_zones();
                    let hit_ids: Vec<usize> = zones
                        .iter()
                        .filter(|z| self.local_rect(z.rect).intersect(&sel_rect).is_some())
                        .map(|z| z.index)
                        .collect();
                    if hit_ids.len() >= 2 {
                        self.push_undo();
                        if self.state.merge_grid_zones(&hit_ids) {
                            let msg = self.lang.ed_toast_merged(hit_ids.len());
                            self.show_toast(msg);
                        }
                    }
                } else if let Some(zid) = start_zone {
                    // 单击格子内部 -> 使用与光刀预览完全一致的微磁吸坐标落刀切分（所见即所得！）
                    let horiz = self.shift_down;
                    let zones = self.resolved_zones();
                    let frac = if let Some(z) = zones.iter().find(|item| item.index == zid) {
                        let lr = self.local_rect(z.rect);
                        let slicer = self.compute_slicer_for_zone(lr, (lx, ly), horiz);
                        self.state.zone_split_abs_fraction(zid, horiz, &slicer)
                    } else if horiz {
                        clamp_finite_f64(ly as f64 / self.work_h().max(1) as f64, 0.05, 0.95)
                    } else {
                        clamp_finite_f64(lx as f64 / self.work_w().max(1) as f64, 0.05, 0.95)
                    };
                    self.push_undo();
                    if !self.state.split_grid_zone_at(zid, horiz, frac) {
                        let _ = self.undo_stack.pop();
                        self.show_toast(self.lang.text(UiKey::EdToastMaxGrid).to_string());
                    }
                }
                self.selected_zone = None;
                self.hovered_zone = self.hit_test_zone_at(lx, ly);
                self.rebuild_dock_geometry(false);
                true
            }
            ActiveDrag::GridDivider { .. } | ActiveDrag::CanvasTransform { .. } | ActiveDrag::DockMove { .. } => {
                self.rebuild_dock_geometry(false);
                true
            }
        }
    }

    pub(super) fn on_lbutton_dblclk(&mut self, lx: i32, ly: i32) -> bool {
        if self.dock_rect.contains_point(lx, ly) {
            return false;
        }
        if self.state.mode == ZoneLayoutType::Canvas && self.hit_test_canvas_handle(lx, ly).is_none() {
            self.add_canvas_zone_at(lx as f64 / self.work_w() as f64, ly as f64 / self.work_h() as f64);
            return true;
        }
        false
    }

    pub(super) fn on_key_down(&mut self, vk: u16) -> ClickOutcome {
        let ctrl = is_vk_down(VK_CONTROL.0);
        if vk == VK_ESCAPE.0 {
            if self.drag.is_some() {
                self.drag = None;
                self.active_guides.clear();
                unsafe {
                    let _ = ReleaseCapture();
                }
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::Cancel;
        }
        if vk == VK_RETURN.0 || (ctrl && (vk == b'S' as u16)) {
            return ClickOutcome::Save;
        }
        if ctrl && vk == b'Z' as u16 {
            if self.perform_undo() {
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::None;
        }
        if !ctrl && vk == b'C' as u16 {
            self.capture_current_windows();
            return ClickOutcome::Redraw;
        }
        if ctrl && vk == b'D' as u16 && self.state.mode == ZoneLayoutType::Canvas
            && let Some(sel) = self.active_canvas_zone()
                && let Some(src) = self.state.canvas_zones.get(sel).cloned() {
                    self.push_undo();
                    let next_idx = self.state.canvas_zones.len();
                    let dup = clamp_canvas_zone(NormalizedZone {
                        index: next_idx,
                        x: src.x + 0.03,
                        y: src.y + 0.03,
                        width: src.width,
                        height: src.height,
                    });
                    self.state.canvas_zones.push(dup);
                    self.selected_zone = Some(next_idx);
                    self.hovered_zone = None;
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
        if vk == VK_DELETE.0 || vk == VK_BACK.0 {
            if self.delete_selected_zone() {
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::None;
        }
        // Ctrl+Tab 在 Canvas 区域间循环切换焦点（复刻 FancyZones 图 6 快捷键）
        if self.state.mode == ZoneLayoutType::Canvas && ctrl && vk == VK_TAB.0 {
            let total = self.state.canvas_zones.len();
            if total > 0 {
                let base = self.active_canvas_zone();
                let next = match base {
                    Some(cur) => {
                        if self.shift_down {
                            (cur + total - 1) % total
                        } else {
                            (cur + 1) % total
                        }
                    }
                    None => 0,
                };
                self.selected_zone = Some(next);
                self.hovered_zone = None;
                return ClickOutcome::Redraw;
            }
        }
        // Canvas 模式精准物理像素微调（复刻 FancyZones 图 6）：
        // 方向键 = 移动 10px，Ctrl+方向键 = 移动 1px；
        // Shift+方向键 = 改大小 10px，Ctrl+Shift+方向键 = 改大小 2px。
        if self.state.mode == ZoneLayoutType::Canvas
            && matches!(vk, x if x == VK_LEFT.0 || x == VK_RIGHT.0 || x == VK_UP.0 || x == VK_DOWN.0)
            && let Some(sel) = self.active_canvas_zone()
                && sel < self.state.canvas_zones.len() {
                    self.selected_zone = Some(sel);
                    let px_step = if self.shift_down {
                        if ctrl { 2.0 } else { 10.0 }
                    } else if ctrl {
                        1.0
                    } else {
                        10.0
                    };
                    let step_x = px_step / self.work_w().max(1) as f64;
                    let step_y = px_step / self.work_h().max(1) as f64;
                    self.push_undo();
                    let z = &mut self.state.canvas_zones[sel];
                    if self.shift_down {
                        if vk == VK_LEFT.0 {
                            z.width -= step_x;
                        } else if vk == VK_RIGHT.0 {
                            z.width += step_x;
                        } else if vk == VK_UP.0 {
                            z.height -= step_y;
                        } else if vk == VK_DOWN.0 {
                            z.height += step_y;
                        }
                    } else if vk == VK_LEFT.0 {
                        z.x -= step_x;
                    } else if vk == VK_RIGHT.0 {
                        z.x += step_x;
                    } else if vk == VK_UP.0 {
                        z.y -= step_y;
                    } else if vk == VK_DOWN.0 {
                        z.y += step_y;
                    }
                    *z = clamp_canvas_zone(z.clone());
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
        // Shift / Alt 状态变化触发重绘（实时更新横/纵切分引导线）
        if vk == VK_SHIFT.0 || vk == VK_MENU.0 {
            return ClickOutcome::Redraw;
        }
        ClickOutcome::None
    }

    fn handle_dock_click(&mut self, btn: DockButtonId, lx: i32, ly: i32) -> ClickOutcome {
        match btn {
            DockButtonId::DragGrip => {
                self.drag = Some(ActiveDrag::DockMove {
                    offset_x: lx - self.dock_x,
                    offset_y: ly - self.dock_y,
                });
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                ClickOutcome::Redraw
            }
            DockButtonId::ModeGrid => {
                if self.state.mode != ZoneLayoutType::Grid {
                    self.push_undo();
                    self.state.mode = ZoneLayoutType::Grid;
                    self.selected_zone = None;
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::ModeCanvas => {
                if self.state.mode != ZoneLayoutType::Canvas {
                    self.push_undo();
                    self.state.canvas_zones = grid_snapshot_to_canvas_zones(
                        self.state.rows,
                        self.state.columns,
                        &self.state.row_weights,
                        &self.state.col_weights,
                        &self.state.cell_map,
                    );
                    self.state.mode = ZoneLayoutType::Canvas;
                    self.selected_zone = Some(0);
                    self.rebuild_dock_geometry(false);
                    self.show_toast(self.lang.text(UiKey::EdToastCanvasMode).to_string());
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::AddOrPreset => {
                if self.state.mode == ZoneLayoutType::Canvas {
                    self.add_canvas_zone_at(0.5, 0.5);
                } else {
                    self.cycle_grid_preset();
                }
                ClickOutcome::Redraw
            }
            DockButtonId::CaptureWindows => {
                self.capture_current_windows();
                ClickOutcome::Redraw
            }
            DockButtonId::GapMinus => {
                if self.state.zone_gap > 0 {
                    self.push_undo();
                    self.state.zone_gap = (self.state.zone_gap - 2).max(0);
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::GapPlus => {
                if self.state.zone_gap < 48 {
                    self.push_undo();
                    self.state.zone_gap = (self.state.zone_gap + 2).min(48);
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::Undo => {
                if self.perform_undo() {
                    ClickOutcome::Redraw
                } else {
                    ClickOutcome::None
                }
            }
            DockButtonId::Cancel => ClickOutcome::Cancel,
            DockButtonId::Save => ClickOutcome::Save,
        }
    }

    fn add_canvas_zone_at(&mut self, center_x: f64, center_y: f64) {
        self.push_undo();
        let w = 0.34;
        let h = 0.42;
        let idx = self.state.canvas_zones.len();
        let offset = (idx % 4) as f64 * 0.025;
        let z = clamp_canvas_zone(NormalizedZone {
            index: idx,
            x: center_x - w * 0.5 + offset,
            y: center_y - h * 0.5 + offset,
            width: w,
            height: h,
        });
        self.state.canvas_zones.push(z);
        self.selected_zone = Some(idx);
        self.hovered_zone = None;
        self.rebuild_dock_geometry(false);
    }

    fn cycle_grid_preset(&mut self) {
        self.push_undo();
        #[allow(clippy::type_complexity)]
        let presets: &[(usize, usize, &[f64], &[f64], &[&[usize]], UiKey)] = &[
            (1, 2, &[100.0], &[50.0, 50.0], &[&[0, 1]], UiKey::EdPreset2Col),
            (
                1,
                3,
                &[100.0],
                &[25.0, 50.0, 25.0],
                &[&[0, 1, 2]],
                UiKey::EdPresetPriority,
            ),
            (
                2,
                2,
                &[50.0, 50.0],
                &[50.0, 50.0],
                &[&[0, 1], &[2, 3]],
                UiKey::EdPreset2x2,
            ),
            (
                2,
                2,
                &[50.0, 50.0],
                &[60.0, 40.0],
                &[&[0, 1], &[0, 2]],
                UiKey::EdPresetMainStack,
            ),
        ];
        let p = &presets[self.preset_cycle % presets.len()];
        self.preset_cycle = self.preset_cycle.wrapping_add(1);
        self.state.rows = p.0;
        self.state.columns = p.1;
        self.state.row_weights = p.2.to_vec();
        self.state.col_weights = p.3.to_vec();
        self.state.cell_map = p.4.iter().map(|r| r.to_vec()).collect();
        self.rebuild_dock_geometry(false);
        let preset_name = self.lang.text(p.5);
        self.show_toast(self.lang.ed_toast_applied_preset(preset_name));
    }

    fn capture_current_windows(&mut self) {
        let captured = capture_zones_from_real_windows(self.monitor.work_rect, &self.real_windows);
        if captured.is_empty() {
            self.show_toast(self.lang.text(UiKey::EdToastNoWindows).to_string());
            return;
        }
        let count = captured.len();
        self.push_undo();
        self.state.mode = ZoneLayoutType::Canvas;
        self.state.canvas_zones = captured;
        self.selected_zone = Some(0);
        self.hovered_zone = None;
        self.rebuild_dock_geometry(false);
        self.show_toast(self.lang.ed_toast_captured(count));
    }

    fn delete_selected_zone(&mut self) -> bool {
        let target = if self.state.mode == ZoneLayoutType::Grid {
            self.selected_zone.or(self.hovered_zone)
        } else {
            self.active_canvas_zone()
        };
        let Some(sel) = target else {
            return false;
        };
        if self.state.mode == ZoneLayoutType::Canvas {
            if self.state.canvas_zones.len() <= 1 || sel >= self.state.canvas_zones.len() {
                self.show_toast(self.lang.text(UiKey::EdToastMinOneZone).to_string());
                return true;
            }
            self.push_undo();
            self.state.canvas_zones.remove(sel);
            for (i, z) in self.state.canvas_zones.iter_mut().enumerate() {
                z.index = i;
            }
            self.selected_zone = Some(sel.min(self.state.canvas_zones.len() - 1));
            self.hovered_zone = None;
            self.rebuild_dock_geometry(false);
            return true;
        }
        self.push_undo();
        if self.state.delete_grid_zone(sel) {
            self.selected_zone = None;
            self.rebuild_dock_geometry(false);
            true
        } else {
            let _ = self.undo_stack.pop();
            false
        }
    }

    fn perform_undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.state = prev;
        self.selected_zone = None;
        self.active_guides.clear();
        self.rebuild_dock_geometry(false);
        self.show_toast(self.lang.text(UiKey::EdToastUndid).to_string());
        true
    }
}

