use super::*;

#[derive(Debug, Clone)]
pub struct ColumnResizeDrag {
    pub col: TableColId,
    pub start_x: f32,
    pub start_width: f32,
}

#[derive(Debug, Clone)]
pub struct ColumnReorderDrag {
    pub col: TableColId,
    pub from_index: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub current_x: f32,
    pub current_y: f32,
    pub active: bool,
    pub target_slot: usize,
    pub table_origin_x: f32,
    pub table_origin_y: f32,
    pub scroll_x: f32,
    pub col_edges: Vec<f32>,
    pub col_width: f32,
}

#[derive(Debug, Clone)]
pub struct ColumnMenuState {
    pub x: f32,
    pub y: f32,
    pub target_col: Option<TableColId>,
}

/// 根据指针在表头内容坐标系的横坐标 `content_x` 与列边界前缀和 `col_edges`，
/// 计算目标插入间隙索引 `0..=N`（跨过列中点即平滑吸附，单调零抖动）
pub fn compute_reorder_target_slot(content_x: f32, col_edges: &[f32]) -> usize {
    if col_edges.len() < 2 {
        return 0;
    }
    let col_count = col_edges.len() - 1;
    for i in 0..col_count {
        let mid = 0.5 * (col_edges[i] + col_edges[i + 1]);
        if content_x < mid {
            return i;
        }
    }
    col_count
}

/// 判断搜索结果条目是否支持双击「所在目录」列直接打开目录并定位高亮。
/// 排除网址/书签、系统命令、计算器以及 UWP `shell:AppsFolder\` 等无实体磁盘路径的虚拟项。
pub(in crate::views::search) fn can_reveal_hit_in_folder(hit: &SearchHit) -> bool {
    if !matches!(hit.result_type.as_str(), "file" | "shortcut" | "app") {
        return false;
    }
    let path = hit.path.trim();
    if path.is_empty() {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("shell:")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ms-")
    {
        return false;
    }
    !hit.parent_dir.trim().is_empty() || hit.is_dir || path.contains('\\') || path.contains('/')
}

/// 判断「所在目录」列左键按下事件是否应拦截冒泡并触发目录定位高亮。
/// 单击及按住 Ctrl/Shift 多选时返回 false，保持行级默认选中与多选逻辑 100% 不变。
pub(in crate::views::search) fn should_reveal_on_path_cell_left_down(
    click_count: usize,
    ctrl: bool,
    shift: bool,
) -> bool {
    click_count >= 2 && !ctrl && !shift
}

// ─────────────────────────────────────────────────────────────────────────────
// SearchAppView 表格控制、物理双轴隔离与 4 态贴边微晶滚动条渲染
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    pub(in crate::views::search) fn open_column_menu_at(
        &mut self,
        raw_x: f32,
        raw_y: f32,
        target_col: Option<TableColId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 248.0f32;
        let menu_h = 520.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);

        self.context_menu = None;
        self.cat_context_menu = None;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.column_menu = Some(ColumnMenuState {
            x: clamped_x,
            y: clamped_y,
            target_col,
        });
        cx.notify();
    }

    pub(in crate::views::search) fn toggle_column_visibility(
        &mut self,
        col: TableColId,
        cx: &mut Context<Self>,
    ) {
        if !self.columns_config.toggle_col(&col) {
            return;
        }
        self.columns_config.save_to_default_path();
        cx.notify();
    }

    pub(in crate::views::search) fn auto_fit_single_column(&mut self, col: TableColId, cx: &mut Context<Self>) {
        for (c, &w) in &self.last_resolved_widths {
            self.columns_config.set_col_width(c.clone(), w);
        }
        let sample = self.collect_sample_hits_for_autofit(160);
        let fitted = estimate_autofit_col_width(&col, &sample, &self.prop_cache);
        let label = col.label_zh();
        self.columns_config.set_col_width(col, fitted);
        self.columns_config.auto_fit = false;
        self.columns_config.save_to_default_path();
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已按内容自动拟合「{{label}}」列宽 ({{width}}px)",
            &[("label", &label), ("width", &format!("{fitted:.0}"))],
        ));
        cx.notify();
    }

    pub(in crate::views::search) fn auto_fit_all_columns(&mut self, cx: &mut Context<Self>) {
        let sample = self.collect_sample_hits_for_autofit(160);
        let cols: Vec<TableColId> = self.columns_config.visible.clone();
        for col in cols {
            let fitted = if sample.is_empty() {
                col.default_width()
            } else {
                estimate_autofit_col_width(&col, &sample, &self.prop_cache)
            };
            self.columns_config.set_col_width(col, fitted);
        }
        self.columns_config.auto_fit = true;
        self.columns_config.save_to_default_path();
        self.hscroll_px = 0.0;
        self.column_menu = None;
        self.action_notice = Some(i18n::tr_zh_str("已自动调整所有列宽至自适应布局"));
        cx.notify();
    }

    pub(in crate::views::search) fn reset_columns_to_default(&mut self, cx: &mut Context<Self>) {
        self.columns_config.reset_to_default();
        self.columns_config.save_to_default_path();
        self.hscroll_px = 0.0;
        self.column_menu = None;
        self.action_notice = Some(i18n::tr_zh_str("已恢复默认 7 列与初始顺序"));
        cx.notify();
    }

    pub(in crate::views::search) fn begin_column_resize(
        &mut self,
        col: TableColId,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        for (c, &w) in &self.last_resolved_widths {
            self.columns_config.set_col_width(c.clone(), w);
        }
        let start_width = self
            .last_resolved_widths
            .get(&col)
            .copied()
            .unwrap_or_else(|| self.columns_config.width_for_col(&col));
        self.columns_config.auto_fit = false;
        self.column_menu = None;
        self.context_menu = None;
        self.column_resize_drag = Some(ColumnResizeDrag {
            col,
            start_x,
            start_width,
        });
        cx.notify();
    }

    pub(in crate::views::search) fn handle_column_resize_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.column_resize_drag.clone() else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_column_resize(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let delta_x = if is_rtl() {
            drag.start_x - cur_x
        } else {
            cur_x - drag.start_x
        };
        let next_w = drag.col.clamp_width(drag.start_width + delta_x);
        let prev_w = self.columns_config.width_for_col(&drag.col);
        if (next_w - prev_w).abs() >= 0.5 {
            self.columns_config.set_col_width(drag.col, next_w);
            cx.notify();
        }
    }

    pub(in crate::views::search) fn finish_column_resize(&mut self, cx: &mut Context<Self>) {
        if self.column_resize_drag.take().is_some() {
            self.columns_config.save_to_default_path();
            cx.notify();
        }
    }

    pub(in crate::views::search) fn begin_column_reorder_candidate(
        &mut self,
        col: TableColId,
        start_x: f32,
        start_y: f32,
        cx: &mut Context<Self>,
    ) {
        if self.column_resize_drag.is_some() {
            return;
        }
        let Some(from_index) = self.columns_config.visible.iter().position(|c| c == &col) else {
            return;
        };
        let mut col_edges = Vec::with_capacity(self.columns_config.visible.len() + 1);
        let mut acc = 8.0f32;
        col_edges.push(acc);
        for c in &self.columns_config.visible {
            let w = self
                .last_resolved_widths
                .get(c)
                .copied()
                .unwrap_or_else(|| self.columns_config.width_for_col(c));
            acc += w;
            col_edges.push(acc);
        }
        let col_width = col_edges
            .get(from_index + 1)
            .zip(col_edges.get(from_index))
            .map(|(r, l)| (r - l).max(64.0))
            .unwrap_or_else(|| col.default_width());
        let table_origin_x = f32::from_bits(self.measured_table_x.load(AtomicOrdering::Relaxed));
        let table_origin_y = f32::from_bits(self.measured_table_y.load(AtomicOrdering::Relaxed));

        self.column_menu = None;
        self.context_menu = None;
        self.column_reorder_drag = Some(ColumnReorderDrag {
            col,
            from_index,
            start_x,
            start_y,
            current_x: start_x,
            current_y: start_y,
            active: false,
            target_slot: from_index,
            table_origin_x: if table_origin_x.is_finite() { table_origin_x } else { 0.0 },
            table_origin_y: if table_origin_y.is_finite() && table_origin_y > 0.0 {
                table_origin_y
            } else {
                122.0
            },
            scroll_x: self.hscroll_px,
            col_edges,
            col_width,
        });
        cx.notify();
    }

    pub(in crate::views::search) fn handle_column_reorder_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(ref mut drag) = self.column_reorder_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_column_reorder(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let cur_y: f32 = ev.position.y.into();
        let dx = cur_x - drag.start_x;
        let dy = cur_y - drag.start_y;
        if !drag.active && (dx.abs() >= COLUMN_REORDER_DRAG_THRESHOLD_PX || dy.abs() >= 12.0) {
            drag.active = true;
        }
        if drag.active {
            drag.current_x = cur_x;
            drag.current_y = cur_y;
            let content_x = cur_x - drag.table_origin_x + drag.scroll_x;
            drag.target_slot = compute_reorder_target_slot(content_x, &drag.col_edges);
            cx.notify();
        }
    }

    pub(in crate::views::search) fn finish_column_reorder(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.column_reorder_drag.take() else {
            return;
        };
        if !drag.active {
            // 移动距离 < 5px：视为精准表头点击 -> 触发 3 态列排序（默认向 -> 反向 -> 恢复相关性）
            if let Some(sf) = drag.col.sort_field_id() {
                self.column_menu = None;
                self.cycle_column_sort(&sf, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.columns_config.reorder_col(&drag.col, drag.target_slot) {
            self.columns_config.save_to_default_path();
            let col_lbl = drag.col.label_zh();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已调整列顺序：「{{label}}」",
                &[("label", &col_lbl)],
            ));
        }
        cx.notify();
    }

    pub(in crate::views::search) fn cancel_column_reorder(&mut self, cx: &mut Context<Self>) {
        if self.column_reorder_drag.take().is_some() {
            cx.notify();
        }
    }

    pub(in crate::views::search) fn render_column_resize_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-col-resize-scrim")
            .absolute()
            .inset_0()
            .cursor_col_resize()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_resize_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_resize(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_resize(cx);
                }),
            )
    }

    pub(in crate::views::search) fn render_column_reorder_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let drag = self.column_reorder_drag.as_ref();
        let vp_w: f32 = window.viewport_size().width.into();
        let ghost_el = drag.filter(|d| d.active).map(|d| {
            let is_sorted = d
                .col
                .sort_field_id()
                .map(|sf| self.settings.sort_field == sf)
                .unwrap_or(false);
            let sort_asc = self.settings.sort_direction == "asc";
            let pill_w = d.col_width.clamp(88.0, 180.0);
            let left_x = (d.current_x - pill_w * 0.5).clamp(8.0, (vp_w - pill_w - 8.0).max(8.0));
            let top_y = (d.table_origin_y - 1.0).max(40.0);

            h_dir()
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(pill_w))
                .h(px(TABLE_HEADER_HEIGHT))
                .px(px(8.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(R_CONTROL))
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(lucide_svg("grip-vertical", 12.0).text_color(pal.accent_text)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(d.col.label_zh()),
                )
                .when(is_sorted, |el| {
                    el.child(
                        lucide_svg(
                            if sort_asc { "chevron-up" } else { "chevron-down" },
                            12.0,
                        )
                        .text_color(pal.accent_text),
                    )
                })
        });

        div()
            .id("search-col-reorder-scrim")
            .absolute()
            .inset_0()
            .cursor_grabbing()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_reorder_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_reorder(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_reorder(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_column_reorder(cx);
                }),
            )
            .when_some(ghost_el, |root, pill| root.child(pill))
    }

    pub(in crate::views::search) fn render_vscroll_drag_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-vscroll-drag-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                cx.stop_propagation();
                this.handle_vscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_vscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_vscroll_drag(cx);
                }),
            )
            // 防锁死逃生阀：若系统 WM_CAPTURECHANGED 吞掉松键，下一次任意点击立刻释放透明遮罩绝不卡死界面
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_vscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_vscroll_drag(cx);
                }),
            )
    }

    pub(in crate::views::search) fn render_hscroll_drag_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-hscroll-drag-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                cx.stop_propagation();
                this.handle_hscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_hscroll_drag(cx);
                }),
            )
    }

    pub(in crate::views::search) fn handle_vscroll_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.vscroll_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) || !is_primary_mouse_button_physically_down()
        {
            self.finish_vscroll_drag(cx);
            return;
        }
        let track_h = self.effective_vscroll_track_height();
        let measured_ty = f32::from_bits(self.measured_vtrack_y.load(AtomicOrdering::Relaxed));
        let track_top = if measured_ty.is_finite() && measured_ty > 0.0 {
            measured_ty
        } else {
            f32::from_bits(self.measured_table_y.load(AtomicOrdering::Relaxed)) + TABLE_HEADER_HEIGHT
        };
        let usable_origin = track_top + VSCROLL_TRACK_EDGE_PAD;
        let usable_track = (track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
        let cur_y: f32 = ev.position.y.into();

        if drag.is_var_height && self.last_var_prefix_tops.len() > 1 {
            let vm = compute_var_vscroll_metrics(
                &self.last_var_prefix_tops,
                track_h,
                self.var_vscroll_px,
            );
            let ratio = compute_abs_scroll_ratio(
                cur_y,
                usable_origin,
                usable_track,
                vm.thumb_h,
                drag.grab_offset,
            );
            let next_pos = (ratio * vm.max_scroll_px).clamp(0.0, vm.max_scroll_px);
            if (next_pos - self.var_vscroll_px).abs() >= 0.25
                || (ratio == 0.0 && self.var_vscroll_px > 0.0)
                || (ratio == 1.0 && (self.var_vscroll_px - vm.max_scroll_px).abs() > 1e-3)
            {
                self.var_vscroll_px = next_pos;
                cx.notify();
            }
        } else {
            let stride = table_row_stride(self.settings.density);
            let vm = compute_vscroll_metrics(
                self.total_row_count(),
                track_h,
                stride,
                self.vscroll_row_pos,
            );
            let ratio = compute_abs_scroll_ratio(
                cur_y,
                usable_origin,
                usable_track,
                vm.thumb_h,
                drag.grab_offset,
            );
            let next_pos = (ratio * vm.max_top_row).clamp(0.0, vm.max_top_row);
            if (next_pos - self.vscroll_row_pos).abs() >= 1e-4
                || (ratio == 0.0 && self.vscroll_row_pos > 0.0)
                || (ratio == 1.0 && (self.vscroll_row_pos - vm.max_top_row).abs() > 1e-4)
            {
                self.vscroll_row_pos = next_pos;
                cx.notify();
            }
        }
    }

    pub(in crate::views::search) fn finish_vscroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.vscroll_drag.take().is_some() {
            self.viewport_page_throttle_pending = false;
            // 松手瞬间为当前停留视口立即补齐原生 Shell 图标与扩展属性，消除拖动期零开销占位
            self.prefetch_visible_native_icons(cx);
            cx.notify();
        }
    }

    pub(in crate::views::search) fn handle_hscroll_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.hscroll_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) || !is_primary_mouse_button_physically_down()
        {
            self.finish_hscroll_drag(cx);
            return;
        }
        let max_scroll_px = self.last_max_hscroll_px;
        if max_scroll_px <= 1.0 {
            self.hscroll_px = 0.0;
            self.finish_hscroll_drag(cx);
            return;
        }
        let measured_hx = f32::from_bits(self.measured_htrack_x.load(AtomicOrdering::Relaxed));
        let track_x = if measured_hx.is_finite() && measured_hx > 0.0 {
            measured_hx
        } else {
            f32::from_bits(self.measured_table_x.load(AtomicOrdering::Relaxed))
        };
        let measured_hw = f32::from_bits(self.measured_htrack_w.load(AtomicOrdering::Relaxed));
        let track_w = if measured_hw.is_finite() && measured_hw >= 80.0 {
            measured_hw
        } else {
            self.last_available_table_w.max(120.0)
        };
        let total_w = (track_w + max_scroll_px).max(track_w);
        let thumb_w = ((track_w / total_w) * track_w).clamp(36.0, track_w);
        let cur_x: f32 = ev.position.x.into();
        let ratio = compute_abs_scroll_ratio(cur_x, track_x, track_w, thumb_w, drag.grab_offset);
        let next_px = ((ratio as f32) * max_scroll_px).clamp(0.0, max_scroll_px);
        if (next_px - self.hscroll_px).abs() >= 0.25
            || (ratio == 0.0 && self.hscroll_px > 0.0)
            || (ratio == 1.0 && (self.hscroll_px - max_scroll_px).abs() > 0.25)
        {
            self.hscroll_px = next_px;
            cx.notify();
        }
    }

    pub(in crate::views::search) fn finish_hscroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.hscroll_drag.take().is_some() {
            cx.notify();
        }
    }

}
