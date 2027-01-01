use super::*;

impl SearchAppView {
    pub(super) fn render_skeleton_table_row(
        &self,
        idx: usize,
        columns: &[(TableColId, f32)],
        base_row_h: f32,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let even_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.015)
        } else {
            hsla(0.0, 0.0, 0.0, 0.018)
        };
        let skel_col = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.075)
        } else {
            hsla(0.0, 0.0, 0.0, 0.062)
        };
        let jitter = ((idx.wrapping_mul(37) % 5) as f32) * 14.0;

        div()
            .id(SharedString::from(format!("res-skel-{idx}")))
            .w_full()
            .px(px(6.0))
            .flex_shrink_0()
            .child(
                h_dir()
                    .w_full()
                    .h(px(base_row_h))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .items_center()
                    .bg(if idx % 2 == 1 {
                        even_bg
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .children(columns.iter().map(|(col, col_w)| {
                        let col_w = *col_w;
                        let bar_w = match col {
                            TableColId::Builtin(SearchColumn::Name) => {
                                (col_w * 0.52 + jitter).min(col_w - 42.0).max(52.0)
                            }
                            TableColId::Builtin(SearchColumn::Path) => {
                                (col_w * 0.62 + jitter).min(col_w - 28.0).max(60.0)
                            }
                            _ => (col_w * 0.52).min(col_w - 18.0).max(28.0),
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .pl(px(if *col == TableColId::Builtin(SearchColumn::Name) {
                                10.0
                            } else {
                                8.0
                            }))
                            .pr(px(8.0))
                            .items_center()
                            .when(col.align_right(), |el| el.justify_end())
                            .child(div().w(px(bar_w)).h(px(10.0)).rounded(px(4.0)).bg(skel_col))
                    }))
                    .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0()),
            )
    }

    /// 渲染单行搜索结果（旧版图 2 级雪白圆角悬浮行 + 双色高亮 + 独立多行全文代码块卡片 + RTL 镜像）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_single_table_row(
        &self,
        idx: usize,
        hit: &SearchHit,
        columns: &[(TableColId, f32)],
        base_row_h: f32,
        name_font_px: f32,
        icon_box_px: f32,
        icon_svg_px: f32,
        show_snippets_block: bool,
        run_count_col_visible: bool,
        keywords: &[String],
        mono_font: &SharedString,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editing = self.inline_rename.as_ref().is_some_and(|edit| edit.row == idx && edit.hit.path == hit.path);
        let selected = self.selection.contains(idx, hit) || self.selected_idx == Some(idx);
        let is_even = !selected && (idx % 2 == 1);
        let has_snippets = show_snippets_block && !hit.snippets.is_empty();
        let rtl = is_rtl();

        // 区分系统设置 / 系统命令 / 应用 / 书签四色语义徽章（对齐旧版 SearchResultRow.tsx）
        let badge_info: Option<(String, gpui_kit::Hsla, gpui_kit::Hsla, gpui_kit::Hsla)> =
            match hit.result_type.as_str() {
                "app" => Some((
                    i18n::t_str("search.badgeApp"),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(160.0 / 360.0, 0.65, 0.40, 0.18)
                    } else {
                        hsla(160.0 / 360.0, 0.72, 0.42, 0.12)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(160.0 / 360.0, 0.65, 0.48, 0.34)
                    } else {
                        hsla(160.0 / 360.0, 0.72, 0.38, 0.28)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(156.0 / 360.0, 0.72, 0.60, 1.0)
                    } else {
                        hsla(160.0 / 360.0, 0.85, 0.28, 1.0)
                    }),
                )),
                "command" if hit.is_system_setting => Some((
                    i18n::t_str("search.badgeSetting"),
                    pal.accent_soft,
                    pal.accent_border,
                    pal.accent_text,
                )),
                "command" => Some((
                    i18n::t_str("search.badgeCommand"),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(38.0 / 360.0, 0.90, 0.50, 0.18)
                    } else {
                        hsla(38.0 / 360.0, 0.92, 0.50, 0.13)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(38.0 / 360.0, 0.90, 0.55, 0.34)
                    } else {
                        hsla(38.0 / 360.0, 0.88, 0.44, 0.30)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(42.0 / 360.0, 0.96, 0.64, 1.0)
                    } else {
                        hsla(32.0 / 360.0, 0.92, 0.36, 1.0)
                    }),
                )),
                "shortcut" => Some((
                    i18n::tr_zh_str("快捷方式"),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(172.0 / 360.0, 0.66, 0.42, 0.18)
                    } else {
                        hsla(172.0 / 360.0, 0.70, 0.38, 0.12)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(172.0 / 360.0, 0.66, 0.50, 0.34)
                    } else {
                        hsla(172.0 / 360.0, 0.70, 0.36, 0.28)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(170.0 / 360.0, 0.75, 0.64, 1.0)
                    } else {
                        hsla(174.0 / 360.0, 0.84, 0.26, 1.0)
                    }),
                )),
                "bookmark" => Some((
                    hit.browser_source
                        .clone()
                        .unwrap_or_else(|| i18n::t_str("search.catBookmarks")),
                    pal.accent_soft,
                    pal.accent_border,
                    pal.accent_text,
                )),
                _ => None,
            };

        let even_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.015)
        } else {
            hsla(0.0, 0.0, 0.0, 0.018)
        };
        let hover_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.044)
        } else {
            hsla(0.0, 0.0, 0.0, 0.032)
        };
        let selected_bg = hex_alpha(pal.accent_hex, if pal.dark { 0x24 } else { 0x13 });
        let selected_border = hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x36 });
        let row_bg = if selected {
            selected_bg
        } else if is_even {
            even_bg
        } else {
            gpui_kit::transparent_black()
        };

        let snippet_box_bg = if pal.dark {
            hsla(0.0, 0.0, 0.0, 0.28)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.10, 0.030)
        };
        let snippet_box_border = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.075)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.10, 0.068)
        };
        let dash_color = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.28)
        } else {
            hsla(0.0, 0.0, 0.0, 0.28)
        };

        let folder_scope_ref = self.folder_scope.as_deref();

        let main_row = h_dir()
            .w_full()
            .h(px(base_row_h))
            .items_center()
            .children(columns.iter().enumerate().map(|(col_i, (col, col_w))| {
                let col_w = *col_w;
                let cell_inner_w = (col_w - 18.0).max(16.0);
                match col {
                    TableColId::Builtin(SearchColumn::Name) => {
                        let badge = if hit.pinned_keyword_match {
                            Some((
                                hit.matched_keyword
                                    .as_deref()
                                    .map(|kw| i18n::tr_zh_fmt_str("关键词: {{kw}}", &[("kw", kw)]))
                                    .unwrap_or_else(|| i18n::tr_zh_str("关键词直达")),
                                pal.accent_soft,
                                pal.accent,
                                pal.accent_text,
                            ))
                        } else {
                            badge_info.clone()
                        };
                        let reserved_badge_w = if hit.pinned_keyword_match {
                            88.0
                        } else if badge.is_some() {
                            48.0
                        } else {
                            0.0
                        } + if !run_count_col_visible && hit.run_count > 0 { 36.0 } else { 0.0 };
                        let name_avail_w =
                            (col_w - 21.0 - icon_box_px - 9.0 - reserved_badge_w).max(24.0);
                        let name_inner = div()
                            .w_full()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(name_font_px))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(render_highlighted_text(hit.name.clone(), keywords, pal));
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .pl(px(11.0))
                            .pr(px(10.0))
                            .gap(px(9.0))
                            .items_center()
                            .child(self.render_hit_icon(hit, icon_box_px, icon_svg_px, pal))
                            .child(if editing {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px((base_row_h - 4.0).max(20.0)))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(pal.accent)
                                    .bg(pal.surface_bg)
                                    .px(spx(6.0))
                                    .flex()
                                    .items_center()
                                    .cursor_text()
                                    .overflow_hidden()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                    .child(t3k_input_bare(&self.rename_input))
                                    .into_any_element()
                            } else {
                                wrap_truncated_cell_tooltip(
                                    SharedString::from(format!("sc-{idx}-name")),
                                    hit.name.clone(),
                                    name_avail_w,
                                    name_font_px,
                                    name_inner,
                                ).into_any_element()
                            })
                            .when_some(badge, |r, (tag, bbg, bbd, bfg)| {
                                r.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.5))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(bbg)
                                        .border_1()
                                        .border_color(bbd)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(bfg)
                                        .child(tag),
                                )
                            })
                            .when(!run_count_col_visible && hit.run_count > 0, |r| {
                                r.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(&format!("×{}", hit.run_count))),
                                )
                            })
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Path) => {
                        let is_localized_source = hit.result_type == "app"
                            && hit.path.to_ascii_lowercase().starts_with("shell:appsfolder\\");
                        let display_dir = if hit.result_type == "command" {
                            hit.command_hint
                                .clone()
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| hit.path.clone())
                        } else if hit.result_type == "bookmark" {
                            hit.path.clone()
                        } else if is_localized_source {
                            i18n::t_str("search.windowsAppSource")
                        } else if let Some(scope) = folder_scope_ref {
                            format_relative_dir_in_scope(&hit.parent_dir, Some(scope))
                        } else {
                            hit.parent_dir.clone()
                        };
                        let empty_dir = display_dir.is_empty();
                        let can_reveal_dir = !empty_dir && can_reveal_hit_in_folder(hit);
                        let path_group = SharedString::from(format!("sc-{idx}-path-grp"));
                        let path_hover_fg = if selected {
                            pal.accent_text
                        } else {
                            pal.text_primary
                        };
                        let dir_tip = if !empty_dir && !is_localized_source {
                            ltr_isolate(&display_dir).to_string()
                        } else {
                            display_dir.clone()
                        };
                        let dir_rendered = if !empty_dir && !is_localized_source && rtl {
                            ltr_isolate(&display_dir).to_string()
                        } else {
                            display_dir
                        };
                        let dir_inner = div()
                            .w_full()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if empty_dir {
                                dash_color
                            } else if selected {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            })
                            .when(can_reveal_dir, |el| {
                                el.group_hover(path_group.clone(), move |s| {
                                    s.text_color(path_hover_fg)
                                })
                            })
                            .truncate()
                            .child(if empty_dir {
                                div().child("—").into_any_element()
                            } else {
                                render_highlighted_text(dir_rendered, keywords, pal)
                                    .into_any_element()
                            });
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .when(can_reveal_dir, |el| {
                                el.group(path_group)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                            if should_reveal_on_path_cell_left_down(
                                                ev.click_count,
                                                ev.modifiers.control,
                                                ev.modifiers.shift,
                                            ) {
                                                cx.stop_propagation();
                                                window.focus(&this.results_focus, cx);
                                                this.select_file_row(idx, false, false);
                                                this.context_menu = None;
                                                this.column_menu = None;
                                                this.cat_context_menu = None;
                                                if let Some(h) = this.hit_cloned(idx)
                                                    && can_reveal_hit_in_folder(&h) {
                                                        this.open_hit(h, true, window, cx);
                                                    }
                                                cx.notify();
                                            }
                                        }),
                                    )
                            })
                            .child(wrap_truncated_cell_tooltip(
                                SharedString::from(format!("sc-{idx}-path")),
                                if empty_dir { String::new() } else { dir_tip },
                                cell_inner_w,
                                12.5,
                                dir_inner,
                            ))
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Size) => {
                        let size_txt = format_table_size(hit);
                        let is_empty = size_txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(&size_txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-size")),
                                    disp,
                                    cell_inner_w,
                                    12.3,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::RunCount) => {
                        let count_txt = format_table_run_count(hit);
                        let has_runs = hit.run_count > 0;
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(if has_runs {
                                div()
                                    .px(px(6.5))
                                    .py(px(0.5))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(ltr_isolate(&count_txt))
                                    .into_any_element()
                            } else {
                                div()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(dash_color)
                                    .child("—")
                                    .into_any_element()
                            })
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateModified) => {
                        let txt = &hit.modified_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-dm")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_secondary
                                    } else {
                                        pal.text_muted
                                    },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateCreated) => {
                        let txt = &hit.created_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-dc")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_secondary
                                    } else {
                                        pal.text_muted
                                    },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateAccessed) => {
                        let txt = &hit.accessed_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-da")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_muted },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Extension) => {
                        let ext = format_table_extension(hit);
                        let is_empty = ext.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(ext).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-ext")),
                                    disp,
                                    cell_inner_w,
                                    12.0,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .font_family(mono_font.clone())
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Type) => {
                        let txt = resolve_any_column_text(col, hit, &self.prop_cache);
                        let is_empty = txt.is_empty();
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-type")),
                                    if is_empty { "—".to_string() } else { txt },
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Attributes) => {
                        let attr_txt = format_file_attributes_mask(hit.attributes, hit.is_dir);
                        let is_empty = attr_txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(&attr_txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-attr")),
                                    disp,
                                    cell_inner_w,
                                    12.0,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_muted },
                                )
                                .font_family(mono_font.clone())
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Snippet) => {
                        let snip_opt = hit.snippets.first().cloned();
                        let extra_cnt = hit.snippets.len().saturating_sub(1);
                        let snip_avail_w = (col_w - 64.0).max(24.0);
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .gap(px(6.0))
                            .items_center()
                            .when_some(snip_opt, |cell, snip| {
                                let snip_tip = format!("L{}: {}", snip.line_number, snip.line_content.trim());
                                let snip_inner = div()
                                    .w_full()
                                    .min_w_0()
                                    .text_start_dir()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(render_snippet_highlighted_text(
                                        snip.line_content,
                                        keywords,
                                        pal,
                                    ));
                                cell.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .font_family(mono_font.clone())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(&format!("L{}", snip.line_number))),
                                )
                                .child(wrap_truncated_cell_tooltip(
                                    SharedString::from(format!("sc-{idx}-snip")),
                                    snip_tip,
                                    snip_avail_w,
                                    12.0,
                                    snip_inner,
                                ))
                                .when(extra_cnt > 0, |r| {
                                    r.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(ltr_isolate(&format!("+{extra_cnt}"))),
                                    )
                                })
                            })
                            .into_any_element()
                    }
                    TableColId::Extended(_) => {
                        let txt = resolve_any_column_text(col, hit, &self.prop_cache);
                        let is_empty = txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else if col.is_mono() {
                            ltr_isolate(&txt).to_string()
                        } else {
                            txt
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .when(col.align_right(), |el| el.justify_end())
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-ext-{col_i}")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                )
                                .when(col.is_mono(), |el| el.font_family(mono_font.clone()))
                                .when(col.align_right(), |el| el.text_end_dir())
                                .when(!col.align_right(), |el| el.text_start_dir()),
                            )
                            .into_any_element()
                    }
                }
            }))
            .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0());

        // ── 旧版图 2 灵魂复刻：独立圆角浅灰全文代码块卡片（完整展开 1~5 条命中行 + L{n} 单行点击复制 + 琥珀荧光高亮）──
        let snippets_card = if has_snippets {
            let snips = hit.snippets.iter().take(5).cloned().collect::<Vec<_>>();
            Some(
                v_flex()
                    .when(!rtl, |d| d.ml(px(34.0)).mr(px(14.0)))
                    .when(rtl, |d| d.mr(px(34.0)).ml(px(14.0)))
                    .mt(px(3.0))
                    .mb(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .gap(px(3.0))
                    .rounded(px(6.0))
                    .bg(snippet_box_bg)
                    .border_1()
                    .border_color(snippet_box_border)
                    .children(snips.into_iter().enumerate().map(|(si, snip)| {
                        let line_num = snip.line_number;
                        let copy_text = snip.line_content.trim().to_string();
                        h_dir()
                            .w_full()
                            .h(px(22.0))
                            .gap(px(8.0))
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .id(SharedString::from(format!("snip-cp-{idx}-{si}")))
                                    .flex_shrink_0()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.accent_soft)
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.accent).text_color(gpui_kit::white()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ));
                                        this.action_notice = Some(i18n::tr_zh_fmt_str(
                                            "已复制第 {{line}} 行命中内容",
                                            &[("line", &format!("L{line_num}"))],
                                        ));
                                        cx.notify();
                                    }))
                                    .child(ltr_isolate(&format!("L{line_num}"))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(render_snippet_highlighted_text(
                                        snip.line_content,
                                        keywords,
                                        pal,
                                    )),
                            )
                    })),
            )
        } else {
            None
        };

        div()
            .id(SharedString::from(format!("res-row-{idx}")))
            .w_full()
            .px(px(6.0))
            .flex_shrink_0()
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .rounded(px(8.0))
                    .bg(row_bg)
                    .border_1()
                    .border_color(if selected {
                        selected_border
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(hover_bg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.results_focus, cx);
                            this.select_file_row(idx, ev.modifiers.control, ev.modifiers.shift);
                            this.context_menu = None;
                            this.column_menu = None;
                            this.cat_context_menu = None;
                            if ev.click_count >= 2 && !ev.modifiers.control && !ev.modifiers.shift
                                && let Some(h) = this.hit_cloned(idx) {
                                    this.open_hit(h, false, window, cx);
                                }
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if !this.hit_at(idx).is_some_and(|hit| this.selection.contains(idx, hit)) {
                                this.selection = crate::views::search::batch::Selection::default();
                            }
                            this.selected_idx = Some(idx);
                            this.column_menu = None;
                            this.cat_context_menu = None;
                            this.open_context_menu_for_hit(idx, ev, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    // 选中态逻辑起始侧居中 3px 主题色强调竖条
                    .when(selected, |el| {
                        el.child(
                            div()
                                .absolute()
                                .when(!rtl, |d| d.left(px(3.0)))
                                .when(rtl, |d| d.right(px(3.0)))
                                .top(px(7.0))
                                .bottom(px(7.0))
                                .w(px(3.0))
                                .rounded(px(99.0))
                                .bg(pal.accent),
                        )
                    })
                    .child(main_row)
                    .when_some(snippets_card, |c, card| c.child(card)),
            )
    }
}
