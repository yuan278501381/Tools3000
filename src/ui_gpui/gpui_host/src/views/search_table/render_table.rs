use super::*;

impl SearchAppView {
    /// 渲染 Everything + Spotlight 旗舰级多列表格（物理双轴隔离 + 贴窗最右缘 14px 4 态自适应微晶滚动条）
    pub(in crate::views::search) fn render_results_table(
        &mut self,
        layout: &ResolvedColumnLayout,
        available_table_w: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let keywords = self.highlight_keywords.clone();
        let total_rows = self.total_row_count();
        let base_row_h = row_height_for_density(self.settings.density);
        let name_font_px = match self.settings.density {
            "compact" => 13.0f32,
            "comfortable" => 14.2f32,
            _ => 13.5f32,
        };
        let (icon_box_px, icon_svg_px) = match self.settings.density {
            "compact" => (18.0f32, 13.0f32),
            "comfortable" => (22.0f32, 15.0f32),
            _ => (20.0f32, 14.0f32),
        };
        let snippet_col_visible = self.columns_config.is_visible(SearchColumn::Snippet);
        let show_snippets_block = self.settings.show_inline_snippets && !snippet_col_visible;
        let run_count_col_visible = self.columns_config.is_visible(SearchColumn::RunCount);
        let mono_font = cached_mono_font_family();

        let active_drag_col = self.column_resize_drag.as_ref().map(|d| d.col.clone());
        let active_reorder = self.column_reorder_drag.as_ref().filter(|d| d.active);
        let active_reorder_col = active_reorder.map(|d| d.col.clone());
        let active_reorder_insert_x = active_reorder.and_then(|d| {
            if d.target_slot == d.from_index || d.target_slot == d.from_index + 1 {
                None
            } else {
                d.col_edges.get(d.target_slot).copied()
            }
        });

        let has_var_snippets = !self.viewport.active
            && show_snippets_block
            && self.results.iter().any(|h| !h.snippets.is_empty());

        // 受控横向偏移夹紧（0 `.overflow_x_scroll()`，绝不劫持垂直滚轮！）
        let max_hscroll = (layout.table_total_width - available_table_w).max(0.0);
        self.last_available_table_w = available_table_w;
        self.last_max_hscroll_px = max_hscroll;
        if max_hscroll <= 1.0 {
            self.hscroll_px = 0.0;
        } else {
            self.hscroll_px = self.hscroll_px.clamp(0.0, max_hscroll);
        }
        if self.inline_rename.is_some() {
            let name_start: f32 = layout.columns.iter()
                .take_while(|(col, _)| !col.is_required())
                .map(|(_, width)| *width)
                .sum();
            self.hscroll_px = name_start.min(max_hscroll);
        }
        let cur_hscroll = self.hscroll_px;
        let show_hscroll_bar = max_hscroll > 1.5;

        let header_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.018)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.97, 1.0)
        };
        let sep_line_col = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.08)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.12, 0.085)
        };

        let mut divider_positions: Vec<(TableColId, f32)> =
            Vec::with_capacity(layout.columns.len());
        let mut acc_x = 6.0f32;
        for (col, col_w) in &layout.columns {
            acc_x += *col_w;
            divider_positions.push((col.clone(), acc_x));
        }
        let active_guide_x = active_drag_col.as_ref().and_then(|dc| {
            divider_positions
                .iter()
                .find(|(c, _)| c == dc)
                .map(|(_, x)| *x)
        });

        // ── 1. 轻盈吸顶表头（5px 死区点击 3 态排序 / 拖动重排 + 12px 跨缝列宽手柄 + 贴逻辑末端列设置钮，支持 RTL）──
        let rtl = is_rtl();
        let content_w = layout.table_total_width.max(available_table_w);
        let header_inner = div()
            .id("search-table-header-inner")
            .relative()
            .w(px(content_w))
            .h_full()
            .when(!rtl, |d| d.ml(px(-cur_hscroll)))
            .when(rtl, |d| d.mr(px(-cur_hscroll)))
            .child(
                h_dir()
                    .size_full()
                    .when(!rtl, |d| d.pl(px(6.0)))
                    .when(rtl, |d| d.pr(px(6.0)))
                    .items_center()
                    .children(layout.columns.iter().map(|(col, col_w)| {
                        let col = col.clone();
                        let col_w = *col_w;
                        let sort_field_id = col.sort_field_id();
                        let is_sorted = sort_field_id
                            .as_deref()
                            .map(|sf| self.settings.sort_field == sf)
                            .unwrap_or(false);
                        let sort_asc = self.settings.sort_direction == "asc";
                        let is_reordering_this = active_reorder_col.as_ref() == Some(&col);
                        let col_for_left = col.clone();
                        let col_for_right = col.clone();

                        div()
                            .relative()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .when(is_reordering_this, |el| {
                                el.opacity(0.36).bg(hex_alpha(
                                    pal.accent_hex,
                                    if pal.dark { 0x1E } else { 0x12 },
                                ))
                            })
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("col-hdr-{}", col.id_str())))
                                    .size_full()
                                    .pl(px(if col == TableColId::Builtin(SearchColumn::Name) {
                                        11.0
                                    } else {
                                        9.0
                                    }))
                                    .pr(px(10.0))
                                    .gap(px(4.0))
                                    .items_center()
                                    .when(col.align_right(), |el| el.justify_end())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            if this.column_resize_drag.is_some() {
                                                return;
                                            }
                                            cx.stop_propagation();
                                            this.begin_column_reorder_candidate(
                                                col_for_left.clone(),
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                cx,
                                            );
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                            this.open_column_menu_at(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                Some(col_for_right.clone()),
                                                window,
                                                cx,
                                            );
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .when(col.align_right(), |d| d.text_end_dir())
                                            .when(!col.align_right(), |d| d.text_start_dir())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_sorted {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(col.label_zh()),
                                    )
                                    .when(is_sorted, |el| {
                                        el.child(
                                            div().flex_shrink_0().child(
                                                lucide_svg(
                                                    if sort_asc { "chevron-up" } else { "chevron-down" },
                                                    12.0,
                                                )
                                                .text_color(pal.accent_text),
                                            ),
                                        )
                                    }),
                            )
                    }))
                    .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0()),
            )
            .children(divider_positions.into_iter().map(|(col, right_x)| {
                let is_dragging_this = active_drag_col.as_ref() == Some(&col);
                let col_for_drag = col.clone();
                let handle_left = if rtl {
                    (content_w - right_x - 6.0).max(0.0)
                } else {
                    (right_x - 6.0).max(0.0)
                };
                div()
                    .id(SharedString::from(format!("col-resize-{}", col.id_str())))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(handle_left))
                    .w(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_col_resize()
                    .hover(|s| {
                        s.bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0x26 } else { 0x16 },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                this.auto_fit_single_column(col_for_drag.clone(), cx);
                            } else {
                                this.begin_column_resize(
                                    col_for_drag.clone(),
                                    f32::from(ev.position.x),
                                    cx,
                                );
                            }
                        }),
                    )
                    .child(
                        div()
                            .w(px(if is_dragging_this { 2.0 } else { 1.0 }))
                            .h(px(if is_dragging_this {
                                TABLE_HEADER_HEIGHT - 6.0
                            } else {
                                13.0
                            }))
                            .rounded(px(99.0))
                            .bg(if is_dragging_this {
                                pal.accent
                            } else {
                                sep_line_col
                            }),
                    )
            }))
            .when_some(active_reorder_insert_x, |hdr, ix| {
                let vis_ix = if rtl {
                    (content_w - ix).max(0.0)
                } else {
                    ix
                };
                hdr.child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .bottom(px(2.0))
                        .left(px((vis_ix - 1.25).max(0.0)))
                        .w(px(2.5))
                        .rounded(px(2.0))
                        .bg(pal.accent),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(1.0))
                        .left(px((vis_ix - 4.0).max(0.0)))
                        .size(px(8.0))
                        .rounded(px(99.0))
                        .bg(pal.accent),
                )
            });

        let header_bar = div()
            .id("search-table-header")
            .relative()
            .w_full()
            .h(px(TABLE_HEADER_HEIGHT))
            .flex()
            .when(rtl, |d| d.justify_end())
            .flex_shrink_0()
            .overflow_hidden()
            .bg(header_bg)
            .border_b_1()
            .border_color(pal.border_hairline)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.open_column_menu_at(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        None,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(header_inner)
            // 表头逻辑末端常驻列设置按钮（紧邻 14px 滚动槽，LTR 在右、RTL 在左）
            .child(
                div()
                    .id("col-hdr-settings-btn")
                    .absolute()
                    .top_0()
                    .when(!rtl, |d| d.right_0().border_l_1())
                    .when(rtl, |d| d.left_0().border_r_1())
                    .w(px(COLUMN_SETTINGS_BTN_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if self.column_menu.is_some() {
                        pal.control_active
                    } else {
                        header_bg
                    })
                    .border_color(pal.border_hairline)
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.column_menu.is_some() {
                                this.column_menu = None;
                                cx.notify();
                            } else {
                                let menu_x = if rtl {
                                    f32::from(ev.position.x) + 4.0
                                } else {
                                    f32::from(ev.position.x) - 236.0
                                };
                                this.open_column_menu_at(
                                    menu_x,
                                    f32::from(ev.position.y) + 14.0,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child(
                        lucide_svg("sliders-horizontal", 12.5).text_color(
                            if self.column_menu.is_some() {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            },
                        ),
                    ),
            );

        // ── 2. 统一纵滚计算（物理轨道唯一事实源：严禁重复扣减 HSCROLL_GUTTER_H，与右侧轨道 0.00px 对齐）──
        let body_vp_h = self.effective_vscroll_track_height();
        let row_stride = table_row_stride(self.settings.density);

        let (
            vis_range,
            sub_top_px,
            v_scrollable,
            v_thumb_h,
            v_thumb_top,
            v_max_scroll,
            v_display_first_row,
        ) = if has_var_snippets {
            let mut prefix = Vec::with_capacity(self.results.len() + 1);
            let mut acc = 0.0f64;
            prefix.push(0.0);
            for h in &self.results {
                acc += (row_stride + snippet_card_extra_height(h.snippets.len())) as f64;
                prefix.push(acc);
            }
            let vm = compute_var_vscroll_metrics(&prefix, body_vp_h, self.var_vscroll_px);
            self.var_vscroll_px = vm.clamped_px;
            self.last_var_prefix_tops = prefix;
            (
                vm.first_row..vm.visible_end,
                vm.sub_top_px,
                vm.scrollable,
                vm.thumb_h,
                vm.thumb_top,
                vm.max_scroll_px,
                vm.first_row,
            )
        } else {
            self.last_var_prefix_tops.clear();
            let vm = compute_vscroll_metrics(total_rows, body_vp_h, row_stride, self.vscroll_row_pos);
            self.vscroll_row_pos = vm.clamped_pos;
            (
                vm.first_row..vm.visible_end,
                vm.sub_row_px,
                vm.scrollable,
                vm.thumb_h,
                vm.thumb_top,
                vm.max_top_row,
                vm.first_row,
            )
        };

        if self.inline_rename.as_ref().is_some_and(|edit| !vis_range.contains(&edit.row) && !edit.saving) {
            self.inline_rename = None;
            self.restore_query_focus = true;
            cx.notify();
        }
        self.ensure_viewport_pages_loaded(vis_range.clone(), cx);
        // 高速拖拽滚动条期间跳过过路行的原生 Shell 图标与扩展属性 IPC 预取，稳住 120fps 0 卡顿，松手即补全！
        if self.vscroll_drag.is_none() {
            self.prefetch_native_icons_for_range(vis_range.clone(), cx);
            self.prefetch_extended_properties_for_range(vis_range.clone(), cx);
        }

        let mut rendered_rows = Vec::with_capacity(vis_range.len());
        for idx in vis_range {
            if let Some(hit) = self.hit_cloned(idx) {
                rendered_rows.push(
                    self.render_single_table_row(
                        idx,
                        &hit,
                        &layout.columns,
                        base_row_h,
                        name_font_px,
                        icon_box_px,
                        icon_svg_px,
                        show_snippets_block,
                        run_count_col_visible,
                        &keywords,
                        &mono_font,
                        pal,
                        cx,
                    )
                    .into_any_element(),
                );
            } else {
                rendered_rows.push(
                    self.render_skeleton_table_row(idx, &layout.columns, base_row_h, pal)
                        .into_any_element(),
                );
            }
        }

        let measured_h_slot = self.measured_table_h.clone();
        let measured_x_slot = self.measured_table_x.clone();
        let measured_y_slot = self.measured_table_y.clone();
        let measured_vtrack_y_slot = self.measured_vtrack_y.clone();
        let measured_vtrack_h_slot = self.measured_vtrack_h.clone();
        let measured_vtrack_h_body_sync = self.measured_vtrack_h.clone();
        let measured_htrack_x_slot = self.measured_htrack_x.clone();
        let measured_htrack_w_slot = self.measured_htrack_w.clone();

        // ── 3. 表体视口：严格物理双轴滚轮隔离（垂直滚轮 100% 锁死 Y 轴 + stop_propagation）──
        let body_viewport = div()
            .id("search-results-vviewport")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .when(rtl, |d| d.items_end())
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.table_body_hovered != *hovered {
                    this.table_body_hovered = *hovered;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                // 严禁任何滚轮事件泄漏冒泡至父层引发误横滚
                cx.stop_propagation();
                let (raw_dx, raw_dy): (f64, f64) = match ev.delta {
                    ScrollDelta::Lines(pt) => ((pt.x as f64) * 36.0, (pt.y as f64) * 3.0),
                    ScrollDelta::Pixels(pt) => (
                        f32::from(pt.x) as f64,
                        (f32::from(pt.y) as f64) / (row_stride as f64),
                    ),
                };

                // 仅 Shift+滚轮 或 触摸板/倾斜滚轮原生水平分量大于垂直分量时才横向滚动
                let wants_horizontal = ev.modifiers.shift
                    || (raw_dx.abs() > 0.1
                        && match ev.delta {
                            ScrollDelta::Lines(pt) => pt.x.abs() > pt.y.abs(),
                            ScrollDelta::Pixels(pt) => {
                                f32::from(pt.x).abs() > f32::from(pt.y).abs()
                            }
                        });

                if wants_horizontal {
                    if max_hscroll > 1.0 {
                        let step_px = if ev.modifiers.shift && raw_dx.abs() < 0.1 {
                            -(raw_dy as f32) * 42.0
                        } else {
                            -(raw_dx as f32)
                        };
                        let next_x = (this.hscroll_px + step_px).clamp(0.0, max_hscroll);
                        if (next_x - this.hscroll_px).abs() >= 0.5 {
                            this.hscroll_px = next_x;
                            cx.notify();
                        }
                    }
                    return;
                }

                // 默认垂直滚轮 100% 只驱动纵向滚动（即使触顶/触底也绝不横滚 1px！）
                if raw_dy.abs() > 1e-6 {
                    if has_var_snippets {
                        let dy_px = match ev.delta {
                            ScrollDelta::Lines(pt) => -(pt.y as f64) * (row_stride as f64) * 2.5,
                            ScrollDelta::Pixels(pt) => -(f32::from(pt.y) as f64),
                        };
                        let next = (this.var_vscroll_px + dy_px).clamp(0.0, v_max_scroll);
                        if (next - this.var_vscroll_px).abs() >= 0.5 {
                            this.var_vscroll_px = next;
                            cx.notify();
                        }
                    } else {
                        let next = (this.vscroll_row_pos - raw_dy).clamp(0.0, v_max_scroll);
                        if (next - this.vscroll_row_pos).abs() > 1e-4 {
                            this.vscroll_row_pos = next;
                            cx.notify();
                        }
                    }
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let h: f32 = bounds.size.height.into();
                        if h.is_finite() && h >= 48.0 {
                            let prev = f32::from_bits(measured_h_slot.load(AtomicOrdering::Relaxed));
                            if (h - prev).abs() >= 1.0 {
                                measured_h_slot.store(h.to_bits(), AtomicOrdering::Relaxed);
                                // 若轨道高度尚为 0，先同步一次并立刻刷新下一帧，杜绝窗口拉伸/F11/横幅变动后滑块悬空
                                if f32::from_bits(
                                    measured_vtrack_h_body_sync.load(AtomicOrdering::Relaxed),
                                ) < 48.0
                                {
                                    measured_vtrack_h_body_sync
                                        .store(h.to_bits(), AtomicOrdering::Relaxed);
                                }
                                window.refresh();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                v_flex()
                    .w(px(content_w))
                    .when(!rtl, |d| d.ml(px(-cur_hscroll)))
                    .when(rtl, |d| d.mr(px(-cur_hscroll)))
                    .mt(px(-sub_top_px))
                    .py(px(TABLE_BODY_PAD_Y))
                    .gap(px(2.0))
                    .children(rendered_rows),
            )
            .when_some(active_guide_x, |el, gx| {
                let guide_x = if rtl {
                    (available_table_w - (gx - cur_hscroll) - 0.75).max(0.0)
                } else {
                    (gx - cur_hscroll - 0.75).max(0.0)
                };
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(guide_x))
                        .w(px(1.5))
                        .bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0xB0 } else { 0x88 },
                        )),
                )
            })
            .when_some(active_reorder_insert_x, |el, ix| {
                let ins_x = if rtl {
                    (available_table_w - (ix - cur_hscroll) - 1.0).max(0.0)
                } else {
                    (ix - cur_hscroll - 1.0).max(0.0)
                };
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(ins_x))
                        .w(px(2.0))
                        .bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0x88 } else { 0x66 },
                        )),
                )
            });

        // ── 4. 底部受控横向微晶胶囊滚动条（全高 12px 命中热区 + 点击直达连拖 + 静默 4px -> 悬停/拖拽 9px）──
        let is_dragging_hscroll = self.hscroll_drag.is_some();
        let h_thumb_bar = if show_hscroll_bar {
            let measured_hw = f32::from_bits(self.measured_htrack_w.load(AtomicOrdering::Relaxed));
            let track_w = if measured_hw.is_finite() && measured_hw >= 80.0 {
                measured_hw
            } else {
                available_table_w.max(120.0)
            };
            let h_thumb_w = ((track_w / layout.table_total_width.max(track_w)) * track_w)
                .clamp(36.0, track_w);
            let h_travel = (track_w - h_thumb_w).max(0.0);
            let h_thumb_left = if max_hscroll > 0.0 && h_travel > 0.0 {
                (cur_hscroll / max_hscroll) * h_travel
            } else {
                0.0
            };
            let h_bar_thick = if is_dragging_hscroll {
                9.0f32
            } else if self.hscroll_gutter_hovered {
                8.0f32
            } else {
                4.0f32
            };
            let h_bg = if is_dragging_hscroll {
                pal.accent
            } else if self.hscroll_gutter_hovered {
                if pal.dark { hsla(0.0, 0.0, 1.0, 0.42) } else { hsla(0.0, 0.0, 0.0, 0.36) }
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.20)
            } else {
                hsla(0.0, 0.0, 0.0, 0.16)
            };

            Some(
                div()
                    .id("search-hscroll-track")
                    .relative()
                    .w_full()
                    .h(px(HSCROLL_GUTTER_H))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(if self.hscroll_gutter_hovered || is_dragging_hscroll {
                        pal.border_hairline
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.hscroll_gutter_hovered != *hovered {
                            this.hscroll_gutter_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let measured_hx =
                                f32::from_bits(this.measured_htrack_x.load(AtomicOrdering::Relaxed));
                            let ox = if measured_hx.is_finite() && measured_hx > 0.0 {
                                measured_hx
                            } else {
                                f32::from_bits(this.measured_table_x.load(AtomicOrdering::Relaxed))
                            };
                            let grab = h_thumb_w * 0.5;
                            let ratio = compute_abs_scroll_ratio(
                                f32::from(ev.position.x),
                                ox,
                                track_w,
                                h_thumb_w,
                                grab,
                            );
                            this.hscroll_px = ((ratio as f32) * max_hscroll).clamp(0.0, max_hscroll);
                            this.hscroll_drag = Some(HScrollDrag { grab_offset: grab });
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let hx: f32 = bounds.origin.x.into();
                                let hw: f32 = bounds.size.width.into();
                                if hx.is_finite() {
                                    measured_htrack_x_slot.store(hx.to_bits(), AtomicOrdering::Relaxed);
                                }
                                if hw.is_finite() && hw >= 80.0 {
                                    let prev = f32::from_bits(
                                        measured_htrack_w_slot.load(AtomicOrdering::Relaxed),
                                    );
                                    if (hw - prev).abs() >= 1.0 {
                                        measured_htrack_w_slot
                                            .store(hw.to_bits(), AtomicOrdering::Relaxed);
                                        window.refresh();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        // 全高 12px 透明命中热区（内部垂直居中渲染微晶胶囊，彻底杜绝抓偏）
                        div()
                            .id("search-hscroll-thumb")
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(px(h_thumb_left))
                            .w(px(h_thumb_w))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let measured_hx = f32::from_bits(
                                        this.measured_htrack_x.load(AtomicOrdering::Relaxed),
                                    );
                                    let ox = if measured_hx.is_finite() && measured_hx > 0.0 {
                                        measured_hx
                                    } else {
                                        f32::from_bits(
                                            this.measured_table_x.load(AtomicOrdering::Relaxed),
                                        )
                                    };
                                    let grab = (f32::from(ev.position.x) - (ox + h_thumb_left))
                                        .clamp(0.0, h_thumb_w);
                                    this.hscroll_drag = Some(HScrollDrag { grab_offset: grab });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(h_bar_thick))
                                    .rounded(px(99.0))
                                    .bg(h_bg),
                            ),
                    ),
            )
        } else {
            None
        };

        // ── 5. 贴窗最右缘 14px 专属槽：4 态自适应微晶胶囊纵向滚动条（永远 0 压字 + 0 悬空 + 全宽 14px 热区！）──
        //   State 0 静默/滚轮滚动: 4px 轻透细丝（命中热区恒定 14px 全槽宽）
        //   State 1 鼠标在列表区:  6px 轻唤醒胶囊
        //   State 2 鼠标悬停滚槽: 11px 饱满易抓大胶囊
        //   State 3 按住拖拽滑块: 12px 主题色胶囊 + 实时 `#行号 / 总数` 定位气泡
        let is_dragging_vscroll = self.vscroll_drag.is_some();
        let (v_capsule_w, v_thumb_color) = if is_dragging_vscroll {
            (12.0f32, pal.accent)
        } else if self.vscroll_gutter_hovered {
            (
                11.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.44)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.38)
                },
            )
        } else if self.table_body_hovered {
            (
                6.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.24)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.20)
                },
            )
        } else {
            (
                4.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.14)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.12)
                },
            )
        };

        let right_scrollbar_gutter = v_flex()
            .w(px(SCROLLBAR_GUTTER_W))
            .h_full()
            .flex_shrink_0()
            // 顶部对齐表头高度，视觉连续无断差
            .child(
                div()
                    .w_full()
                    .h(px(TABLE_HEADER_HEIGHT))
                    .flex_shrink_0()
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline),
            )
            .child(
                div()
                    .id("search-vscroll-track")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(if self.vscroll_gutter_hovered || is_dragging_vscroll {
                        if pal.dark {
                            hsla(0.0, 0.0, 1.0, 0.03)
                        } else {
                            hsla(0.0, 0.0, 0.0, 0.024)
                        }
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.vscroll_gutter_hovered != *hovered {
                            this.vscroll_gutter_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    // 物理实测轨道几何作为唯一事实源（窗口拉伸/F11/横幅显隐瞬间 window.refresh() 对齐，永不悬空）
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let ty: f32 = bounds.origin.y.into();
                                let th: f32 = bounds.size.height.into();
                                if ty.is_finite() {
                                    measured_vtrack_y_slot
                                        .store(ty.to_bits(), AtomicOrdering::Relaxed);
                                }
                                if th.is_finite() && th >= 48.0 {
                                    let prev = f32::from_bits(
                                        measured_vtrack_h_slot.load(AtomicOrdering::Relaxed),
                                    );
                                    if (th - prev).abs() >= 1.0 {
                                        measured_vtrack_h_slot
                                            .store(th.to_bits(), AtomicOrdering::Relaxed);
                                        window.refresh();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .when(v_scrollable, |track| {
                        track
                            // 轨道空白处按下左键：滑块中心瞬移到光标处并顺势无缝进入连续拖拽（指哪打哪、一拉即走）
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let measured_ty = f32::from_bits(
                                        this.measured_vtrack_y.load(AtomicOrdering::Relaxed),
                                    );
                                    let track_top = if measured_ty.is_finite() && measured_ty > 0.0 {
                                        measured_ty
                                    } else {
                                        f32::from_bits(
                                            this.measured_table_y.load(AtomicOrdering::Relaxed),
                                        ) + TABLE_HEADER_HEIGHT
                                    };
                                    let usable_origin = track_top + VSCROLL_TRACK_EDGE_PAD;
                                    let usable_track =
                                        (body_vp_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
                                    let grab = v_thumb_h * 0.5;
                                    let ratio = compute_abs_scroll_ratio(
                                        f32::from(ev.position.y),
                                        usable_origin,
                                        usable_track,
                                        v_thumb_h,
                                        grab,
                                    );
                                    let next_pos = (ratio * v_max_scroll).clamp(0.0, v_max_scroll);
                                    if has_var_snippets {
                                        this.var_vscroll_px = next_pos;
                                    } else {
                                        this.vscroll_row_pos = next_pos;
                                    }
                                    this.vscroll_drag = Some(VScrollDrag {
                                        grab_offset: grab,
                                        is_var_height: has_var_snippets,
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                // 全宽 14px 透明命中热区（内部居中渲染 4/6/11/12px 精致微晶胶囊，绝不抓偏！）
                                div()
                                    .id("search-vscroll-thumb")
                                    .absolute()
                                    .left_0()
                                    .w_full()
                                    .top(px(v_thumb_top))
                                    .h(px(v_thumb_h))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let measured_ty = f32::from_bits(
                                                this.measured_vtrack_y.load(AtomicOrdering::Relaxed),
                                            );
                                            let track_top =
                                                if measured_ty.is_finite() && measured_ty > 0.0 {
                                                    measured_ty
                                                } else {
                                                    f32::from_bits(
                                                        this.measured_table_y
                                                            .load(AtomicOrdering::Relaxed),
                                                    ) + TABLE_HEADER_HEIGHT
                                                };
                                            let thumb_abs_top = track_top + v_thumb_top;
                                            let grab = (f32::from(ev.position.y) - thumb_abs_top)
                                                .clamp(0.0, v_thumb_h);
                                            this.vscroll_drag = Some(VScrollDrag {
                                                grab_offset: grab,
                                                is_var_height: has_var_snippets,
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(v_capsule_w))
                                            .h_full()
                                            .rounded(px(99.0))
                                            .bg(v_thumb_color),
                                    ),
                            )
                    }),
            )
            // 横向滚动条存在时在右下角补齐 12px 对齐角块，确保左表体与右轨道底边 0.00px 齐平
            .when(show_hscroll_bar, |col| {
                col.child(
                    div()
                        .w_full()
                        .h(px(HSCROLL_GUTTER_H))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(if self.hscroll_gutter_hovered || is_dragging_hscroll {
                            pal.border_hairline
                        } else {
                            gpui_kit::transparent_black()
                        }),
                )
            });

        // ── 6. 组合：主区（表头 + 表体 + 可选横滚槽）+ 贴窗逻辑末端 14px 专属滚动槽（LTR 在右，RTL 自动翻转至最左侧！）──
        h_dir()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        if ox.is_finite() {
                            measured_x_slot.store(ox.to_bits(), AtomicOrdering::Relaxed);
                        }
                        if oy.is_finite() {
                            measured_y_slot.store(oy.to_bits(), AtomicOrdering::Relaxed);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(header_bar)
                    .child(body_viewport)
                    .when_some(h_thumb_bar, |col, hbar| col.child(hbar)),
            )
            .child(right_scrollbar_gutter)
            // 百万行高速拖滑块时的实时行号浮标（RTL 时自动跟随左侧滚动条）
            .when(is_dragging_vscroll && total_rows > 1_000, |root| {
                let display_row = (v_display_first_row + 1).min(total_rows);
                let badge_top = (TABLE_HEADER_HEIGHT + v_thumb_top + v_thumb_h * 0.5 - 13.0)
                    .clamp(
                        TABLE_HEADER_HEIGHT + 4.0,
                        (TABLE_HEADER_HEIGHT + body_vp_h - 30.0).max(TABLE_HEADER_HEIGHT + 4.0),
                    );
                root.child(
                    div()
                        .absolute()
                        .top(px(badge_top))
                        .when(!rtl, |d| d.right(px(SCROLLBAR_GUTTER_W + 6.0)))
                        .when(rtl, |d| d.left(px(SCROLLBAR_GUTTER_W + 6.0)))
                        .h(px(24.0))
                        .px(px(9.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow(floating_shadows(pal.dark))
                        .flex()
                        .items_center()
                        .font_family(mono_font.clone())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(ltr_isolate(&format!(
                            "#{} / {}",
                            format_thousands_u64(display_row as u64),
                            format_thousands_u64(total_rows as u64)
                        ))),
                )
            })
    }

    /// 渲染表头右键 / 右端设置按钮弹出的完整列管理浮卡（含单列拟合/隐藏 + Tier1 勾选 + 最近使用 + 添加 48+ 属性列 + 管理列）
    pub(in crate::views::search) fn render_column_menu_overlay(
        &self,
        menu: &ColumnMenuState,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible_count = self.columns_config.visible.len();
        let target_col = menu.target_col.clone();
        let menu_max_h = (vp_h - menu.y - 12.0).clamp(200.0, 560.0);
        let recent_ext: Vec<TableColId> = self
            .columns_config
            .recent
            .iter()
            .filter(|c| matches!(c, TableColId::Extended(_)))
            .take(5)
            .cloned()
            .collect();

        div()
            .id("search-col-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .child(
                // 外层绝对定位外壳与内层 overflow_y_scrollbar 物理分层，确保右键列菜单精准落位光标处
                div()
                    .id("search-col-menu-card")
                    .absolute()
                    .left(px(menu.x))
                    .top(px(menu.y))
                    .w(px(268.0))
                    .max_h(px(menu_max_h))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        v_flex()
                            .w_full()
                            .max_h(px((menu_max_h - 2.0).max(160.0)))
                            .overflow_y_scrollbar()
                            .p(px(5.0))
                            .gap(px(2.0))
                            // 顶部标题与拖拽提示
                    .child(
                        v_flex()
                            .px(px(9.0))
                            .py(px(4.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("选择与管理列")),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt(
                                                "已显 {{count}} 列",
                                                &[("count", &visible_count.to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("拖拽表头可自由调序 · 双击分隔线拟合列宽")),
                            ),
                    )
                    // 针对当前右键列的快捷项（单列拟合 + 隐藏当前列）
                    .when_some(target_col, |card, tcol| {
                        let tlabel = tcol.label_zh();
                        let tcol_fit = tcol.clone();
                        let tcol_hide = tcol.clone();
                        let can_hide = !tcol.is_required();
                        card.child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .id("col-menu-fit-target")
                                    .w_full()
                                    .h(px(27.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(8.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.column_menu = None;
                                        this.auto_fit_single_column(tcol_fit.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg("maximize-2", 12.5).text_color(pal.text_secondary)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "自动调整「{{label}}」列宽",
                                                &[("label", &tlabel)],
                                            )),
                                    ),
                            )
                            .when(can_hide, |c2| {
                                c2.child(
                                    h_dir()
                                        .id("col-menu-hide-target")
                                        .w_full()
                                        .h(px(27.0))
                                        .px(px(9.0))
                                        .rounded(px(R_CONTROL))
                                        .gap(px(8.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.column_menu = None;
                                            if this.columns_config.hide_col(&tcol_hide) {
                                                this.columns_config.save_to_default_path();
                                                cx.notify();
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .child(lucide_svg("eye-off", 12.5).text_color(pal.text_secondary)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(i18n::tr_zh_fmt(
                                                    "隐藏「{{label}}」列",
                                                    &[("label", &tlabel)],
                                                )),
                                        ),
                                )
                            })
                    })
                    .child(flat_divider(pal))
                    // Tier 1 全部 11 个基础列快速勾选
                    .children(ALL_COLUMNS.iter().map(|&col| {
                        let sp = col.spec();
                        let cid = TableColId::Builtin(col);
                        let checked = self.columns_config.is_col_visible(&cid);
                        let required = sp.required;
                        h_dir()
                            .id(SharedString::from(format!("col-menu-item-{}", sp.id)))
                            .w_full()
                            .h(px(25.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .justify_between()
                            .when(!required, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_column_visibility(cid.clone(), cx);
                                    }))
                            })
                            .child(
                                h_dir()
                                    .flex_1()
                                    .gap(px(8.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .size(px(14.0))
                                            .rounded(px(4.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if checked {
                                                if required {
                                                    pal.control_track
                                                } else {
                                                    pal.accent_soft
                                                }
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if checked {
                                                if required {
                                                    pal.border_strong
                                                } else {
                                                    pal.accent_border
                                                }
                                            } else {
                                                pal.border_strong
                                            })
                                            .when(checked, |box_el| {
                                                box_el.child(
                                                    lucide_svg("check", 10.5).text_color(
                                                        if required {
                                                            pal.text_muted
                                                        } else {
                                                            pal.accent_text
                                                        },
                                                    ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if required {
                                                pal.text_muted
                                            } else {
                                                pal.text_primary
                                            })
                                            .truncate()
                                            .child(sp.label()),
                                    ),
                            )
                            .when(required, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("必选")),
                                )
                            })
                    }))
                    // 最近使用的扩展属性快捷开关
                    .when(!recent_ext.is_empty(), |card| {
                        card.child(flat_divider(pal))
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .px(px(9.0))
                                    .py(px(2.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("最近使用的扩展列")),
                            )
                            .children(recent_ext.into_iter().map(|rc| {
                                let checked = self.columns_config.is_col_visible(&rc);
                                let label = rc.label_zh();
                                let rid = rc.id_str().to_string();
                                h_dir()
                                    .id(SharedString::from(format!("col-menu-recent-{rid}")))
                                    .w_full()
                                    .h(px(25.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(8.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_column_visibility(rc.clone(), cx);
                                    }))
                                    .child(
                                        div().flex_shrink_0().child(
                                            lucide_svg(
                                                if checked { "check" } else { "plus" },
                                                11.5,
                                            )
                                            .text_color(if checked {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(label),
                                    )
                            }))
                    })
                    .child(flat_divider(pal))
                    // Tier 2 / Tier 3 属性选择器与列管理器弹窗入口
                    .child(
                        h_dir()
                            .id("col-menu-add-props")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_property_picker_modal(false, window, cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("plus", 13.0).text_color(pal.accent_text)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(i18n::tr_zh("添加属性列（48+ 媒体/EXIF/哈希）…")),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("col-menu-organize")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_column_manager_modal(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("columns-3", 13.0).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("管理表格列与顺序…")),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .id("col-menu-autofit-all")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_fit_all_columns(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("sliders-horizontal", 12.5).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("自动调整所有列宽（自适应）")),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("col-menu-reset-default")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_columns_to_default(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("rotate-ccw", 12.5).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("恢复默认 7 列与顺序")),
                            ),
                    ),
                    ),
            )
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试
// ─────────────────────────────────────────────────────────────────────────────

