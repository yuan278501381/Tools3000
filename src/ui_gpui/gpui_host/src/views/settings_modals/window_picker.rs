// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/window_picker.rs — 原生屏幕准星抓窗与常用软件预设拾取器 (WindowPickerModal)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 4. WindowPickerModal — 原生屏幕准星抓窗 + 运行中窗口 + 22 款 4 分类软件预设
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn apply_window_picker_selection(
        &mut self,
        target_tag: &str,
        raw_proc: &str,
        cx: &mut Context<Self>,
    ) {
        let procs = split_process_entries(raw_proc);
        if procs.is_empty() {
            self.toast_text = Some((
                i18n::t_or_str("", "未获取到有效进程名", "No valid process name detected"),
                true,
            ));
            cx.notify();
            return;
        }
        // 自动缓存来自屏幕直接抓取或运行中窗口列表的真实软件图标（全站所有进程芯片立即可用）
        if let Some(meta) = self.ui_values.get(&format!("picked_app_meta:{target_tag}")) {
            if let Some(uri) = meta
                .get("iconDataUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                for p in &procs {
                    cache_process_icon_uri(p, uri);
                }
            }
        }
        if target_tag == "global_excl" {
            for p in &procs {
                if !self.hotkey_ui.global_exclusions.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                    self.hotkey_ui.global_exclusions.push(p.clone());
                }
            }
            let next_list = self.hotkey_ui.global_exclusions.clone();
            let joined = procs.join(", ");
            self.invoke_host_action(
                "hotkey.setGlobalExclusions",
                json!({ "apps": next_list }),
                fmt_bilingual(
                    "已添加至全局免打扰黑名单：{{apps}}",
                    "Added to global exclusion list: {{apps}}",
                    &[("apps", &joined)],
                ),
                cx,
            );
            self.modal_feedback.active_modal = None;
        } else if let Some(hk_name) = target_tag.strip_prefix("hotkey_excl:") {
            let entry = self
                .hotkey_ui.per_hotkey_exclusions
                .entry(hk_name.to_string())
                .or_default();
            for p in &procs {
                if !entry.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                    entry.push(p.clone());
                }
            }
            let next_apps = entry.clone();
            let hk_owned = hk_name.to_string();
            let i18n_ctx = i18n::current_settings_i18n();
            let disp_hk = resolve_hotkey_display_name_i18n(hk_name, &i18n_ctx);
            let joined = procs.join(", ");
            self.invoke_host_action_and_refresh(
                "hotkey.setHotkeyExclusions",
                json!({ "name": hk_owned, "apps": next_apps }),
                fmt_bilingual(
                    "已为「{{name}}」添加避让进程：{{apps}}",
                    "Added excluded apps for \"{{name}}\": {{apps}}",
                    &[("name", &disp_hk), ("apps", &joined)],
                ),
                "hotkeys",
                cx,
            );
            self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
            self.modal_feedback.active_modal = Some(ActiveModal::HotkeyExclusion {
                hotkey_name: hk_name.to_string(),
            });
        } else {
            let trimmed = raw_proc.trim();
            self.ui_strings
                .insert(format!("picked_app:{target_tag}"), trimmed.to_string());
            self.toast_text = Some((
                fmt_bilingual(
                    "已选定目标应用：{{app}}",
                    "Selected target application: {{app}}",
                    &[("app", trimmed)],
                ),
                false,
            ));
            self.modal_feedback.active_modal = None;
        }
        cx.notify();
    }

    pub(super) fn render_window_picker_modal(
        &mut self,
        target_tag: String,
        title: String,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let is_screen_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        let active_tab = self
            .ui_strings
            .get("wp_tab")
            .cloned()
            .unwrap_or_else(|| "running".to_string());
        let preset_cat = self
            .ui_strings
            .get("wp_preset_cat")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let filter_ph = i18n::t_or_str(
            "",
            "过滤窗口标题、进程名或常用软件...",
            "Filter window title, process name, or common apps...",
        );
        let manual_ph = i18n::t_or_str(
            "",
            "或直接输入进程名（支持分号批量，如 cs2.exe;Photoshop.exe）",
            "Or enter process names directly (semicolon-separated, e.g. cs2.exe;Photoshop.exe)",
        );
        let filter_inp = self.get_or_create_input(
            "wp-filter-input",
            &filter_ph,
            window,
            cx,
        );
        let manual_inp = self.get_or_create_input(
            "wp-manual-input",
            &manual_ph,
            window,
            cx,
        );
        let q_lower = filter_inp.read(cx).value().trim().to_ascii_lowercase();

        // 去重并过滤当前运行窗口（双保险过滤 Tools3000 自身套件进程，同时预热全局进程软件图标缓存）
        let mut seen_proc = std::collections::HashSet::new();
        let running_windows: Vec<(String, String, String, String)> = self
            .open_windows
            .iter()
            .filter_map(|w| {
                let proc_n = w.get("processName").and_then(Value::as_str).unwrap_or("").trim();
                let title_s = w.get("title").and_then(Value::as_str).unwrap_or("").trim();
                let cls_s = w.get("windowClass").and_then(Value::as_str).unwrap_or("").trim();
                let icon_uri = w.get("iconDataUrl").and_then(Value::as_str).unwrap_or("").trim();
                if proc_n.is_empty() || is_tools3000_suite_process(proc_n) {
                    return None;
                }
                if !icon_uri.is_empty() {
                    cache_process_icon_uri(proc_n, icon_uri);
                }
                if !q_lower.is_empty()
                    && !proc_n.to_ascii_lowercase().contains(&q_lower)
                    && !title_s.to_ascii_lowercase().contains(&q_lower)
                    && !cls_s.to_ascii_lowercase().contains(&q_lower)
                {
                    return None;
                }
                let dedup_k = format!("{}|{}", proc_n.to_ascii_lowercase(), title_s.to_ascii_lowercase());
                if !seen_proc.insert(dedup_k) {
                    return None;
                }
                Some((
                    if title_s.is_empty() { proc_n.to_string() } else { title_s.to_string() },
                    proc_n.to_string(),
                    cls_s.to_string(),
                    icon_uri.to_string(),
                ))
            })
            .collect();

        // 动态提取 COMMON_APP_PRESETS 分类
        let mut preset_cats: Vec<&'static str> = vec!["all"];
        for p in COMMON_APP_PRESETS {
            if !preset_cats.contains(&p.category) {
                preset_cats.push(p.category);
            }
        }
        let filtered_presets: Vec<_> = COMMON_APP_PRESETS
            .iter()
            .filter(|p| preset_cat == "all" || p.category == preset_cat)
            .filter(|p| {
                if q_lower.is_empty() {
                    return true;
                }
                let lbl_loc = i18n::t_or_str("", p.label, app_preset_label_en(p.label));
                let cat_loc = i18n::t_or_str("", p.category, app_preset_category_en(p.category));
                p.label.to_ascii_lowercase().contains(&q_lower)
                    || lbl_loc.to_ascii_lowercase().contains(&q_lower)
                    || app_preset_label_en(p.label).to_ascii_lowercase().contains(&q_lower)
                    || p.process.to_ascii_lowercase().contains(&q_lower)
                    || p.category.to_ascii_lowercase().contains(&q_lower)
                    || cat_loc.to_ascii_lowercase().contains(&q_lower)
                    || app_preset_category_en(p.category).to_ascii_lowercase().contains(&q_lower)
            })
            .collect();

        let tag_for_pick = target_tag.clone();
        let tag_for_manual = target_tag.clone();
        let manual_for_btn = manual_inp.clone();

        v_flex()
            .w_full()
            .h_full()
            .p(px(20.0))
            .gap(px(14.0))
            // 顶部栏（双击空白/标题区放大或还原）
            .child(
                attach_modal_header_double_click(
                    h_dir()
                        .flex_shrink_0()
                        .pb(px(12.0))
                        .border_b_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .gap(px(10.0)),
                    "modal_expanded",
                    cx,
                )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(if title.is_empty() {
                                        i18n::t_or_str("", "选择目标应用程序", "Select Target Application")
                                    } else {
                                        title
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(640.0))
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .line_height(crate::typography::spx(18.0))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "支持直接从屏幕点击抓取任意窗口，或从运行中窗口与常见软件预设中快速选择",
                                        "Click any window on screen directly, or choose from running windows and common app presets",
                                    )),
                            ),
                    )
                    .child(
                        stop_modal_header_double_click(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .items_center(),
                        )
                        .child(self.render_modal_expand_button("wp-expand", "modal_expanded", cx))
                        .child({
                            let return_hk = target_tag.strip_prefix("hotkey_excl:").map(String::from);
                            icon_button("close-wp", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cancel_native_screen_window_pick(cx);
                                    if let Some(hk_name) = return_hk.clone() {
                                        this.modal_feedback.active_modal = Some(ActiveModal::HotkeyExclusion { hotkey_name: hk_name });
                                    } else {
                                        this.modal_feedback.active_modal = None;
                                    }
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            // 原生屏幕准星吸管抓窗主控条（指哪抓哪，彻底告别 3 秒倒计时）
            .child(
                h_dir()
                    .flex_shrink_0()
                    .p(px(13.0))
                    .rounded(px(R_CARD))
                    .bg(if is_screen_picking { pal.accent_soft } else { pal.surface_elevated })
                    .border_1()
                    .border_color(if is_screen_picking { pal.accent_border } else { pal.border_hairline })
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(if is_screen_picking { pal.accent } else { pal.accent_soft })
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("crosshair", 15.0).text_color(if is_screen_picking {
                                        pal.on_accent
                                    } else {
                                        pal.accent_text
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(if is_screen_picking {
                                                i18n::t_or("", "屏幕抓窗已就绪：请移至目标窗口并左键点击", "Picker Active: Hover target window and left-click")
                                            } else {
                                                i18n::t_or("", "从屏幕直接抓取窗口（指哪抓哪）", "Pick Window Directly from Screen")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .max_w(px(640.0))
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(18.0))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "自动暂隐设置窗并高亮鼠标下方的目标窗口外框，左键锁定，右键或 Esc 取消",
                                                "Temporarily hides Settings and highlights the hovered window frame. Left-click to select; right-click or Esc to cancel",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("wp-refresh-wins", i18n::t_or("", "刷新窗口", "Refresh"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        this.toast_text = Some((
                                            i18n::t_or_str("", "已刷新当前运行中的窗口列表", "Refreshed running windows list"),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                            )
                            .child(if is_screen_picking {
                                std_button("wp-cancel-screen-pick", i18n::t_or("", "取消抓取 (Esc)", "Cancel (Esc)"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_native_screen_window_pick(cx);
                                    }))
                            } else {
                                std_button("wp-start-screen-pick", i18n::t_or("", "从屏幕直接抓取", "Pick from Screen"), BTN_H_COMPACT)
                                    .primary()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_native_screen_window_pick(tag_for_pick.clone(), cx);
                                    }))
                            }),
                    ),
            )
            // 切页与过滤栏
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        segmented_track(pal)
                            .child(
                                segmented_item(
                                    "wp-tab-running",
                                    fmt_bilingual(
                                        "运行中窗口 ({{count}})",
                                        "Running Windows ({{count}})",
                                        &[("count", &running_windows.len().to_string())],
                                    ),
                                    active_tab == "running",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.insert("wp_tab".into(), "running".into());
                                    this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    cx.notify();
                                })),
                            )
                            .child(
                                segmented_item(
                                    "wp-tab-presets",
                                    fmt_bilingual(
                                        "常用软件预设 ({{count}})",
                                        "Common Apps ({{count}})",
                                        &[("count", &COMMON_APP_PRESETS.len().to_string())],
                                    ),
                                    active_tab == "presets",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.insert("wp_tab".into(), "presets".into());
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(div().flex_1().min_w(px(180.0)).child(t3k_input(&filter_inp, BTN_H_STANDARD).cleanable(true))),
            )
            // 主列表区（弹性填充剩余高度 + 内部独立滚动轴，全幅展开不留空洞且矮屏绝不裁切底栏）
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(180.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("wp-list-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .when(rtl, |d| d.pl(px(10.0)))
                            .when(!rtl, |d| d.pr(px(10.0)))
                            .child(if active_tab == "running" {
                                if running_windows.is_empty() {
                                    v_flex()
                                        .w_full()
                                        .py(px(36.0))
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(lucide_svg("app-window", 22.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_center()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "暂未扫描到匹配的运行中窗口，可点击上方「从屏幕直接抓取」或切换至「常用软件预设」",
                                                    "No matching running windows found. Try 'Pick from Screen' above or switch to 'Common Apps'",
                                                )),
                                        )
                                        .into_any_element()
                                } else {
                                    let rows_cnt = running_windows.len().div_ceil(2);
                                    v_flex()
                                        .gap(px(6.0))
                                        .children((0..rows_cnt).map(|ri| {
                                            let left = &running_windows[ri * 2];
                                            let right = running_windows.get(ri * 2 + 1);
                                            let mk_item = |idx_k: usize, (wtitle, wproc, wcls, wicon): &(String, String, String, String)| {
                                                let p_sel = wproc.clone();
                                                let t_sel = target_tag.clone();
                                                let meta_title = wtitle.clone();
                                                let meta_cls = wcls.clone();
                                                let meta_icon = wicon.clone();
                                                let icon_img = if !wicon.is_empty() {
                                                    decode_or_get_cached_app_icon(
                                                        &format!("win:{}:{}", wproc.to_ascii_lowercase(), wtitle),
                                                        wicon,
                                                    )
                                                    .or_else(|| get_cached_process_icon(wproc))
                                                } else {
                                                    get_cached_process_icon(wproc)
                                                };
                                                let tip = fmt_bilingual(
                                                    "窗口：{{title}}\n进程：{{proc}}\n类名：{{cls}}",
                                                    "Window: {{title}}\nProcess: {{proc}}\nClass: {{cls}}",
                                                    &[("title", wtitle), ("proc", wproc), ("cls", wcls)],
                                                );
                                                h_dir()
                                                    .id(SharedString::from(format!("wp-win-{idx_k}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(9.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.paper_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                                    .cursor_pointer()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !meta_icon.is_empty() {
                                                            cache_process_icon_uri(&p_sel, &meta_icon);
                                                        }
                                                        this.ui_values.insert(
                                                            format!("picked_app_meta:{t_sel}"),
                                                            json!({
                                                                "processName": p_sel,
                                                                "title": meta_title,
                                                                "windowClass": meta_cls,
                                                                "iconDataUrl": meta_icon,
                                                            }),
                                                        );
                                                        this.apply_window_picker_selection(&t_sel, &p_sel, cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(26.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.surface_elevated)
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(app_icon_badge(
                                                                icon_img,
                                                                app_icon_for_process(wproc),
                                                                16.0,
                                                                pal.text_secondary,
                                                            )),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_start_dir()
                                                            .overflow_hidden()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .text_start_dir()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .truncate()
                                                                    .child(wtitle.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .text_start_dir()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .text_color(pal.text_muted)
                                                                    .truncate()
                                                                    .child(ltr_isolate(wproc)),
                                                            ),
                                                    )
                                            };
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(mk_item(ri * 2, left))
                                                .when_some(right, |r, it| r.child(mk_item(ri * 2 + 1, it)))
                                                .when(right.is_none(), |r| r.child(div().flex_1()))
                                        }))
                                        .into_any_element()
                                }
                            } else {
                                v_flex()
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .children(preset_cats.into_iter().map(|cat| {
                                                let active = preset_cat == cat;
                                                let lbl = if cat == "all" {
                                                    i18n::t_or_str("", "全部分类", "All Categories")
                                                } else {
                                                    i18n::t_or_str("", cat, app_preset_category_en(cat))
                                                };
                                                let nc = cat.to_string();
                                                selectable_chip(
                                                    SharedString::from(format!("wp-pcat-{cat}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("wp_preset_cat".into(), nc.clone());
                                                    cx.notify();
                                                }))
                                            })),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(filtered_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                let proc_s = preset.process.to_string();
                                                let lbl_loc = i18n::t_or_str("", preset.label, app_preset_label_en(preset.label));
                                                let lbl_s = lbl_loc.clone();
                                                let t_sel = target_tag.clone();
                                                let tip = format!("{lbl_loc} ({})", preset.process);
                                                let preset_cached_icon = split_process_entries(preset.process)
                                                    .iter()
                                                    .find_map(|p| get_cached_process_icon(p));
                                                h_dir()
                                                    .id(SharedString::from(format!("wp-preset-{pi}")))
                                                    .px(px(10.0))
                                                    .py(px(7.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.paper_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                                    .cursor_pointer()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ui_values.insert(
                                                            format!("picked_app_meta:{t_sel}"),
                                                            json!({
                                                                "processName": proc_s,
                                                                "title": lbl_s,
                                                                "windowClass": "",
                                                            }),
                                                        );
                                                        this.apply_window_picker_selection(&t_sel, &proc_s, cx);
                                                    }))
                                                    .child(app_icon_badge(
                                                        preset_cached_icon,
                                                        app_icon_for_process(preset.process),
                                                        15.0,
                                                        pal.accent_text,
                                                    ))
                                                    .child(
                                                        v_flex()
                                                            .items_start_dir()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .child(lbl_loc),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .text_color(pal.text_muted)
                                                                    .child(ltr_isolate(preset.process)),
                                                            ),
                                                    )
                                            })),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            // 底部手动补录进程栏
            .child(
                h_dir()
                    .flex_shrink_0()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .gap(px(8.0))
                    .items_center()
                    .child(div().flex_1().min_w_0().child(t3k_input(&manual_inp, BTN_H_STANDARD).cleanable(true)))
                    .child(
                        std_button("wp-manual-add", i18n::t_or("", "确定使用", "Confirm"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let raw = manual_for_btn.read(cx).value().trim().to_string();
                                if raw.is_empty() {
                                    this.toast_text = Some((
                                        i18n::t_or_str("", "请先输入进程名或从上方列表点选", "Enter a process name or pick one from the list above"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                manual_for_btn.update(cx, |s, cx| s.set_value("", window, cx));
                                this.apply_window_picker_selection(&tag_for_manual, &raw, cx);
                            })),
                    ),
            )
    }

}
