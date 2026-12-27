// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/hotkey_exclusion.rs — 单条全局热键按应用自动避让管理弹窗 (HotkeyExclusionModal)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 5. HotkeyExclusionModal — 单条全局热键按应用自动避让管理
    // ═════════════════════════════════════════════════════════════════════════
    fn save_single_hotkey_exclusions(
        &mut self,
        hotkey_name: &str,
        next_apps: Vec<String>,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        self.hotkey_ui.per_hotkey_exclusions
            .insert(hotkey_name.to_string(), next_apps.clone());
        // 同步更新内存热键列表里的 excludedApps 便于即刻显示数量
        for item in &mut self.hotkey_ui.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("excludedApps".into(), json!(next_apps));
                }
            }
        }
        self.invoke_host_action_and_refresh(
            "hotkey.setHotkeyExclusions",
            json!({ "name": hotkey_name, "apps": next_apps }),
            msg,
            "hotkeys",
            cx,
        );
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        cx.notify();
    }

    fn save_single_hotkey_fullscreen_exempt(
        &mut self,
        hotkey_name: &str,
        exempt: bool,
        cx: &mut Context<Self>,
    ) {
        // 乐观更新内存热键列表及兜底豁免集合，保障开关即点即响应
        for item in &mut self.hotkey_ui.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("userFullscreenExempt".into(), json!(exempt));
                    if exempt {
                        obj.insert("fullscreenExempt".into(), json!(true));
                    }
                }
            }
        }
        let mut next_list: Vec<String> = self
            .ui_values
            .get("_hk_fullscreen_exempt")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if exempt {
            if !next_list.iter().any(|n| n.eq_ignore_ascii_case(hotkey_name)) {
                next_list.push(hotkey_name.to_string());
                next_list.sort();
            }
        } else {
            next_list.retain(|n| !n.eq_ignore_ascii_case(hotkey_name));
        }
        self.ui_values
            .insert("_hk_fullscreen_exempt".into(), json!(next_list));
        let msg = if exempt {
            i18n::t_or_str(
                "",
                "已开启全屏游戏内强制生效",
                "Enabled forced activation in fullscreen games",
            )
        } else {
            i18n::t_or_str(
                "",
                "已恢复跟随全局全屏避让策略",
                "Restored default fullscreen game auto-yield policy",
            )
        };
        self.invoke_host_action_and_refresh(
            "hotkey.setFullscreenExempt",
            json!({ "name": hotkey_name, "exempt": exempt }),
            msg,
            "hotkeys",
            cx,
        );
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        cx.notify();
    }

    pub(super) fn render_hotkey_exclusion_modal(
        &mut self,
        hotkey_name: String,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        // 同步预热运行中窗口的真实软件图标到全局进程缓存（相同 URI O(1) 短路零重复解码）
        for w in &self.open_windows {
            if let (Some(proc_n), Some(uri)) = (
                w.get("processName").and_then(Value::as_str).map(str::trim),
                w.get("iconDataUrl").and_then(Value::as_str).map(str::trim),
            ) {
                if !proc_n.is_empty() && !uri.is_empty() && !is_tools3000_suite_process(proc_n) {
                    cache_process_icon_uri(proc_n, uri);
                }
            }
        }
        let i18n_ctx = i18n::current_settings_i18n();
        let disp_name = resolve_hotkey_display_name_i18n(&hotkey_name, &i18n_ctx);

        // 优先读 per_hotkey_exclusions，缺失时兜底读 hotkeys_list 中该条目的 excludedApps
        let mut apps: Vec<String> = self
            .hotkey_ui.per_hotkey_exclusions
            .get(&hotkey_name)
            .cloned()
            .unwrap_or_default();
        if apps.is_empty() {
            if let Some(arr) = self
                .hotkey_ui.hotkeys_list
                .iter()
                .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name.as_str()))
                .and_then(|it| it.get("excludedApps"))
                .and_then(Value::as_array)
            {
                apps = arr.iter().filter_map(Value::as_str).map(String::from).collect();
            }
        }

        let add_ph = i18n::t_or_str(
            "",
            "输入进程名（支持逗号/分号批量，如 Photoshop.exe;Code.exe）",
            "Enter process names (comma/semicolon-separated, e.g. Photoshop.exe;Code.exe)",
        );
        let add_inp = self.get_or_create_input(
            "hk-excl-add-input",
            &add_ph,
            window,
            cx,
        );
        let add_inp_btn = add_inp.clone();
        let hk_for_add = hotkey_name.clone();
        let hk_for_pick = hotkey_name.clone();
        let hk_for_fs = hotkey_name.clone();
        let hk_for_side = hotkey_name.clone();
        let hk_for_adv = hotkey_name.clone();
        let apps_for_add = apps.clone();
        let disp_for_pick = disp_name.clone();
        let user_fs_exempt = self.is_hotkey_user_fullscreen_exempt(&hotkey_name);
        let cur_shortcut = self
            .hotkey_ui.hotkeys_list
            .iter()
            .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name.as_str()))
            .and_then(|it| it.get("shortcut"))
            .and_then(Value::as_str)
            .or_else(|| {
                self.domains
                    .get("hotkeys")
                    .and_then(|h| h.get(&hotkey_name))
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
            .trim()
            .to_string();
        let sided_suggestion = super::super::sided_space_hotkey_suggestion(&cur_shortcut);
        let app_advisory = tools3000_settings_model::detect_mainstream_app_conflict(
            &cur_shortcut,
            self.is_hotkey_session_only(&hotkey_name),
        );
        let app_recommended = app_advisory.and_then(|_| {
            let occupied = self.collect_occupied_hotkey_strings(&hotkey_name);
            tools3000_settings_model::recommend_safe_hotkey_for_conflict(
                &hotkey_name,
                &cur_shortcut,
                &occupied,
            )
        });

        // 精选常用浏览器 / 开发工具 / 设计建模 / 热门游戏一键芯片
        let quick_presets: Vec<_> = COMMON_APP_PRESETS
            .iter()
            .filter(|p| matches!(p.category, "浏览器" | "开发工具" | "设计建模" | "热门游戏"))
            .collect();

        v_flex()
            .w_full()
            .h_full()
            .p(px(20.0))
            .gap(px(14.0))
            // 顶部栏（双击空白/标题区放大或还原）
            .child(
                attach_modal_header_double_click(
                    h_dir()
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
                            .gap(px(2.5))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .id("hk-excl-modal-title")
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .tooltip({
                                                let raw_hk = hotkey_name.clone();
                                                move |w, cx| {
                                                    let tip = fmt_bilingual(
                                                        "快捷键标识：{{id}}",
                                                        "Shortcut ID: {{id}}",
                                                        &[("id", &raw_hk)],
                                                    );
                                                    Tooltip::new(tip).build(w, cx)
                                                }
                                            })
                                            .child(fmt_bilingual(
                                                "单热键应用避让 · {{name}}",
                                                "Per-Shortcut App Exclusions · {{name}}",
                                                &[("name", &disp_name)],
                                            )),
                                    ),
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
                                        "当下列软件处于前台焦点时，自动让出此快捷键给目标软件，避免快捷键冲突",
                                        "Automatically yields this shortcut to the target app whenever any of the apps below is focused",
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
                        .child(self.render_modal_expand_button("hk-excl-expand", "modal_expanded", cx))
                        .child(
                            icon_button("close-hk-excl", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal_feedback.active_modal = None;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            // 添加输入框 + 从运行中窗口/预设拾取
            .child(
                h_dir()
                    .gap(px(7.0))
                    .items_center()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(200.0)).child(t3k_input(&add_inp, BTN_H_STANDARD).cleanable(true)))
                    .child(
                        std_button("hk-excl-add-btn", i18n::t_or("", "添加", "Add"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let raw = add_inp_btn.read(cx).value().trim().to_string();
                                let items = split_process_entries(&raw);
                                if items.is_empty() {
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "请先输入要避让的进程名（如 Photoshop.exe）",
                                            "Enter a process name to exclude (e.g. Photoshop.exe)",
                                        ),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let mut next = apps_for_add.clone();
                                for p in &items {
                                    if !next.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                                        next.push(p.clone());
                                    }
                                }
                                add_inp_btn.update(cx, |s, cx| s.set_value("", window, cx));
                                let joined = items.join(", ");
                                this.save_single_hotkey_exclusions(
                                    &hk_for_add,
                                    next,
                                    fmt_bilingual(
                                        "已添加避让进程：{{apps}}",
                                        "Added excluded apps: {{apps}}",
                                        &[("apps", &joined)],
                                    ),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("hk-excl-pick-win", i18n::t_or("", "从屏幕抓取 / 选择应用", "Pick from Screen / Apps"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("crosshair"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_window_picker_modal(
                                    format!("hotkey_excl:{hk_for_pick}"),
                                    fmt_bilingual(
                                        "为「{{name}}」选择要避让的应用",
                                        "Choose Excluded Apps for \"{{name}}\"",
                                        &[("name", &disp_for_pick)],
                                    ),
                                    cx,
                                );
                            })),
                    ),
            )
            // 可滚动内容：当前已排除进程芯片 + 常用游戏/IDE 快捷芯片（响应式高度防矮屏裁切）
            .child(
                div()
                    .id("hk-excl-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(820.0))
                            .mx_auto()
                            .when(rtl, |col| col.pl(px(6.0)))
                            .when(!rtl, |col| col.pr(px(6.0)))
                            .gap(px(14.0))
                            // 全屏游戏内强制生效豁免卡片（#357）
                            .child(
                                elevated_card(pal)
                                    .p(px(14.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_start_dir()
                                                    .gap(px(3.5))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                lucide_svg("gamepad-2", 14.5)
                                                                    .flex_shrink_0()
                                                                    .text_color(if user_fs_exempt {
                                                                        pal.success
                                                                    } else {
                                                                        pal.text_secondary
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(i18n::t_or(
                                                                        "",
                                                                        "全屏游戏内仍强制生效",
                                                                        "Force Active in Fullscreen Games",
                                                                    )),
                                                            )
                                                            .when(user_fs_exempt, |r| {
                                                                r.child(status_pill(
                                                                    pal.success,
                                                                    i18n::t_or("", "全屏强制生效", "Active in Fullscreen"),
                                                                    pal,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .line_height(crate::typography::spx(18.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "开启后，即使前台为全屏或无边框游戏（含 F1 等裸单键），此快捷键也绝不自动避让；请勿与游戏核心操作键冲突",
                                                                "When enabled, this shortcut never auto-yields in fullscreen or borderless games (including bare keys like F1); avoid conflicting with core game controls",
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("hk-excl-fs-exempt-sw")
                                                    .checked(user_fs_exempt)
                                                    .on_change(cx.listener(move |this, next, _, cx| {
                                                        this.save_single_hotkey_fullscreen_exempt(
                                                            &hk_for_fs,
                                                            *next,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // 主流应用黄金快捷键冲突预警与一键安全换键建议
                            .when_some(app_advisory, |col, adv| {
                                let detail = i18n::t_str(adv.detail_key);
                                let rec_opt = app_recommended.clone();
                                col.child(
                                    elevated_card(pal)
                                        .p(px(14.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(180.0))
                                                        .items_start_dir()
                                                        .gap(px(2.5))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("triangle-alert", 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(pal.warning),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(i18n::t_str("hotkeys.advisoryModalTitle")),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .line_height(crate::typography::spx(18.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.warning)
                                                                .child(detail),
                                                        ),
                                                )
                                                .when_some(rec_opt, |row_el, rec_combo| {
                                                    let btn_lbl = i18n::t_str("hotkeys.switchToRecommended")
                                                        .replace("{{combo}}", &rec_combo);
                                                    let apply_combo = rec_combo.clone();
                                                    row_el.child(
                                                        std_button(
                                                            "hk-excl-adv-btn",
                                                            btn_lbl,
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.apply_hotkey_binding(
                                                                &hk_for_adv,
                                                                &apply_combo,
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                }),
                                        ),
                                )
                            })
                            // 未限定左右侧别的 Alt+Space / Ctrl+Space 一键切左侧修饰键提示（#316）
                            .when_some(sided_suggestion, |col, (target_combo, lbl_zh, lbl_en)| {
                                col.child(
                                    elevated_card(pal)
                                        .p(px(14.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(180.0))
                                                        .items_start_dir()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "修饰键左右侧别快捷优化",
                                                                    "Modifier Side Optimization",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .line_height(crate::typography::spx(18.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "当前绑定未区分左右修饰键，容易与输入法或系统窗口菜单撞车，可一键限定仅左侧触发",
                                                                    "Current binding matches both left and right modifiers; restrict to the left side to reduce IME or menu conflicts",
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    std_button(
                                                        "hk-excl-sided-btn",
                                                        i18n::t_or("", lbl_zh, lbl_en),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.apply_hotkey_binding(
                                                            &hk_for_side,
                                                            target_combo,
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                elevated_card(pal)
                                    .p(px(14.0))
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(fmt_bilingual(
                                                        "已配置避让进程 ({{count}})",
                                                        "Excluded Processes ({{count}})",
                                                        &[("count", &apps.len().to_string())],
                                                    )),
                                            )
                                            .when(!apps.is_empty(), |r| {
                                                let hk_clr = hotkey_name.clone();
                                                r.child(
                                                    std_button("hk-excl-clear-all", i18n::t_or("", "全部清空", "Clear All"), BTN_H_COMPACT)
                                                        .ghost()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.save_single_hotkey_exclusions(
                                                                &hk_clr,
                                                                Vec::new(),
                                                                i18n::t_or_str("", "已清空该热键的全部应用避让规则", "Cleared all app exclusions for this shortcut"),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(if apps.is_empty() {
                                        div()
                                            .w_full()
                                            .py(px(8.0))
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "暂无专属避让进程；该热键在全部非全局黑名单应用中均正常生效",
                                                "No per-shortcut exclusions configured; this shortcut works in all apps not in the global blocklist",
                                            ))
                                            .into_any_element()
                                    } else {
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(apps.iter().enumerate().map(|(i, app)| {
                                                let app_rm = app.clone();
                                                let hk_rm = hotkey_name.clone();
                                                let cur_apps = apps.clone();
                                                let icon_el = app_icon_badge(
                                                    get_cached_process_icon(app),
                                                    app_icon_for_process(app),
                                                    14.0,
                                                    pal.text_secondary,
                                                );
                                                removable_entity_chip_with_icon(
                                                    SharedString::from(format!("hk-excl-rm-{i}")),
                                                    icon_el,
                                                    app.clone(),
                                                    i18n::t_or("", "移除避让进程", "Remove excluded process"),
                                                    pal,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let mut next = cur_apps.clone();
                                                        next.retain(|a| !a.eq_ignore_ascii_case(&app_rm));
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_rm,
                                                            next,
                                                            fmt_bilingual(
                                                                "已移除避让进程：{{app}}",
                                                                "Removed excluded process: {{app}}",
                                                                &[("app", &app_rm)],
                                                            ),
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }))
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                v_flex()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "常见开发 / 设计 / 游戏软件一键切换", "Quick Toggle Common Dev / Design / Game Apps")),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(quick_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                let preset_procs = split_process_entries(preset.process);
                                                let all_added = !preset_procs.is_empty()
                                                    && preset_procs
                                                        .iter()
                                                        .all(|pp| apps.iter().any(|a| a.eq_ignore_ascii_case(pp)));
                                                let hk_q = hotkey_name.clone();
                                                let cur_apps = apps.clone();
                                                let lbl = i18n::t_or_str("", preset.label, app_preset_label_en(preset.label));
                                                let lbl_click = lbl.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("hk-excl-qp-{pi}")),
                                                    lbl,
                                                    all_added,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = cur_apps.clone();
                                                    if all_added {
                                                        next.retain(|a| !preset_procs.iter().any(|pp| a.eq_ignore_ascii_case(pp)));
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_q,
                                                            next,
                                                            fmt_bilingual(
                                                                "已取消避让：{{app}}",
                                                                "Removed exclusion: {{app}}",
                                                                &[("app", &lbl_click)],
                                                            ),
                                                            cx,
                                                        );
                                                    } else {
                                                        for pp in &preset_procs {
                                                            if !next.iter().any(|a| a.eq_ignore_ascii_case(pp)) {
                                                                next.push(pp.clone());
                                                            }
                                                        }
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_q,
                                                            next,
                                                            fmt_bilingual(
                                                                "已一键加入避让：{{app}}",
                                                                "Added exclusion: {{app}}",
                                                                &[("app", &lbl_click)],
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                            })),
                                    ),
                            ),
                    ),
            )
            // 底部栏
            .child(
                h_dir()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(status_pill(
                        if apps.is_empty() { pal.text_muted } else { pal.accent },
                        fmt_bilingual(
                            "当前避让 {{count}} 个进程",
                            "{{count}} excluded processes",
                            &[("count", &apps.len().to_string())],
                        ),
                        pal,
                    ))
                    .child(
                        std_button("hk-excl-done", i18n::t_or("", "完成", "Done"), BTN_H_STANDARD)
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal_feedback.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
    }
}
