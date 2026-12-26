// ─────────────────────────────────────────────────────────────────────────────
// search/prefs_tabs.rs — 首次二选一风格卡、设置抽屉 Tab 1（视图与排序）、
//                         Tab 2（单行紧凑网页搜索）与底栏极简状态菜单
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::theme_bridge::cached_mono_font_family;
use crate::ui_primitives::{
    inset_grouped_card, inset_switch_row, neutral_checkbox_tile, segmented_item, segmented_track,
};
use super::search_table::{SearchColumn, TableColId};
use super::search_web_rank::{active_result_order_preset, RESULT_ORDER_PRESETS};

impl SearchAppView {
    // ── 热键呼出默认范围（内置分类 / 常用搜索，双端同步 SSOT） ────────────────

    pub(super) fn set_default_launch_category(
        &mut self,
        cat_id: &'static str,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.settings.default_category = cat_id.to_string();
        self.settings.default_pinned_search_id.clear();
        self.save_settings_patch(json!({
            "defaultCategory": cat_id,
            "defaultPinnedSearchId": "",
            "uiPreferences": {
                "defaultCategory": cat_id,
                "defaultPinnedSearchId": "",
            }
        }));
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已将呼出默认范围设为「{{name}}」",
            &[("name", label.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn set_default_launch_pinned_search(
        &mut self,
        pinned_id: String,
        pinned_name: String,
        cx: &mut Context<Self>,
    ) {
        self.settings.default_pinned_search_id = pinned_id.clone();
        self.save_settings_patch(json!({
            "defaultPinnedSearchId": &pinned_id,
            "uiPreferences": {
                "defaultPinnedSearchId": &pinned_id,
            }
        }));
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已将呼出默认范围设为常用搜索「{{name}}」",
            &[("name", pinned_name.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn render_prefs_default_launch_scope_section(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let resolved = resolve_default_launch_scope(&self.settings);
        let active_cat_id: Option<&'static str> = match &resolved {
            ResolvedDefaultLaunchScope::Category(cid) => Some(*cid),
            ResolvedDefaultLaunchScope::PinnedSearch(_) => None,
        };
        let active_pinned_id: Option<String> = match &resolved {
            ResolvedDefaultLaunchScope::PinnedSearch(item) => Some(item.id.clone()),
            ResolvedDefaultLaunchScope::Category(_) => None,
        };
        let is_non_default = !matches!(resolved, ResolvedDefaultLaunchScope::Category("all"));
        let active_summary: SharedString = match &resolved {
            ResolvedDefaultLaunchScope::Category("all") => {
                i18n::t_or("", "全部（默认）", "All (Default)")
            }
            ResolvedDefaultLaunchScope::Category(cid) => SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == *cid)
                .map(|c| SharedString::from(localized_category_label(c.id, c.label).to_string()))
                .unwrap_or_else(|| i18n::t_or("", "全部（默认）", "All (Default)")),
            ResolvedDefaultLaunchScope::PinnedSearch(item) => {
                SharedString::from(i18n::tr_zh_fmt_str(
                    "常用搜索 · {{name}}",
                    &[("name", item.name.as_str())],
                ))
            }
        };

        let cats: Vec<CategorySpec> = DEFAULT_LAUNCH_CATEGORY_IDS
            .iter()
            .filter_map(|&cid| SEARCH_CATEGORIES.iter().find(|c| c.id == cid).copied())
            .filter(|c| {
                c.id == "all"
                    || !self
                        .settings
                        .hidden_categories
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(c.id))
            })
            .collect();
        let pinned_items = self.settings.pinned_searches.clone();
        let default_all_label = i18n::t_or_str("", "全部（默认）", "All (Default)");

        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "呼出默认范围",
                                        "Default scope on open",
                                    )),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(px(170.0))
                                    .truncate()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(R_CHIP))
                                    .bg(if is_non_default {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if is_non_default {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_non_default {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(active_summary),
                            ),
                    )
                    .when(is_non_default, |r| {
                        let reset_lbl = default_all_label.clone();
                        r.child(
                            div()
                                .id("prefs-def-scope-reset")
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.accent_text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_default_launch_category("all", reset_lbl.clone(), cx);
                                }))
                                .child(i18n::tr_zh("恢复默认")),
                        )
                    }),
            )
            // 内置分类胶囊组
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .gap(px(4.5))
                    .children(cats.into_iter().map(|spec| {
                        let cid = spec.id;
                        let selected = active_cat_id == Some(cid);
                        let lbl_str = if cid == "all" {
                            i18n::t_or_str("", "全部（默认）", "All (Default)")
                        } else {
                            localized_category_label(spec.id, spec.label).to_string()
                        };
                        let lbl_clk = lbl_str.clone();
                        div()
                            .id(SharedString::from(format!("prefs-def-cat-{cid}")))
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(R_CHIP))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .border_1()
                            .when(selected, |d| {
                                d.bg(pal.accent_soft)
                                    .border_color(pal.accent_border)
                                    .text_color(pal.accent_text)
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(!selected, |d| {
                                d.bg(pal.surface_elevated)
                                    .border_color(pal.border_hairline)
                                    .text_color(pal.text_secondary)
                                    .font_weight(FontWeight::MEDIUM)
                                    .hover(|s| s.bg(pal.wash_strong).text_color(pal.text_primary))
                            })
                            .text_size(fpx(TYPE_CAPTION))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_default_launch_category(cid, lbl_clk.clone(), cx);
                            }))
                            .child(lbl_str)
                    })),
            )
            // 已保存常用搜索胶囊组
            .child(if pinned_items.is_empty() {
                div()
                    .w_full()
                    .text_start_dir()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "在顶栏星标收藏常用搜索后，可在此设为热键呼出默认范围",
                        "Save a pinned search via the top star icon to set it as your default scope here",
                    ))
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .gap(px(4.5))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh("常用搜索")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(4.5))
                            .children(pinned_items.into_iter().enumerate().map(|(idx, item)| {
                                let selected =
                                    active_pinned_id.as_deref() == Some(item.id.as_str());
                                let pid_clk = item.id.clone();
                                let pname_clk = item.name.clone();
                                let chip_label = i18n::tr_zh_fmt_str(
                                    "常用搜索 · {{name}}",
                                    &[("name", item.name.as_str())],
                                );
                                let detail_tip = {
                                    let mut parts: Vec<String> = Vec::new();
                                    if let Some(ref sc) = item.folder_scope {
                                        if !sc.trim().is_empty() {
                                            parts.push(sc.clone());
                                        }
                                    }
                                    if !item.query.trim().is_empty() {
                                        parts.push(item.query.clone());
                                    }
                                    if parts.is_empty() {
                                        chip_label.clone()
                                    } else {
                                        format!("{} ({})", item.name, parts.join(" · "))
                                    }
                                };
                                let tip_ss = SharedString::from(detail_tip);
                                h_dir()
                                    .id(SharedString::from(format!("prefs-def-pin-{idx}")))
                                    .h(px(24.0))
                                    .max_w(px(240.0))
                                    .px(px(8.0))
                                    .gap(px(4.5))
                                    .rounded(px(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .border_1()
                                    .when(selected, |d| {
                                        d.bg(pal.accent_soft)
                                            .border_color(pal.accent_border)
                                            .text_color(pal.accent_text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .when(!selected, |d| {
                                        d.bg(pal.surface_elevated)
                                            .border_color(pal.border_hairline)
                                            .text_color(pal.text_secondary)
                                            .font_weight(FontWeight::MEDIUM)
                                            .hover(|s| {
                                                s.bg(pal.wash_strong).text_color(pal.text_primary)
                                            })
                                    })
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tip_ss.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_default_launch_pinned_search(
                                            pid_clk.clone(),
                                            pname_clk.clone(),
                                            cx,
                                        );
                                    }))
                                    .child(
                                        lucide_svg("star", 11.5).text_color(if selected {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .child(chip_label),
                                    )
                            })),
                    )
                    .into_any_element()
            })
    }

    // ── 分类标签可见性管理 ───────────────────────────────────────────────────

    /// 切换单个分类标签的可见性并持久化（`all` 不可隐藏；若隐藏当前选中分类则自动回退至 `all`）
    pub(super) fn toggle_category_visibility(
        &mut self,
        cat_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cat_id == "all" {
            return;
        }
        let low = cat_id.to_ascii_lowercase();
        let hiding = if let Some(pos) = self
            .settings
            .hidden_categories
            .iter()
            .position(|x| x.eq_ignore_ascii_case(&low))
        {
            self.settings.hidden_categories.remove(pos);
            false
        } else {
            self.settings.hidden_categories.push(low);
            true
        };
        let hidden_snap = self.settings.hidden_categories.clone();
        self.save_settings_patch(json!({
            "uiPreferences": { "hiddenCategories": hidden_snap }
        }));
        if hiding && self.category.eq_ignore_ascii_case(cat_id) {
            self.set_category("all", window, cx);
        } else {
            cx.notify();
        }
    }

    /// 恢复全部默认分类标签显示与顺序
    pub(super) fn reset_category_visibility_and_order(&mut self, cx: &mut Context<Self>) {
        self.settings.hidden_categories.clear();
        let default_order: Vec<String> = SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect();
        self.settings.category_order = default_order.clone();
        self.save_settings_patch(json!({
            "uiPreferences": {
                "hiddenCategories": [],
                "categoryOrder": default_order,
            }
        }));
        self.action_notice = Some(i18n::t_or_str(
            "",
            "已恢复默认分类标签显示",
            "Default category tabs restored",
        ));
        cx.notify();
    }

    // ── 首次打开顶部「温和二选一」风格卡 ─────────────────────────────────────

    /// 是否展示首次温和二选一风格卡（联机等待首包落定防闪烁；点击任一项或关闭后永久收起）
    pub(super) fn should_show_first_run_style_card(&self) -> bool {
        !self.settings.style_preset_chosen
            && (self.initial_settings_loaded || !is_ipc_connected())
            && self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && self.active_web_engine_id.is_none()
            && self.calc_result.is_none()
    }

    /// 选择首次风格卡任一预设并永久收起
    pub(super) fn apply_first_run_style_preset(
        &mut self,
        preset_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_files = preset_id == "files";
        let (mode_str, show_all, ranking_profile, order): (
            &'static str,
            bool,
            &'static str,
            Vec<String>,
        ) = if is_files {
            (
                "all_files",
                true,
                "files_first",
                RESULT_ORDER_PRESETS[1]
                    .order
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            )
        } else {
            (
                "quick_launch",
                false,
                "balanced_frecency",
                RESULT_ORDER_PRESETS[0]
                    .order
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            )
        };

        self.settings.style_preset_chosen = true;
        self.settings.empty_query_mode = mode_str.to_string();
        self.settings.empty_query_show_all = show_all;
        self.local_empty_query_override = Some((show_all, Instant::now()));
        self.settings.ranking_profile = ranking_profile.to_string();
        self.settings.result_type_order = order.clone();
        self.search_home_guide_visible = false;
        self.micro_guides
            .mark_dismissed(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
        crate::views::micro_guide::persist_micro_guide_tip(
            "search",
            crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
            &self.micro_guides,
        );

        self.save_settings_patch(json!({
            "rankingProfile": ranking_profile,
            "resultTypeOrder": order,
            "uiPreferences": {
                "stylePresetChosen": true,
                "emptyQueryMode": mode_str,
                "emptyQueryShowAll": show_all,
            }
        }));

        if show_all {
            if is_ipc_connected() {
                request_search_service_warmup();
            }
            self.trigger_search(cx);
        } else {
            self.query_seq = self.query_seq.wrapping_add(1);
            self.close_active_viewport_session();
            self.results.clear();
            self.elapsed_ms = 0;
            self.searching = false;
            self.service_initializing = false;
            self.error_banner = None;
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
        }
        self.query_input.update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    /// 关闭首次风格卡（保留当前默认偏好，永久不再弹出）
    pub(super) fn dismiss_first_run_style_preset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.style_preset_chosen = true;
        self.search_home_guide_visible = false;
        self.micro_guides
            .mark_dismissed(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
        crate::views::micro_guide::persist_micro_guide_tip(
            "search",
            crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
            &self.micro_guides,
        );
        self.save_settings_patch(json!({
            "uiPreferences": { "stylePresetChosen": true }
        }));
        self.query_input.update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    /// 渲染首次打开顶部温和二选一风格卡（启动器优先 vs 全盘文件优先，复用微晶玻璃零抢焦引导条）
    pub(super) fn render_first_run_style_preset_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if !self.should_show_first_run_style_card() {
            return None;
        }
        let files_selected = self.settings.empty_query_show_all
            || self.settings.ranking_profile == "files_first";
        let launcher_selected = !files_selected;

        let actions: Vec<gpui_kit::AnyElement> = vec![
            crate::views::micro_guide::micro_guide_choice_button(
                "first-run-style-launcher",
                i18n::t_or(
                    "",
                    "快捷启动优先（先搜软件）",
                    "Quick Launch First (Apps & Tools)",
                ),
                launcher_selected,
                pal,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply_first_run_style_preset("launcher", window, cx);
            }))
            .into_any_element(),
            crate::views::micro_guide::micro_guide_choice_button(
                "first-run-style-files",
                i18n::t_or(
                    "",
                    "文件搜索优先（打开即列全盘文件）",
                    "File Search First (List All Files)",
                ),
                files_selected,
                pal,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply_first_run_style_preset("files", window, cx);
            }))
            .into_any_element(),
        ];

        let dismiss = crate::views::micro_guide::micro_guide_dismiss_button(
            "first-run-style-dismiss",
            pal,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.dismiss_first_run_style_preset(window, cx);
        }))
        .into_any_element();

        Some(
            crate::views::micro_guide::render_micro_guide_bar(
                "first-run-style-preset-card",
                "sparkles",
                i18n::t_or(
                    "",
                    "选择偏好的搜索风格（随时可在设置中切换）",
                    "Choose your search style (changeable anytime in Settings)",
                ),
                actions,
                dismiss,
                pal,
            )
            .into_any_element(),
        )
    }

    // ── 搜索设置抽屉 Tab 1：视图与排序 ───────────────────────────────────────

    pub(super) fn render_view_and_sort_prefs_tab(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur_win_size = crate::window_shell::get_own_window_dip_size(SEARCH_WINDOW_TITLE);
        let is_max = crate::window_shell::is_own_window_maximized(SEARCH_WINDOW_TITLE);
        let cur_name_w = self
            .columns_config
            .width_for_col(&TableColId::Builtin(SearchColumn::Name));
        let cur_path_w = self
            .columns_config
            .width_for_col(&TableColId::Builtin(SearchColumn::Path));
        let quick_cols: &[SearchColumn] = &[
            SearchColumn::Name,
            SearchColumn::Path,
            SearchColumn::Size,
            SearchColumn::Extension,
            SearchColumn::RunCount,
            SearchColumn::DateModified,
            SearchColumn::DateCreated,
        ];
        let active_preset = active_result_order_preset(&self.settings.result_type_order);
        let empty_all_on = self.settings.empty_query_show_all;
        let all_cats = self.all_ordered_categories();
        let has_hidden_cats = !self.settings.hidden_categories.is_empty();
        let layout_expanded = self.prefs_layout_section_expanded;

        v_flex()
            .w_full()
            .gap(px(10.0))
            // 1. 搜索风格一键切换（启动器优先 / 文件检索优先 / 书签与开发）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "搜索风格", "Search style")),
                    )
                    .child(
                        segmented_track(pal).w_full().children(
                            [
                                ("launcher", i18n::t_or("", "启动器优先", "Launcher First")),
                                ("files", i18n::t_or("", "文件检索优先", "Files First")),
                                ("knowledge", i18n::t_or("", "书签与开发", "Bookmarks & Dev")),
                            ]
                            .into_iter()
                            .map(|(pid, lbl)| {
                                segmented_item(
                                    SharedString::from(format!("prefs-style-preset-{pid}")),
                                    lbl,
                                    active_preset == Some(pid),
                                    25.0,
                                    pal,
                                )
                                .flex_1()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_result_order_preset(pid, cx);
                                    if pid == "files" {
                                        this.settings.empty_query_show_all = true;
                                        this.settings.empty_query_mode = "all_files".into();
                                        this.local_empty_query_override = Some((true, Instant::now()));
                                        this.settings.style_preset_chosen = true;
                                        this.save_settings_patch(json!({
                                            "uiPreferences": {
                                                "emptyQueryMode": "all_files",
                                                "emptyQueryShowAll": true,
                                                "stylePresetChosen": true
                                            }
                                        }));
                                    } else if pid == "launcher" {
                                        this.settings.empty_query_show_all = false;
                                        this.settings.empty_query_mode = "quick_launch".into();
                                        this.local_empty_query_override = Some((false, Instant::now()));
                                        this.settings.style_preset_chosen = true;
                                        this.save_settings_patch(json!({
                                            "uiPreferences": {
                                                "emptyQueryMode": "quick_launch",
                                                "emptyQueryShowAll": false,
                                                "stylePresetChosen": true
                                            }
                                        }));
                                    }
                                    this.trigger_search(cx);
                                }))
                            }),
                        ),
                    ),
            )
            // 2. 空输入首屏 + 默认检索模式（双行高密度）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("未输入时显示")),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            SharedString::from("prefs-empty-mode-start"),
                                            i18n::tr_zh("快捷启动页"),
                                            !empty_all_on,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.settings.empty_query_show_all {
                                                this.settings.empty_query_show_all = false;
                                                this.settings.empty_query_mode = "quick_launch".into();
                                                this.local_empty_query_override =
                                                    Some((false, Instant::now()));
                                                this.save_settings_patch(json!({
                                                    "uiPreferences": {
                                                        "emptyQueryMode": "quick_launch",
                                                        "emptyQueryShowAll": false
                                                    }
                                                }));
                                                this.trigger_search(cx);
                                            }
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            SharedString::from("prefs-empty-mode-all"),
                                            i18n::tr_zh("全部文件"),
                                            empty_all_on,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if !this.settings.empty_query_show_all {
                                                this.settings.empty_query_show_all = true;
                                                this.settings.empty_query_mode = "all_files".into();
                                                this.local_empty_query_override =
                                                    Some((true, Instant::now()));
                                                this.save_settings_patch(json!({
                                                    "uiPreferences": {
                                                        "emptyQueryMode": "all_files",
                                                        "emptyQueryShowAll": true
                                                    }
                                                }));
                                                this.trigger_search(cx);
                                            }
                                        })),
                                    ),
                            ),
                    )
                    .when(!empty_all_on, |col| {
                        col.child(self.render_prefs_home_sections_list(pal, cx))
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("默认检索模式")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("name", i18n::tr_zh_str("仅文件名")),
                                        ("both", i18n::tr_zh_str("同步扫正文")),
                                        ("content", i18n::tr_zh_str("仅全文")),
                                    ]
                                    .into_iter()
                                    .map(|(id, lbl)| {
                                        segmented_item(
                                            SharedString::from(format!("prefs-mode-{id}")),
                                            lbl,
                                            self.search_mode == id,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.set_search_mode(id, window, cx);
                                        }))
                                    }),
                                ),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 2b. 热键呼出默认范围（内置分类 / 已保存常用搜索，与设置中心实时双向同步）
            .child(self.render_prefs_default_launch_scope_section(pal, cx))
            .child(flat_divider(pal))
            // 3. 分类标签显示设置（一键勾选显示/隐藏各分类 + 恢复默认）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "分类标签显示",
                                        "Category tab visibility",
                                    )),
                            )
                            .when(has_hidden_cats, |r| {
                                r.child(
                                    div()
                                        .id("prefs-cats-reset-vis")
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.accent_text)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.reset_category_visibility_and_order(cx);
                                        }))
                                        .child(i18n::tr_zh("恢复默认")),
                                )
                            }),
                    )
                    .child({
                        let mut grid = v_flex().w_full().gap(px(5.0));
                        for chunk in all_cats.chunks(3) {
                            let mut row = h_dir().w_full().gap(px(5.0));
                            for spec in chunk {
                                let cid = spec.id;
                                let required = cid == "all";
                                let visible = required
                                    || !self
                                        .settings
                                        .hidden_categories
                                        .iter()
                                        .any(|h| h.eq_ignore_ascii_case(cid));
                                let lbl = localized_category_label(spec.id, spec.label);
                                row = row.child(
                                    neutral_checkbox_tile(
                                        SharedString::from(format!("prefs-cat-vis-{cid}")),
                                        lbl,
                                        visible,
                                        required,
                                        pal,
                                    )
                                    .flex_1()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if !required {
                                            this.toggle_category_visibility(cid, window, cx);
                                        }
                                    })),
                                );
                            }
                            for _ in chunk.len()..3 {
                                row = row.child(div().flex_1().min_w_0());
                            }
                            grid = grid.child(row);
                        }
                        grid
                    }),
            )
            .child(flat_divider(pal))
            // 4. 7 类搜索结果来源排序顺序（复用现有拖拽排序组件）
            .child(self.render_result_type_order_section(pal, cx))
            .child(flat_divider(pal))
            // 5. 高频检索与交互开关组
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh("检索与交互偏好")),
                    )
                    .child(
                        inset_grouped_card(pal)
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-match-path",
                                    i18n::tr_zh("匹配完整路径"),
                                    self.settings.match_path,
                                    false,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.match_path = !this.settings.match_path;
                                    let v = this.settings.match_path;
                                    this.save_settings_patch(json!({ "matchPath": v }));
                                    this.trigger_search(cx);
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-inline-snip",
                                    i18n::tr_zh("行内展开多行全文代码块"),
                                    self.settings.show_inline_snippets,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.show_inline_snippets =
                                        !this.settings.show_inline_snippets;
                                    let v = this.settings.show_inline_snippets;
                                    this.save_settings_patch(
                                        json!({ "uiPreferences": { "showInlineSnippets": v } }),
                                    );
                                    cx.notify();
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-pinyin",
                                    i18n::tr_zh("拼音首字母与全拼"),
                                    self.settings.pinyin_enabled,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.pinyin_enabled = !this.settings.pinyin_enabled;
                                    let v = this.settings.pinyin_enabled;
                                    this.save_settings_patch(json!({ "pinyinEnabled": v }));
                                    this.trigger_search(cx);
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-case",
                                    i18n::t_or("searchPage.caseTitle", "区分大小写", "Case sensitive"),
                                    self.settings.case_sensitive,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.case_sensitive = !this.settings.case_sensitive;
                                    let v = this.settings.case_sensitive;
                                    this.save_settings_patch(json!({ "caseSensitive": v }));
                                    this.trigger_search(cx);
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-auto-scope",
                                    i18n::tr_zh("自动限定当前活动文件夹"),
                                    self.settings.auto_scope_active_folder,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.auto_scope_active_folder =
                                        !this.settings.auto_scope_active_folder;
                                    let v = this.settings.auto_scope_active_folder;
                                    this.save_settings_patch(json!({ "autoScopeActiveFolder": v }));
                                    cx.notify();
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-explorer-type",
                                    i18n::tr_zh("资源管理器直接打字搜当前目录"),
                                    self.settings.explorer_type_to_search,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.explorer_type_to_search =
                                        !this.settings.explorer_type_to_search;
                                    let v = this.settings.explorer_type_to_search;
                                    this.save_settings_patch(json!({ "explorerTypeToSearch": v }));
                                    cx.notify();
                                })),
                            )
                            .child(
                                inset_switch_row(
                                    "prefs-toggle-hide-open",
                                    i18n::tr_zh("打开结果后自动隐藏"),
                                    self.settings.hide_on_open,
                                    true,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.hide_on_open = !this.settings.hide_on_open;
                                    let v = this.settings.hide_on_open;
                                    this.save_settings_patch(json!({ "hideOnOpen": v }));
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 6. 行高密度 + 文件图标风格 + 外观主题（收纳原顶栏低频明暗切换）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t("search.density")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("compact", i18n::t_str("search.densityCompact")),
                                        ("standard", i18n::t_str("search.densityStandard")),
                                        ("comfortable", i18n::t_str("search.densityComfortable")),
                                    ]
                                    .into_iter()
                                    .map(|(id, lbl)| {
                                        segmented_item(
                                            SharedString::from(format!("prefs-dens-{id}")),
                                            lbl,
                                            self.settings.density == id,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_density(id, cx);
                                        }))
                                    }),
                                ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t("search.iconStyle")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("native", i18n::t_str("search.iconStyleNative")),
                                        ("vector", i18n::t_str("search.iconStyleVector")),
                                    ]
                                    .into_iter()
                                    .map(|(id, lbl)| {
                                        segmented_item(
                                            SharedString::from(format!("prefs-ico-{id}")),
                                            lbl,
                                            self.settings.icon_style == id,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.icon_style = id.to_string();
                                            this.save_settings_patch(json!({ "iconStyle": id }));
                                            cx.notify();
                                        }))
                                    }),
                                ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or("", "窗口主题", "Window theme")),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            SharedString::from("prefs-theme-light"),
                                            i18n::t_or("", "浅色", "Light"),
                                            !self.dark,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.dark {
                                                this.set_appearance(
                                                    false,
                                                    this.accent.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            SharedString::from("prefs-theme-dark"),
                                            i18n::t_or("", "深色", "Dark"),
                                            self.dark,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if !this.dark {
                                                this.set_appearance(
                                                    true,
                                                    this.accent.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                    ),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 7. 轻量折叠行：列宽与窗口布局（收纳可见列、48+ 扩展列、名称/路径占比与窗口位置重置）
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .child(
                        h_dir()
                            .id("prefs-layout-collapse-toggle")
                            .w_full()
                            .px(px(10.0))
                            .py(px(8.0))
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prefs_layout_section_expanded =
                                    !this.prefs_layout_section_expanded;
                                cx.notify();
                            }))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        lucide_svg(
                                            if layout_expanded {
                                                "chevron-down"
                                            } else {
                                                icon_chevron_forward()
                                            },
                                            13.0,
                                        )
                                        .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "列宽与窗口布局",
                                                "Columns & window layout",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(if is_max {
                                        i18n::tr_zh("已最大化")
                                    } else if let Some((w, h)) = cur_win_size {
                                        SharedString::from(format!("{:.0}×{:.0}", w, h))
                                    } else {
                                        i18n::t_or("", "自动记忆", "Auto saved")
                                    }),
                            ),
                    )
                    .when(layout_expanded, |card| {
                        card.child(
                            v_flex()
                                .w_full()
                                .px(px(10.0))
                                .pt(px(8.0))
                                .pb(px(10.0))
                                .gap(px(8.0))
                                .border_t_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("可见列与列宽比例")),
                                        )
                                        .child(
                                            h_dir()
                                                .id("prefs-v2-columns-mgr")
                                                .flex_shrink_0()
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .gap(px(4.0))
                                                .rounded(px(4.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.prefs_drawer_open = false;
                                                    this.open_column_manager_modal(cx);
                                                }))
                                                .child(
                                                    lucide_svg("columns-3", 11.5)
                                                        .text_color(pal.accent_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .whitespace_nowrap()
                                                        .child(i18n::tr_zh("管理 48+ 扩展列…")),
                                                ),
                                        ),
                                )
                                .child({
                                    let mut grid = v_flex().w_full().gap(px(5.0));
                                    for chunk in quick_cols.chunks(3) {
                                        let mut row = h_dir().w_full().gap(px(5.0));
                                        for &col in chunk {
                                            let col_id = TableColId::Builtin(col);
                                            let visible = self.columns_config.is_visible(col);
                                            let required = col_id.is_required();
                                            let c_toggle = col_id.clone();
                                            row = row.child(
                                                neutral_checkbox_tile(
                                                    SharedString::from(format!(
                                                        "prefs-qcol-{:?}",
                                                        col
                                                    )),
                                                    col.label_zh(),
                                                    visible,
                                                    required,
                                                    pal,
                                                )
                                                .flex_1()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !required {
                                                        this.columns_config.toggle_col(&c_toggle);
                                                        this.columns_config.save_to_default_path();
                                                        cx.notify();
                                                    }
                                                })),
                                            );
                                        }
                                        for _ in chunk.len()..3 {
                                            row = row.child(div().flex_1().min_w_0());
                                        }
                                        grid = grid.child(row);
                                    }
                                    grid
                                })
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child({
                                                    let ratio = format!(
                                                        "{:.0}px : {:.0}px",
                                                        cur_name_w, cur_path_w
                                                    );
                                                    i18n::tr_zh_fmt(
                                                        "名称 / 路径占比 ({{ratio}})",
                                                        &[("ratio", ratio.as_str())],
                                                    )
                                                }),
                                        )
                                        .child(
                                            segmented_track(pal).children(
                                                [
                                                    ("narrow", i18n::tr_zh_str("窄名宽径"), 210.0f32, 460.0f32),
                                                    ("balanced", i18n::tr_zh_str("均衡"), 270.0f32, 360.0f32),
                                                    ("wide", i18n::tr_zh_str("宽名"), 360.0f32, 280.0f32),
                                                ]
                                                .into_iter()
                                                .map(|(pid, plbl, nw, pw)| {
                                                    let active = (cur_name_w - nw).abs() < 35.0;
                                                    segmented_item(
                                                        SharedString::from(format!(
                                                            "prefs-col-ratio-{pid}"
                                                        )),
                                                        plbl,
                                                        active,
                                                        22.0,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.apply_name_path_width_preset(
                                                            nw, pw, cx,
                                                        );
                                                    }))
                                                }),
                                            ),
                                        ),
                                )
                                .child(flat_divider(pal))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("窗口位置与大小")),
                                        )
                                        .child(
                                            h_dir()
                                                .id("prefs-win-reset-pos")
                                                .flex_shrink_0()
                                                .h(spx(24.0))
                                                .px(px(7.0))
                                                .gap(px(4.0))
                                                .rounded(px(5.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.reset_search_window_placement_async(cx);
                                                }))
                                                .child(
                                                    lucide_svg("rotate-ccw", 11.0)
                                                        .text_color(pal.accent_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .whitespace_nowrap()
                                                        .child(i18n::tr_zh("重置自适应居中")),
                                                ),
                                        ),
                                ),
                        )
                    }),
            )
    }

    // ── 搜索设置抽屉 Tab 2：网页搜索（单行紧凑列表版，视觉高度直降 55%+）─────

    pub(super) fn render_web_search_prefs_tab_compact(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ws = &self.settings.web_search;
        let engines_snap = ws.engines.clone();
        let def_id = ws.default_engine_id.clone();
        let enabled_quick_engines: Vec<WebSearchEngine> = engines_snap
            .iter()
            .filter(|e| e.enabled)
            .take(6)
            .cloned()
            .collect();
        let editor_open = self.web_engine_editor.is_some();
        let editor_is_edit = self
            .web_engine_editor
            .as_ref()
            .and_then(|e| e.editing_id.as_ref())
            .is_some();

        v_flex()
            .w_full()
            .gap(px(9.0))
            // 1. 总开关 + 列表快捷条开关 + 默认搜索引擎紧凑选择
            .child(
                inset_grouped_card(pal)
                    .child(
                        inset_switch_row(
                            "prefs-ws-enabled",
                            i18n::tr_zh("启用浏览器网页搜索与触发关键词"),
                            ws.enabled,
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.web_search.enabled = !this.settings.web_search.enabled;
                            if !this.settings.web_search.enabled {
                                this.active_web_engine_id = None;
                            }
                            this.persist_web_search_config(cx);
                        })),
                    )
                    .child(
                        inset_switch_row(
                            "prefs-ws-show-strip",
                            i18n::tr_zh("结果列表显示「浏览器网页搜索」快捷直达条"),
                            ws.show_in_results,
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.web_search.show_in_results =
                                !this.settings.web_search.show_in_results;
                            this.persist_web_search_config(cx);
                        })),
                    )
                    .when(ws.enabled && !enabled_quick_engines.is_empty(), |card| {
                        card.child(
                            v_flex()
                                .w_full()
                                .px(px(10.0))
                                .py(px(7.0))
                                .gap(px(5.0))
                                .border_t_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "默认搜索引擎（Shift+Enter 直搜）",
                                            "Default search engine (Shift+Enter)",
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .flex_wrap()
                                        .gap(px(4.5))
                                        .children(enabled_quick_engines.into_iter().enumerate().map(
                                            |(i, eng)| {
                                                let is_def =
                                                    eng.id.eq_ignore_ascii_case(&def_id);
                                                let eid = eng.id.clone();
                                                let disp = i18n::tr_zh_str(&eng.name);
                                                let disp_notice = disp.clone();
                                                let dot_col = crate::theme_bridge::calibrated_rgb(
                                                    engine_brand_hex(&eng.id),
                                                );
                                                h_dir()
                                                    .id(SharedString::from(format!(
                                                        "prefs-ws-quickdef-{i}"
                                                    )))
                                                    .h(spx(23.0))
                                                    .px(px(7.5))
                                                    .gap(px(4.5))
                                                    .rounded(px(R_CHIP))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if is_def {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if is_def {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.settings.web_search.default_engine_id =
                                                            eid.clone();
                                                        this.action_notice = Some(i18n::tr_zh_fmt_str(
                                                            "已将 {{engine}} 设为默认搜索引擎",
                                                            &[("engine", &disp_notice)],
                                                        ));
                                                        this.persist_web_search_config(cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(6.0))
                                                            .rounded(px(99.0))
                                                            .bg(dot_col),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .font_weight(if is_def {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if is_def {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            })
                                                            .whitespace_nowrap()
                                                            .child(disp),
                                                    )
                                            },
                                        )),
                                ),
                        )
                    }),
            )
            // 2. 操作栏：新增自定义引擎 + 恢复内置
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_fmt(
                                "搜索引擎列表 ({{count}} 项)",
                                &[("count", &engines_snap.len().to_string())],
                            )),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                t3k_button(
                                    "prefs-ws-add-btn",
                                    if editor_open && !editor_is_edit {
                                        i18n::tr_zh("收起表单")
                                    } else {
                                        i18n::tr_zh("新增搜索引擎")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .px(spx(9.0))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if editor_open && !editor_is_edit {
                                        this.web_engine_editor = None;
                                        cx.notify();
                                    } else {
                                        this.open_web_engine_editor(None, window, cx);
                                    }
                                })),
                            )
                            .child(
                                t3k_button(
                                    "prefs-ws-reset-btn",
                                    i18n::tr_zh("恢复内置"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .text_size(fpx(TYPE_CAPTION))
                                .px(spx(8.5))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.web_search = WebSearchConfig::default();
                                    this.web_engine_editor = None;
                                    this.action_notice = Some(i18n::tr_zh_str(
                                        "已恢复 13 款内置搜索引擎（默认 Bing）",
                                    ));
                                    this.persist_web_search_config(cx);
                                })),
                            ),
                    ),
            )
            // 3. 按需展开的新建 / 编辑表单（点击编辑时才暴露 URL 模板修改）
            .when(editor_open, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p(px(10.0))
                        .gap(px(7.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.accent_border)
                        .child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .child(if editor_is_edit {
                                    i18n::tr_zh("编辑搜索引擎")
                                } else {
                                    i18n::tr_zh("新增自定义搜索引擎")
                                }),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(140.0))
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t("common.name")),
                                        )
                                        .child(
                                            t3k_input(&self.web_eng_name_input, BTN_H_COMPACT)
                                                .cleanable(true),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .min_w(px(130.0))
                                        .flex_shrink_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("触发关键词（可选）")),
                                        )
                                        .child(
                                            t3k_input(&self.web_eng_kw_input, BTN_H_COMPACT)
                                                .cleanable(true),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh(
                                            "URL 模板（使用 {query} 或 %s 代表搜索关键词）",
                                        )),
                                )
                                .child(
                                    t3k_input(&self.web_eng_url_input, BTN_H_COMPACT)
                                        .cleanable(true),
                                ),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    t3k_button(
                                        "prefs-ws-ed-cancel",
                                        i18n::t("common.cancel"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .px(spx(10.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.web_engine_editor = None;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    t3k_button(
                                        "prefs-ws-ed-save",
                                        i18n::tr_zh("保存引擎"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .px(spx(11.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_web_engine_from_editor(window, cx);
                                    })),
                                ),
                        ),
                )
            })
            // 4. 13+ 搜索引擎单行紧凑列表（默认隐藏冗长 URL，点击编辑展开修改）
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .children(engines_snap.into_iter().enumerate().map(|(idx, eng)| {
                        let is_default = eng.id.eq_ignore_ascii_case(&def_id);
                        let dot_col =
                            crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                        let eid_def = eng.id.clone();
                        let ename_disp = i18n::tr_zh_str(&eng.name);
                        let ename_def = ename_disp.clone();
                        let eid_ed = eng.id.clone();
                        let eid_tg = eng.id.clone();
                        let eid_del = eng.id.clone();
                        let ename_del = ename_disp.clone();
                        let url_tip = eng.url_template.clone();

                        h_dir()
                            .w_full()
                            .h(spx(32.0))
                            .px(px(9.0))
                            .gap(px(7.0))
                            .items_center()
                            .justify_between()
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.border_hairline))
                            .when(!eng.enabled, |r| r.opacity(0.54))
                            .hover(|s| s.bg(pal.wash))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.5))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(7.0))
                                            .flex_shrink_0()
                                            .rounded(px(99.0))
                                            .bg(dot_col),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(ename_disp),
                                    )
                                    .when(!eng.keyword.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.0))
                                                .py(px(0.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.control_track)
                                                .font_family(cached_mono_font_family())
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&eng.keyword)),
                                        )
                                    })
                                    .when(is_default, |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.5))
                                                .py(px(0.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh("默认")),
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(4.5))
                                    .items_center()
                                    .when(!is_default && eng.enabled, |r| {
                                        r.child(
                                            div()
                                                .id(SharedString::from(format!("ws-def-{idx}")))
                                                .h(spx(21.0))
                                                .px(px(6.5))
                                                .rounded(px(4.5))
                                                .flex()
                                                .items_center()
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(pal.accent_soft)
                                                        .border_color(pal.accent_border)
                                                })
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .whitespace_nowrap()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.settings.web_search.default_engine_id =
                                                        eid_def.clone();
                                                    this.action_notice = Some(i18n::tr_zh_fmt_str(
                                                        "已将 {{engine}} 设为默认搜索引擎",
                                                        &[("engine", &ename_def)],
                                                    ));
                                                    this.persist_web_search_config(cx);
                                                }))
                                                .child(i18n::tr_zh("设为默认")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ws-ed-{idx}")))
                                            .size(spx(21.0))
                                            .rounded(px(4.5))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(move |w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    ltr_isolate(&url_tip),
                                                )
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_web_engine_editor(
                                                    Some(eid_ed.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                lucide_svg("pencil", 11.5)
                                                    .text_color(pal.text_secondary),
                                            ),
                                    )
                                    .when(!eng.builtin, |r| {
                                        r.child(
                                            div()
                                                .id(SharedString::from(format!("ws-del-{idx}")))
                                                .size(spx(21.0))
                                                .rounded(px(4.5))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.settings
                                                        .web_search
                                                        .engines
                                                        .retain(|e| e.id != eid_del);
                                                    if this
                                                        .settings
                                                        .web_search
                                                        .default_engine_id
                                                        .eq_ignore_ascii_case(&eid_del)
                                                    {
                                                        if let Some(f) = this
                                                            .settings
                                                            .web_search
                                                            .engines
                                                            .iter()
                                                            .find(|e| e.enabled)
                                                        {
                                                            this.settings
                                                                .web_search
                                                                .default_engine_id = f.id.clone();
                                                        }
                                                    }
                                                    this.action_notice = Some(i18n::tr_zh_fmt_str(
                                                        "已删除自定义搜索引擎：{{engine}}",
                                                        &[("engine", &ename_del)],
                                                    ));
                                                    this.persist_web_search_config(cx);
                                                }))
                                                .child(
                                                    lucide_svg("trash-2", 11.5)
                                                        .text_color(pal.danger),
                                                ),
                                        )
                                    })
                                    .child(
                                        h_dir()
                                            .id(SharedString::from(format!("ws-tg-{idx}")))
                                            .w(px(30.0))
                                            .h(px(17.0))
                                            .p(px(2.0))
                                            .rounded(px(99.0))
                                            .items_center()
                                            .justify_end()
                                            .when(!eng.enabled, |el| el.justify_start())
                                            .cursor_pointer()
                                            .bg(if eng.enabled {
                                                pal.accent
                                            } else {
                                                pal.control_track
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let enabled_cnt = this
                                                    .settings
                                                    .web_search
                                                    .engines
                                                    .iter()
                                                    .filter(|e| e.enabled)
                                                    .count();
                                                if let Some(target) = this
                                                    .settings
                                                    .web_search
                                                    .engines
                                                    .iter_mut()
                                                    .find(|e| e.id == eid_tg)
                                                {
                                                    if target.enabled && enabled_cnt <= 1 {
                                                        this.action_notice = Some(
                                                            i18n::tr_zh_str(
                                                                "至少需保留 1 个已启用的搜索引擎",
                                                            ),
                                                        );
                                                        cx.notify();
                                                        return;
                                                    }
                                                    target.enabled = !target.enabled;
                                                }
                                                if !this.settings.web_search.engines.iter().any(|e| {
                                                    e.enabled
                                                        && e.id.eq_ignore_ascii_case(
                                                            &this.settings.web_search.default_engine_id,
                                                        )
                                                }) {
                                                    if let Some(first) = this
                                                        .settings
                                                        .web_search
                                                        .engines
                                                        .iter()
                                                        .find(|e| e.enabled)
                                                    {
                                                        this.settings.web_search.default_engine_id =
                                                            first.id.clone();
                                                    }
                                                }
                                                this.persist_web_search_config(cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(13.0))
                                                    .rounded(px(99.0))
                                                    .bg(gpui_kit::white()),
                                            ),
                                    ),
                            )
                    })),
            )
    }

    // ── 底部状态栏点击弹出的极简索引控制菜单（收纳实时监控与中止扫描）──────

    pub(super) fn render_status_menu_overlay(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let is_scanning = self.searching || self.progressive_scan.is_some();
        let live_on = self.settings.live_refresh_enabled;

        div()
            .id("search-status-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.status_menu_open = false;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.status_menu_open = false;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-status-menu-card")
                    .absolute()
                    .bottom(spx(36.0))
                    .when(!rtl, |d| d.left(spx(12.0)))
                    .when(rtl, |d| d.right(spx(12.0)))
                    .min_w(spx(220.0))
                    .p(px(5.0))
                    .gap(px(2.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .id("status-menu-rebuild")
                            .h(spx(28.0))
                            .px(px(9.0))
                            .gap(px(8.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_menu_open = false;
                                this.rebuild_index(cx);
                            }))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("refresh-cw", 12.5)
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("重新扫描 (F5)")),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("status-menu-live-toggle")
                            .h(spx(28.0))
                            .px(px(9.0))
                            .gap(px(8.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_live_refresh(cx);
                                this.status_menu_open = false;
                                cx.notify();
                            }))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg(
                                            if live_on { "play" } else { "pause" },
                                            12.0,
                                        )
                                        .text_color(if live_on {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "实时同步文件变更",
                                                "Live file index sync",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if live_on {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(if live_on {
                                        i18n::t_or("", "已开启", "On")
                                    } else {
                                        i18n::tr_zh("已暂停")
                                    }),
                            ),
                    )
                    .when(is_scanning, |card| {
                        card.child(flat_divider(pal)).child(
                            h_dir()
                                .id("status-menu-stop-scan")
                                .h(spx(28.0))
                                .px(px(9.0))
                                .gap(px(7.0))
                                .rounded(px(R_CONTROL))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status_menu_open = false;
                                    this.stop_active_search(cx);
                                    this.action_notice =
                                        Some(i18n::tr_zh_str("已中止当前检索"));
                                    cx.notify();
                                }))
                                .child(lucide_svg("x", 12.5).text_color(pal.danger))
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.danger)
                                        .child(i18n::t_or("", "中止当前检索", "Stop active search")),
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_settings_sync_handles_exclude_system_metadata_hidden_categories_and_empty_mode() {
        let mut s = SearchUserSettings::default();
        assert!(s.exclude_system_metadata);
        assert!(!s.style_preset_chosen);
        assert!(s.hidden_categories.is_empty());
        assert_eq!(s.empty_query_mode, "quick_launch");
        assert!(!s.empty_query_show_all);

        // 1. 远端下发新字段：hiddenCategories 自动过滤 "all" 且去重小写；emptyQueryMode="all_files" 同步 empty_query_show_all=true
        apply_remote_settings_to_struct(
            &mut s,
            &json!({
                "excludeSystemMetadata": false,
                "uiPreferences": {
                    "hiddenCategories": ["all", "code", "CODE", "audio"],
                    "stylePresetChosen": true,
                    "emptyQueryMode": "all_files"
                }
            }),
        );
        assert!(!s.exclude_system_metadata);
        assert!(s.style_preset_chosen);
        assert_eq!(s.hidden_categories, vec!["code".to_string(), "audio".to_string()]);
        assert_eq!(s.empty_query_mode, "all_files");
        assert!(s.empty_query_show_all);

        let payload = compose_viewport_open_payload(&s, 9, "");
        assert_eq!(payload["excludeSystemMetadata"], json!(false));

        // 2. 向后兼容旧配置：仅有 showAllOnEmpty=true（无 emptyQueryMode）保持全盘文件浏览不篡改
        let mut legacy = SearchUserSettings::default();
        apply_remote_settings_to_struct(
            &mut legacy,
            &json!({
                "uiPreferences": {
                    "showAllOnEmpty": true
                }
            }),
        );
        assert!(legacy.empty_query_show_all);
        assert_eq!(legacy.empty_query_mode, "all_files");
    }

    #[test]
    fn primary_categories_keep_required_seven_and_concise_placeholder() {
        assert_eq!(PRIMARY_CATEGORY_VISIBLE_LIMIT, 7);
        assert_eq!(SEARCH_CATEGORIES[0].id, "all");
        assert_eq!(SEARCH_CATEGORIES[0].placeholder_hint.0, "搜索文件、应用、书签或网页…");
        assert!(!SEARCH_CATEGORIES[0].placeholder_hint.0.contains("255 to hex"));
        let first_seven: Vec<&str> = SEARCH_CATEGORIES
            .iter()
            .take(PRIMARY_CATEGORY_VISIBLE_LIMIT)
            .map(|c| c.id)
            .collect();
        assert_eq!(
            first_seven,
            vec!["all", "app", "file", "folder", "bookmark", "system", "content"]
        );
    }
}
