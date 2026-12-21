// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keyboard_remapper.rs — 键盘映射、冲突保护与 CapsLock 超键层工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 规范化键盘映射「启动程序」的窗口激活策略（缺失或非法值默认 `activate_or_run`）
pub(super) fn normalize_prog_run_mode(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some("toggle_or_run") => "toggle_or_run",
        Some("always_new") => "always_new",
        _ => "activate_or_run",
    }
}

/// 键盘映射目标类型中文徽章文案
pub(super) fn remap_target_type_label(t: &str) -> String {
    match t {
        "key" => i18n::tr_zh_str("单键"),
        "combo" => i18n::tr_zh_str("组合键"),
        "builtin" | "command" => i18n::tr_zh_str("内置命令"),
        "program" => i18n::tr_zh_str("启动程序"),
        "text" => i18n::tr_zh_str("输入文本"),
        "disabled" => i18n::tr_zh_str("屏蔽按键"),
        _ => i18n::tr_zh_str("单键"),
    }
}

/// 键盘映射目标值可读展示文本（支持 #39/#40 反查布局与工作区名）
pub(super) fn format_remap_target_summary(
    rule: &Value,
    domains: &std::collections::HashMap<String, Value>,
) -> String {
    let ttype = rule
        .get("targetType")
        .and_then(Value::as_str)
        .unwrap_or("key");
    let tval = rule
        .get("targetValue")
        .map(|v| {
            v.as_str()
                .map(String::from)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    match ttype {
        "disabled" => i18n::tr_zh_str("已屏蔽（吞没按键）"),
        "builtin" | "command" => {
            if let Ok(idx) = tval.trim().parse::<i64>() {
                let lbl = builtin_command_label(idx);
                let param = rule
                    .get("commandParam")
                    .or_else(|| rule.get("builtinParam"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let resolved = resolve_builtin_param_display(domains, idx, param);
                if resolved.is_empty() {
                    lbl.to_string()
                } else {
                    format!("{lbl} ({resolved})")
                }
            } else {
                tval
            }
        }
        "program" => {
            let p = rule
                .pointer("/program/path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(tval.as_str());
            let args = rule
                .pointer("/program/args")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if args.is_empty() {
                p.to_string()
            } else {
                format!("{p} {args}")
            }
        }
        "text" => {
            let short: String = tval.chars().take(42).collect();
            format!("\"{short}\"")
        }
        _ => tval,
    }
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 键盘映射工作台 (keyboard_remapper)
    //    - 修复无 id 历史规则编辑产生重复的 P0 Bug（id 优先 + idx 精准原地替换）
    //    - 5 项校验与冲突保护：系统保护键拦截 / shortcut 必须含修饰键 / 同域重复触发键拦截 /
    //      CapsLock 单键与超键层冲突告警+一键关闭 / Esc 绑定窗口管理安全提示
    //    - 源触发键、目标单键/组合键、透传白名单全量接入内联录键器
    //    - Builtin 接入完整 51 命令 + 5 分类搜索 + #39/#40 布局/工作区联动
    //    - 分应用与排除应用直开 WindowPicker；CapsLock 页签就近展示超键层摘要快捷控制
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_keyboard_remapper_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let is_filters_tab = self.active_sub_tab == "filters";
        let rm_dom = self.domains.get("keyboard_remapper");
        let breaker_tripped = rm_dom
            .and_then(|v| v.get("circuitBreakerTripped"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let build_breaker_card = |cx: &mut Context<Self>| {
            elevated_card(pal).p(px(14.0)).child(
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
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("circle-alert", 16.0).flex_shrink_0().text_color(pal.danger))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.danger)
                                    .child(i18n::tr_zh_str("键盘映射安全熔断器已触发（连续钩子异常），引擎已自动保护性暂停")),
                            ),
                    )
                    .child(
                        std_button("rm-breaker-recover", i18n::tr_zh_str("重置并恢复引擎"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "keyboardRemapper.updateSettings",
                                    json!({ "enabled": true }),
                                    i18n::tr_zh_str("已重置安全熔断器并恢复键盘映射引擎"),
                                    "keyboard_remapper",
                                    cx,
                                );
                            })),
                    ),
            )
        };

        // ── TAB 2: filters（透传与排除）────────────────────────────────────────
        if is_filters_tab {
            let passthrough_shortcuts: Vec<String> = rm_dom
                .and_then(|v| v.get("passthroughShortcuts"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            let excluded_apps: Vec<String> = rm_dom
                .and_then(|v| v.get("excludedApps"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            let rm_pt_inp = self.get_or_create_input(
                "rm-passthrough-input",
                &i18n::tr_zh_str("全局透传快捷键（如 F1 / Ctrl+Alt+A / PrintScreen）"),
                window,
                cx,
            );
            let rec_pt = self.inline_hotkey_target.as_deref() == Some("rm-pt");
            let running_procs = unique_running_processes(&self.open_windows);

            let pt_len = passthrough_shortcuts.len();
            let pt_add = passthrough_shortcuts.clone();
            let pt_quick = passthrough_shortcuts.clone();
            let pt_all = passthrough_shortcuts.clone();
            let pt_in_save = rm_pt_inp.clone();
            let quick_pts: &[&'static str] = &["F1", "Ctrl+Alt+A", "Alt+Q", "PrintScreen"];
            let remaining_quick_pts: Vec<&'static str> = quick_pts
                .iter()
                .copied()
                .filter(|combo| !pt_quick.iter().any(|x| x.eq_ignore_ascii_case(combo)))
                .collect();

            let excl_len = excluded_apps.len();
            let has_excl = excl_len > 0;
            let excl_add = excluded_apps.clone();
            let excl_quick = excluded_apps.clone();
            let all_excl = excluded_apps.clone();

            return v_flex()
                .w_full()
                .min_w_0()
                .gap(px(14.0))
                .when(breaker_tripped, |col| col.child(build_breaker_card(cx)))
                // 卡片 1：全局透传快捷键白名单（实体键帽紧凑标签流 + 未添加快捷预设 + 一体化添加栏）
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(11.0))
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .items_start_dir()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_fmt_str(
                                            "全局透传快捷键白名单 ({{pt_len}})",
                                            &[("pt_len", &format!("{}", pt_len))],
                                        )),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str(
                                            "白名单中的组合键将原样直通给系统或其他工具（如截图 F1 / QQ 截图 Ctrl+Alt+A），不被映射拦截",
                                        )),
                                ),
                        )
                        .when(pt_len > 0, |col| {
                            col.child(flat_divider(pal)).child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(passthrough_shortcuts.into_iter().enumerate().map(|(i, combo)| {
                                        let c_rm = combo.clone();
                                        let list_now = pt_all.clone();
                                        let rm_tip = SharedString::from(i18n::tr_zh_str("移除透传快捷键"));
                                        h_dir()
                                            .h(px(30.0))
                                            .pl(px(7.0))
                                            .pr(px(5.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .child(kbd_combo(&combo, pal))
                                            .child(
                                                entity_chip_remove_btn(
                                                    SharedString::from(format!("rm-pt-del-{i}")),
                                                    pal,
                                                )
                                                .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = list_now.clone();
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "passthroughShortcuts": next }),
                                                        i18n::tr_zh_str("已移除该透传快捷键"),
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                            )
                                    })),
                            )
                        })
                        .when(!remaining_quick_pts.is_empty(), |col| {
                            col.child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "常用快捷加入：", "Quick add:")),
                                    )
                                    .children(remaining_quick_pts.into_iter().enumerate().map(|(qi, combo)| {
                                        let c_str = combo;
                                        let list_q = pt_quick.clone();
                                        selectable_chip(
                                            SharedString::from(format!("rm-pt-q-{qi}")),
                                            format!("+ {combo}"),
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_q.clone();
                                            if !next.iter().any(|x| x.eq_ignore_ascii_case(c_str)) {
                                                next.push(c_str.to_string());
                                            }
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "passthroughShortcuts": next }),
                                                i18n::tr_zh_fmt_str(
                                                    "已将 {{c_str}} 加入透传白名单",
                                                    &[("c_str", &format!("{}", c_str))],
                                                ),
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        }))
                                    })),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                .gap(px(8.0))
                                .child(div().flex_1().min_w_0().child(Input::new(&rm_pt_inp).cleanable(true)))
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .child(
                                                    std_button(
                                                        "rm-rec-pt",
                                                        if rec_pt {
                                                            i18n::tr_zh_str("请按键... (Esc取消)")
                                                        } else {
                                                            i18n::tr_zh_str("录制快捷键")
                                                        },
                                                        BTN_H_STANDARD,
                                                    )
                                                    .flex_shrink_0()
                                                    .when(rec_pt, |b| b.primary())
                                                    .when(!rec_pt, |b| b.outline())
                                                    .icon(t3k_btn_icon("keyboard"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.inline_hotkey_target.as_deref() == Some("rm-pt") {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_inline_hotkey_recording("rm-pt", true, cx);
                                                        }
                                                    })),
                                                ),
                                        )
                                        .child(
                                            std_button("rm-add-pt", i18n::tr_zh_str("添加透传"), BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("plus"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let combo = pt_in_save.read(cx).value().trim().to_string();
                                                    if combo.is_empty() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请录制或输入要加入透传白名单的快捷键"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let mut next = pt_add.clone();
                                                    if !next.iter().any(|x| x.eq_ignore_ascii_case(&combo)) {
                                                        next.push(combo);
                                                    }
                                                    pt_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "passthroughShortcuts": next }),
                                                        i18n::tr_zh_str("已更新全局透传快捷键白名单"),
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        ),
                )
                // 卡片 2：键盘映射排除应用名单（紧凑实体标签流 + 屏幕抓取 + 运行中进程快捷加入 + 手动输入栏）
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(11.0))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_fmt_str(
                                                    "键盘映射排除应用名单 ({{excl_len}})",
                                                    &[("excl_len", &format!("{}", excl_len))],
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "当以下应用处于前台时自动暂停键盘映射，避免干扰游戏、远程桌面或虚拟机按键",
                                                    "Pause keyboard remapping automatically while these apps are focused",
                                                )),
                                        ),
                                )
                                .child(
                                    std_button(
                                        "rm-excl-winpicker",
                                        i18n::tr_zh_str("从屏幕抓取 / 选择应用"),
                                        BTN_H_COMPACT,
                                    )
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "rm_excl",
                                            i18n::tr_zh_str("选择键盘映射排除应用"),
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .when(has_excl, |col| {
                            col.child(flat_divider(pal)).child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                        let app_rm = app.clone();
                                        let list_now = all_excl.clone();
                                        let rm_tip = SharedString::from(i18n::tr_zh_str("移除排除应用"));
                                        let rm_btn = entity_chip_remove_btn(
                                            SharedString::from(format!("rm-excl-del-{i}")),
                                            pal,
                                        )
                                        .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_now.clone();
                                            next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "excludedApps": next }),
                                                i18n::tr_zh_str("已移除排除应用"),
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        }));
                                        let icon_el = app_icon_badge(
                                            get_cached_process_icon(&app),
                                            "shield",
                                            16.0,
                                            pal.text_muted,
                                        );
                                        removable_entity_chip_custom_icon(
                                            icon_el, app, true, 220.0, pal, rm_btn,
                                        )
                                    })),
                            )
                        })
                        .when(!running_procs.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("点击下方运行中进程一键加入排除名单：")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(running_procs.iter().enumerate().map(|(wi, (proc_n, _))| {
                                                let already = excl_quick
                                                    .iter()
                                                    .any(|x| x.eq_ignore_ascii_case(proc_n));
                                                let p_val = proc_n.clone();
                                                let list_q = excl_quick.clone();
                                                h_dir()
                                                    .id(SharedString::from(format!("rm-excl-pick-{wi}")))
                                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                                    .max_w_full()
                                                    .overflow_hidden()
                                                    .px(px(9.0))
                                                    .rounded(px(R_CONTROL))
                                                    .gap(px(5.5))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if already {
                                                        pal.surface_bg
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .border_1()
                                                    .border_color(if already {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .when(!already, |el| {
                                                        el.hover(move |s| {
                                                            s.bg(pal.surface_elevated)
                                                                .border_color(pal.border_subtle)
                                                                .text_color(pal.text_primary)
                                                        })
                                                    })
                                                    .child(app_icon_badge(
                                                        get_cached_process_icon(proc_n),
                                                        "app-window",
                                                        15.0,
                                                        if already {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if already {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if already {
                                                                pal.text_primary
                                                            } else {
                                                                pal.text_secondary
                                                            })
                                                            .child(ltr_isolate(proc_n)),
                                                    )
                                                    .when(already, |el| {
                                                        el.child(
                                                            lucide_svg("check", 11.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.accent_text),
                                                        )
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = list_q.clone();
                                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p_val)) {
                                                            next.push(p_val.clone());
                                                        }
                                                        this.request_process_icons_for([p_val.clone()], cx);
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.updateSettings",
                                                            json!({ "excludedApps": next }),
                                                            i18n::tr_zh_fmt_str(
                                                                "已将 {{p_val}} 加入键盘映射排除名单",
                                                                &[("p_val", &format!("{}", p_val))],
                                                            ),
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    }))
                                            })),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(self.lazy_input(super::LazyInputSlot::RmExcl)).cleanable(true)),
                                )
                                .child(
                                    std_button("rm-add-excl", i18n::tr_zh_str("添加排除"), BTN_H_STANDARD)
                                        .flex_shrink_0()
                                        .outline()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let p = normalize_exe_name(
                                                &this.lazy_input(super::LazyInputSlot::RmExcl).read(cx).value(),
                                            );
                                            if p.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请输入要排除的进程名（如 cs2.exe / mstsc.exe）"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let mut next = excl_add.clone();
                                            if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                next.push(p);
                                            }
                                            this.lazy_input(super::LazyInputSlot::RmExcl)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "excludedApps": next }),
                                                i18n::tr_zh_str("已更新键盘映射排除应用名单"),
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .into_any_element();
        }

        // ── TAB 1: rules（映射规则主工作台：融合作用域与 3 类规则为一体高定主卡）──
        let rm_prof_name_inp = self.get_or_create_input(
            "rm-add-prof-name",
            &i18n::tr_zh_str("应用名称（如 VS Code / Chrome / Figma）"),
            window,
            cx,
        );
        let rm_prof_proc_inp = self.get_or_create_input(
            "rm-add-prof-proc",
            &i18n::tr_zh_str("进程名（如 code.exe / chrome.exe）"),
            window,
            cx,
        );
        let rm_label_inp = self.get_or_create_input(
            "rm-new-label",
            &i18n::tr_zh_str("规则备注说明（可选）"),
            window,
            cx,
        );
        let rm_cmd_param_inp = self.get_or_create_input(
            "rm-new-cmd-param",
            &i18n::tr_zh_str("可选命令参数（切换分屏布局或启动工作区时自动填入）"),
            window,
            cx,
        );
        let rm_prog_path_inp = self.get_or_create_input(
            "rm-new-prog-path",
            &i18n::tr_zh_str("可执行程序或脚本路径（如 C:\\Windows\\notepad.exe）"),
            window,
            cx,
        );
        let rm_prog_args_inp = self.get_or_create_input(
            "rm-new-prog-args",
            &i18n::tr_zh_str("启动参数（可选）"),
            window,
            cx,
        );
        let rm_prog_dir_inp = self.get_or_create_input(
            "rm-new-prog-workdir",
            &i18n::tr_zh_str("工作目录（可选，留空自动跟随程序目录）"),
            window,
            cx,
        );

        let rm_dom = self.domains.get("keyboard_remapper");
        let caps_layer_enabled = rm_dom
            .and_then(|v| v.pointer("/capsLayer/enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let caps_tap_action = rm_dom
            .and_then(|v| v.pointer("/capsLayer/tapAction"))
            .and_then(Value::as_str)
            .unwrap_or("toggle_caps")
            .to_string();
        let caps_shift_native = rm_dom
            .and_then(|v| v.pointer("/capsLayer/shiftCapsTogglesNative"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let global_key_rules: Vec<Value> = rm_dom
            .and_then(|v| v.get("keyRules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let global_sc_rules: Vec<Value> = rm_dom
            .and_then(|v| v.get("shortcutRules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let global_caps_rules: Vec<Value> = rm_dom
            .and_then(|v| v.pointer("/capsLayer/rules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let app_profiles: Vec<Value> = rm_dom
            .and_then(|v| v.get("appProfiles"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let scope_idx = if self.rm_selected_profile_idx <= app_profiles.len() {
            self.rm_selected_profile_idx
        } else {
            0
        };
        let active_tab = match self.rm_active_tab {
            "key" => "key",
            "shortcut" => "shortcut",
            _ => "caps",
        };
        let (scope_key_rules, scope_sc_rules, scope_caps_rules) = if scope_idx == 0 {
            (
                global_key_rules.clone(),
                global_sc_rules.clone(),
                global_caps_rules.clone(),
            )
        } else {
            let p = &app_profiles[scope_idx - 1];
            (
                p.get("keyRules").and_then(Value::as_array).cloned().unwrap_or_default(),
                p.get("shortcutRules").and_then(Value::as_array).cloned().unwrap_or_default(),
                p.get("capsRules").and_then(Value::as_array).cloned().unwrap_or_default(),
            )
        };
        let active_rules: Vec<Value> = match active_tab {
            "key" => scope_key_rules.clone(),
            "shortcut" => scope_sc_rules.clone(),
            _ => scope_caps_rules.clone(),
        };
        let global_total_cnt = global_key_rules.len() + global_sc_rules.len() + global_caps_rules.len();
        let running_procs = unique_running_processes(&self.open_windows);

        // 冲突检测 #4：单键映射包含 CapsLock 且 capsLayer.enabled == true
        let capslock_single_conflict = caps_layer_enabled
            && scope_key_rules.iter().any(|r| {
                let en = r.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let trig = r
                    .get("trigger")
                    .or_else(|| r.get("key"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                en && (trig.eq_ignore_ascii_case("CapsLock") || trig.eq_ignore_ascii_case("Caps"))
            });

        // 冲突/安全检测 #5：表单内正在将 Esc 绑定到窗口管理内置命令
        let live_from_key = self.lazy_input(super::LazyInputSlot::RmFromKey).read(cx).value().trim().to_string();
        let live_to_bid = self.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().parse::<i64>().unwrap_or(-1);
        let esc_wm_warning = self.rm_new_rule_open
            && self.rm_new_action_type == "builtin"
            && (live_from_key.eq_ignore_ascii_case("Esc") || live_from_key.eq_ignore_ascii_case("Escape"))
            && live_to_bid >= 0
            && is_window_management_command(live_to_bid as usize);

        // 提前构建内置功能选择器（避免在 closure 中重复借用 &mut self）
        let rm_to_inp_clone = self.lazy_input(super::LazyInputSlot::RmToVal).clone();
        let rm_builtin_picker_el = if self.rm_new_rule_open && self.rm_new_action_type == "builtin" {
            Some(self.render_builtin_command_picker(
                "rm",
                live_to_bid,
                Some(&rm_cmd_param_inp),
                Some(&rm_to_inp_clone),
                Some(&rm_label_inp),
                None,
                None,
                pal,
                window,
                cx,
            ))
        } else {
            None
        };

        let rec_from = self.inline_hotkey_target.as_deref() == Some("rm-from");
        let rec_to = self.inline_hotkey_target.as_deref() == Some("rm-to");
        let domains_for_list = self.domains.clone();

        let presets: [(&'static str, String, String); 3] = [
            ("arrows_ijkl", i18n::tr_zh_str("经典 IJKL 方向层"), i18n::tr_zh_str("CapsLock + I/J/K/L 上左下右，贴合右手自然落位")),
            ("arrows_vim", i18n::tr_zh_str("Vim HJKL 方向层"), i18n::tr_zh_str("CapsLock + H/J/K/L 左下上右，专业编辑器肌肉记忆")),
            ("arrows_esdf", i18n::tr_zh_str("人体工学 ESDF 方向层"), i18n::tr_zh_str("CapsLock + E/S/D/F 左手单手操控方向，兼容游戏手型")),
        ];

        fn build_remap_rules_patch(
            s_idx: usize,
            tab: &str,
            next_rules: Vec<Value>,
            profs: &[Value],
        ) -> Value {
            if s_idx == 0 {
                match tab {
                    "key" => json!({ "keyRules": next_rules }),
                    "shortcut" => json!({ "shortcutRules": next_rules }),
                    _ => json!({ "capsLayer": { "rules": next_rules } }),
                }
            } else {
                let mut next_profs = profs.to_vec();
                let tab_key = match tab {
                    "key" => "keyRules",
                    "shortcut" => "shortcutRules",
                    _ => "capsRules",
                };
                if let Some(obj) = next_profs.get_mut(s_idx - 1).and_then(Value::as_object_mut) {
                    obj.insert(tab_key.to_string(), json!(next_rules));
                }
                json!({ "appProfiles": next_profs })
            }
        }

        let prof_name_pick = rm_prof_name_inp.clone();
        let prof_proc_pick = rm_prof_proc_inp.clone();
        let prof_name_save = rm_prof_name_inp.clone();
        let prof_proc_save = rm_prof_proc_inp.clone();
        let profs_add = app_profiles.clone();

        let rules_now = active_rules.clone();
        let profs_now = app_profiles.clone();
        let tab_now = active_tab;
        let s_idx_now = scope_idx;

        let lbl_toggle = rm_label_inp.clone();
        let cparam_toggle = rm_cmd_param_inp.clone();
        let ppath_toggle = rm_prog_path_inp.clone();
        let pargs_toggle = rm_prog_args_inp.clone();
        let pdir_toggle = rm_prog_dir_inp.clone();

        let lbl_empty_new = rm_label_inp.clone();
        let cparam_empty_new = rm_cmd_param_inp.clone();
        let ppath_empty_new = rm_prog_path_inp.clone();
        let pargs_empty_new = rm_prog_args_inp.clone();
        let pdir_empty_new = rm_prog_dir_inp.clone();

        let lbl_empty_ex = rm_label_inp.clone();
        let cparam_empty_ex = rm_cmd_param_inp.clone();
        let ppath_empty_ex = rm_prog_path_inp.clone();
        let pargs_empty_ex = rm_prog_args_inp.clone();
        let pdir_empty_ex = rm_prog_dir_inp.clone();

        let lbl_save = rm_label_inp.clone();
        let cparam_save = rm_cmd_param_inp.clone();
        let ppath_save = rm_prog_path_inp.clone();
        let pargs_save = rm_prog_args_inp.clone();
        let pdir_save = rm_prog_dir_inp.clone();
        let ppath_test = rm_prog_path_inp.clone();
        let pargs_test = rm_prog_args_inp.clone();
        let pdir_test = rm_prog_dir_inp.clone();

        let tab_items: [(&'static str, String); 3] = [
            ("key", i18n::tr_zh_fmt_str("单键映射 ({{count}})", &[("count", &format!("{}", scope_key_rules.len()))])),
            ("shortcut", i18n::tr_zh_fmt_str("快捷键映射 ({{count}})", &[("count", &format!("{}", scope_sc_rules.len()))])),
            ("caps", i18n::tr_zh_fmt_str("CapsLock 超键层 ({{count}})", &[("count", &format!("{}", scope_caps_rules.len()))])),
        ];

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 熔断保护告警条
            .when(breaker_tripped, |col| col.child(build_breaker_card(cx)))
            // 校验保护 #4：CapsLock 单键映射与 CapsLock 超键层冲突告警横幅 + 一键关闭按钮
            .when(capslock_single_conflict, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .border_color(pal.warning)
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
                                        .gap(px(9.0))
                                        .items_center()
                                        .child(lucide_svg("circle-alert", 16.0).flex_shrink_0().text_color(pal.warning))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_start_dir()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh_str("检测到 CapsLock 单键映射与 CapsLock 超键层同时启用")),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("CapsLock 超键层会优先拦截 CapsLock 按键，导致单键映射无法触发；建议关闭超键层或停用该单键规则。")),
                                                ),
                                        ),
                                )
                                .child(
                                    std_button("rm-disable-caps-layer-btn", i18n::tr_zh_str("一键关闭 CapsLock 层"), BTN_H_COMPACT)
                                        .flex_shrink_0()
                                        .primary()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("keyboard_remapper".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "capsLayer.enabled", json!(false));
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "capsLayer": { "enabled": false } }),
                                                i18n::tr_zh_str("已关闭 CapsLock 超键层，单键映射现已正常生效"),
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 融合主工作台卡片：顶部作用范围胶囊栏 + 细分隔线 + 3 类规则分段条与全量 CRUD
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    // 顶栏：左侧作用范围胶囊（全局 + 分应用）+ 右侧轻量「抓窗/选应用」「+ 添加应用」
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
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        selectable_chip(
                                            "rm-scope-global",
                                            i18n::tr_zh_fmt_str(
                                                "全局规则 ({{global_total_cnt}})",
                                                &[("global_total_cnt", &format!("{}", global_total_cnt))],
                                            ),
                                            scope_idx == 0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.rm_selected_profile_idx = 0;
                                            this.rm_new_rule_open = false;
                                            this.rm_editing_rule_id = None;
                                            this.ui_strings.remove("rm_editing_idx");
                                            cx.notify();
                                        })),
                                    )
                                    .children(app_profiles.iter().enumerate().map(|(pi, p)| {
                                        let pname = p
                                            .get("name")
                                            .and_then(Value::as_str)
                                            .filter(|s| !s.is_empty())
                                            .or_else(|| p.get("processName").and_then(Value::as_str))
                                            .map(str::to_string)
                                            .unwrap_or_else(|| i18n::tr_zh_str("应用"));
                                        let pproc = p.get("processName").and_then(Value::as_str).unwrap_or("");
                                        let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                        let cnt = p.get("keyRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
                                            + p.get("shortcutRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
                                            + p.get("capsRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                        let lbl = if !pen {
                                            i18n::tr_zh_fmt_str(
                                                "{{pname}} ({{pproc}} · 已停用)",
                                                &[("pname", &format!("{}", pname)), ("pproc", &format!("{}", pproc))],
                                            )
                                        } else {
                                            format!("{pname} ({cnt})")
                                        };
                                        let is_sel = scope_idx == pi + 1;
                                        h_dir()
                                            .id(SharedString::from(format!("rm-scope-app-{pi}")))
                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                            .max_w_full()
                                            .overflow_hidden()
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(5.5))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if is_sel {
                                                pal.surface_bg
                                            } else {
                                                pal.control_track
                                            })
                                            .border_1()
                                            .border_color(if is_sel {
                                                pal.accent_border
                                            } else {
                                                pal.border_hairline
                                            })
                                            .when(!is_sel, |el| {
                                                el.hover(move |s| {
                                                    s.bg(pal.surface_elevated)
                                                        .border_color(pal.border_subtle)
                                                        .text_color(pal.text_primary)
                                                })
                                            })
                                            .child(app_icon_badge(
                                                get_cached_process_icon(pproc),
                                                "app-window",
                                                15.0,
                                                if is_sel {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(if is_sel {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_sel {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .child(lbl),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.rm_selected_profile_idx = pi + 1;
                                                this.rm_new_rule_open = false;
                                                this.rm_editing_rule_id = None;
                                                this.ui_strings.remove("rm_editing_idx");
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        std_button(
                                            "rm-prof-winpicker",
                                            i18n::t_or("", "抓窗/选应用", "Pick App"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("crosshair"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_window_picker_modal(
                                                "rm_profile",
                                                i18n::tr_zh_str("选择分应用键位配置目标进程"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "rm-toggle-add-prof",
                                            if self.rm_add_profile_open {
                                                i18n::tr_zh_str("收起表单")
                                            } else {
                                                i18n::t_or_str("", "添加应用", "Add App")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon(if self.rm_add_profile_open { "x" } else { "plus" }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.rm_add_profile_open = !this.rm_add_profile_open;
                                            if this.rm_add_profile_open && this.open_windows.is_empty() {
                                                this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                            }
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    // 当前选中应用专属配置的启停与删除条
                    .when(scope_idx > 0, |col| {
                        let pidx = scope_idx - 1;
                        let p = &app_profiles[pidx];
                        let pname = p.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| i18n::tr_zh_str("应用"));
                        let pproc = p.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let profs_sw = app_profiles.clone();
                        let profs_del = app_profiles.clone();
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(app_icon_badge(
                                            get_cached_process_icon(&pproc),
                                            "app-window",
                                            16.0,
                                            pal.accent_text,
                                        ))
                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).child(pname))
                                        .child(micro_tag(ltr_isolate(&pproc).to_string(), false, pal)),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(if pen { i18n::tr_zh_str("配置已启用") } else { i18n::tr_zh_str("配置已暂停") }),
                                        )
                                        .child(
                                            Switch::new(SharedString::from(format!("rm-prof-sw-{pidx}")))
                                                .checked(pen)
                                                .on_change(cx.listener(move |this, next_en, _, cx| {
                                                    let mut next = profs_sw.clone();
                                                    if let Some(obj) = next.get_mut(pidx).and_then(Value::as_object_mut) {
                                                        obj.insert("enabled".into(), json!(*next_en));
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "appProfiles": next }),
                                                        if *next_en { i18n::tr_zh_str("已启用该应用映射配置") } else { i18n::tr_zh_str("已暂停该应用映射配置") },
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            ctrl_flat_trash_button(
                                                SharedString::from(format!("rm-prof-del-{pidx}")),
                                                i18n::tr_zh_str("删除此应用配置"),
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = profs_del.clone();
                                                if pidx < next.len() {
                                                    next.remove(pidx);
                                                }
                                                this.rm_selected_profile_idx = 0;
                                                this.rm_new_rule_open = false;
                                                this.rm_editing_rule_id = None;
                                                this.ui_strings.remove("rm_editing_idx");
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "appProfiles": next }),
                                                    i18n::tr_zh_str("已删除该应用专属映射配置"),
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // 内联添加应用配置表单
                    .when(self.rm_add_profile_open, |col| {
                        col.child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .when(!running_procs.is_empty(), |box_col| {
                                    box_col.child(
                                        v_flex()
                                            .items_start_dir()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("快速点选当前正在运行的窗口进程：")),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(running_procs.iter().enumerate().map(|(wi, (proc_n, title))| {
                                                        let nin = prof_name_pick.clone();
                                                        let pin = prof_proc_pick.clone();
                                                        let p_val = proc_n.clone();
                                                        let t_val = if title.is_empty() {
                                                            proc_n.clone()
                                                        } else {
                                                            title.chars().take(24).collect()
                                                        };
                                                        std_button(
                                                            SharedString::from(format!("rm-prof-pick-{wi}")),
                                                            proc_n.clone(),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            nin.update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                                            pin.update(cx, |s, cx| s.set_value(p_val.clone(), window, cx));
                                                            cx.notify();
                                                        }))
                                                    })),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                        .gap(px(8.0))
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_prof_name_inp).cleanable(true)))
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_prof_proc_inp).cleanable(true)))
                                        .child(
                                            std_button("rm-prof-save-new", i18n::tr_zh_str("创建配置"), BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let raw_proc = prof_proc_save.read(cx).value().trim().to_string();
                                                    let proc_norm = normalize_exe_name(&raw_proc);
                                                    if proc_norm.is_empty() {
                                                        this.toast_text = Some((i18n::tr_zh_str("请填写或点选应用进程名（如 code.exe）"), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let raw_name = prof_name_save.read(cx).value().trim().to_string();
                                                    let disp_name = if raw_name.is_empty() { proc_norm.clone() } else { raw_name };
                                                    let mut next = profs_add.clone();
                                                    if let Some(existing_idx) = next.iter().position(|p| {
                                                        p.get("processName")
                                                            .and_then(Value::as_str)
                                                            .map(|x| x.eq_ignore_ascii_case(&proc_norm))
                                                            .unwrap_or(false)
                                                    }) {
                                                        this.rm_selected_profile_idx = existing_idx + 1;
                                                        this.rm_add_profile_open = false;
                                                        this.toast_text = Some((i18n::tr_zh_fmt_str("已切换至现有应用配置：{{proc_norm}}", &[("proc_norm", &format!("{}", proc_norm))]), false));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    next.push(json!({
                                                        "id": format!("app_{}_{}", proc_norm.replace('.', "_"), next.len() + 1),
                                                        "name": disp_name,
                                                        "processName": proc_norm,
                                                        "enabled": true,
                                                        "keyRules": [],
                                                        "shortcutRules": [],
                                                        "capsRules": [],
                                                    }));
                                                    this.rm_selected_profile_idx = next.len();
                                                    this.rm_add_profile_open = false;
                                                    prof_name_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    prof_proc_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "appProfiles": next }),
                                                        i18n::tr_zh_fmt_str("已创建应用专属映射配置：{{proc_norm}}", &[("proc_norm", &format!("{}", proc_norm))]),
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    // 细分隔线下方：单键映射 | 快捷键映射 | CapsLock 超键层 精致分段条 + 右侧主色「+ 新增映射规则」
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                segmented_track(pal).children(tab_items.iter().map(|(tid, tlbl)| {
                                    let next_tab = *tid;
                                    segmented_item(
                                        SharedString::from(format!("rm-tab-{tid}")),
                                        tlbl.clone(),
                                        active_tab == *tid,
                                        26.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rm_active_tab = next_tab;
                                        this.rm_new_rule_open = false;
                                        this.rm_editing_rule_id = None;
                                        this.ui_strings.remove("rm_editing_idx");
                                        cx.notify();
                                    }))
                                })),
                            )
                            .child(
                                std_button(
                                    "rm-toggle-add",
                                    if self.rm_new_rule_open { i18n::tr_zh_str("收起表单") } else { i18n::tr_zh_str("新增映射规则") },
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .when(!self.rm_new_rule_open, |b| b.primary())
                                .when(self.rm_new_rule_open, |b| b.outline())
                                .icon(t3k_btn_icon(if self.rm_new_rule_open { "x" } else { "plus" }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.rm_new_rule_open = !this.rm_new_rule_open;
                                    this.rm_editing_rule_id = None;
                                    this.ui_strings.remove("rm_editing_idx");
                                    if this.rm_new_rule_open {
                                        this.rm_new_action_type = "key";
                                        this.rm_new_only_no_mod = false;
                                        this.rm_new_prog_hide = true;
                                        this.rm_new_prog_admin = false;
                                        this.ui_strings.insert("rm_new_prog_run_mode".into(), "activate_or_run".into());
                                        this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value("", window, cx));
                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value("", window, cx));
                                        lbl_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        cparam_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ppath_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        pargs_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        pdir_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    // CapsLock 超键层独立核心控制（与 Schema 已去重的 3 项完美衔接：enabled / tapAction / shiftCapsTogglesNative）
                    .when(active_tab == "caps", |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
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
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("keyboard", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(i18n::tr_zh_str("CapsLock 超键引导层核心控制")),
                                                )
                                                .child(micro_tag(
                                                    if caps_layer_enabled { i18n::tr_zh_str("已开启") } else { i18n::tr_zh_str("已关闭") },
                                                    caps_layer_enabled,
                                                    pal,
                                                )),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(12.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-caps-quick-en")
                                                                .checked(caps_layer_enabled)
                                                                .on_change(cx.listener(|this, checked, _, cx| {
                                                                    let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "capsLayer.enabled", json!(*checked));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "keyboardRemapper.updateSettings",
                                                                        json!({ "capsLayer": { "enabled": *checked } }),
                                                                        if *checked { i18n::tr_zh_str("已启用 CapsLock 超键层") } else { i18n::tr_zh_str("已关闭 CapsLock 超键层") },
                                                                        "keyboard_remapper",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(i18n::tr_zh_str("启用超键层"))),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-caps-quick-shift")
                                                                .checked(caps_shift_native)
                                                                .on_change(cx.listener(|this, checked, _, cx| {
                                                                    let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "capsLayer.shiftCapsTogglesNative", json!(*checked));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "keyboardRemapper.updateSettings",
                                                                        json!({ "capsLayer": { "shiftCapsTogglesNative": *checked } }),
                                                                        i18n::tr_zh_str("已更新 Shift+CapsLock 保留原生大写设定"),
                                                                        "keyboard_remapper",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(i18n::tr_zh_str("Shift+Caps 保留原生大写"))),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(i18n::tr_zh_str("轻点短按 CapsLock 行为：")))
                                        .child(
                                            segmented_track(pal).children(
                                                [
                                                    ("toggle_caps", i18n::tr_zh_str("切换大写锁定")),
                                                    ("esc", i18n::tr_zh_str("发送 Esc 键")),
                                                    ("none", i18n::tr_zh_str("无动作 (纯修饰层)")),
                                                ]
                                                .into_iter()
                                                .map(|(tid, tlbl)| {
                                                    let next_tap = tid.to_string();
                                                    segmented_item(
                                                        SharedString::from(format!("rm-caps-tap-{tid}")),
                                                        &tlbl,
                                                        caps_tap_action == tid,
                                                        24.0,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "capsLayer.tapAction", json!(next_tap));
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.updateSettings",
                                                            json!({ "capsLayer": { "tapAction": next_tap } }),
                                                            i18n::tr_zh_fmt_str("已将轻点 CapsLock 行为设为：{{tlbl}}", &[("tlbl", &format!("{}", tlbl))]),
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    }))
                                                }),
                                            ),
                                        ),
                                ),
                        )
                    })
                    // 全局 CapsLock 3 套一键方向键预设
                    .when(active_tab == "caps" && scope_idx == 0, |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("CapsLock 超键方向层一键预设")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir())
                                        .gap(px(8.0))
                                        .children(presets.iter().map(|(pid, title, desc)| {
                                            let preset_id = *pid;
                                            let title_s = title.clone();
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .p(px(10.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(6.0))
                                                .justify_between()
                                                .child(
                                                    v_flex()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .whitespace_normal()
                                                                .child(desc.clone()),
                                                        ),
                                                )
                                                .child(
                                                    std_button(
                                                        SharedString::from(format!("rm-pre-{pid}")),
                                                        i18n::tr_zh_str("套用此预设"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.applyPreset",
                                                            json!({ "presetId": preset_id }),
                                                            i18n::tr_zh_fmt_str("已套用「{{title_s}}」方向键映射方案", &[("title_s", &format!("{}", title_s))]),
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                ),
                        )
                    })
                    // 完整新增 / 编辑规则表单（接入录键器 + 动态内置命令数 + 5 项校验保护 + 无 id 索引修复）
                    .when(self.rm_new_rule_open, |col| {
                        let is_edit = self.rm_editing_rule_id.is_some();
                        let cur_ttype = self.rm_new_action_type;
                        let rm_builtin_label = i18n::tr_zh_fmt_str(
                            "内置命令 ({{count}})",
                            &[("count", &Self::active_builtin_command_count().to_string())],
                        );
                        let target_types: [(&'static str, String); 6] = [
                            ("key", i18n::tr_zh_str("单键")),
                            ("combo", i18n::tr_zh_str("组合键")),
                            ("builtin", rm_builtin_label),
                            ("program", i18n::tr_zh_str("启动程序")),
                            ("text", i18n::tr_zh_str("输入文本")),
                            ("disabled", i18n::tr_zh_str("禁用屏蔽")),
                        ];
                        let quick_triggers: &[&'static str] = match active_tab {
                            "key" => &["CapsLock", "Esc", "Insert", "F1", "ScrollLock", "PrintScreen", "RAlt", "RCtrl"],
                            "shortcut" => &["Ctrl+Q", "Alt+W", "Ctrl+Shift+S", "Alt+Q", "Win+Alt+V"],
                            _ => &["I", "J", "K", "L", "H", "U", "O", "E", "S", "D", "F", "Space", "Backspace"],
                        };
                        let quick_target_keys: &[&'static str] = &[
                            "Up", "Down", "Left", "Right", "Home", "End", "Esc", "Backspace", "Delete", "Enter", "Tab", "PgUp", "PgDn", "VolumeMute",
                        ];
                        let quick_target_combos: &[&'static str] = &[
                            "Ctrl+C", "Ctrl+V", "Ctrl+W", "Ctrl+Z", "Alt+Left", "Alt+Right", "Win+Tab", "Ctrl+Shift+Esc",
                        ];
                        let rules_save = rules_now.clone();
                        let profs_save = profs_now.clone();

                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_edit { i18n::tr_zh_str("编辑键盘映射规则") } else { i18n::tr_zh_str("新增键盘映射规则") }),
                                        )
                                        .child(
                                            std_button("rm-form-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.rm_new_rule_open = false;
                                                    this.rm_editing_rule_id = None;
                                                    this.ui_strings.remove("rm_editing_idx");
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                // 触发键输入 + 一键录键器 + 常用快速触发键芯片
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(match active_tab {
                                                    "key" => i18n::tr_zh_str("源触发单键（例如 CapsLock / Insert / RAlt）"),
                                                    "shortcut" => i18n::tr_zh_str("源触发组合键（必须包含 Ctrl/Alt/Shift/Win 至少 1 个修饰键）"),
                                                    _ => i18n::tr_zh_str("按住 CapsLock 后按下的触发键（例如 I / J / K / L / Space）"),
                                                }),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmFromKey)).cleanable(true)))
                                                .child(
                                                    div()
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                        .child(
                                                            std_button(
                                                                "rm-rec-from",
                                                                if rec_from { i18n::tr_zh_str("请按键... (Esc取消)") } else { i18n::tr_zh_str("录制触发键") },
                                                                BTN_H_STANDARD,
                                                            )
                                                            .flex_shrink_0()
                                                            .when(rec_from, |b| b.primary())
                                                            .when(!rec_from, |b| b.outline())
                                                            .icon(t3k_btn_icon("keyboard"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                if this.inline_hotkey_target.as_deref() == Some("rm-from") {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_inline_hotkey_recording("rm-from", tab_now != "shortcut", cx);
                                                                }
                                                            })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_triggers.iter().enumerate().map(|(qi, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtrig-{qi}")),
                                                        k_str,
                                                        false,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        ),
                                )
                                // 校验提示 #5：Esc 绑定窗口管理内置命令安全提醒
                                .when(esc_wm_warning, |box_c| {
                                    box_c.child(notice_banner(
                                        "info",
                                        pal.warning,
                                        i18n::tr_zh_str("安全提示：正在将 Esc 绑定至窗口管理命令"),
                                        i18n::tr_zh_str("Esc 在关闭弹窗、退出全屏和编辑器操作中使用极频繁；建议开启「仅无修饰键时触发」或改用快捷键组合（如 Alt+Esc）以避免误操作。"),
                                        pal,
                                    ))
                                })
                                // 单键页签专属：仅无修饰键时触发
                                .when(active_tab == "key", |box_col| {
                                    box_col.child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                Switch::new("rm-only-no-mod")
                                                    .checked(self.rm_new_only_no_mod)
                                                    .on_change(cx.listener(|this, v, _, cx| {
                                                        this.rm_new_only_no_mod = *v;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("仅单独按下时触发（同时按住 Ctrl/Alt/Shift/Win 时放行原键）")),
                                            ),
                                    )
                                })
                                // 6 种目标动作类型切换
                                .child(
                                    segmented_track(pal)
                                        .flex_wrap()
                                        .children(target_types.iter().map(|(at, lbl)| {
                                            let next_at = *at;
                                            segmented_item(
                                                SharedString::from(format!("rm-at-{at}")),
                                                lbl.clone(),
                                                cur_ttype == *at,
                                                24.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.rm_new_action_type = next_at;
                                                cx.notify();
                                            }))
                                        })),
                                )
                                // 6 类目标参数输入区（均接入录键器 / 内置命令联动）
                                .child(match cur_ttype {
                                    "key" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(
                                                    div()
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                        .child(
                                                            std_button(
                                                                "rm-rec-to-key",
                                                                if rec_to { i18n::tr_zh_str("请按键... (Esc取消)") } else { i18n::tr_zh_str("录制目标单键") },
                                                                BTN_H_STANDARD,
                                                            )
                                                            .flex_shrink_0()
                                                            .when(rec_to, |b| b.primary())
                                                            .when(!rec_to, |b| b.outline())
                                                            .icon(t3k_btn_icon("keyboard"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if this.inline_hotkey_target.as_deref() == Some("rm-to") {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_inline_hotkey_recording("rm-to", true, cx);
                                                                }
                                                            })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_target_keys.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtk-{ki}")),
                                                        k_str,
                                                        true,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "combo" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(
                                                    div()
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                        .child(
                                                            std_button(
                                                                "rm-rec-to-combo",
                                                                if rec_to { i18n::tr_zh_str("请按键... (Esc取消)") } else { i18n::tr_zh_str("录制组合键") },
                                                                BTN_H_STANDARD,
                                                            )
                                                            .flex_shrink_0()
                                                            .when(rec_to, |b| b.primary())
                                                            .when(!rec_to, |b| b.outline())
                                                            .icon(t3k_btn_icon("keyboard"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if this.inline_hotkey_target.as_deref() == Some("rm-to") {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_inline_hotkey_recording("rm-to", false, cx);
                                                                }
                                                            })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_target_combos.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtc-{ki}")),
                                                        k_str,
                                                        false,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "builtin" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(8.0))
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(div().flex_1().min_w_0().child(Input::new(&rm_cmd_param_inp).cleanable(true))),
                                        )
                                        .when_some(rm_builtin_picker_el, |c, el| c.child(el))
                                        .into_any_element(),
                                    "program" => {
                                        let rm_prog_run_mode_now = normalize_prog_run_mode(
                                            self.ui_strings.get("rm_new_prog_run_mode").map(String::as_str),
                                        );
                                        let rm_prog_run_modes: [(&'static str, String); 3] = [
                                            ("activate_or_run", i18n::tr_zh_str("激活已有窗口或启动")),
                                            ("toggle_or_run", i18n::tr_zh_str("显隐切换（已前台则最小化）")),
                                            ("always_new", i18n::tr_zh_str("每次新建实例")),
                                        ];
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_path_inp).cleanable(true)))
                                                    .child(
                                                        std_button("rm-prog-browse", i18n::tr_zh_str("浏览..."), BTN_H_STANDARD)
                                                            .flex_shrink_0()
                                                            .outline()
                                                            .icon(t3k_btn_icon("folder-open"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if !is_ipc_connected() {
                                                                    this.toast_text = Some((i18n::tr_zh_str("请从主程序启动以浏览选择可执行程序"), true));
                                                                    cx.notify();
                                                                    return;
                                                                }
                                                                let q = this.pending_action_results.clone();
                                                                let dirty = this.async_dirty.clone();
                                                                call_rpc("settings", "keyboardRemapper.browseProgram", json!({}), move |v| {
                                                                    if let Ok(mut g) = q.lock() {
                                                                        g.push(("rm_browse_program".to_string(), v));
                                                                    }
                                                                    dirty.store(true, Ordering::Release);
                                                                });
                                                                this.notify_async_dirty();
                                                            })),
                                                    )
                                                    .child(
                                                        std_button("rm-prog-test", i18n::tr_zh_str("测试启动"), BTN_H_STANDARD)
                                                            .flex_shrink_0()
                                                            .outline()
                                                            .icon(t3k_btn_icon("play"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let path = ppath_test.read(cx).value().trim().to_string();
                                                                if path.is_empty() {
                                                                    this.toast_text = Some((i18n::tr_zh_str("请先填写或浏览选择要启动的程序路径"), true));
                                                                    cx.notify();
                                                                    return;
                                                                }
                                                                let args = pargs_test.read(cx).value().trim().to_string();
                                                                let workdir = pdir_test.read(cx).value().trim().to_string();
                                                                let run_mode = normalize_prog_run_mode(
                                                                    this.ui_strings.get("rm_new_prog_run_mode").map(String::as_str),
                                                                );
                                                                this.invoke_host_action(
                                                                    "keyboardRemapper.testLaunchProgram",
                                                                    json!({
                                                                        "program": {
                                                                            "path": path,
                                                                            "args": args,
                                                                            "workingDir": workdir,
                                                                            "hideWindow": this.rm_new_prog_hide,
                                                                            "runAsAdmin": this.rm_new_prog_admin,
                                                                            "runMode": run_mode,
                                                                        }
                                                                    }),
                                                                    i18n::tr_zh_str("测试启动程序成功"),
                                                                    cx,
                                                                );
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .flex()
                                                    .when(is_narrow, |d| d.flex_col())
                                                    .when(!is_narrow, |d| d.flex_row_dir())
                                                    .gap(px(8.0))
                                                    .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_args_inp).cleanable(true)))
                                                    .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_dir_inp).cleanable(true))),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("窗口激活策略：")),
                                                    )
                                                    .child(
                                                        segmented_track(pal).flex_wrap().children(rm_prog_run_modes.iter().map(|(mid, mlbl)| {
                                                            let next_m = (*mid).to_string();
                                                            segmented_item(
                                                                SharedString::from(format!("rm-prog-rmode-{mid}")),
                                                                mlbl.clone(),
                                                                rm_prog_run_mode_now == *mid,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("rm_new_prog_run_mode".into(), next_m.clone());
                                                                cx.notify();
                                                            }))
                                                        })),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(14.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                Switch::new("rm-prog-hide")
                                                                    .checked(self.rm_new_prog_hide)
                                                                    .on_change(cx.listener(|this, v, _, cx| {
                                                                        this.rm_new_prog_hide = *v;
                                                                        cx.notify();
                                                                    })),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_secondary)
                                                                    .child(i18n::tr_zh_str("静默隐藏命令行黑框窗口")),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                Switch::new("rm-prog-admin")
                                                                    .checked(self.rm_new_prog_admin)
                                                                    .on_change(cx.listener(|this, v, _, cx| {
                                                                        this.rm_new_prog_admin = *v;
                                                                        cx.notify();
                                                                    })),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_secondary)
                                                                    .child(i18n::tr_zh_str("以管理员身份运行此程序")),
                                                            ),
                                                    ),
                                            )
                                            .into_any_element()
                                    }
                                    "text" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(5.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("触发时自动模拟键入的固定文本：")),
                                        )
                                        .child(div().w_full().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                        .into_any_element(),
                                    _ => div()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_str("禁用屏蔽模式：触发该按键/快捷键时将直接吞没拦截，不向系统传递任何按键事件。"))
                                        .into_any_element(),
                                })
                                // 备注 + 保存按钮（全量 5 项校验 + 无 id 规则原地替换修复）
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_label_inp).cleanable(true)))
                                        .child(
                                            std_button(
                                                "rm-save-new",
                                                if is_edit { i18n::tr_zh_str("保存修改") } else { i18n::tr_zh_str("添加规则") },
                                                BTN_H_STANDARD,
                                            )
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let trigger = this.lazy_input(super::LazyInputSlot::RmFromKey).read(cx).value().trim().to_string();
                                                if trigger.is_empty() {
                                                    this.toast_text = Some((i18n::tr_zh_str("请填写或录制源触发键后再保存"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                // 校验 #1：拦截系统安全保护组合键
                                                if is_protected_system_combo(&trigger) {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("系统安全保护键 ({{trigger}}) 不可被重映射（Ctrl+Alt+Delete / Win+L 受 Windows 内核保护）", &[("trigger", &format!("{}", trigger))]),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                // 校验 #2：shortcut 页签必须包含至少 1 个修饰键
                                                if tab_now == "shortcut" && !combo_has_modifier(&trigger) {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("快捷键映射的触发键必须包含至少 1 个修饰键（Ctrl/Alt/Shift/Win）；单键重映射请切至「单键映射」页签"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }

                                                // 解析正在编辑的目标索引（修复无 id 历史规则重复 Bug）
                                                let editing_id = this.rm_editing_rule_id.clone();
                                                let editing_idx_opt: Option<usize> = editing_id
                                                    .as_deref()
                                                    .and_then(|eid| {
                                                        if let Some(raw_i) = eid.strip_prefix("idx-") {
                                                            raw_i.parse::<usize>().ok()
                                                        } else {
                                                            rules_save.iter().position(|r| {
                                                                r.get("id").and_then(Value::as_str) == Some(eid)
                                                            })
                                                        }
                                                    })
                                                    .or_else(|| {
                                                        this.ui_strings
                                                            .get("rm_editing_idx")
                                                            .and_then(|s| s.parse::<usize>().ok())
                                                    })
                                                    .filter(|idx| *idx < rules_save.len());

                                                // 校验 #3：拦截同作用域重复触发键
                                                if let Some(dup_idx) = rules_save.iter().position(|r| {
                                                    r.get("trigger")
                                                        .or_else(|| r.get("key"))
                                                        .and_then(Value::as_str)
                                                        .map(|t| t.trim().eq_ignore_ascii_case(&trigger))
                                                        .unwrap_or(false)
                                                }) {
                                                    if editing_idx_opt != Some(dup_idx) {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("当前作用域已存在触发键「{{trigger}}」的映射规则，请先编辑或删除旧规则", &[("trigger", &format!("{}", trigger))]),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                }

                                                let ttype = this.rm_new_action_type;
                                                let raw_label = lbl_save.read(cx).value().trim().to_string();
                                                let mut rule_obj = match ttype {
                                                    "disabled" => {
                                                        let lbl = if raw_label.is_empty() { i18n::tr_zh_str("屏蔽按键") } else { raw_label };
                                                        json!({
                                                            "trigger": trigger,
                                                            "targetType": "disabled",
                                                            "targetValue": "",
                                                            "label": lbl,
                                                            "enabled": true,
                                                        })
                                                    }
                                                    "program" => {
                                                        let ppath = ppath_save.read(cx).value().trim().to_string();
                                                        if ppath.is_empty() {
                                                            this.toast_text = Some((i18n::tr_zh_str("请填写或浏览选择要启动的程序路径"), true));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let pargs = pargs_save.read(cx).value().trim().to_string();
                                                        let pdir = pdir_save.read(cx).value().trim().to_string();
                                                        let prun_mode = normalize_prog_run_mode(
                                                            this.ui_strings.get("rm_new_prog_run_mode").map(String::as_str),
                                                        );
                                                        let lbl = if raw_label.is_empty() { ppath.clone() } else { raw_label };
                                                        json!({
                                                            "trigger": trigger,
                                                            "targetType": "program",
                                                            "targetValue": ppath,
                                                            "program": {
                                                                "path": ppath,
                                                                "args": pargs,
                                                                "workingDir": pdir,
                                                                "hideWindow": this.rm_new_prog_hide,
                                                                "runAsAdmin": this.rm_new_prog_admin,
                                                                "runMode": prun_mode,
                                                            },
                                                            "label": lbl,
                                                            "enabled": true,
                                                        })
                                                    }
                                                    "builtin" => {
                                                        let raw_val = this.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().to_string();
                                                        let Ok(b_idx) = raw_val.parse::<i64>() else {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("请从下方内置功能列表中选择一项有效命令"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        };
                                                        if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("所选内置命令超出有效范围，请重新选择"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let cparam = cparam_save.read(cx).value().trim().to_string();
                                                        let lbl = if raw_label.is_empty() {
                                                            builtin_command_label(b_idx).to_string()
                                                        } else {
                                                            raw_label
                                                        };
                                                        let mut obj = json!({
                                                            "trigger": trigger,
                                                            "targetType": "builtin",
                                                            "targetValue": b_idx.to_string(),
                                                            "label": lbl,
                                                            "enabled": true,
                                                        });
                                                        if !cparam.is_empty() {
                                                            if let Some(m) = obj.as_object_mut() {
                                                                m.insert("commandParam".into(), json!(cparam));
                                                            }
                                                        }
                                                        obj
                                                    }
                                                    _ => {
                                                        let target_val = this.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().to_string();
                                                        if target_val.is_empty() {
                                                            this.toast_text = Some((i18n::tr_zh_str("请填写或录制目标按键、组合键或输出文本内容"), true));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let lbl = if raw_label.is_empty() { target_val.clone() } else { raw_label };
                                                        json!({
                                                            "trigger": trigger,
                                                            "targetType": ttype,
                                                            "targetValue": target_val,
                                                            "label": lbl,
                                                            "enabled": true,
                                                        })
                                                    }
                                                };

                                                if tab_now == "key" && this.rm_new_only_no_mod {
                                                    if let Some(m) = rule_obj.as_object_mut() {
                                                        m.insert("onlyWithoutModifiers".into(), json!(true));
                                                    }
                                                }

                                                let mut next_rules = rules_save.clone();
                                                let unix_ms = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_millis())
                                                    .unwrap_or(0);
                                                let final_id = editing_id
                                                    .filter(|eid| !eid.is_empty() && !eid.starts_with("idx-"))
                                                    .unwrap_or_else(|| format!("{tab_now}-custom-{unix_ms}"));
                                                if let Some(m) = rule_obj.as_object_mut() {
                                                    m.insert("id".into(), json!(final_id));
                                                }

                                                if let Some(pos) = editing_idx_opt {
                                                    let keep_en = next_rules[pos]
                                                        .get("enabled")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if let Some(m) = rule_obj.as_object_mut() {
                                                        m.insert("enabled".into(), json!(keep_en));
                                                    }
                                                    next_rules[pos] = rule_obj;
                                                } else {
                                                    next_rules.push(rule_obj);
                                                }

                                                this.rm_editing_rule_id = None;
                                                this.ui_strings.remove("rm_editing_idx");
                                                this.ui_strings.insert("rm_new_prog_run_mode".into(), "activate_or_run".into());
                                                this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value("", window, cx));
                                                this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value("", window, cx));
                                                lbl_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                cparam_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                ppath_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                pargs_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                pdir_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.rm_new_rule_open = false;

                                                let patch = build_remap_rules_patch(s_idx_now, tab_now, next_rules, &profs_save);
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    patch,
                                                    i18n::tr_zh_str("已保存键盘映射规则"),
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // 真实规则列表（精致居中轻引导空态 + #39/#40 反查真实名 + 精准索引编辑）
                    .child(if active_rules.is_empty() {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .py(px(26.0))
                            .px(px(20.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .size(px(38.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("keyboard", 18.0).text_color(pal.accent_text)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(match active_tab {
                                        "key" => i18n::t_or("", "当前作用域暂无单键映射规则", "No Single-Key Remaps Yet"),
                                        "shortcut" => i18n::t_or("", "当前作用域暂无快捷键映射规则", "No Shortcut Remaps Yet"),
                                        _ => i18n::t_or("", "当前作用域暂无 CapsLock 超键规则", "No CapsLock Layer Rules Yet"),
                                    }),
                            )
                            .child(
                                div()
                                    .max_w(px(520.0))
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(match active_tab {
                                        "key" => i18n::t_or(
                                            "",
                                            "将不常用的实体键改写为高频操作，例如把 Insert 映射为 Delete 或静音键",
                                            "Remap any physical key to another key, combo, app launch, or built-in command",
                                        ),
                                        "shortcut" => i18n::t_or(
                                            "",
                                            "自定义系统或软件组合键输出，例如把 Alt+Q 绑定为快速切屏或启动常用应用",
                                            "Rewrite key combinations into custom actions, commands, or shortcuts",
                                        ),
                                        _ => i18n::t_or(
                                            "",
                                            "可一键套用上方 IJKL / Vim / ESDF 方向层预设，或自由定制专属超键动作",
                                            "Apply a directional preset above or create custom CapsLock+Key bindings",
                                        ),
                                    }),
                            )
                            .when(!self.rm_new_rule_open, |col| {
                                col.child(
                                    h_dir()
                                        .pt(px(4.0))
                                        .gap(px(8.0))
                                        .items_center()
                                        .justify_center()
                                        .flex_wrap()
                                        .child(
                                            std_button(
                                                "rm-empty-create",
                                                i18n::tr_zh_str("新增映射规则"),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.rm_new_rule_open = true;
                                                this.rm_editing_rule_id = None;
                                                this.ui_strings.remove("rm_editing_idx");
                                                this.rm_new_action_type = "key";
                                                this.rm_new_only_no_mod = false;
                                                this.rm_new_prog_hide = true;
                                                this.rm_new_prog_admin = false;
                                                this.ui_strings.insert("rm_new_prog_run_mode".into(), "activate_or_run".into());
                                                this.lazy_input(super::LazyInputSlot::RmFromKey)
                                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                                this.lazy_input(super::LazyInputSlot::RmToVal)
                                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                                lbl_empty_new.update(cx, |s, cx| s.set_value("", window, cx));
                                                cparam_empty_new.update(cx, |s, cx| s.set_value("", window, cx));
                                                ppath_empty_new.update(cx, |s, cx| s.set_value("", window, cx));
                                                pargs_empty_new.update(cx, |s, cx| s.set_value("", window, cx));
                                                pdir_empty_new.update(cx, |s, cx| s.set_value("", window, cx));
                                                cx.notify();
                                            })),
                                        )
                                        .when(active_tab == "key", |row| {
                                            row.child(
                                                std_button(
                                                    "rm-empty-example",
                                                    i18n::t_or(
                                                        "",
                                                        "试建示例：Insert -> Delete",
                                                        "Try Example: Insert -> Delete",
                                                    ),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("sparkles"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.rm_new_rule_open = true;
                                                    this.rm_editing_rule_id = None;
                                                    this.ui_strings.remove("rm_editing_idx");
                                                    this.rm_new_action_type = "key";
                                                    this.rm_new_only_no_mod = true;
                                                    this.rm_new_prog_hide = true;
                                                    this.rm_new_prog_admin = false;
                                                    this.ui_strings.insert("rm_new_prog_run_mode".into(), "activate_or_run".into());
                                                    this.lazy_input(super::LazyInputSlot::RmFromKey)
                                                        .update(cx, |s, cx| s.set_value("Insert", window, cx));
                                                    this.lazy_input(super::LazyInputSlot::RmToVal)
                                                        .update(cx, |s, cx| s.set_value("Delete", window, cx));
                                                    lbl_empty_ex.update(cx, |s, cx| {
                                                        s.set_value(
                                                            i18n::t_or_str("", "防误触改写键", "Prevent Insert overwrite"),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    cparam_empty_ex.update(cx, |s, cx| s.set_value("", window, cx));
                                                    ppath_empty_ex.update(cx, |s, cx| s.set_value("", window, cx));
                                                    pargs_empty_ex.update(cx, |s, cx| s.set_value("", window, cx));
                                                    pdir_empty_ex.update(cx, |s, cx| s.set_value("", window, cx));
                                                    cx.notify();
                                                })),
                                            )
                                        }),
                                )
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(active_rules.iter().enumerate().map(|(i, rule)| {
                                let rid = rule
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let trig = rule
                                    .get("trigger")
                                    .or_else(|| rule.get("key"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let ttype = rule
                                    .get("targetType")
                                    .and_then(Value::as_str)
                                    .unwrap_or("key")
                                    .to_string();
                                let ttype_static: &'static str = match ttype.as_str() {
                                    "combo" => "combo",
                                    "builtin" | "command" => "builtin",
                                    "program" => "program",
                                    "text" => "text",
                                    "disabled" => "disabled",
                                    _ => "key",
                                };
                                let tval_raw = rule
                                    .get("targetValue")
                                    .map(|v| {
                                        v.as_str()
                                            .map(String::from)
                                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                                            .unwrap_or_default()
                                    })
                                    .unwrap_or_default();
                                let cparam = rule
                                    .get("commandParam")
                                    .or_else(|| rule.get("builtinParam"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let prog_path = rule
                                    .pointer("/program/path")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(tval_raw.as_str())
                                    .to_string();
                                let prog_args = rule.pointer("/program/args").and_then(Value::as_str).unwrap_or("").to_string();
                                let prog_dir = rule.pointer("/program/workingDir").and_then(Value::as_str).unwrap_or("").to_string();
                                let prog_hide = rule.pointer("/program/hideWindow").and_then(Value::as_bool).unwrap_or(true);
                                let prog_admin = rule.pointer("/program/runAsAdmin").and_then(Value::as_bool).unwrap_or(false);
                                let prog_run_mode = normalize_prog_run_mode(
                                    rule.pointer("/program/runMode").and_then(Value::as_str),
                                );
                                let only_no_mod = rule.get("onlyWithoutModifiers").and_then(Value::as_bool).unwrap_or(false);
                                let label = rule.get("label").and_then(Value::as_str).unwrap_or("").trim().to_string();
                                let enabled = rule.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let target_summary = format_remap_target_summary(rule, &domains_for_list);
                                let show_label = !label.is_empty()
                                    && !label.eq_ignore_ascii_case(&tval_raw)
                                    && !label.eq_ignore_ascii_case(&target_summary);

                                let rules_sw = active_rules.clone();
                                let profs_sw = app_profiles.clone();
                                let rules_del = active_rules.clone();
                                let profs_del = app_profiles.clone();

                                let lbl_ed = rm_label_inp.clone();
                                let cparam_ed = rm_cmd_param_inp.clone();
                                let ppath_ed = rm_prog_path_inp.clone();
                                let pargs_ed = rm_prog_args_inp.clone();
                                let pdir_ed = rm_prog_dir_inp.clone();
                                let trig_ed = trig.clone();
                                let tval_ed = tval_raw.clone();
                                let label_ed = label.clone();

                                div()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(if active_tab == "caps" {
                                                kbd_combo(&format!("Caps+{trig}"), pal)
                                            } else if active_tab == "shortcut" {
                                                kbd_combo(&trig, pal)
                                            } else {
                                                kbd_cap(trig, pal)
                                            })
                                            .when(active_tab == "key" && only_no_mod, |r| r.child(micro_tag(i18n::tr_zh_str("仅单按"), false, pal)))
                                            .child(lucide_svg(icon_chevron_forward(), 13.0).text_color(pal.text_muted))
                                            .child(micro_tag(remap_target_type_label(&ttype), true, pal))
                                            .child(if ttype == "key" || ttype == "combo" {
                                                kbd_combo(&target_summary, pal).into_any_element()
                                            } else {
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("rm-rule-sum-{s_idx_now}-{tab_now}-{i}")),
                                                    target_summary,
                                                    crate::typography::TYPE_BODY,
                                                    FontWeight::SEMIBOLD,
                                                    if enabled { pal.text_primary } else { pal.text_muted },
                                                )
                                                .max_w(px(360.0))
                                                .into_any_element()
                                            })
                                            .when(ttype == "program" && prog_run_mode == "toggle_or_run", |r| {
                                                r.child(micro_tag(
                                                    i18n::t_or_str("", "显隐切换", "Toggle Window"),
                                                    false,
                                                    pal,
                                                ))
                                            })
                                            .when(ttype == "program" && prog_run_mode == "always_new", |r| {
                                                r.child(micro_tag(i18n::tr_zh_str("每次新建实例"), false, pal))
                                            })
                                            .when(ttype == "program" && prog_hide, |r| r.child(micro_tag(i18n::tr_zh_str("无黑框"), false, pal)))
                                            .when(ttype == "program" && prog_admin, |r| r.child(micro_tag(i18n::tr_zh_str("管理员"), false, pal)))
                                            .when(show_label, |r| {
                                                r.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("rm-rule-lbl-{s_idx_now}-{tab_now}-{i}")),
                                                        format!("· {label}"),
                                                        crate::typography::TYPE_CAPTION,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .max_w(px(280.0)),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                Switch::new(SharedString::from(format!("rm-sw-{s_idx_now}-{tab_now}-{i}")))
                                                    .checked(enabled)
                                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                                        let mut next = rules_sw.clone();
                                                        if let Some(obj) = next.get_mut(i).and_then(Value::as_object_mut) {
                                                            obj.insert("enabled".into(), json!(*next_en));
                                                        }
                                                        let patch = build_remap_rules_patch(s_idx_now, tab_now, next, &profs_sw);
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.updateSettings",
                                                            patch,
                                                            if *next_en { i18n::tr_zh_str("已启用该映射规则") } else { i18n::tr_zh_str("已停用该映射规则") },
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("rm-ed-{s_idx_now}-{tab_now}-{i}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("编辑此规则"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.rm_editing_rule_id = Some(if rid.is_empty() {
                                                        format!("idx-{i}")
                                                    } else {
                                                        rid.clone()
                                                    });
                                                    this.ui_strings.insert("rm_editing_idx".into(), i.to_string());
                                                    this.rm_new_rule_open = true;
                                                    this.rm_new_action_type = ttype_static;
                                                    this.rm_new_only_no_mod = only_no_mod;
                                                    this.rm_new_prog_hide = prog_hide;
                                                    this.rm_new_prog_admin = prog_admin;
                                                    this.ui_strings.insert("rm_new_prog_run_mode".into(), prog_run_mode.into());
                                                    this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value(trig_ed.clone(), window, cx));
                                                    this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(tval_ed.clone(), window, cx));
                                                    lbl_ed.update(cx, |s, cx| s.set_value(label_ed.clone(), window, cx));
                                                    cparam_ed.update(cx, |s, cx| s.set_value(cparam.clone(), window, cx));
                                                    ppath_ed.update(cx, |s, cx| s.set_value(prog_path.clone(), window, cx));
                                                    pargs_ed.update(cx, |s, cx| s.set_value(prog_args.clone(), window, cx));
                                                    pdir_ed.update(cx, |s, cx| s.set_value(prog_dir.clone(), window, cx));
                                                    this.scroll_main_to_top();
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                ctrl_flat_trash_button(
                                                    SharedString::from(format!("rm-del-{s_idx_now}-{tab_now}-{i}")),
                                                    i18n::tr_zh_str("删除规则"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = rules_del.clone();
                                                    if i < next.len() {
                                                        next.remove(i);
                                                    }
                                                    let patch = build_remap_rules_patch(s_idx_now, tab_now, next, &profs_del);
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        patch,
                                                        i18n::tr_zh_str("已删除该条映射规则"),
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }
}
