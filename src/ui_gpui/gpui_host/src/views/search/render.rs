// ─────────────────────────────────────────────────────────────────────────────
// search/render.rs — SearchAppView 主面板与工具栏 Render 实现
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl Render for SearchAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        sync_window_rem_size(window);
        let cur_locale = i18n::locale_code();
        if cur_locale != self.last_locale_code {
            self.last_locale_code = cur_locale;
            self.sync_all_input_placeholders(window, cx);
        }
        let rtl = is_rtl();
        if std::mem::take(&mut self.pending_sync_query_input_and_placeholder) {
            let synced_q = self.query.clone();
            self.query_input.update(cx, |st, cx| {
                if st.value().to_string() != synced_q {
                    st.set_value(synced_q, window, cx);
                }
            });
            self.sync_input_placeholder(window, cx);
        }
        let live_input = self.query_input.read(cx).value().to_string();
        if live_input != self.query {
            self.pending_apply_default_scope_on_settings_sync = false;
            self.last_applied_launch_scope = None;
            self.query = live_input;
            self.selected_idx = None;
            self.trigger_search(cx);
            self.schedule_auto_record_history(cx);
        }
        let _ = self.drain_async_updates(cx);
        if std::mem::take(&mut self.pending_sync_query_input_and_placeholder) {
            let synced_q = self.query.clone();
            self.query_input.update(cx, |st, cx| {
                if st.value().to_string() != synced_q {
                    st.set_value(synced_q, window, cx);
                }
            });
            self.sync_input_placeholder(window, cx);
        }
        if self.pending_external_drop.is_some() && !cx.has_active_drag() {
            self.pending_external_drop = None;
        }
        if self
            .highlighted_pinned_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.highlighted_pinned_item_ids.clear();
            self.highlighted_pinned_until = None;
        }
        if std::mem::take(&mut self.pending_hide_after_open) {
            self.maybe_hide_after_open(window, cx);
        }
        // The window material may be transparent. Mount only the active page
        // so the search controls cannot paint or receive input below the editor.
        let pal = crate::window_shell::palette_for_main_window(self.dark, &self.accent, window);
        if let Some(batch) = self.batch.as_ref() {
            return v_flex()
                .id("search-batch-root")
                .track_focus(&self.results_focus)
                .size_full()
                .overflow_hidden()
                .bg(pal.window_bg)
                .text_color(pal.text_primary)
                .on_key_down(cx.listener(Self::handle_key_down))
                .child(TitleBar::new().h(spx(TITLEBAR_H)).child(
                    titlebar_safe_content_row(window.viewport_size().width)
                        .px(spx(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(i18n::t_str("search.batchTitle")),
                        ),
                ))
                .child(self.render_batch(batch, pal, cx));
        }
        if self.inline_rename.as_ref().is_some_and(|edit| {
            self.hit_at(edit.row).is_none_or(|hit| {
                hit.path != edit.hit.path
                    || (hit.result_type != "file" && hit.result_type != "shortcut")
            })
        }) {
            self.inline_rename = None;
            self.restore_query_focus = true;
        }
        if std::mem::take(&mut self.restore_query_focus) && self.inline_rename.is_none() {
            self.query_input.update(cx, |st, cx| st.focus(window, cx));
        }

        // 消费 `search.browseFolder` 异步选中的目录路径并精准回填至固定搜索弹窗输入框
        if let Some(picked) = self
            .action_notice
            .as_deref()
            .and_then(|s| s.strip_prefix("__PIN_FOLDER_PICKED__:"))
            .map(String::from)
        {
            self.pin_folder_input
                .update(cx, |st, cx| st.set_value(picked.clone(), window, cx));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已选定目录：{{path}}",
                &[("path", picked.as_str())],
            ));
        }

        // 消费 `search.browseLocalLaunchTarget` 异步选中的目标路径并回填至本地启动项编辑弹窗
        if let Some(picked_target) = self.pending_pitem_target_from_picker.take() {
            let derived_title = derive_pinned_title_from_target(&picked_target);
            self.pitem_target_input
                .update(cx, |st, cx| st.set_value(picked_target.clone(), window, cx));
            if self.pitem_title_input.read(cx).value().trim().is_empty()
                && !derived_title.is_empty()
            {
                self.pitem_title_input
                    .update(cx, |st, cx| st.set_value(derived_title, window, cx));
            }
            if let Some(ref mut modal) = self.pinned_item_editor_modal {
                let is_dir = std::path::Path::new(&picked_target).is_dir();
                modal.is_directory = is_dir;
                modal.kind = infer_pinned_item_kind(&picked_target, is_dir);
            }
        }

        // 消费搜索框文件夹选择器异步返回的目录作用域并立即聚焦输入框
        if let Some(picked_dir) = self.pending_scope_from_picker.take() {
            let dir_lbl = folder_scope_display_label(&picked_dir);
            if self.active_web_engine_id.is_some() {
                self.active_web_engine_id = None;
            }
            self.apply_folder_scope(Some(picked_dir), window, cx);
            self.query_input.update(cx, |st, cx| {
                st.focus(window, cx);
            });
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已限定在「{{dir}}」内搜索",
                &[("dir", dir_lbl.as_str())],
            ));
        }

        // 全局统一响应 5 档表面材质（云母轻透 / 深层云母 / 磨砂亚克力 / 纯净瓷纸 / 护眼暖纸）且零重复叠涂
        let canvas_bg = pal.paper_bg;
        let active_seasonal_theme = self.active_seasonal_theme();
        let seasonal_overlay_el = seasonal_decorations::render_search_bar_seasonal_overlay(
            active_seasonal_theme,
            self.settings.seasonal.motion_mode,
            self.seasonal_reduced_motion,
            self.seasonal_entrance_epoch,
            self.seasonal_snow_tick,
            pal,
            self.surface_material,
            rtl,
        );
        let ipc_online = is_ipc_connected();
        let ordered_cats = self.ordered_categories();
        let selected_hit = self.selected_idx.and_then(|i| self.hit_cloned(i));
        let results_len = self.total_row_count();
        let is_empty_home = self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && results_len == 0
            && !self.searching
            && !self.service_initializing
            && self.calc_result.is_none();
        let show_inspector = !is_empty_home && self.inspector_open && results_len > 0;
        let current_pinned = self.is_current_search_pinned();
        let vp_w: f32 = window.viewport_size().width.into();
        let vp_h: f32 = window.viewport_size().height.into();
        let active_syntax_comp = self.active_syntax_completion();
        let drawer_deduction = if active_syntax_comp.is_some() {
            scale_dim(38.0)
        } else {
            0.0
        };
        self.estimated_table_h = (vp_h - scale_dim(166.0) - drawer_deduction).max(scale_dim(160.0));
        let inspector_deduction = if show_inspector {
            scale_dim(312.0) + 1.0
        } else {
            0.0
        };
        // 主表格直出全宽（贴窗逻辑末端留出 14px 专属 4 态自适应滚动条槽，绝不重叠最后列文字！）
        let available_table_w = (vp_w - SCROLLBAR_GUTTER_W - inspector_deduction).max(320.0);
        let table_layout = compute_resolved_column_widths(&self.columns_config, available_table_w);
        if !table_layout.overflows_x && self.hscroll_px.abs() > 0.5 {
            self.hscroll_px = 0.0;
        } else if table_layout.overflows_x {
            let max_hx = (table_layout.table_total_width - available_table_w).max(0.0);
            self.hscroll_px = self.hscroll_px.clamp(0.0, max_hx);
        }
        self.last_resolved_widths.clear();
        for (col, w) in &table_layout.columns {
            self.last_resolved_widths.insert(col.clone(), *w);
        }
        let total_idx_display = self.total_indexed.max(self.db_stats.total_records);
        let is_empty_index = is_honest_empty_index_state(
            ipc_online,
            self.db_stats_loaded,
            self.service_initializing,
            self.searching,
            self.rebuilding_index,
            self.db_stats.indexing,
            self.db_stats.rebuild_in_progress,
            &self.db_stats.phase,
            total_idx_display,
        );
        let is_service_standby = is_service_standby_state(
            ipc_online,
            self.db_stats_loaded,
            total_idx_display,
            self.service_initializing,
            self.searching,
            self.rebuilding_index,
            self.db_stats.indexing,
            self.db_stats.rebuild_in_progress,
        );
        let status_dot_color = if self.service_initializing
            || self.searching
            || self.rebuilding_index
            || self.db_stats.indexing
            || self.db_stats.rebuild_in_progress
        {
            pal.accent
        } else if is_empty_index {
            pal.warning
        } else if is_service_standby {
            pal.text_muted
        } else if ipc_online {
            pal.success
        } else {
            pal.warning
        };

        let title_icon_btn = |id: &'static str, active: bool| {
            titlebar_clickable(
                div()
                    .id(id)
                    .size(spx(BTN_H_COMPACT))
                    .flex_shrink_0()
                    .rounded(spx(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if active {
                        pal.control_active
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        pal.border_strong
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(pal.wash_strong)),
            )
        };

        let selected_footer_str = match (self.selected_idx, selected_hit.as_ref()) {
            (Some(sidx), Some(h)) => {
                let sz = if !h.is_dir && h.size_bytes > 0 {
                    format!(
                        " ({})",
                        ltr_isolate(&format_size(h.size_bytes, h.is_dir, &h.result_type))
                    )
                } else {
                    String::new()
                };
                let idx_s = format_thousands_u64((sidx + 1) as u64);
                let total_s = format_thousands_u64(results_len as u64);
                i18n::tr_zh_fmt_str(
                    " · 选中 {{idx}}/{{total}}{{size}}",
                    &[
                        ("idx", idx_s.as_str()),
                        ("total", total_s.as_str()),
                        ("size", sz.as_str()),
                    ],
                )
            }
            _ => String::new(),
        };
        let row_pos_str = if results_len > 1000 && self.vscroll_row_pos >= 1.0 {
            let top_row = (self.vscroll_row_pos.floor() as usize + 1).min(results_len);
            format!(" · {}", ltr_isolate(&format!("#{}", format_thousands_u64(top_row as u64))))
        } else {
            String::new()
        };

        let is_empty_all_browse = self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && self.category == "all"
            && self.viewport.active;
        let results_s = format_thousands_u64(results_len as u64);
        let ms_s = self.elapsed_ms.to_string();
        let show_empty_index_warning = is_empty_index
            && self.action_notice.is_none()
            && !self.service_initializing
            && self.scan_progress.is_none();
        let status_summary_text = if let Some(ref note) = self.action_notice {
            note.clone()
        } else if self.selection.len() > 1 {
            format!("{}   ·   F2  {}", self.selection.len(), i18n::t_str("search.batchTitle"))
        } else if let Some((scanned, total)) = self.scan_progress {
            let scanned_s = format_thousands_u64(scanned);
            let total_s = format_thousands_u64(total);
            i18n::t_or_str(
                "",
                "已匹配 {{count}} 项 · {{scanned}}/{{total}}",
                "Matched {{count}} · {{scanned}}/{{total}}",
            )
            .replace("{{count}}", results_s.as_str())
            .replace("{{scanned}}", scanned_s.as_str())
            .replace("{{total}}", total_s.as_str())
        } else if show_empty_index_warning {
            i18n::tr_zh_str("索引为空 (0 项) · 按 F5 重建")
        } else if self.service_initializing {
            if results_len > 0 {
                i18n::t_or_str("", "已匹配 {{count}} 项", "Matched {{count}}")
                    .replace("{{count}}", results_s.as_str())
            } else {
                i18n::t_or_str("", "索引唤醒中", "Waking index")
            }
        } else if is_empty_all_browse || results_len > 0 {
            i18n::tr_zh_fmt_str("共 {{count}} 项", &[("count", results_s.as_str())])
        } else if is_service_standby {
            i18n::t_or_str("", "文件索引待机", "File index standby")
        } else if total_idx_display > 0 {
            let total_s = format_thousands_u64(total_idx_display);
            i18n::tr_zh_fmt_str("共 {{count}} 项", &[("count", total_s.as_str())])
        } else {
            i18n::t_or_str("", "就绪", "Ready")
        };
        let status_hover_detail = {
            let live_lbl = if self.settings.live_refresh_enabled {
                i18n::t_or_str("", "实时同步：已开启", "Live sync: On")
            } else {
                i18n::t_or_str("", "实时同步：已暂停", "Live sync: Paused")
            };
            let phase_lbl = if self.rebuilding_index || self.db_stats.indexing || self.db_stats.rebuild_in_progress {
                localize_index_phase(&self.db_stats.phase)
            } else if total_idx_display > 0 {
                let total_s = format_thousands_u64(total_idx_display);
                i18n::t_or_str("", "索引总计 {{total}} 项", "{{total}} indexed items")
                    .replace("{{total}}", total_s.as_str())
            } else {
                i18n::t_or_str("", "按需启动索引", "On-demand index")
            };
            format!("{phase_lbl} · {ms_s} ms{row_pos_str}{selected_footer_str} · {live_lbl}")
        };
        let preview_hk_footer = if self.settings.preview_shortcut.trim().is_empty() {
            "Space".to_string()
        } else {
            self.settings.preview_shortcut.clone()
        };
        let mode_badge_label = match self.search_mode {
            "content" => Some(i18n::tr_zh("仅全文")),
            "both" => Some(i18n::tr_zh("同步扫正文")),
            _ => None,
        };

        let root_drop_border = pal.accent;
        v_flex()
            .id("search-root")
            .track_focus(&self.results_focus)
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .when(self.column_resize_drag.is_some(), |el| {
                el.cursor_col_resize()
            })
            // 全窗级外部文件拖放接管（标准 OLE `.drag_over`/`.on_drop` + Capture 级 `on_drag_move`/`on_mouse_up_out`
            // 双保险，彻底绕过 GPUI 0.3.16 `last_input_modality == Keyboard` 盲区与 `.occlude()` 截断）
            .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                s.border_color(root_drop_border)
            })
            .on_drag_move::<gpui_kit::ExternalPaths>(cx.listener(
                |this, ev: &gpui_kit::DragMoveEvent<gpui_kit::ExternalPaths>, _, cx| {
                    let same_paths = this
                        .pending_external_drop
                        .as_ref()
                        .is_some_and(|st| st.paths.as_slice() == ev.drag(cx).paths());
                    if same_paths {
                        this.handle_external_drag_move_keep_paths(None, cx);
                    } else {
                        let paths = ev.drag(cx).paths().to_vec();
                        this.handle_external_drag_move(&paths, None, cx);
                    }
                },
            ))
            .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                this.clear_pending_external_drop(cx);
            }))
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                this.consume_external_file_drop(Some(paths.paths()), None, window, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_resize_move(ev, cx);
                this.handle_column_reorder_move(ev, cx);
                this.handle_category_drag_move(ev, cx);
                this.handle_result_order_drag_move(ev, cx);
                this.handle_home_section_drag_move(ev, cx);
                this.handle_pinned_item_card_drag_move(ev, cx);
                this.handle_pinned_category_drag_move(ev, cx);
                this.handle_vscroll_drag_move(ev, cx);
                this.handle_hscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.finish_column_resize(cx);
                    this.finish_column_reorder(cx);
                    this.finish_category_drag(window, cx);
                    this.finish_result_order_drag(cx);
                    this.finish_home_section_drag(cx);
                    this.finish_pinned_item_card_drag(cx);
                    this.finish_pinned_category_drag(cx);
                    this.finish_vscroll_drag(cx);
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    if cx.has_active_drag() && this.pending_external_drop.is_some() {
                        this.consume_external_file_drop(None, None, window, cx);
                        cx.stop_active_drag(window);
                        cx.stop_propagation();
                        return;
                    }
                    this.finish_column_resize(cx);
                    this.finish_column_reorder(cx);
                    this.finish_category_drag(window, cx);
                    this.finish_result_order_drag(cx);
                    this.finish_home_section_drag(cx);
                    this.finish_pinned_item_card_drag(cx);
                    this.finish_pinned_category_drag(cx);
                    this.finish_vscroll_drag(cx);
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极简可拖动顶栏（统一防溢出安全预算，绝不挤压原生三键）
            .child(
                TitleBar::new().h(spx(TITLEBAR_H)).child(
                    titlebar_safe_content_row(window.viewport_size().width)
                        .gap(spx(6.0))
                        .when(!rtl, |d| d.pr(spx(8.0)))
                        .when(rtl, |d| d.pl(spx(8.0)))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(spx(8.0))
                                .items_center()
                                .child(tools3000_brand_logo(17.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or(
                                            "search.title",
                                            SEARCH_WINDOW_TITLE,
                                            "Tools3000 Search",
                                        )),
                                )
                                .child(div().size(spx(6.5)).flex_shrink_0().rounded(px(99.0)).bg(status_dot_color))
                                .when_some(mode_badge_label, |row, ml| {
                                    row.child(
                                        titlebar_clickable(
                                            h_dir()
                                                .id("titlebar-reset-fast-mode")
                                                .flex_shrink_0()
                                                .px(spx(7.0))
                                                .py(spx(1.5))
                                                .gap(spx(4.0))
                                                .items_center()
                                                .rounded(spx(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .tooltip(|w, cx| {
                                                    gpui_kit::component::tooltip::Tooltip::new(
                                                        i18n::tr_zh(
                                                            "点击切回极速文件名模式（<5ms，按需搜正文）",
                                                        ),
                                                    )
                                                    .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_search_mode("name", window, cx);
                                                    this.action_notice = Some(i18n::tr_zh_str(
                                                        "已切回极速文件名模式（仅显式指定时扫描正文）",
                                                    ));
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .child(ml),
                                                )
                                                .child(
                                                    lucide_svg("x", scale_dim(11.0))
                                                        .text_color(pal.accent_text),
                                                ),
                                        ),
                                    )
                                }),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(spx(4.5))
                                .items_center()
                                // 1. 收藏（常用搜索）一级直达
                                .child(
                                    title_icon_btn(
                                        "search-pin-query",
                                        self.pinned_popover_open || current_pinned,
                                    )
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                            "常用搜索",
                                        ))
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_popover_open = !this.pinned_popover_open;
                                        if this.pinned_popover_open {
                                            this.history_dropdown_open = false;
                                            this.prefs_drawer_open = false;
                                            this.syntax_help_open = false;
                                            this.cat_more_menu_open = false;
                                            this.status_menu_open = false;
                                            this.column_menu = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("star", scale_dim(14.0)).text_color(
                                        if current_pinned || self.pinned_popover_open {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        },
                                    )),
                                )
                                // 2. 历史下拉 (Alt+Down / Ctrl+H) 一级直达
                                .child(
                                    title_icon_btn(
                                        "search-history-toggle",
                                        self.history_dropdown_open,
                                    )
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(i18n::t_or(
                                            "",
                                            "搜索历史 (Ctrl+H)",
                                            "Search history (Ctrl+H)",
                                        ))
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.history_dropdown_open = !this.history_dropdown_open;
                                        this.history_active_idx = 0;
                                        if this.history_dropdown_open {
                                            this.prefs_drawer_open = false;
                                            this.syntax_help_open = false;
                                            this.pinned_popover_open = false;
                                            this.cat_more_menu_open = false;
                                            this.status_menu_open = false;
                                            this.column_menu = None;
                                            this.fetch_search_history(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("history", scale_dim(14.0)).text_color(
                                        if self.history_dropdown_open {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    )),
                                )
                                // 3. 预览窗（检视栏）常驻一级直达
                                .child(
                                    title_icon_btn(
                                        "search-inspector-toggle",
                                        self.inspector_open,
                                    )
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(i18n::t_or(
                                            "",
                                            "预览窗",
                                            "Preview pane",
                                        ))
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.inspector_open = !this.inspector_open;
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(
                                            if self.inspector_open {
                                                "panel-left-close"
                                            } else {
                                                "panel-left-open"
                                            },
                                            scale_dim(14.0),
                                        )
                                        .text_color(if self.inspector_open {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        }),
                                    ),
                                )
                                // 4. 置顶按钮 (Ctrl+P) 常驻一级直达
                                .child(
                                    title_icon_btn("search-pin-toggle", self.pinned)
                                        .tooltip(|w, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(i18n::t_or(
                                                "",
                                                "窗口置顶 (Ctrl+P)",
                                                "Always on top (Ctrl+P)",
                                            ))
                                            .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_pinned(cx);
                                        }))
                                        .child(lucide_svg("pin", scale_dim(14.0)).text_color(if self.pinned {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })),
                                )
                                // 5. 醒目「设置」胶囊（支持 Ctrl+,；明暗主题已归入设置抽屉，顶栏干净舒展）
                                .child({
                                    use gpui_kit::{Animation, AnimationExt as _};
                                    let show_first_run_hint = should_show_prefs_first_run_hint(
                                        is_ipc_connected(),
                                        self.initial_settings_loaded,
                                        self.settings.prefs_hint_seen,
                                        self.prefs_drawer_open,
                                    );
                                    let prefs_fg = if self.prefs_drawer_open {
                                        pal.text_primary
                                    } else if show_first_run_hint {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    };
                                    let prefs_bg = if self.prefs_drawer_open {
                                        pal.control_active
                                    } else if show_first_run_hint {
                                        pal.accent_soft
                                    } else {
                                        pal.wash
                                    };
                                    let prefs_border = if self.prefs_drawer_open {
                                        pal.border_strong
                                    } else if show_first_run_hint {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    };
                                    let prefs_hover_bg = if show_first_run_hint {
                                        hex_alpha(pal.accent_hex, if pal.dark { 0x36 } else { 0x22 })
                                    } else {
                                        pal.wash_strong
                                    };
                                    let prefs_tip: SharedString =
                                        format!("{} (Ctrl+,)", i18n::tr_zh_str("搜索设置")).into();

                                    titlebar_clickable(
                                        h_dir()
                                            .id("search-prefs-toggle")
                                            .flex_shrink_0()
                                            .h(spx(BTN_H_COMPACT))
                                            .px(spx(8.5))
                                            .gap(spx(4.5))
                                            .rounded(spx(R_CONTROL))
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(prefs_bg)
                                            .border_1()
                                            .border_color(prefs_border)
                                            .hover(move |s| s.bg(prefs_hover_bg)),
                                    )
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(prefs_tip.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_prefs_drawer(cx);
                                    }))
                                    .child(
                                        lucide_svg("sliders-horizontal", scale_dim(13.5))
                                            .text_color(prefs_fg),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(if self.prefs_drawer_open || show_first_run_hint {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .whitespace_nowrap()
                                            .text_color(prefs_fg)
                                            .child(i18n::tr_zh("设置")),
                                    )
                                    .when(show_first_run_hint, |pill| {
                                        pill.child(
                                            div()
                                                .size(spx(6.0))
                                                .flex_shrink_0()
                                                .rounded(px(99.0))
                                                .bg(pal.accent)
                                                .with_animation(
                                                    "search-prefs-first-run-dot",
                                                    Animation::new(Duration::from_millis(2400))
                                                        .with_max_fps(30.0),
                                                    |el, delta| {
                                                        // 柔和呼吸 2 次后平稳停在 1.0 静止（0 常驻 GPU 消耗）
                                                        let wave = (1.0
                                                            - (delta * std::f32::consts::TAU * 2.0)
                                                                .cos())
                                                            * 0.5;
                                                        let alpha = 1.0 - 0.55 * wave;
                                                        el.opacity(alpha)
                                                    },
                                                ),
                                        )
                                    })
                                }),
                        ),
                ),
            )
            // 2. 全宽无缝 Spotlight 命令面板主搜索栏（宽敞 54px 基准高度 + 16px 大字号 × 全局 UI 缩放）
            .child(
                h_dir()
                    .relative()
                    .w_full()
                    .h(spx(54.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(spx(10.0))
                    .px(spx(18.0))
                    .bg(canvas_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline)
                    .when_some(seasonal_overlay_el, |row, overlay| row.child(overlay))
                    .child(
                        lucide_svg("search", scale_dim(19.0))
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    // 显式浏览器搜索引擎胶囊徽标（输入 `bi ` / `g ` / `bd ` / `gh ` 瞬时激活）
                    .when_some(self.active_web_engine(), |row, eng| {
                        let dot_col = crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                        row.child(
                            h_dir()
                                .h(spx(28.0))
                                .px(spx(8.0))
                                .rounded(spx(R_CONTROL))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(spx(5.5))
                                .items_center()
                                .flex_shrink_0()
                                .child(div().size(spx(6.5)).rounded(px(99.0)).bg(dot_col))
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(eng.name),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-web-eng")
                                        .size(spx(19.0))
                                        .rounded(spx(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clear_active_web_engine(window, cx);
                                        }))
                                        .child(
                                            lucide_svg("x", scale_dim(11.5))
                                                .text_color(pal.accent_text),
                                        ),
                                ),
                        )
                    })
                    // 文件夹作用域芯片 (folderScope)
                    .when_some(self.folder_scope.clone(), |row, scope| {
                        let label = folder_scope_display_label(&scope);
                        let full_scope_tip = scope.clone();
                        row.child(
                            h_dir()
                                .id("chip-folder-scope")
                                .h(spx(28.0))
                                .px(spx(8.0))
                                .rounded(spx(R_CONTROL))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(spx(5.5))
                                .items_center()
                                .flex_shrink_0()
                                .tooltip(move |w, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(ltr_isolate(
                                        &full_scope_tip,
                                    ))
                                    .build(w, cx)
                                })
                                .child(
                                    lucide_svg("folder", scale_dim(13.0))
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .max_w(spx(176.0))
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .truncate()
                                        .child(ltr_isolate(&label)),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-folder")
                                        .size(spx(19.0))
                                        .rounded(spx(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_folder_scope(None, window, cx);
                                        }))
                                        .child(
                                            lucide_svg("x", scale_dim(11.5))
                                                .text_color(pal.accent_text),
                                        ),
                                ),
                        )
                    })
                    // 分类作用域芯片（选中非 all 时呈现，支持「全文 · 文档/代码」子范围）
                    .when(self.category != "all", |row| {
                        let spec = SEARCH_CATEGORIES
                            .iter()
                            .find(|c| c.id == self.category)
                            .copied()
                            .unwrap_or(SEARCH_CATEGORIES[0]);
                        let chip_label = match (self.category, self.content_sub_scope) {
                            ("content", Some("doc")) => i18n::tr_zh("文档内容"),
                            ("content", Some("code")) => i18n::tr_zh("代码内容"),
                            ("content", _) => i18n::t("search.catContent"),
                            _ => localized_category_label(spec.id, spec.label),
                        };
                        let is_content_chip = self.category == "content";
                        row.child(
                            h_dir()
                                .h(spx(28.0))
                                .px(spx(8.0))
                                .rounded(spx(R_CONTROL))
                                .bg(if is_content_chip {
                                    pal.accent_soft
                                } else {
                                    pal.control_track
                                })
                                .border_1()
                                .border_color(if is_content_chip {
                                    pal.accent_border
                                } else {
                                    pal.border_subtle
                                })
                                .gap(spx(5.5))
                                .items_center()
                                .flex_shrink_0()
                                .child(lucide_svg(spec.icon, scale_dim(13.0)).text_color(
                                    if is_content_chip {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_content_chip {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(chip_label),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-cat")
                                        .size(spx(19.0))
                                        .rounded(spx(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_category("all", window, cx);
                                        }))
                                        .child(lucide_svg("x", scale_dim(11.5)).text_color(
                                            if is_content_chip {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            },
                                        )),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(fpx(TYPE_TITLE))
                            .text_start_dir()
                            .child(
                                t3k_input_bare(&self.query_input)
                                    .text_size(fpx(TYPE_TITLE)),
                            ),
                    )
                    .when(!self.query.is_empty(), |row| {
                        row.child(
                            clear_search_capsule(
                                "search-clear-query",
                                if vp_w >= scale_dim(540.0) { Some("清空") } else { None },
                                pal,
                            )
                            .flex_shrink_0()
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                    "清空搜索关键词 (Esc)",
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_query_and_focus(window, cx);
                            })),
                        )
                    })
                    // 轻巧「限定文件夹」选择器按钮 (Ctrl+Shift+F)
                    .child({
                        let has_scope = self.folder_scope.is_some();
                        let scope_tip = self.folder_scope.clone();
                        div()
                            .id("search-pick-folder-scope")
                            .flex_shrink_0()
                            .size(spx(28.0))
                            .rounded(spx(R_CONTROL))
                            .bg(if has_scope {
                                pal.accent_soft
                            } else {
                                pal.surface_elevated
                            })
                            .border_1()
                            .border_color(if has_scope {
                                pal.accent_border
                            } else {
                                pal.border_subtle
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .tooltip(move |w, cx| {
                                let tip = if let Some(ref dir) = scope_tip {
                                    i18n::tr_zh_fmt(
                                        "当前限定目录：{{path}} · 点击更换文件夹 (Ctrl+Shift+F)",
                                        &[("path", dir.as_str())],
                                    )
                                } else {
                                    i18n::tr_zh("限定在指定文件夹内搜索 (Ctrl+Shift+F)")
                                };
                                gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.browse_folder_for_scope(cx);
                            }))
                            .child(
                                lucide_svg(
                                    if has_scope { "folder-open" } else { "folder" },
                                    scale_dim(13.5),
                                )
                                .text_color(if has_scope {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                }),
                            )
                    })
                    // 浏览器网页直搜双段胶囊（一键用默认引擎搜 + 箭头速切任意引擎）
                    .when(self.settings.web_search.enabled, |row| {
                        let def_eng = self
                            .active_web_engine()
                            .or_else(|| self.default_web_engine());
                        let def_label = def_eng
                            .as_ref()
                            .map(|e| e.name.clone())
                            .unwrap_or_else(|| "Bing".into());
                        let has_q = !self.query.trim().is_empty();
                        let q_click = self.query.clone();
                        let eid_click = def_eng.as_ref().map(|e| e.id.clone());
                        row.child(
                            h_dir()
                                .flex_shrink_0()
                                .h(spx(28.0))
                                .rounded(spx(R_CONTROL))
                                .bg(if self.web_quick_picker_open || self.active_web_engine_id.is_some() {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                })
                                .border_1()
                                .border_color(if self.web_quick_picker_open || self.active_web_engine_id.is_some() {
                                    pal.accent_border
                                } else {
                                    pal.border_subtle
                                })
                                .overflow_hidden()
                                .items_center()
                                .child(
                                    h_dir()
                                        .id("search-web-direct-btn")
                                        .h_full()
                                        .px(spx(8.5))
                                        .gap(spx(5.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip({
                                            let lbl = def_label.clone();
                                            move |w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    i18n::tr_zh_fmt(
                                                        "使用 {{engine}} 在浏览器搜索 (Shift+Enter)",
                                                        &[("engine", lbl.as_str())],
                                                    ),
                                                )
                                                .build(w, cx)
                                            }
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if has_q {
                                                this.open_web_search_with_engine(
                                                    eid_click.as_deref(),
                                                    &q_click,
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                this.web_quick_picker_open = !this.web_quick_picker_open;
                                                cx.notify();
                                            }
                                        }))
                                        .child(
                                            lucide_svg("globe", scale_dim(13.0))
                                                .text_color(pal.accent_text),
                                        )
                                        .when(vp_w >= scale_dim(580.0), |b| {
                                            b.child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(if has_q {
                                                        i18n::tr_zh_fmt(
                                                            "{{engine}} 搜",
                                                            &[("engine", def_label.as_str())],
                                                        )
                                                    } else {
                                                        SharedString::from(def_label.clone())
                                                    }),
                                            )
                                        }),
                                )
                                .child(div().w(px(1.0)).h(spx(15.0)).bg(pal.border_hairline))
                                .child(
                                    div()
                                        .id("search-web-picker-trigger")
                                        .h_full()
                                        .px(spx(5.5))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.web_quick_picker_open = !this.web_quick_picker_open;
                                            if this.web_quick_picker_open {
                                                this.prefs_drawer_open = false;
                                                this.history_dropdown_open = false;
                                                this.pinned_popover_open = false;
                                                this.syntax_help_open = false;
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("chevron-down", scale_dim(12.0))
                                                .text_color(pal.text_muted),
                                        ),
                                ),
                        )
                    })
                    // 搜索框右侧内嵌「?」语法速查按钮（点击或空框输入 `?` 呼出语法速查浮层）
                    .child(
                        div()
                            .id("search-syntax-toggle")
                            .flex_shrink_0()
                            .size(spx(28.0))
                            .rounded(spx(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if self.syntax_help_open {
                                pal.accent_soft
                            } else {
                                pal.surface_elevated
                            })
                            .border_1()
                            .border_color(if self.syntax_help_open {
                                pal.accent_border
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.syntax_help_open {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            })
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(i18n::t_or(
                                    "",
                                    "语法速查（点击或空框输入 ?）",
                                    "Search syntax guide (click or type ? when empty)",
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.syntax_help_open = !this.syntax_help_open;
                                if this.syntax_help_open {
                                    this.prefs_drawer_open = false;
                                    this.history_dropdown_open = false;
                                    this.pinned_popover_open = false;
                                    this.cat_more_menu_open = false;
                                    this.status_menu_open = false;
                                    this.column_menu = None;
                                }
                                cx.notify();
                            }))
                            .child("?"),
                    )
                    .when(self.searching && !self.service_initializing, |row| {
                        row.child(Spinner::new().color(pal.accent))
                    })
                    .when(query_requests_path_match(&self.query), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .px(spx(8.0))
                                .py(spx(2.5))
                                .rounded(spx(R_CHIP))
                                .bg(pal.control_track)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh("路径模式")),
                        )
                    }),
            )
            // 2b. 智能语法补全悬浮提示条（输入 `:` / `dm:` / `dc:` / `size:` / `ext:` / `depth:` / `len:` 实时出现，Tab 填入）
            .when_some(active_syntax_comp, |col, comp| {
                col.child(self.render_syntax_autocomplete_bar(&comp, pal, cx))
            })
            // 3. 12 分类单行拖拽栏 + 右侧排序复位胶囊 / 绿点命中数 / 导出 CSV (N)
            .child(self.render_category_bar_v2(
                &ordered_cats,
                results_len,
                total_idx_display,
                vp_w,
                pal,
                cx,
            ))
            // 4. 实时计算器 / 网址直达 / 错误提示条（加载唤醒统一收口至列表区单一轻盈提示，彻底消灭顶栏+居中+底栏 3 处重复转圈）
            .when_some(self.calc_result.clone(), |col, calc| {
                col.child(
                    div()
                        .px(spx(14.0))
                        .py(spx(6.0))
                        .child(self.render_calculator_banner(&calc, pal, cx)),
                )
            })
            .when_some(self.url_direct.clone(), |col, url| {
                col.child(
                    div()
                        .px(spx(14.0))
                        .py(spx(6.0))
                        .child(self.render_url_direct_banner(&url, pal, cx)),
                )
            })
            .when_some(
                if self.service_initializing {
                    None
                } else {
                    self.error_banner.clone()
                },
                |col, err| {
                    col.child(
                        h_dir()
                            .mx(spx(14.0))
                            .my(spx(5.0))
                            .px(spx(11.0))
                            .py(spx(7.5))
                            .rounded(spx(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3E }))
                            .gap(spx(8.0))
                            .items_center()
                            .child(
                                lucide_svg("circle-alert", scale_dim(15.0))
                                    .text_color(pal.warning),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .child(err),
                            ),
                    )
                },
            )
            // 4b. 裸空输入且切换为「全部文件」预览态时，保持首次启动页偏好微引导可见以便随时实时切回对比
            .when_some(
                if !is_empty_home
                    && self.query.trim().is_empty()
                    && self.folder_scope.is_none()
                    && self.active_web_engine_id.is_none()
                    && self.calc_result.is_none()
                {
                    self.render_search_home_mode_guide_bar(pal, cx)
                } else {
                    None
                },
                |col, guide_bar| {
                    col.child(
                        div()
                            .w_full()
                            .px(spx(14.0))
                            .pt(spx(8.0))
                            .pb(spx(4.0))
                            .bg(canvas_bg)
                            .child(guide_bar),
                    )
                },
            )
            // 5. 全宽无缝纯白主舞台（0 外套框！逻辑末端 14px 4 态自适应滚动条物理贴齐窗口边缘！）
            .child(
                h_dir()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(canvas_bg)
                    .overflow_hidden()
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(
                        if let Some(active_eng) = self.active_web_engine() {
                            self.render_web_search_stage(&active_eng, pal, cx)
                                .into_any_element()
                        } else if is_empty_home {
                            self.render_empty_home_stage(pal, cx).into_any_element()
                        } else if results_len == 0 {
                            let empty_title = if self.service_initializing {
                                i18n::t_or(
                                    "",
                                    "正在唤醒文件索引…",
                                    "Waking file index...",
                                )
                            } else if self.searching {
                                i18n::tr_zh("正在极速检索…")
                            } else if self.calc_result.is_some() {
                                i18n::tr_zh("上方已呈现实时计算结果，按 Enter 直接复制")
                            } else if self.url_direct.is_some() {
                                i18n::tr_zh("按 Enter 直接在浏览器打开该网址")
                            } else if !ipc_online {
                                i18n::tr_zh("离线常用目录未命中（请经 Tools3000.exe 启动以启用全盘 MFT 索引）")
                            } else {
                                i18n::tr_zh(
                                    "本地未命中匹配项 — 可直接按 Shift+Enter 用浏览器网页搜索，或按 Enter 穿透全文内容",
                                )
                            };
                            let show_wakeup_hint = self.service_initializing;
                            let show_content_cta = !self.searching
                                && !self.service_initializing
                                && !self.query.trim().is_empty()
                                && self.calc_result.is_none()
                                && !is_effective_content_search(
                                    &self.query,
                                    self.category,
                                    self.search_mode,
                                )
                                && !is_local_only_prefix_query(&self.query, self.category);
                            let show_web_cta = self.settings.web_search.enabled
                                && !self.searching
                                && !self.query.trim().is_empty()
                                && self.calc_result.is_none();
                            let def_web_eng = self.default_web_engine();
                            let quick_web_engines: Vec<WebSearchEngine> = self
                                .settings
                                .web_search
                                .engines
                                .iter()
                                .filter(|e| e.enabled)
                                .take(6)
                                .cloned()
                                .collect();
                            let q_empty = self.query.trim().to_string();
                            v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .px(spx(24.0))
                                .gap(spx(12.0))
                                .child(if self.service_initializing || self.searching {
                                    Spinner::new().color(pal.accent).into_any_element()
                                } else {
                                    div()
                                        .size(spx(40.0))
                                        .rounded(spx(R_CARD))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            lucide_svg("search", scale_dim(19.0))
                                                .text_color(pal.text_muted),
                                        )
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(fpx(TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(empty_title),
                                )
                                .when(show_wakeup_hint, |col| {
                                    col.child(
                                        div()
                                            .text_center()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "应用、系统设置与书签已可立即搜索",
                                                "Apps, system settings & bookmarks are ready to search now",
                                            )),
                                    )
                                })
                                .when(show_web_cta || show_content_cta, |col| {
                                    let q_btn = q_empty.clone();
                                    let def_name = def_web_eng
                                        .as_ref()
                                        .map(|e| e.name.clone())
                                        .unwrap_or_else(|| "Bing".into());
                                    let def_id = def_web_eng.as_ref().map(|e| e.id.clone());
                                    col.child(
                                        h_dir()
                                            .gap(spx(8.0))
                                            .flex_wrap()
                                            .justify_center()
                                            .when(show_web_cta, |row| {
                                                row.child(
                                                    t3k_button(
                                                        "empty-web-search-btn",
                                                        i18n::tr_zh_fmt(
                                                            "用 {{engine}} 浏览器搜索 (Shift+Enter)",
                                                            &[("engine", def_name.as_str())],
                                                        ),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .primary()
                                                    .px(spx(14.0))
                                                    .icon(t3k_btn_icon("globe"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.open_web_search_with_engine(
                                                                def_id.as_deref(),
                                                                &q_btn,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            })
                                            .when(show_content_cta, |row| {
                                                row.child(
                                                    t3k_button(
                                                        "empty-switch-content",
                                                        i18n::tr_zh("按需穿透全文内容 (Enter)"),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .outline()
                                                    .px(spx(14.0))
                                                    .icon(t3k_btn_icon("file-text"))
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.set_category(
                                                                "content", window, cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            }),
                                    )
                                })
                                .when(show_web_cta && !quick_web_engines.is_empty(), |col| {
                                    col.child(
                                        h_dir()
                                            .gap(spx(6.0))
                                            .flex_wrap()
                                            .justify_center()
                                            .children(quick_web_engines.into_iter().enumerate().map(
                                                |(i, eng)| {
                                                    let eid = eng.id.clone();
                                                    let q_go = q_empty.clone();
                                                    let dot_c = crate::theme_bridge::calibrated_rgb(
                                                        engine_brand_hex(&eng.id),
                                                    );
                                                    h_dir()
                                                        .id(SharedString::from(format!(
                                                            "empty-web-chip-{i}"
                                                        )))
                                                        .h(spx(28.0))
                                                        .px(spx(10.0))
                                                        .gap(spx(5.5))
                                                        .items_center()
                                                        .rounded(spx(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(pal.wash_strong)
                                                                .border_color(pal.border_strong)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_web_search_with_engine(
                                                                    Some(&eid),
                                                                    &q_go,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .size(spx(6.5))
                                                                .rounded(px(99.0))
                                                                .bg(dot_c),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(fpx(TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(eng.name),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .into_any_element()
                        } else {
                            let web_top =
                                is_web_prioritized_before_files(&self.settings.result_type_order);
                            let web_strip = if self.category == "all" {
                                self.render_web_result_strip(pal, web_top, cx)
                            } else {
                                None
                            };
                            let (top_strip, bottom_strip) = if web_top {
                                (web_strip, None)
                            } else {
                                (None, web_strip)
                            };
                            v_flex()
                                .size_full()
                                .overflow_hidden()
                                .when(self.service_initializing, |col| {
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .px(spx(14.0))
                                            .py(spx(5.0))
                                            .gap(spx(7.0))
                                            .items_center()
                                            .bg(pal.surface_elevated)
                                            .border_b_1()
                                            .border_color(pal.border_hairline)
                                            .child(Spinner::new().color(pal.accent))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "正在唤醒文件索引 · 应用、系统设置与书签已优先呈现",
                                                        "Waking file index · Apps, system settings & bookmarks shown first",
                                                    )),
                                            ),
                                    )
                                })
                                .when_some(top_strip, |col, el| col.child(el))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .child(self.render_results_table(
                                            &table_layout,
                                            available_table_w,
                                            pal,
                                            cx,
                                        )),
                                )
                                .when_some(bottom_strip, |col, el| col.child(el))
                                .into_any_element()
                        },
                    ))
                    // 可折叠逻辑末端 Live Inspector（空态自动隐藏，非空态随用户开关呈现）
                    .when(show_inspector, |row| {
                        row.child(
                            div()
                                .h_full()
                                .border_start_1()
                                .border_color(pal.border_hairline)
                                .child(self.render_inspector_panel(selected_hit, pal, cx)),
                        )
                    }),
            )
            // 6. 非阻断全文深扫暂停横幅 & 右键排除目录一键撤销横幅
            .when_some(self.content_scan_paused.clone(), |col, paused| {
                col.child(self.render_content_paused_banner(&paused, pal, cx))
            })
            .when_some(self.last_excluded_undo_path.clone(), |col, p| {
                col.child(self.render_exclude_undo_banner(&p, pal, cx))
            })
            .when_some(self.last_excluded_undo_file_pattern.clone(), |col, rule| {
                col.child(self.render_file_exclude_undo_banner(&rule, pal, cx))
            })
            // 7. 极简底部状态栏（左侧：结果数 + 轻量状态点/点击控制菜单 + 单图标刷新微按钮；右侧：3 组核心键帽）
            .child(
                desktop_status_bar(pal)
                    .flex_row_dir()
                    .flex_wrap()
                    .h_auto()
                    .min_h(spx(28.0))
                    .py(spx(3.0))
                    .gap(spx(6.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .gap(spx(6.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child({
                                let hover_tip = status_hover_detail.clone();
                                h_dir()
                                    .id("status-summary-pill")
                                    .min_w_0()
                                    .gap(spx(6.0))
                                    .px(spx(5.0))
                                    .py(spx(1.5))
                                    .rounded(spx(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            SharedString::from(hover_tip.clone()),
                                        )
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_service_standby {
                                            request_search_service_warmup();
                                            this.service_initializing = true;
                                            this.action_notice = Some(i18n::tr_zh_str(
                                                "正在按需唤醒全盘文件索引…",
                                            ));
                                            this.fetch_db_stats(cx);
                                        } else {
                                            this.status_menu_open = !this.status_menu_open;
                                            if this.status_menu_open {
                                                this.prefs_drawer_open = false;
                                                this.history_dropdown_open = false;
                                                this.pinned_popover_open = false;
                                                this.syntax_help_open = false;
                                                this.cat_more_menu_open = false;
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .size(spx(6.5))
                                            .flex_shrink_0()
                                            .rounded(px(99.0))
                                            .bg(status_dot_color),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if show_empty_index_warning {
                                                pal.warning
                                            } else {
                                                pal.text_secondary
                                            })
                                            .text_start_dir()
                                            .truncate()
                                            .child(status_summary_text),
                                    )
                            })
                            // 轻量刷新微按钮（悬停显示快捷键提示，消灭重复的刷新+F5与杂乱实时/停止胶囊）
                            .child(
                                div()
                                    .id("status-rebuild-btn")
                                    .size(spx(22.0))
                                    .rounded(spx(R_CHIP))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                            "重新扫描 (F5)",
                                        ))
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rebuild_index(cx);
                                    }))
                                    .child(
                                        lucide_svg("refresh-cw", scale_dim(11.5))
                                            .text_color(pal.text_muted),
                                    ),
                            ),
                    )
                    // 右侧精炼保留 3 组核心键帽（Enter 打开 · Alt+P 预览 · Esc 关闭）
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap(spx(10.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("status-act-open")
                                    .gap(spx(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.handle_enter_primary(false, window, cx);
                                    }))
                                    .child(kbd_cap_compact("Enter", pal))
                                    .child(i18n::tr_zh("打开")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-preview")
                                    .gap(spx(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_selected(true, cx);
                                    }))
                                    .child(kbd_combo_compact(&preview_hk_footer, pal))
                                    .child(i18n::tr_zh("预览")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-esc")
                                    .gap(spx(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_search_window(window, cx);
                                    }))
                                    .child(kbd_cap_compact("Esc", pal))
                                    .child(i18n::t("common.close")),
                            )
                            .when(
                                active_seasonal_theme != seasonal_decorations::SeasonalTheme::None,
                                |row| {
                                    row.child(
                                        div()
                                            .id("status-seasonal-dismiss")
                                            .size(spx(22.0))
                                            .rounded(spx(R_CHIP))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_shrink_0()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    i18n::tr_zh("关闭节日性点缀"),
                                                )
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dismiss_seasonal_decorations_in_place(cx);
                                            }))
                                            .child(
                                                lucide_svg("sparkles", scale_dim(11.5))
                                                    .text_color(pal.text_muted),
                                            ),
                                    )
                                },
                            ),
                    ),
            )
            // 8. 全套浮层与事件捕获幕（按 Z 序分层叠加）
            .when_some(self.context_menu.clone(), |root, menu| {
                root.child(self.render_context_menu_overlay(&menu, pal, cx))
            })
            .when_some(self.pinned_item_ctx_menu.clone(), |root, menu| {
                root.child(self.render_pinned_item_context_menu(&menu, pal, cx))
            })
            .when_some(self.pinned_category_ctx_menu.clone(), |root, menu| {
                root.child(self.render_pinned_category_context_menu(&menu, pal, cx))
            })
            .when_some(self.column_menu.clone(), |root, menu| {
                root.child(self.render_column_menu_overlay(&menu, vp_h, pal, cx))
            })
            .when_some(self.cat_context_menu, |root, menu| {
                root.child(self.render_category_context_menu(menu, pal, cx))
            })
            .when(self.cat_more_menu_open, |root| {
                root.child(self.render_cat_more_menu_overlay(&ordered_cats, vp_w, pal, cx))
            })
            .when(self.status_menu_open, |root| {
                root.child(self.render_status_menu_overlay(pal, cx))
            })
            .when(self.pinned_popover_open, |root| {
                root.child(self.render_pinned_searches_popover(vp_w, vp_h, pal, cx))
            })
            .when(self.web_quick_picker_open, |root| {
                root.child(self.render_web_quick_picker_overlay(pal, cx))
            })
            .when(self.history_dropdown_open, |root| {
                root.child(self.render_history_popover_overlay(vp_w, vp_h, pal, cx))
            })
            .when(self.prefs_drawer_open, |root| {
                root.child(self.render_prefs_popover_overlay(vp_w, vp_h, pal, cx))
            })
            .when(self.syntax_help_open, |root| {
                root.child(self.render_syntax_help_modal(vp_w, vp_h, pal, cx))
            })
            .when_some(self.pinned_editor_modal.clone(), |root, modal| {
                root.child(self.render_pinned_editor_modal(&modal, pal, cx))
            })
            .when_some(self.pinned_item_editor_modal.clone(), |root, modal| {
                root.child(self.render_pinned_item_editor_modal(&modal, pal, cx))
            })
            .when_some(self.pinned_category_modal.clone(), |root, modal| {
                root.child(self.render_pinned_category_modal(&modal, pal, cx))
            })
            .when_some(self.column_manager_modal.clone(), |root, modal| {
                root.child(self.render_column_manager_modal(&modal, pal, cx))
            })
            .when_some(self.property_picker_modal.clone(), |root, modal| {
                root.child(self.render_property_picker_modal(&modal, pal, cx))
            })
            .when(self.column_resize_drag.is_some(), |root| {
                root.child(self.render_column_resize_scrim(cx))
            })
            .when(
                self.column_reorder_drag.as_ref().is_some_and(|d| d.active),
                |root| root.child(self.render_column_reorder_scrim(window, pal, cx)),
            )
            .when(self.cat_reorder_drag.is_some(), |root| {
                root.child(self.render_category_reorder_scrim(window, pal, cx))
            })
            .when(self.result_order_drag.is_some(), |root| {
                root.child(self.render_result_order_drag_scrim(window, pal, cx))
            })
            .when(self.home_section_drag.is_some(), |root| {
                root.child(self.render_home_section_drag_scrim(pal, cx))
            })
            .when(self.vscroll_drag.is_some(), |root| {
                root.child(self.render_vscroll_drag_scrim(cx))
            })
            .when(self.hscroll_drag.is_some(), |root| {
                root.child(self.render_hscroll_drag_scrim(cx))
            })
            .children(self.render_external_file_drop_overlay(pal))
    }
}
