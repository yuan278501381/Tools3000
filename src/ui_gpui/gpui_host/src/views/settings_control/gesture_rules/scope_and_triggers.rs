// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_rules/scope_and_triggers.rs — 作用域表单、目标头栏、免打扰与触发药丸条
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    #[allow(unused_variables)]
    pub(super) fn render_gesture_add_scope_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        ctx: &GestureRulesCtx,
        cx: &mut Context<Self>,
    ) -> Div {
        let GestureRulesCtx {
            gst_search_inp,
            gst_code_inp,
            gst_scope_proc_inp,
            gst_scope_cls_inp,
            gst_scope_title_inp,
            gst_scope_name_inp,
            selected_target,
            selected_rule_pair,
            target_title,
            target_subtitle,
            target_icon,
            is_disabled_target,
            active_profile,
            active_profile_name,
            active_trigger_states,
            mappings,
            total_mappings,
            total_enabled_triggers,
            enabled_edge_triggers,
            edge_triggers_open,
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
            running_procs,
            rules_all,
            disabled_rules,
            custom_app_rules,
            has_browser_profile,
            global_cnt,
            browser_cnt,
            desktop_cnt,
            taskbar_cnt,
            cat_specs,
            rocker_globally_enabled,
            has_any_enabled_rocker,
        } = ctx.clone();
        let live_proc = gst_scope_proc_inp.read(cx).value().to_string();
        let live_cls = gst_scope_cls_inp.read(cx).value().to_string();
        let live_title = gst_scope_title_inp.read(cx).value().to_string();
        let editing_scope_id = self.ui_strings.get("gst_edit_scope_rule_id").cloned();
        let is_editing_scope = editing_scope_id.is_some();
        let use_regex_scope = *self.ui_flags.get("gst_scope_use_regex").unwrap_or(&false);
        let has_wildcard = !use_regex_scope
            && (live_proc.contains('*')
                || live_proc.contains('?')
                || live_cls.contains('*')
                || live_cls.contains('?')
                || live_title.contains('*')
                || live_title.contains('?'));
        let scope_adv_open =
            *self.ui_flags.get("gst_scope_adv_open").unwrap_or(&false) || !live_cls.trim().is_empty();
        let is_screen_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        let proc_in_save = gst_scope_proc_inp.clone();
        let cls_in_save = gst_scope_cls_inp.clone();
        let title_in_save = gst_scope_title_inp.clone();
        let name_in_save = gst_scope_name_inp.clone();
        let proc_in_pick = gst_scope_proc_inp.clone();
        let cls_in_pick = gst_scope_cls_inp.clone();
        let name_in_pick = gst_scope_name_inp.clone();
        let rules_for_add = rules_all.clone();
                    elevated_card(pal)
                        .p(px(15.0))
                        .border_color(pal.accent_border)
                        .gap(px(11.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(if is_editing_scope {
                                                    i18n::t_or_str(
                                                        "",
                                                        "编辑应用作用域匹配条件",
                                                        "Edit Application Scope Rule",
                                                    )
                                                } else if self.gesture_add_scope_effect == 1 {
                                                    i18n::tr_zh_str("添加免打扰应用（前台自动禁用手势）")
                                                } else {
                                                    i18n::tr_zh_str("添加指定应用专属手势配置")
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("直接从屏幕点选任意窗口，或从运行中软件与常见软件预设中一键选取")),
                                        ),
                                )
                                .child(
                                    icon_button("gst-close-add-scope", "x", i18n::tr_zh_str("收起"), 24.0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_native_screen_window_pick(cx);
                                            this.ui_strings.remove("gst_edit_scope_rule_id");
                                            this.gesture_add_scope_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        // 第 1 层：原生屏幕准星抓窗（黄金主入口） + 22 款软件预设 + 刷新
                        .child(
                            h_dir()
                                .p(px(10.0))
                                .rounded(px(9.0))
                                .bg(if is_screen_picking { pal.accent_soft } else { pal.surface_bg })
                                .border_1()
                                .border_color(if is_screen_picking {
                                    pal.accent_border
                                } else {
                                    pal.border_hairline
                                })
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(if is_screen_picking {
                                            std_button("gst-cancel-screen-pick", i18n::tr_zh_str("取消屏幕抓窗 (Esc)"), BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("x"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_native_screen_window_pick(cx);
                                                }))
                                        } else {
                                            std_button("gst-start-screen-pick", i18n::tr_zh_str("从屏幕直接抓取窗口"), BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("crosshair"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.start_native_screen_window_pick("gesture_scope", cx);
                                                }))
                                        })
                                        .child(
                                            std_button("gst-open-presets-pick", i18n::tr_zh_str("22 款常用软件预设"), BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("app-window"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_window_picker_modal(
                                                        "gesture_scope",
                                                        i18n::tr_zh_str("从常用软件预设选择目标应用"),
                                                        cx,
                                                    );
                                                    this.ui_strings.insert("wp_tab".into(), "presets".into());
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    std_button("gst-refresh-open-wins", i18n::tr_zh_str("刷新窗口"), BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        // 第 2 层：当前正在运行的软件（人类可读应用名 + 图标 + 淡色进程名，告别难懂裸 .exe 墙）
                        .when(!running_procs.is_empty(), |box_col| {
                            box_col.child(
                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("或点击当前正在运行的软件快速填入：")),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(running_procs.iter().take(10).enumerate().map(|(pi, (proc_n, wtitle))| {
                                                let pin = proc_in_pick.clone();
                                                let cin = cls_in_pick.clone();
                                                let nin = name_in_pick.clone();
                                                let p_val = proc_n.clone();
                                                let friendly = super::settings_modals::friendly_app_label_for_window(proc_n, wtitle);
                                                let t_val = friendly.clone();
                                                let selected = live_proc.trim().eq_ignore_ascii_case(proc_n);
                                                let tip = if wtitle.is_empty() {
                                                    format!("{friendly} ({proc_n})")
                                                } else {
                                                    i18n::tr_zh_fmt_str("{{wtitle}}\n进程：{{proc_n}}", &[("wtitle", &wtitle.to_string()), ("proc_n", &proc_n.to_string())])
                                                };
                                                h_dir()
                                                    .id(SharedString::from(format!("gst-sc-pick-{pi}")))
                                                    .px(px(9.0))
                                                    .py(px(5.0))
                                                    .gap(px(6.0))
                                                    .rounded(px(8.0))
                                                    .cursor_pointer()
                                                    .items_center()
                                                    .bg(if selected { pal.accent_soft } else { pal.surface_bg })
                                                    .border_1()
                                                    .border_color(if selected {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .hover(move |s| {
                                                        if selected {
                                                            s
                                                        } else {
                                                            s.bg(pal.wash).border_color(pal.accent_border)
                                                        }
                                                    })
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                        pin.update(cx, |s, cx| s.set_value(p_val.clone(), window, cx));
                                                        nin.update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                                        cin.update(cx, |s, cx| s.set_value("", window, cx));
                                                        cx.notify();
                                                    }))
                                                    .child(app_icon_badge(
                                                        get_cached_process_icon(proc_n),
                                                        gesture_target_icon(proc_n),
                                                        16.0,
                                                        if selected { pal.accent_text } else { pal.text_secondary },
                                                    ))
                                                    .child(
                                                        div()
                                                            .max_w(px(140.0))
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if selected { pal.accent_text } else { pal.text_primary })
                                                            .child(friendly),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(proc_n.clone()),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // 第 3 层：精简双输入行（进程名 + 显示名称） + 折叠高级（窗口类名 / 通配符）
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("目标进程名")),
                                        )
                                        .child(t3k_input(&gst_scope_proc_inp, BTN_H_STANDARD).cleanable(true)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("显示名称")),
                                        )
                                        .child(t3k_input(&gst_scope_name_inp, BTN_H_STANDARD).cleanable(true)),
                                ),
                        )
                        // 窗口标题匹配（支持通配符如 *YouTube* / *Figma* 或正则表达式）
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or_str(
                                            "",
                                            "窗口标题匹配（可选，如 *YouTube* / *Figma*，留空匹配该软件全部标题）",
                                            "Window Title Match (optional, e.g. *YouTube* / *Figma*, blank matches all titles)",
                                        )),
                                )
                                .child(t3k_input(&gst_scope_title_inp, BTN_H_STANDARD).cleanable(true)),
                        )
                        .when(scope_adv_open, |box_col| {
                            box_col.child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("高级：按窗口类名精准限定（支持 * / ? 通配符，留空匹配该软件所有窗口）")),
                                    )
                                    .child(t3k_input(&gst_scope_cls_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                        })
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    Switch::new("gst-scope-regex-sw")
                                        .checked(use_regex_scope)
                                        .on_change(cx.listener(|this, v, _, cx| {
                                            this.ui_flags.insert("gst_scope_use_regex".into(), *v);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or_str(
                                            "",
                                            "使用正则表达式匹配",
                                            "Use Regular Expression Matching",
                                        )),
                                )
                                .when(use_regex_scope, |r| {
                                    r.child(micro_tag(
                                        i18n::t_or_str("", "正则模式 (Regex)", "Regex Mode"),
                                        true,
                                        pal,
                                    ))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or_str(
                                                "",
                                                "示例：^(chrome|msedge)\\.exe$（忽略大小写）",
                                                "Example: ^(chrome|msedge)\\.exe$ (case-insensitive)",
                                            )),
                                    )
                                }),
                        )
                        .when(has_wildcard, |box_col| {
                            box_col.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(micro_tag(i18n::tr_zh_str("已识别通配符匹配"), true, pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("包含 * 或 ? 将自动启用通配符规则")),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            segmented_track(pal).children(
                                                [(1i64, i18n::tr_zh_str("禁用手势（免打扰）")), (2i64, i18n::tr_zh_str("应用专属手势"))]
                                                    .into_iter()
                                                    .map(|(eff, lbl)| {
                                                        segmented_item(
                                                            SharedString::from(format!("gst-sc-eff-{eff}")),
                                                            lbl,
                                                            self.gesture_add_scope_effect == eff,
                                                            24.0,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.gesture_add_scope_effect = eff;
                                                            cx.notify();
                                                        }))
                                                    }),
                                            ),
                                        )
                                        .child(
                                            std_button(
                                                "gst-scope-toggle-adv",
                                                if scope_adv_open { i18n::tr_zh_str("收起类名") } else { i18n::tr_zh_str("高级：窗口类名") },
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .icon(t3k_btn_icon(if scope_adv_open {
                                                "chevron-up"
                                            } else {
                                                "sliders-horizontal"
                                            }))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let cur = *this
                                                    .ui_flags
                                                    .get("gst_scope_adv_open")
                                                    .unwrap_or(&false);
                                                this.ui_flags.insert("gst_scope_adv_open".into(), !cur);
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    std_button("gst-sc-save", i18n::tr_zh_str("保存并切换"), BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw_proc = proc_in_save.read(cx).value().trim().to_string();
                                            let raw_cls = cls_in_save.read(cx).value().trim().to_string();
                                            let raw_title = title_in_save.read(cx).value().trim().to_string();
                                            let use_regex = *this
                                                .ui_flags
                                                .get("gst_scope_use_regex")
                                                .unwrap_or(&false);
                                            let proc_norm = if use_regex {
                                                raw_proc.clone()
                                            } else {
                                                normalize_exe_name(&raw_proc)
                                            };
                                            if proc_norm.is_empty() && raw_cls.is_empty() && raw_title.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "请至少填写目标进程名、窗口标题匹配或窗口类名之一",
                                                        "Please enter at least a process name, window title pattern, or window class",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let raw_name = name_in_save.read(cx).value().trim().to_string();
                                            let disp_name = if !raw_name.is_empty() {
                                                raw_name
                                            } else if !proc_norm.is_empty() && !raw_title.is_empty() {
                                                format!("{proc_norm} ({raw_title})")
                                            } else if !proc_norm.is_empty() {
                                                proc_norm.clone()
                                            } else if !raw_title.is_empty() {
                                                raw_title.clone()
                                            } else {
                                                raw_cls.clone()
                                            };
                                            let match_mode = resolve_scope_match_mode_with_title(
                                                use_regex,
                                                &proc_norm,
                                                &raw_cls,
                                                &raw_title,
                                            );
                                            let eff = if this.gesture_add_scope_effect == 2 { 2 } else { 1 };
                                            let seed_src = if !proc_norm.is_empty() && !raw_title.is_empty() {
                                                format!("{proc_norm}_{raw_title}")
                                            } else if !proc_norm.is_empty() {
                                                proc_norm.clone()
                                            } else if !raw_title.is_empty() {
                                                raw_title.clone()
                                            } else {
                                                raw_cls.clone()
                                            };
                                            let key_seed = sanitize_scope_rule_key_seed(&seed_src);

                                            let edit_id_opt = this.ui_strings.remove("gst_edit_scope_rule_id");
                                            let existing_prof_for_edit = edit_id_opt
                                                .as_deref()
                                                .and_then(|eid| {
                                                    rules_for_add.iter().find(|r| {
                                                        r.get("id").and_then(Value::as_str) == Some(eid)
                                                    })
                                                })
                                                .and_then(|r| r.get("profileName").and_then(Value::as_str))
                                                .filter(|s| !s.trim().is_empty())
                                                .map(String::from);

                                            let prof_name = if eff == 2 {
                                                if let Some(ep) = existing_prof_for_edit {
                                                    ep
                                                } else if !use_regex && raw_title.is_empty() && !proc_norm.is_empty() {
                                                    format!("app_{proc_norm}")
                                                } else {
                                                    format!("app_{key_seed}")
                                                }
                                            } else {
                                                String::new()
                                            };
                                            let init_profile_opt = if eff == 2 {
                                                build_app_initial_profile(
                                                    &this.gesture_profiles,
                                                    &prof_name,
                                                    &proc_norm,
                                                )
                                            } else {
                                                None
                                            };
                                            if let Some(ref ip) = init_profile_opt {
                                                this.gesture_profiles.push(ip.clone());
                                            }
                                            let mut next_rules = rules_for_add.clone();
                                            let new_id = edit_id_opt
                                                .clone()
                                                .unwrap_or_else(|| format!("scope_{}_{}", key_seed, next_rules.len() + 1));
                                            let new_rule = json!({
                                                "id": new_id,
                                                "name": disp_name,
                                                "enabled": true,
                                                "processName": proc_norm,
                                                "windowClass": raw_cls,
                                                "windowTitle": raw_title,
                                                "matchMode": match_mode,
                                                "effect": eff,
                                                "profileName": prof_name,
                                            });
                                            let target_rule_id = if let Some(ref eid) = edit_id_opt {
                                                if let Some(pos) = next_rules.iter().position(|r| {
                                                    r.get("id").and_then(Value::as_str) == Some(eid.as_str())
                                                }) {
                                                    next_rules[pos] = new_rule;
                                                    eid.clone()
                                                } else {
                                                    next_rules.push(new_rule);
                                                    new_id
                                                }
                                            } else if !proc_norm.is_empty() || !raw_title.is_empty() {
                                                if let Some(pos) = next_rules.iter().position(|r| {
                                                    r.get("processName").and_then(Value::as_str).unwrap_or("").eq_ignore_ascii_case(&proc_norm)
                                                        && r.get("windowClass").and_then(Value::as_str).unwrap_or("").eq_ignore_ascii_case(&raw_cls)
                                                        && r.get("windowTitle").and_then(Value::as_str).unwrap_or("").eq_ignore_ascii_case(&raw_title)
                                                }) {
                                                    let keep_id = next_rules[pos]
                                                        .get("id")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or(&new_id)
                                                        .to_string();
                                                    let mut merged = new_rule;
                                                    if let Some(obj) = merged.as_object_mut() {
                                                        obj.insert("id".into(), json!(keep_id));
                                                    }
                                                    next_rules[pos] = merged;
                                                    keep_id
                                                } else {
                                                    next_rules.push(new_rule);
                                                    new_id
                                                }
                                            } else {
                                                next_rules.push(new_rule);
                                                new_id
                                            };

                                            this.ui_strings.insert(
                                                "gst_selected_target".into(),
                                                format!("rule:{target_rule_id}"),
                                            );
                                            if eff == 2 {
                                                this.gesture_active_profile_name = prof_name.clone();
                                            }
                                            this.gesture_add_scope_open = false;
                                            this.ui_flags.insert("gst_scope_use_regex".into(), false);
                                            proc_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            cls_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            title_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            name_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "gesture.updateScopeRules",
                                                build_update_scope_rules_payload(next_rules, init_profile_opt),
                                                if edit_id_opt.is_some() {
                                                    fmt_bilingual(
                                                        "已更新「{{name}}」的作用域匹配规则",
                                                        "Updated scope rule for {{name}}",
                                                        &[("name", disp_name.as_str())],
                                                    )
                                                } else if eff == 2 {
                                                    i18n::tr_zh_fmt_str("已为 {{disp_name}} 创建专属手势配置", &[("disp_name", &disp_name.to_string())])
                                                } else {
                                                    i18n::tr_zh_fmt_str("已将 {{disp_name}} 加入手势免打扰", &[("disp_name", &disp_name.to_string())])
                                                },
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                        )
    }

    #[allow(unused_variables)]
    pub(super) fn render_gesture_target_header_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        ctx: &GestureRulesCtx,
        cx: &mut Context<Self>,
    ) -> Div {
        let GestureRulesCtx {
            gst_search_inp,
            gst_code_inp,
            gst_scope_proc_inp,
            gst_scope_cls_inp,
            gst_scope_title_inp,
            gst_scope_name_inp,
            selected_target,
            selected_rule_pair,
            target_title,
            target_subtitle,
            target_icon,
            is_disabled_target,
            active_profile,
            active_profile_name,
            active_trigger_states,
            mappings,
            total_mappings,
            total_enabled_triggers,
            enabled_edge_triggers,
            edge_triggers_open,
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
            running_procs,
            rules_all,
            disabled_rules,
            custom_app_rules,
            has_browser_profile,
            global_cnt,
            browser_cnt,
            desktop_cnt,
            taskbar_cnt,
            cat_specs,
            rocker_globally_enabled,
            has_any_enabled_rocker,
        } = ctx.clone();
                let proc_in_edit_rule = gst_scope_proc_inp.clone();
                let cls_in_edit_rule = gst_scope_cls_inp.clone();
                let title_in_edit_rule = gst_scope_title_inp.clone();
                let name_in_edit_rule = gst_scope_name_inp.clone();
                let rule_opt_for_header = selected_rule_pair.clone();
                let header_proc_name = rule_opt_for_header
                    .as_ref()
                    .and_then(|(_, rv)| rv.get("processName").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();
                let rules_for_strat = rules_all.clone();
                elevated_card(pal)
                    .px(px(16.0))
                    .py(px(13.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(34.0))
                                            .flex_shrink_0()
                                            .rounded(px(9.0))
                                            .bg(if is_disabled_target {
                                                pal.control_track
                                            } else {
                                                pal.accent_soft
                                            })
                                            .border_1()
                                            .border_color(if is_disabled_target {
                                                pal.border_hairline
                                            } else {
                                                pal.accent_border
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(app_icon_badge(
                                                if header_proc_name.is_empty() {
                                                    None
                                                } else {
                                                    get_cached_process_icon(&header_proc_name)
                                                },
                                                target_icon,
                                                18.0,
                                                if is_disabled_target {
                                                    pal.danger
                                                } else {
                                                    pal.accent_text
                                                },
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(target_title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .truncate()
                                                    .child(target_subtitle.clone()),
                                            ),
                                    ),
                            )
                            .child(if let Some((rule_idx, rule_val)) = rule_opt_for_header {
                                let cur_eff = rule_val.get("effect").and_then(Value::as_i64).unwrap_or(1);
                                let cur_mmode = parse_scope_match_mode(rule_val.get("matchMode"));
                                let is_regex_rule = cur_mmode == 2;
                                let rid_edit = rule_val.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                let rname_edit = rule_val.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                                let proc_s = rule_val.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                                let cls_s = rule_val.get("windowClass").and_then(Value::as_str).unwrap_or("").to_string();
                                let title_s = rule_val.get("windowTitle").and_then(Value::as_str).unwrap_or("").to_string();
                                let prof_s = rule_val.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                                let rules_a = rules_for_strat.clone();
                                let rules_b = rules_for_strat.clone();
                                let rules_rx = rules_for_strat.clone();
                                let proc_a = proc_s.clone();
                                let prof_a = prof_s.clone();
                                let proc_e = proc_s.clone();
                                let cls_e = cls_s.clone();
                                let title_e = title_s.clone();
                                let prof_export_app = active_profile_name.clone();

                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        icon_button(
                                            "gst-tgt-edit-scope",
                                            "pencil",
                                            i18n::t_or_str(
                                                "",
                                                "编辑此应用作用域匹配条件（进程 / 窗口标题 / 类名）",
                                                "Edit scope match criteria (process / window title / class)",
                                            ),
                                            26.0,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.gesture_add_scope_effect = if cur_eff == 1 { 1 } else { 2 };
                                            this.gesture_add_scope_open = true;
                                            this.ui_strings.insert("gst_edit_scope_rule_id".into(), rid_edit.clone());
                                            this.ui_flags.insert("gst_scope_use_regex".into(), is_regex_rule);
                                            this.ui_flags.insert("gst_scope_adv_open".into(), !cls_e.trim().is_empty());
                                            proc_in_edit_rule.update(cx, |s, cx| s.set_value(proc_e.clone(), window, cx));
                                            cls_in_edit_rule.update(cx, |s, cx| s.set_value(cls_e.clone(), window, cx));
                                            title_in_edit_rule.update(cx, |s, cx| s.set_value(title_e.clone(), window, cx));
                                            name_in_edit_rule.update(cx, |s, cx| s.set_value(rname_edit.clone(), window, cx));
                                            cx.notify();
                                        })),
                                    )
                                    .when(cur_eff != 1, |r| {
                                        r.child(
                                            icon_button(
                                                "gst-tgt-export-app",
                                                "upload",
                                                i18n::t_or_str(
                                                    "",
                                                    "导出当前软件手势 (.t3kgesture.json)",
                                                    "Export current app gestures (.t3kgesture.json)",
                                                ),
                                                26.0,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_gesture_export_profile(prof_export_app.clone(), cx);
                                            })),
                                        )
                                    })
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(if is_regex_rule { pal.accent_soft } else { pal.surface_bg })
                                            .border_1()
                                            .border_color(if is_regex_rule { pal.accent_border } else { pal.border_hairline })
                                            .child(
                                                Switch::new("gst-tgt-regex-sw")
                                                    .checked(is_regex_rule)
                                                    .on_change(cx.listener(move |this, checked, _, cx| {
                                                        let next_mode = resolve_scope_match_mode_with_title(
                                                            *checked,
                                                            &proc_s,
                                                            &cls_s,
                                                            &title_s,
                                                        );
                                                        let mut next = rules_rx.clone();
                                                        if let Some(obj) = next.get_mut(rule_idx).and_then(Value::as_object_mut) {
                                                            obj.insert("matchMode".into(), json!(next_mode));
                                                        }
                                                        this.invoke_host_action_and_refresh(
                                                            "gesture.updateScopeRules",
                                                            json!({ "rules": next }),
                                                            if *checked {
                                                                i18n::t_or_str("", "已为该规则启用正则表达式匹配", "Enabled regex matching for this rule")
                                                            } else {
                                                                i18n::t_or_str("", "已关闭正则表达式匹配（自动按通配符/精确匹配）", "Disabled regex matching (auto wildcard/exact)")
                                                            },
                                                            "gesture",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_regex_rule { pal.accent_text } else { pal.text_secondary })
                                                    .child(i18n::t_or_str("", "正则匹配", "Regex")),
                                            ),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item("gst-tgt-custom", i18n::tr_zh_str("自定义手势"), cur_eff != 1, 24.0, pal)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if cur_eff != 1 {
                                                            return;
                                                        }
                                                        let next_prof = if !prof_a.is_empty() {
                                                            prof_a.clone()
                                                        } else {
                                                            format!("app_{}", sanitize_scope_rule_key_seed(&proc_a))
                                                        };
                                                        let init_profile_opt = build_app_initial_profile(
                                                            &this.gesture_profiles,
                                                            &next_prof,
                                                            &proc_a,
                                                        );
                                                        if let Some(ref ip) = init_profile_opt {
                                                            this.gesture_profiles.push(ip.clone());
                                                        }
                                                        let mut next = rules_a.clone();
                                                        if let Some(obj) = next.get_mut(rule_idx).and_then(Value::as_object_mut) {
                                                            obj.insert("effect".into(), json!(2));
                                                            obj.insert("profileName".into(), json!(next_prof));
                                                        }
                                                        this.gesture_active_profile_name = next_prof;
                                                        this.invoke_host_action_and_refresh(
                                                            "gesture.updateScopeRules",
                                                            build_update_scope_rules_payload(next, init_profile_opt),
                                                            i18n::tr_zh_str("已切换为应用专属手势模式"),
                                                            "gesture",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                segmented_item("gst-tgt-dnd", i18n::tr_zh_str("禁用免打扰"), cur_eff == 1, 24.0, pal)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if cur_eff == 1 {
                                                            return;
                                                        }
                                                        let mut next = rules_b.clone();
                                                        if let Some(obj) = next.get_mut(rule_idx).and_then(Value::as_object_mut) {
                                                            obj.insert("effect".into(), json!(1));
                                                        }
                                                        this.invoke_host_action_and_refresh(
                                                            "gesture.updateScopeRules",
                                                            json!({ "rules": next }),
                                                            i18n::tr_zh_str("已将该应用设为手势免打扰"),
                                                            "gesture",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                let prof_export_hdr = active_profile_name.clone();
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        icon_button(
                                            "gst-hdr-export-prof",
                                            "upload",
                                            i18n::t_or_str(
                                                "",
                                                "导出当前配置手势 (.t3kgesture.json)",
                                                "Export current profile gestures (.t3kgesture.json)",
                                            ),
                                            BTN_H_COMPACT,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_gesture_export_profile(prof_export_hdr.clone(), cx);
                                        })),
                                    )
                                    .child(
                                        std_button("gst-toggle-editor", i18n::tr_zh_str("录制新手势"), BTN_H_COMPACT)
                                            .primary()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_new_gesture_editor(window, cx);
                                            })),
                                    )
                                    .into_any_element()
                            }),
                    )
    }

    #[allow(unused_variables)]
    pub(super) fn render_gesture_disabled_target_card(
        &self,
        pal: GpuiPalette,
        ctx: &GestureRulesCtx,
        cx: &mut Context<Self>,
    ) -> Div {
        let GestureRulesCtx {
            gst_search_inp,
            gst_code_inp,
            gst_scope_proc_inp,
            gst_scope_cls_inp,
            gst_scope_title_inp,
            gst_scope_name_inp,
            selected_target,
            selected_rule_pair,
            target_title,
            target_subtitle,
            target_icon,
            is_disabled_target,
            active_profile,
            active_profile_name,
            active_trigger_states,
            mappings,
            total_mappings,
            total_enabled_triggers,
            enabled_edge_triggers,
            edge_triggers_open,
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
            running_procs,
            rules_all,
            disabled_rules,
            custom_app_rules,
            has_browser_profile,
            global_cnt,
            browser_cnt,
            desktop_cnt,
            taskbar_cnt,
            cat_specs,
            rocker_globally_enabled,
            has_any_enabled_rocker,
        } = ctx.clone();
                let rule_opt_restore = selected_rule_pair.clone();
                let rules_restore = rules_all.clone();
                    elevated_card(pal)
                        .p(px(28.0))
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .size(px(44.0))
                                .rounded(px(12.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg("shield", 22.0).text_color(pal.danger)),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt_str("「{{target_title}}」已开启手势免打扰", &[("target_title", &target_title.to_string())])),
                        )
                        .child(
                            div()
                                .max_w(px(440.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .text_center()
                                .child(i18n::tr_zh_str("当该应用处于前台时，鼠标右键、中键、侧键与滚轮操作将 100% 原生放行，绝不拦截或触发手势。")),
                        )
                        .when_some(rule_opt_restore, |card, (ridx, rval)| {
                            let proc_s = rval.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                            let prof_s = rval.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                            card.child(
                                div().pt(px(4.0)).child(
                                    std_button("gst-restore-custom", i18n::tr_zh_str("切换为自定义手势"), BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("sliders-horizontal"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let next_prof = if !prof_s.is_empty() {
                                                prof_s.clone()
                                            } else {
                                                format!("app_{}", normalize_exe_name(&proc_s))
                                            };
                                            let init_profile_opt = build_app_initial_profile(
                                                &this.gesture_profiles,
                                                &next_prof,
                                                &proc_s,
                                            );
                                            if let Some(ref ip) = init_profile_opt {
                                                this.gesture_profiles.push(ip.clone());
                                            }
                                            let mut next = rules_restore.clone();
                                            if let Some(obj) = next.get_mut(ridx).and_then(Value::as_object_mut) {
                                                obj.insert("effect".into(), json!(2));
                                                obj.insert("profileName".into(), json!(next_prof));
                                            }
                                            this.gesture_active_profile_name = next_prof;
                                            this.invoke_host_action_and_refresh(
                                                "gesture.updateScopeRules",
                                                build_update_scope_rules_payload(next, init_profile_opt),
                                                i18n::tr_zh_str("已切换为应用专属手势模式"),
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                            )
                        })
    }

    #[allow(unused_variables)]
    pub(super) fn render_gesture_trigger_strip_card(
        &self,
        pal: GpuiPalette,
        ctx: &GestureRulesCtx,
        cx: &mut Context<Self>,
    ) -> Div {
        let GestureRulesCtx {
            gst_search_inp,
            gst_code_inp,
            gst_scope_proc_inp,
            gst_scope_cls_inp,
            gst_scope_title_inp,
            gst_scope_name_inp,
            selected_target,
            selected_rule_pair,
            target_title,
            target_subtitle,
            target_icon,
            is_disabled_target,
            active_profile,
            active_profile_name,
            active_trigger_states,
            mappings,
            total_mappings,
            total_enabled_triggers,
            enabled_edge_triggers,
            edge_triggers_open,
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
            running_procs,
            rules_all,
            disabled_rules,
            custom_app_rules,
            has_browser_profile,
            global_cnt,
            browser_cnt,
            desktop_cnt,
            taskbar_cnt,
            cat_specs,
            rocker_globally_enabled,
            has_any_enabled_rocker,
        } = ctx.clone();
                let prof_batch = active_profile_name.clone();
                elevated_card(pal)
                    .px(px(15.0))
                    .py(px(12.0))
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("允许的触发方式")),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str("已开 {{total_enabled_triggers}} / 17", &[("total_enabled_triggers", &format!("{}", total_enabled_triggers))]),
                                        total_enabled_triggers > 0,
                                        pal,
                                    ))
                                    .when(!edge_triggers_open && enabled_edge_triggers > 0, |r| {
                                        r.child(micro_tag(
                                            i18n::tr_zh_fmt_str("含 {{enabled_edge_triggers}} 项屏幕边缘", &[("enabled_edge_triggers", &format!("{}", enabled_edge_triggers))]),
                                            false,
                                            pal,
                                        ))
                                    }),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        std_button(
                                            "gst-toggle-edge-trigs",
                                            if edge_triggers_open {
                                                i18n::tr_zh_str("收起屏幕边缘 (12)")
                                            } else {
                                                i18n::tr_zh_str("屏幕边缘触发 (12)")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon(if edge_triggers_open {
                                            "chevron-up"
                                        } else {
                                            "chevron-down"
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let next = !*this
                                                .ui_flags
                                                .get("gst_edge_triggers_open")
                                                .unwrap_or(&false);
                                            this.ui_flags.insert("gst_edge_triggers_open".into(), next);
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        icon_button(
                                            "gst-trig-reset",
                                            "rotate-ccw",
                                            i18n::tr_zh_str("将当前目标的全部触发方式恢复默认"),
                                            BTN_H_COMPACT,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.setTriggerBatch",
                                                json!({ "profile": prof_batch, "state": "default" }),
                                                i18n::tr_zh_str("已将当前目标的触发方式恢复默认"),
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 鼠标按键 5 枚主药丸（1 行直达，点一下即启/停）
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(GESTURE_MOUSE_TRIGGER_PILLS.iter().enumerate().map(|(pi, (tid, lbl))| {
                                let (on, _) = resolve_trigger_effective_enabled(
                                    active_profile.as_ref(),
                                    tid,
                                    &mappings,
                                );
                                let trig_id = *tid;
                                let trig_lbl_disp = i18n::tr_zh_str(lbl);
                                let trig_lbl = trig_lbl_disp.clone();
                                let prof_t = active_profile_name.clone();
                                h_dir()
                                    .id(SharedString::from(format!("gst-mpill-{pi}")))
                                    .px(px(10.0))
                                    .h(px(28.0))
                                    .rounded(px(99.0))
                                    .cursor_pointer()
                                    .gap(px(5.0))
                                    .items_center()
                                    .border_1()
                                    .when(on, |el| {
                                        el.bg(pal.accent_soft)
                                            .border_color(pal.accent_border)
                                    })
                                    .when(!on, |el| {
                                        el.bg(pal.surface_elevated)
                                            .border_color(pal.border_hairline)
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next_state = if on { "disabled" } else { "enabled" };
                                        if let Some(prof) = this.gesture_profiles.iter_mut().find(|p| {
                                            p.get("name").and_then(Value::as_str) == Some(prof_t.as_str())
                                        }) {
                                            write_dotted_value(
                                                prof,
                                                &format!("triggerStates.{trig_id}"),
                                                json!(next_state),
                                            );
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "gesture.setTriggerState",
                                            json!({
                                                "profile": prof_t,
                                                "trigger": trig_id,
                                                "state": next_state,
                                            }),
                                            if on {
                                                i18n::tr_zh_fmt_str("已关闭「{{trig_lbl}}」触发", &[("trig_lbl", &trig_lbl.to_string())])
                                            } else {
                                                i18n::tr_zh_fmt_str("已开启「{{trig_lbl}}」触发", &[("trig_lbl", &trig_lbl.to_string())])
                                            },
                                            "gesture",
                                            cx,
                                        );
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(if on { "check" } else { "mouse" }, 12.5)
                                            .text_color(if on { pal.accent_text } else { pal.text_muted }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if on { pal.accent_text } else { pal.text_secondary })
                                            .child(trig_lbl_disp),
                                    )
                            })),
                    )
                    // 展开后的 3×4 屏幕边缘紧凑网格
                    .when(edge_triggers_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex().gap(px(7.0)).children(
                                GESTURE_EDGE_TRIGGER_GROUPS.iter().enumerate().map(|(gi, (gname, items))| {
                                    let gname_i = i18n::tr_zh_str(gname);
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .min_w(px(68.0))
                                                .flex_shrink_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(gname_i.clone()),
                                        )
                                        .children(items.iter().enumerate().map(|(ei, (tid, lbl))| {
                                            let (on, _) = resolve_trigger_effective_enabled(
                                                active_profile.as_ref(),
                                                tid,
                                                &mappings,
                                            );
                                            let trig_id = *tid;
                                            let lbl_i = i18n::tr_zh_str(lbl);
                                            let trig_lbl = format!("{gname_i}·{lbl_i}");
                                            let prof_t = active_profile_name.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("gst-epill-{gi}-{ei}")))
                                                .px(px(9.0))
                                                .h(px(26.0))
                                                .rounded(px(99.0))
                                                .cursor_pointer()
                                                .gap(px(4.5))
                                                .items_center()
                                                .border_1()
                                                .when(on, |el| {
                                                    el.bg(pal.accent_soft)
                                                        .border_color(pal.accent_border)
                                                })
                                                .when(!on, |el| {
                                                    el.bg(pal.surface_elevated)
                                                        .border_color(pal.border_hairline)
                                                        .hover(move |s| s.bg(pal.wash))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next_state = if on { "disabled" } else { "enabled" };
                                                    if let Some(prof) = this.gesture_profiles.iter_mut().find(|p| {
                                                        p.get("name").and_then(Value::as_str) == Some(prof_t.as_str())
                                                    }) {
                                                        write_dotted_value(
                                                            prof,
                                                            &format!("triggerStates.{trig_id}"),
                                                            json!(next_state),
                                                        );
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.setTriggerState",
                                                        json!({
                                                            "profile": prof_t,
                                                            "trigger": trig_id,
                                                            "state": next_state,
                                                        }),
                                                        if on {
                                                            i18n::tr_zh_fmt_str("已关闭「{{trig_lbl}}」", &[("trig_lbl", &trig_lbl.to_string())])
                                                        } else {
                                                            i18n::tr_zh_fmt_str("已开启「{{trig_lbl}}」", &[("trig_lbl", &trig_lbl.to_string())])
                                                        },
                                                        "gesture",
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }))
                                                .when(on, |r| {
                                                    r.child(lucide_svg("check", 11.5).text_color(pal.accent_text))
                                                })
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if on { pal.accent_text } else { pal.text_secondary })
                                                        .child(lbl_i),
                                                )
                                        }))
                                }),
                            ),
                        )
                    })
    }
}
