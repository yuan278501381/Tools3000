// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_rules/target_tree.rs — 左侧作用目标导航树卡片
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    #[allow(unused_variables)]
    pub(super) fn render_gesture_target_sidebar(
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
        // ── 构建左侧「作用目标」导航树卡片（支持自定义真实软件图标原语） ──
        let nav_item_with_icon = |id: SharedString,
                                  icon_el: AnyElement,
                                  title: String,
                                  sub: Option<String>,
                                  badge: Option<String>,
                                  active: bool| {
            h_dir()
                .id(id)
                .w_full()
                .min_w_0()
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .items_center()
                .justify_between()
                .gap(px(7.0))
                .when(active, |el| {
                    el.bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                })
                .when(!active, |el| {
                    el.border_1()
                        .border_color(gpui_kit::hsla(0.0, 0.0, 0.0, 0.0))
                        .hover(move |s| s.bg(pal.wash))
                })
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .items_center()
                        .child(icon_el)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if active {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(title),
                                )
                                .when_some(sub, |col, s| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(s),
                                    )
                                }),
                        ),
                )
                .when_some(badge, |row, b| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(if active { pal.surface_bg } else { pal.control_track })
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if active { pal.accent_text } else { pal.text_muted })
                            .child(b),
                    )
                })
        };
        let nav_item = |id: SharedString,
                        icon: &'static str,
                        icon_color: gpui_kit::Hsla,
                        title: String,
                        sub: Option<String>,
                        badge: Option<String>,
                        active: bool| {
            let icon_el = lucide_svg(icon, 14.0)
                .flex_shrink_0()
                .text_color(if active { pal.accent_text } else { icon_color })
                .into_any_element();
            nav_item_with_icon(id, icon_el, title, sub, badge, active)
        };

        let proc_in_open_dnd = gst_scope_proc_inp.clone();
        let cls_in_open_dnd = gst_scope_cls_inp.clone();
        let title_in_open_dnd = gst_scope_title_inp.clone();
        let name_in_open_dnd = gst_scope_name_inp.clone();
        let proc_in_open_dnd2 = gst_scope_proc_inp.clone();
        let cls_in_open_dnd2 = gst_scope_cls_inp.clone();
        let title_in_open_dnd2 = gst_scope_title_inp.clone();
        let name_in_open_dnd2 = gst_scope_name_inp.clone();
        let proc_in_open_app = gst_scope_proc_inp.clone();
        let cls_in_open_app = gst_scope_cls_inp.clone();
        let title_in_open_app = gst_scope_title_inp.clone();
        let name_in_open_app = gst_scope_name_inp.clone();
        let proc_in_edit_rule = gst_scope_proc_inp.clone();
        let cls_in_edit_rule = gst_scope_cls_inp.clone();
        let title_in_edit_rule = gst_scope_title_inp.clone();
        let name_in_edit_rule = gst_scope_name_inp.clone();

        elevated_card(pal)
            .when(!is_narrow, |d| d.w(px(216.0)).flex_shrink_0())
            .when(is_narrow, |d| d.w_full())
            .p(px(10.0))
            .gap(px(10.0))
            // 分组 1：全局
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("全局手势")),
                    )
                    .child(
                        nav_item(
                            "gst-nav-global".into(),
                            "globe",
                            pal.text_secondary,
                            i18n::tr_zh_str("全局默认"),
                            None,
                            Some(global_cnt.to_string()),
                            selected_target == "global",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), "global".into());
                            this.gesture_active_profile_name = "default".into();
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(flat_divider(pal))
            // 分组 2：免打扰 / 禁用应用
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        h_dir()
                            .px(px(8.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("免打扰 / 禁用")),
                            )
                            .child(
                                icon_button("gst-tree-add-dnd", "plus", i18n::tr_zh_str("添加免打扰应用（禁用手势）"), 22.0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.gesture_add_scope_effect = 1;
                                        this.gesture_add_scope_open = true;
                                        this.ui_strings.remove("gst_edit_scope_rule_id");
                                        this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                        this.ui_flags.insert("gst_scope_use_regex".into(), false);
                                        proc_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        cls_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        title_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        name_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(disabled_rules.iter().map(|(orig_i, r)| {
                        let rid = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let win_title = r
                            .get("windowTitle")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let mmode = parse_scope_match_mode(r.get("matchMode"));
                        let rname = r
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(if !proc_n.is_empty() {
                                proc_n.as_str()
                            } else {
                                win_title.as_str()
                            })
                            .to_string();
                        let mut parts: Vec<String> = Vec::new();
                        if mmode == 2 {
                            parts.push("Regex".to_string());
                        }
                        if !proc_n.is_empty() {
                            parts.push(proc_n.clone());
                        }
                        if !win_title.is_empty() {
                            parts.push(fmt_bilingual(
                                "标题 {{t}}",
                                "Title {{t}}",
                                &[("t", win_title.as_str())],
                            ));
                        }
                        let sub_label = if parts.is_empty() {
                            None
                        } else {
                            Some(parts.join(" · "))
                        };
                        let tid = format!("rule:{rid}");
                        let active = selected_target == tid;
                        let tid_clk = tid.clone();
                        let rules_del = rules_all.clone();
                        let del_idx = *orig_i;

                        let dnd_icon_el = app_icon_badge(
                            get_cached_process_icon(&proc_n),
                            "shield",
                            16.0,
                            if active { pal.accent_text } else { pal.danger },
                        );
                        nav_item_with_icon(
                            SharedString::from(format!("gst-nav-dnd-{orig_i}")),
                            dnd_icon_el,
                            rname,
                            sub_label,
                            None,
                            active,
                        )
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    icon_button(
                                        SharedString::from(format!("gst-nav-dnd-del-{orig_i}")),
                                        "x",
                                        i18n::tr_zh_str("移除此免打扰规则"),
                                        20.0,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = rules_del.clone();
                                        if del_idx < next.len() {
                                            next.remove(del_idx);
                                        }
                                        this.ui_strings.insert("gst_selected_target".into(), "global".into());
                                        this.gesture_active_profile_name = "default".into();
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateScopeRules",
                                            json!({ "rules": next }),
                                            i18n::tr_zh_str("已移除该免打扰规则"),
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), tid_clk.clone());
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        }))
                    }))
                    .when(disabled_rules.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .id("gst-tree-empty-dnd-add")
                                .w_full()
                                .px(px(9.0))
                                .py(px(6.0))
                                .gap(px(6.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .items_center()
                                .border_1()
                                .border_color(pal.border_hairline)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.gesture_add_scope_effect = 1;
                                    this.gesture_add_scope_open = true;
                                    this.ui_strings.remove("gst_edit_scope_rule_id");
                                    this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                    this.ui_flags.insert("gst_scope_use_regex".into(), false);
                                    proc_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    cls_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    title_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    name_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    cx.notify();
                                }))
                                .child(lucide_svg("plus", 12.5).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("添加免打扰应用")),
                                ),
                        )
                    }),
            )
            .child(flat_divider(pal))
            // 分组 3：指定应用专属
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(8.0))
                            .gap(px(4.0))
                            .items_center()
                            .justify_between()
                            .child(
                                truncated_text_with_tooltip(
                                    "gst-tree-app-hdr",
                                    i18n::tr_zh_str("指定应用专属"),
                                    crate::typography::TYPE_CAPTION,
                                    FontWeight::SEMIBOLD,
                                    pal.text_muted,
                                ),
                            )
                            .child(
                                icon_button("gst-tree-add-app", "plus", i18n::tr_zh_str("添加应用专属手势配置"), 22.0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.gesture_add_scope_effect = 2;
                                        this.gesture_add_scope_open = true;
                                        this.ui_strings.remove("gst_edit_scope_rule_id");
                                        this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                        this.ui_flags.insert("gst_scope_use_regex".into(), false);
                                        proc_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        cls_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        title_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        name_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(has_browser_profile, |col| {
                        col.child(
                            nav_item(
                                "gst-nav-browser".into(),
                                "globe",
                                pal.text_secondary,
                                i18n::tr_zh_str("浏览器通用"),
                                Some("Chrome / Edge / Firefox".to_string()),
                                Some(browser_cnt.to_string()),
                                selected_target == "profile:browser",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings
                                    .insert("gst_selected_target".into(), "profile:browser".into());
                                this.gesture_active_profile_name = "browser".into();
                                if this.gesture_editor_open {
                                    this.close_gesture_editor(cx);
                                } else {
                                    cx.notify();
                                }
                            })),
                        )
                    })
                    .children(custom_app_rules.iter().map(|(orig_i, r)| {
                        let rid = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let win_title = r
                            .get("windowTitle")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let mmode = parse_scope_match_mode(r.get("matchMode"));
                        let prof_ref = r.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                        let rname = r
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(if !proc_n.is_empty() {
                                proc_n.as_str()
                            } else {
                                win_title.as_str()
                            })
                            .to_string();
                        let mut parts: Vec<String> = Vec::new();
                        if mmode == 2 {
                            parts.push("Regex".to_string());
                        }
                        if !proc_n.is_empty() {
                            parts.push(proc_n.clone());
                        }
                        if !win_title.is_empty() {
                            parts.push(fmt_bilingual(
                                "标题 {{t}}",
                                "Title {{t}}",
                                &[("t", win_title.as_str())],
                            ));
                        }
                        let sub_label = if parts.is_empty() {
                            None
                        } else {
                            Some(parts.join(" · "))
                        };
                        let cnt = profile_count_of(&self.gesture_profiles, &prof_ref).unwrap_or(0);
                        let tid = format!("rule:{rid}");
                        let active = selected_target == tid;
                        let tid_clk = tid.clone();
                        let prof_clk = prof_ref.clone();
                        let rules_del = rules_all.clone();
                        let del_idx = *orig_i;

                        let app_icon_el = app_icon_badge(
                            get_cached_process_icon(&proc_n),
                            gesture_target_icon(&proc_n),
                            16.0,
                            if active { pal.accent_text } else { pal.text_secondary },
                        );
                        nav_item_with_icon(
                            SharedString::from(format!("gst-nav-app-{orig_i}")),
                            app_icon_el,
                            rname,
                            sub_label,
                            Some(cnt.to_string()),
                            active,
                        )
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    icon_button(
                                        SharedString::from(format!("gst-nav-app-del-{orig_i}")),
                                        "x",
                                        i18n::tr_zh_str("移除此应用规则"),
                                        20.0,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = rules_del.clone();
                                        if del_idx < next.len() {
                                            next.remove(del_idx);
                                        }
                                        this.ui_strings.insert("gst_selected_target".into(), "global".into());
                                        this.gesture_active_profile_name = "default".into();
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateScopeRules",
                                            json!({ "rules": next }),
                                            i18n::tr_zh_str("已移除该应用规则"),
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), tid_clk.clone());
                            if !prof_clk.is_empty() {
                                this.gesture_active_profile_name = prof_clk.clone();
                            }
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        }))
                    })),
            )
            .child(flat_divider(pal))
            // 分组 4：特殊系统区域
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("特殊区域")),
                    )
                    .child(
                        nav_item(
                            "gst-nav-desktop".into(),
                            "monitor",
                            pal.text_secondary,
                            i18n::tr_zh_str("Windows 桌面"),
                            None,
                            desktop_cnt.map(|n| n.to_string()),
                            selected_target == "special:desktop",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings
                                .insert("gst_selected_target".into(), "special:desktop".into());
                            this.gesture_active_profile_name = "special_desktop".into();
                            if desktop_cnt.is_none() {
                                this.invoke_host_action_and_refresh(
                                    "gesture.updateProfile",
                                    json!({
                                        "name": "special_desktop",
                                        "mappings": [],
                                        "triggerStates": {},
                                    }),
                                    i18n::tr_zh_str("已初始化「Windows 桌面」专属手势配置"),
                                    "gesture",
                                    cx,
                                );
                            } else if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        nav_item(
                            "gst-nav-taskbar".into(),
                            "layout-grid",
                            pal.text_secondary,
                            i18n::tr_zh_str("Windows 任务栏"),
                            None,
                            taskbar_cnt.map(|n| n.to_string()),
                            selected_target == "special:taskbar",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings
                                .insert("gst_selected_target".into(), "special:taskbar".into());
                            this.gesture_active_profile_name = "special_taskbar".into();
                            if taskbar_cnt.is_none() {
                                this.invoke_host_action_and_refresh(
                                    "gesture.updateProfile",
                                    json!({
                                        "name": "special_taskbar",
                                        "mappings": [],
                                        "triggerStates": {},
                                    }),
                                    i18n::tr_zh_str("已初始化「Windows 任务栏」专属手势配置"),
                                    "gesture",
                                    cx,
                                );
                            } else if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    ),
            )
    }
}
