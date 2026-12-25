// ─────────────────────────────────────────────────────────────────────────────
// settings_system/hotkeys.rs — 快捷键中心与功能内上下文快捷键工作台 (hotkeys)
// ─────────────────────────────────────────────────────────────────────────────

use std::rc::Rc;

use crate::filter_bar::{FacetBarMode, FacetDimensionSpec, FacetOptionSpec, FacetTone};
use super::*;

/// 将 HotkeyDomainSpec.icon 映射为 assets_icons.rs 真实内置图标名
fn hotkey_domain_icon(raw_icon: &str) -> &'static str {
    match raw_icon {
        "clipboard" => "clipboard-list",
        "zap" => "zap",
        "scan-text" => "scan-text",
        "video" => "video",
        "folder-open" => "folder-open",
        "layout-grid" => "layout-grid",
        "mouse" => "mouse",
        _ => "command",
    }
}

fn hotkey_domain_key(id: HotkeyDomainId) -> &'static str {
    match id {
        HotkeyDomainId::Core => "core",
        HotkeyDomainId::PasteQueue => "paste_queue",
        HotkeyDomainId::PinOcr => "pin_ocr",
        HotkeyDomainId::Recording => "recording",
        HotkeyDomainId::Dialog => "dialog",
        HotkeyDomainId::WindowManager => "window_manager",
        HotkeyDomainId::Input => "input",
    }
}

/// 常态常显的应用避让盾牌触发器（彻底修复“幽灵避让按钮”未悬停不可见暗坑）：
/// - 未配置避让（空态）：常态常显淡雅轮廓盾牌按钮 + 清晰 Tooltip，整行悬停时柔和提亮；
/// - 已配置避让（count > 0）：直接复用 `ui_primitives::hotkey_exclusion_trigger` 高亮强调色带数字微胶囊。
fn render_visible_hotkey_exclusion_trigger(
    id: impl Into<ElementId>,
    row_group: SharedString,
    excluded_apps: &[String],
    pal: GpuiPalette,
) -> Stateful<Div> {
    if !excluded_apps.is_empty() {
        return hotkey_exclusion_trigger(id, row_group, excluded_apps, pal);
    }
    let tip = format_hotkey_exclusion_tooltip(excluded_apps);
    div()
        .id(id)
        .size(crate::typography::spx(26.0))
        .flex_shrink_0()
        .rounded(crate::typography::spx(R_CONTROL))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .opacity(0.76)
        .text_color(pal.text_muted)
        .group_hover(row_group, move |s| s.opacity(1.0).border_color(pal.border_subtle))
        .hover(move |s| {
            s.opacity(1.0)
                .bg(pal.wash)
                .border_color(pal.border_strong)
                .text_color(pal.text_primary)
        })
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(
            lucide_svg("shield", crate::typography::scale_dim(13.5))
                .text_color(pal.text_muted),
        )
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 快捷键中心工作台 (hotkeys) — 全中文译名 + 7 域 + 7 维筛选 + 单热键排除 + 7 项上下文快捷键
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_hotkeys_page(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "hk-search",
            &i18n::tr_zh_str("搜索中文功能名、快捷键组合（如 Alt+Q）或英文键名..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_ascii_lowercase();
        let health_filter = self
            .ui_strings
            .get("hk_health_filter")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let fullscreen_mode = self.current_fullscreen_mode();

        // 结构化热键列表（离线时降级读取 domains["hotkeys"]）
        #[derive(Clone)]
        struct HotkeyRowData {
            raw_name: String,
            display_name: String,
            shortcut: String,
            conflict: bool,
            conflict_internal: bool,
            conflict_with: String,
            session_only: bool,
            user_fullscreen_exempt: bool,
        }

        let raw_items: Vec<Value> = if !self.hotkeys_list.is_empty() {
            self.hotkeys_list.clone()
        } else if let Some(obj) = self.domains.get("hotkeys").and_then(Value::as_object) {
            obj.iter()
                .map(|(k, v)| json!({ "name": k, "shortcut": v.as_str().unwrap_or("") }))
                .collect()
        } else {
            Vec::new()
        };

        let all_hk_rows: Vec<HotkeyRowData> = raw_items
            .iter()
            .filter_map(|item| {
                let raw_name = item.get("name").and_then(Value::as_str)?.trim().to_string();
                if raw_name.is_empty() {
                    return None;
                }
                let shortcut = item
                    .get("shortcut")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let registered = item.get("registered").and_then(Value::as_bool);
                let armed = item.get("armed").and_then(Value::as_bool).unwrap_or(true);
                let raw_conflict = item.get("conflict").and_then(Value::as_bool).unwrap_or(false)
                    || self.hotkey_conflicts.contains_key(&raw_name);
                let conflict_type = item
                    .get("conflictType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let conflict_internal = conflict_type.eq_ignore_ascii_case("internal");
                let unregistered_external = registered == Some(false) && !shortcut.is_empty() && armed;
                let conflict_external = conflict_type.eq_ignore_ascii_case("external")
                    || (!conflict_internal && (unregistered_external || raw_conflict));
                let conflict = conflict_internal || conflict_external;
                let mut conflict_with = item
                    .get("conflictWith")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| self.hotkey_conflicts.get(&raw_name).cloned())
                    .unwrap_or_default();
                if conflict_external && conflict_with.trim().is_empty() {
                    conflict_with = i18n::tr_zh_str("已被其他系统或第三方程序占用");
                }
                let session_only_flag = item.get("sessionOnly").and_then(Value::as_bool).unwrap_or(false);
                let session_only = !shortcut.is_empty() && !conflict && (!armed || session_only_flag);
                let display_name = i18n::t_or_str(
                    "",
                    &resolve_hotkey_display_name(&raw_name, true),
                    &resolve_hotkey_display_name(&raw_name, false),
                );
                let user_fullscreen_exempt = self.is_hotkey_user_fullscreen_exempt(&raw_name);
                Some(HotkeyRowData {
                    raw_name,
                    display_name,
                    shortcut,
                    conflict,
                    conflict_internal,
                    conflict_with,
                    session_only,
                    user_fullscreen_exempt,
                })
            })
            .collect();

        // 7 维健康统计计数
        let cnt_all_global = all_hk_rows.len();
        let cnt_active = all_hk_rows
            .iter()
            .filter(|r| !r.shortcut.is_empty() && !r.conflict && !r.session_only)
            .count();
        let cnt_session = all_hk_rows.iter().filter(|r| r.session_only).count();
        let cnt_conf_int = all_hk_rows.iter().filter(|r| r.conflict && r.conflict_internal).count();
        let cnt_conf_ext = all_hk_rows.iter().filter(|r| r.conflict && !r.conflict_internal).count();
        let cnt_unbound = all_hk_rows.iter().filter(|r| r.shortcut.is_empty()).count();
        let cnt_contextual = 7usize;

        // 按 7 域统计实时条数（全局热键 + 同域功能内快捷键）
        let mut domain_counts: HashMap<&'static str, usize> = HashMap::new();
        for (dom_spec, rows) in group_hotkey_names(&all_hk_rows, |r| &r.raw_name) {
            *domain_counts.entry(hotkey_domain_key(dom_spec.id)).or_insert(0) += rows.len();
        }
        for dk in ["core", "pin_ocr", "pin_ocr", "pin_ocr", "dialog", "dialog", "dialog"] {
            *domain_counts.entry(dk).or_insert(0) += 1;
        }

        let mut domain_options = vec![FacetOptionSpec::always(
            "all",
            i18n::t_or("filterBar.allDomains", "全部功能域", "All domains"),
            Some(cnt_all_global + cnt_contextual),
        )];
        for spec in HOTKEY_DOMAIN_SPECS {
            let dk = hotkey_domain_key(spec.id);
            let cnt = domain_counts.get(dk).copied().unwrap_or(0);
            domain_options.push(FacetOptionSpec::when_non_empty(
                dk,
                i18n::t_or("", spec.title_zh, spec.title_en),
                cnt,
            ));
        }

        let facet_dims = vec![
            FacetDimensionSpec::new(
                "health",
                i18n::t_or("filterBar.dimStatus", "状态", "Status"),
                "all",
                health_filter.clone(),
                vec![
                    FacetOptionSpec::always(
                        "all",
                        i18n::tr_zh("全部"),
                        Some(cnt_all_global + cnt_contextual),
                    ),
                    FacetOptionSpec::alert(
                        "conflict_internal",
                        i18n::tr_zh("内部冲突"),
                        cnt_conf_int,
                        FacetTone::Danger,
                    ),
                    FacetOptionSpec::alert(
                        "conflict_external",
                        i18n::t_or("filterBar.externalConflict", "外部冲突", "External conflict"),
                        cnt_conf_ext,
                        FacetTone::Danger,
                    ),
                    FacetOptionSpec::when_non_empty("active", i18n::tr_zh("生效中"), cnt_active),
                    FacetOptionSpec::when_non_empty(
                        "session_only",
                        i18n::tr_zh("仅会话生效"),
                        cnt_session,
                    )
                    .with_tone(FacetTone::Warning),
                    FacetOptionSpec::when_non_empty("unbound", i18n::tr_zh("未绑定"), cnt_unbound),
                    FacetOptionSpec::when_non_empty(
                        "contextual",
                        i18n::tr_zh("功能内快捷键"),
                        cnt_contextual,
                    ),
                ],
            ),
            FacetDimensionSpec::new(
                "domain",
                i18n::t_or("filterBar.dimDomain", "功能域", "Domain"),
                "all",
                self.hotkey_filter_domain,
                domain_options,
            ),
        ];

        let mut facet_ui = self.build_page_facet_bar(
            "hotkeys",
            facet_dims,
            FacetBarMode::ExceptionOnlyWithMenu,
            BTN_H_COMPACT,
            pal,
            cx,
            Rc::new(|dim_id, val, this, _window, cx| {
                match dim_id {
                    "health" => {
                        this.ui_strings.insert("hk_health_filter".into(), val);
                    }
                    "domain" => {
                        this.hotkey_filter_domain = HOTKEY_DOMAIN_SPECS
                            .iter()
                            .map(|s| hotkey_domain_key(s.id))
                            .find(|&k| k == val.as_str())
                            .unwrap_or("all");
                    }
                    _ => {}
                }
                cx.notify();
            }),
        );

        // 过滤全局热键并按 SSOT 7 域分组
        let filtered_hk: Vec<HotkeyRowData> = all_hk_rows
            .into_iter()
            .filter(|r| match health_filter.as_str() {
                "active" => !r.shortcut.is_empty() && !r.conflict && !r.session_only,
                "session_only" => r.session_only,
                "conflict_internal" => r.conflict && r.conflict_internal,
                "conflict_external" => r.conflict && !r.conflict_internal,
                "unbound" => r.shortcut.is_empty(),
                "contextual" => false,
                _ => true,
            })
            .filter(|r| {
                if query.is_empty() {
                    return true;
                }
                r.display_name.to_ascii_lowercase().contains(&query)
                    || r.raw_name.to_ascii_lowercase().contains(&query)
                    || r.shortcut.to_ascii_lowercase().contains(&query)
            })
            .collect();

        let grouped = group_hotkey_names(&filtered_hk, |r| &r.raw_name);
        let show_contextual = health_filter == "all" || health_filter == "contextual";

        let mut root = v_flex()
            .gap(px(14.0))
            // 1. 顶部搜索 + 极简「筛选」Portal 下拉 + 全局操作条（常态 0 胶囊墙，问题出现自动浮现）
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(460.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .child(t3k_input(&search_inp, BTN_H_COMPACT).cleanable(true)),
                            )
                            .when_some(facet_ui.trigger.take(), |bar, el| bar.child(el)),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("hk-reload-btn", i18n::tr_zh_str("重新检测冲突"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into("_hotkeys", "hotkey.reconcile", json!({}), cx);
                                        this.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
                                        this.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                                        this.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                                        this.toast_text = Some((i18n::tr_zh_str("已重新扫描全部全局热键注册状态"), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("hk-open-gexcl-pick", i18n::tr_zh_str("从屏幕抓取 / 排除应用"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "global_excl",
                                            i18n::tr_zh_str("选择全局热键免打扰进程"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 2. 按需浮现的异常诊断与当前激活筛选条（常态健康且未筛选时 0 像素隐身）
            .when_some(facet_ui.signal_strip.take(), |col, el| col.child(el));

        // 4. 7 域有序分组全局热键卡片（自然流式随外层主页面滚动，无固定高度二次滚动框）
        if health_filter != "contextual" {
            let mut rendered_groups = 0usize;
            for (dom_spec, rows) in grouped {
                let dk = hotkey_domain_key(dom_spec.id);
                if self.hotkey_filter_domain != "all" && self.hotkey_filter_domain != dk {
                    continue;
                }
                rendered_groups += 1;
                let dom_icon = hotkey_domain_icon(dom_spec.icon);

                root = root
                    .child(
                        h_dir()
                            .pt(px(4.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg(dom_icon, 13.5).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(format!("{} ({})", i18n::t_or_str("", dom_spec.title_zh, dom_spec.title_en), rows.len())),
                            ),
                    )
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            .children(rows.into_iter().enumerate().map(|(i, row)| {
                                let raw_name = row.raw_name.clone();
                                let rec_name = raw_name.clone();
                                let clr_name = raw_name.clone();
                                let excl_name = raw_name.clone();
                                let side_name = raw_name.clone();
                                let is_recording = self.recording_hotkey.as_deref() == Some(raw_name.as_str());
                                let show_bare_single_hint = !row.shortcut.is_empty()
                                    && !is_recording
                                    && !row.user_fullscreen_exempt
                                    && super::super::is_bare_single_key_hotkey(&row.shortcut)
                                    && !fullscreen_mode.eq_ignore_ascii_case("off");
                                let sided_suggestion = if !row.shortcut.is_empty() && !is_recording {
                                    super::super::sided_space_hotkey_suggestion(&row.shortcut)
                                } else {
                                    None
                                };
                                let app_advisory = if !row.shortcut.is_empty()
                                    && !is_recording
                                    && !row.conflict
                                {
                                    tools3000_settings_model::detect_mainstream_app_conflict(
                                        &row.shortcut,
                                        row.session_only,
                                    )
                                } else {
                                    None
                                };
                                let app_recommended = app_advisory.and_then(|_| {
                                    let occupied = self.collect_occupied_hotkey_strings(&raw_name);
                                    tools3000_settings_model::recommend_safe_hotkey_for_conflict(
                                        &raw_name,
                                        &row.shortcut,
                                        &occupied,
                                    )
                                });
                                let adv_name = raw_name.clone();
                                let excl_apps: Vec<String> = self
                                    .per_hotkey_exclusions
                                    .get(&raw_name)
                                    .cloned()
                                    .unwrap_or_default();
                                let supports_excl = hotkey_supports_app_exclusion(&raw_name);
                                let row_group = SharedString::from(format!("hk-row-{raw_name}"));

                                h_dir()
                                    .group(row_group.clone())
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(52.0))
                                    .px(px(16.0))
                                    .py(px(8.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .gap(px(3.0))
                                            .child(
                                                h_dir()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("hk-name-{raw_name}")),
                                                        row.display_name.clone(),
                                                        13.0,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    ))
                                                    .when(row.user_fullscreen_exempt, |r| {
                                                        r.child(status_pill(
                                                            pal.success,
                                                            i18n::t_or("", "全屏强制生效", "Active in Fullscreen"),
                                                            pal,
                                                        ))
                                                    })
                                                    .when(row.session_only, |r| {
                                                        r.child(status_pill(pal.warning, i18n::tr_zh_str("仅会话生效"), pal))
                                                    })
                                                    .when(app_advisory.is_some(), |r| {
                                                        r.child(status_pill(
                                                            pal.warning,
                                                            i18n::t_str("hotkeys.appConflictBadge"),
                                                            pal,
                                                        ))
                                                    })
                                                    .when(row.conflict, |r| {
                                                        r.child(status_pill(
                                                            pal.danger,
                                                            if row.conflict_internal {
                                                                i18n::tr_zh_str("内部冲突")
                                                            } else {
                                                                i18n::tr_zh_str("外部占用")
                                                            },
                                                            pal,
                                                        ))
                                                    }),
                                            )
                                            .when(show_bare_single_hint, |c| {
                                                c.child(
                                                    h_dir()
                                                        .gap(px(4.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("info", 12.0)
                                                                .flex_shrink_0()
                                                                .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "裸单键在全屏游戏中默认避让；如需游戏内生效可点右侧避让按钮勾选豁免或改用组合键",
                                                                    "Bare single keys yield in fullscreen games by default; open the exclusion button to exempt it or use a combo key",
                                                                )),
                                                        ),
                                                )
                                            })
                                            .when_some(
                                                if matches!(self.view_mode, SettingsViewMode::Advanced) {
                                                    sided_suggestion
                                                } else {
                                                    None
                                                },
                                                |c, (target_combo, lbl_zh, lbl_en)| {
                                                c.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "未限定左右侧别，可切换为：",
                                                                    "Unsided modifier; switch to:",
                                                                )),
                                                        )
                                                        .child(
                                                            selectable_chip(
                                                                SharedString::from(format!("hk-sys-side-{raw_name}")),
                                                                i18n::t_or_str("", lbl_zh, lbl_en),
                                                                false,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.apply_hotkey_binding(&side_name, target_combo, cx);
                                                            })),
                                                        ),
                                                )
                                            })
                                            .when_some(app_advisory, |c, adv| {
                                                let detail = i18n::t_str(adv.detail_key);
                                                let rec_opt = app_recommended.clone();
                                                let target_hk = adv_name.clone();
                                                c.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            lucide_svg("triangle-alert", 12.0)
                                                                .flex_shrink_0()
                                                                .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.warning)
                                                                .child(detail),
                                                        )
                                                        .when_some(rec_opt, |row_el, rec_combo| {
                                                            let chip_lbl = i18n::t_str("hotkeys.switchToRecommended")
                                                                .replace("{{combo}}", &rec_combo);
                                                            let apply_combo = rec_combo.clone();
                                                            row_el.child(
                                                                selectable_chip(
                                                                    SharedString::from(format!("hk-sys-adv-{raw_name}")),
                                                                    chip_lbl,
                                                                    false,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.apply_hotkey_binding(&target_hk, &apply_combo, cx);
                                                                })),
                                                            )
                                                        }),
                                                )
                                            })
                                            .when(row.conflict && !row.conflict_with.is_empty(), |c| {
                                                c.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("hk-conf-{raw_name}")),
                                                        i18n::tr_zh_fmt_str("冲突对象：{{v1}}", &[("v1", &format!("{}", row.conflict_with))]),
                                                        11.8,
                                                        FontWeight::MEDIUM,
                                                        pal.danger,
                                                    )
                                                    .w_full(),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .child(
                                                        hotkey_recorder_slot(
                                                            SharedString::from(format!("hk-rec-{raw_name}")),
                                                            is_recording,
                                                            row.conflict,
                                                            pal,
                                                        )
                                                        .tooltip(|w, cx| {
                                                            Tooltip::new(i18n::tr_zh_str("点击录制或修改全局快捷键")).build(w, cx)
                                                        })
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            if is_recording {
                                                                this.cancel_hotkey_recording(cx);
                                                            } else {
                                                                this.begin_hotkey_recording(rec_name.clone(), window, cx);
                                                            }
                                                        }))
                                                        .child(if is_recording {
                                                            sys_hotkey_recording_prompt(i18n::tr_zh_str("请按下组合键..."), pal)
                                                                .into_any_element()
                                                        } else if row.shortcut.is_empty() {
                                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未绑定 · 点击录制"), pal)
                                                                .into_any_element()
                                                        } else {
                                                            kbd_combo(&row.shortcut, pal).into_any_element()
                                                        }),
                                                    ),
                                            )
                                            // 右对齐固定宽度「避让应用」操作轨（常态常显淡雅轮廓，已配置高亮带数字）
                                            .child(
                                                h_dir()
                                                    .w(px(HOTKEY_EXCLUSION_RAIL_WIDTH_PX))
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(supports_excl, |slot| {
                                                        slot.child(
                                                            render_visible_hotkey_exclusion_trigger(
                                                                SharedString::from(format!("hk-excl-{raw_name}")),
                                                                row_group.clone(),
                                                                &excl_apps,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.open_hotkey_exclusion_modal(excl_name.clone(), cx);
                                                            })),
                                                        )
                                                    }),
                                            )
                                            .child(if !row.shortcut.is_empty() {
                                                sys_flat_trash_button(
                                                    SharedString::from(format!("hk-clr-{raw_name}")),
                                                    i18n::tr_zh_str("清空此快捷键"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_hotkey_binding(&clr_name, "", cx);
                                                }))
                                                .into_any_element()
                                            } else {
                                                div().w(px(26.0)).flex_shrink_0().into_any_element()
                                            }),
                                    )
                            })),
                    );
            }

            if rendered_groups == 0 {
                if facet_ui.plan.active_filter_count > 0 && query.is_empty() {
                    root = root.child(facet_ui.render_empty_banner(pal));
                } else {
                    root = root.child(
                        elevated_card(pal)
                            .p(px(24.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("当前筛选条件下暂无匹配的全局快捷键")),
                            ),
                    );
                }
            }
        }

        // 5. 独立功能内上下文快捷键卡片（与上方 7 域筛选联动过滤）
        if show_contextual {
            if let Some(ctx_el) = self.render_contextual_hotkeys_card(
                pal,
                &query,
                self.hotkey_filter_domain,
                health_filter == "contextual",
                cx,
            ) {
                root = root.child(ctx_el);
            }
        }

        // 6. 单层精致折叠式全局免打扰排除应用名单（消除双层套娃卡片）
        root.child(
            elevated_card(pal)
                .p(px(14.0))
                .gap(px(10.0))
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("shield", 14.5).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("全局免打扰排除应用名单")),
                                )
                                .child(status_pill(
                                    pal.text_muted,
                                    i18n::tr_zh_fmt_str("{{count}} 个进程", &[("count", &format!("{}", self.global_exclusions.len()))]),
                                    pal,
                                )),
                        )
                        .child(
                            std_button(
                                "hk-toggle-gexcl",
                                if self.hotkey_exclusions_open { i18n::tr_zh_str("收起名单") } else { i18n::tr_zh_str("展开编辑") },
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon(if self.hotkey_exclusions_open {
                                "chevron-down"
                            } else {
                                icon_chevron_forward()
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hotkey_exclusions_open = !this.hotkey_exclusions_open;
                                cx.notify();
                            })),
                        ),
                )
                .when(self.hotkey_exclusions_open, |col| {
                    col.child(flat_divider(pal))
                        .child(self.render_global_exclusions_body(pal, true, cx))
                }),
        )
    }

    /// 独立渲染 7 项功能内上下文快捷键（与 7 域筛选严格联动过滤）
    fn render_contextual_hotkeys_card(
        &self,
        pal: GpuiPalette,
        query: &str,
        domain_filter: &str,
        show_empty_placeholder: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        struct InlineCtxKey {
            setting_id: &'static str,
            title: String,
            desc: String,
            badge: String,
            domains: &'static [&'static str],
        }

        let inline_specs = [
            InlineCtxKey {
                setting_id: "cap-sc-pin",
                title: i18n::tr_zh_str("截图选区内 · 贴图置顶"),
                desc: i18n::tr_zh_str("在拉起截图框选状态中直接将选区生成桌面置顶贴图"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-ocr",
                title: i18n::tr_zh_str("截图选区内 · 离线 OCR 识字"),
                desc: i18n::tr_zh_str("在截图选区中一键拉起离线文本识别并复制结果"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-translate",
                title: i18n::tr_zh_str("截图选区内 · 划区翻译"),
                desc: i18n::tr_zh_str("在截图选区中对选中文字实时进行双语对照翻译"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-qrcode",
                title: i18n::tr_zh_str("截图选区内 · 二维码识别"),
                desc: i18n::tr_zh_str("直接解码截图选区内的二维码 / 条码内容"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-scroll",
                title: i18n::tr_zh_str("截图选区内 · 滚动长截图"),
                desc: i18n::tr_zh_str("在截图选区中直接切入自动滚动长图拼接模式"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core"],
            },
        ];

        let domain_matches = |doms: &[&str]| -> bool {
            domain_filter == "all" || doms.contains(&domain_filter)
        };

        // 单一事实源 (SSOT)：严格从 settings_model::schema `cap-reg-key` 读取与 C++ CaptureRegionHistory
        // 100% 对齐的 5 项合法选项（R / ` / F2 / F4 / ""禁用），彻底杜绝手写伪选项导致点击无效或禁用不高亮
        let reg_history_def = find_setting_by_id("cap-reg-key");
        let reg_history_choices = reg_history_def.map(|d| d.choices).unwrap_or(&[]);

        let cur_setting_str = |setting_id: &str| -> (String, String) {
            if let Some(def) = find_setting_by_id(setting_id) {
                let dft = default_value(def)
                    .as_str()
                    .map(String::from)
                    .unwrap_or_default();
                let resolved = resolve_domain_value(&self.domains, def);
                let cur = resolved
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| dft.clone());
                (cur, dft)
            } else {
                (String::new(), String::new())
            }
        };

        let (reg_cur, _) = cur_setting_str("cap-reg-key");
        let (srch_prev_cur, srch_prev_dft) = cur_setting_str("srch-preview-sc");
        let srch_target = "setting:srch-preview-sc".to_string();
        let srch_recording = self.inline_hotkey_target.as_deref() == Some(srch_target.as_str());

        let matches_query = |t: &str, d: &str, sc: &str| -> bool {
            query.is_empty()
                || t.to_ascii_lowercase().contains(query)
                || d.to_ascii_lowercase().contains(query)
                || sc.to_ascii_lowercase().contains(query)
        };

        let mut rows: Vec<gpui_kit::AnyElement> = Vec::new();
        for spec in inline_specs {
            if !domain_matches(spec.domains) {
                continue;
            }
            let (cur, dft) = cur_setting_str(spec.setting_id);
            if !matches_query(&spec.title, &spec.desc, &cur) {
                continue;
            }
            let target_key = format!("setting:{}", spec.setting_id);
            let is_rec = self.inline_hotkey_target.as_deref() == Some(target_key.as_str());
            let sid = spec.setting_id;
            let dft_reset = dft.clone();
            let modified = !dft.is_empty() && cur != dft;
            let idx = rows.len();

            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        SharedString::from(format!("ctx-title-{sid}")),
                                        spec.title.clone(),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.accent, spec.badge.clone(), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    SharedString::from(format!("ctx-desc-{sid}")),
                                    spec.desc.clone(),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            SharedString::from(format!("ctx-hk-{sid}")),
                                            is_rec,
                                            false,
                                            pal,
                                        )
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::t_or_str(
                                                "",
                                                "点击录制键盘键、鼠标中键或侧键 (Esc 取消)",
                                                "Click to record key, middle click, or mouse X1/X2 (Esc to cancel)",
                                            ))
                                            .build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if is_rec {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_inline_hotkey_recording(target_key.clone(), true, window, cx);
                                            }
                                        }))
                                        .child(if is_rec {
                                            sys_hotkey_recording_prompt(
                                                i18n::t_or_str("", "请按键 / 鼠标中键 / 侧键...", "Press key / Middle / X1 / X2..."),
                                                pal,
                                            )
                                            .into_any_element()
                                        } else if cur.is_empty() {
                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未设置 · 点击录制"), pal).into_any_element()
                                        } else {
                                            kbd_combo(&cur, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("ctx-rst-{sid}")),
                                        i18n::tr_zh_str("恢复默认"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(def) = find_setting_by_id(sid) {
                                            this.commit_setting(def, json!(dft_reset), cx);
                                        }
                                    })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        // 第 6 项：历史选区轮换键 (cap-reg-key · 归属 core)
        if domain_matches(&["core"])
            && matches_query(&i18n::tr_zh_str("截图选区内 · 历史选区轮换键"), &i18n::tr_zh_str("快速循环调用最近保存的截图选区几何范围"), &reg_cur)
        {
            let idx = rows.len();
            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        "ctx-title-cap-reg",
                                        i18n::tr_zh_str("截图选区内 · 历史选区轮换键"),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.accent, i18n::tr_zh_str("截图选区"), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "ctx-desc-cap-reg",
                                    i18n::tr_zh_str("在拉起截图遮罩时按此键快速循环切换历史保存的选区范围"),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .flex_wrap()
                            .children(reg_history_choices.iter().enumerate().map(|(ci, opt)| {
                                let val = opt.value;
                                let lbl = i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en);
                                let active = if val.is_empty() {
                                    reg_cur.is_empty() || reg_cur.eq_ignore_ascii_case("disabled")
                                } else {
                                    reg_cur.eq_ignore_ascii_case(val)
                                };
                                let next_v = val.to_string();
                                selectable_chip(
                                    SharedString::from(format!("ctx-reg-{ci}")),
                                    lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(def) = find_setting_by_id("cap-reg-key") {
                                        this.commit_setting(def, json!(next_v), cx);
                                    }
                                }))
                            })),
                    )
                    .into_any_element(),
            );
        }

        // 第 7 项：搜索窗口内快速预览键 (srch-preview-sc · 归属 core)
        if domain_matches(&["core"])
            && matches_query(
                &i18n::tr_zh_str("搜索窗口内 · 快速预览键 (QuickLook)"),
                &i18n::tr_zh_str("在全局搜索结果列表选中条目时快速唤起悬浮预览"),
                &srch_prev_cur,
            )
        {
            let idx = rows.len();
            let modified = !srch_prev_dft.is_empty() && srch_prev_cur != srch_prev_dft;
            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        "ctx-title-srch-preview",
                                        i18n::tr_zh_str("搜索窗口内 · 快速预览键 (QuickLook)"),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.success, i18n::tr_zh_str("全局搜索"), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "ctx-desc-srch-preview",
                                    i18n::tr_zh_str("在搜索窗口选中文件时即时预览；保留键提醒：请勿绑定 Enter / Esc / 方向键"),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            "ctx-hk-srch-preview",
                                            srch_recording,
                                            false,
                                            pal,
                                        )
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh_str("点击录制快速预览快捷键")).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if srch_recording {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_inline_hotkey_recording(srch_target.clone(), true, window, cx);
                                            }
                                        }))
                                        .child(if srch_recording {
                                            sys_hotkey_recording_prompt(i18n::tr_zh_str("请按下快捷键..."), pal)
                                                .into_any_element()
                                        } else if srch_prev_cur.is_empty() {
                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未设置 · 点击录制"), pal).into_any_element()
                                        } else {
                                            kbd_combo(&srch_prev_cur, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button("ctx-rst-srch-preview", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("rotate-ccw"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(def) = find_setting_by_id("srch-preview-sc") {
                                                this.commit_setting(def, json!(srch_prev_dft), cx);
                                            }
                                        })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        if rows.is_empty() && !show_empty_placeholder {
            return None;
        }

        let heading_text = if domain_filter == "all" {
            i18n::tr_zh_fmt_str("功能内上下文快捷键 ({{count}} / 7)", &[("count", &format!("{}", rows.len()))])
        } else {
            i18n::tr_zh_fmt_str("功能内上下文快捷键（当前域匹配 {{count}} 项）", &[("count", &format!("{}", rows.len()))])
        };

        Some(
            v_flex()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .pt(px(4.0))
                        .gap(px(6.0))
                        .items_center()
                        .child(lucide_svg("keyboard", 13.5).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(heading_text),
                        ),
                )
                .child(if rows.is_empty() {
                    elevated_card(pal)
                        .p(px(18.0))
                        .items_center()
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当前筛选域或关键词下暂无匹配的功能内上下文快捷键")),
                        )
                        .into_any_element()
                } else {
                    elevated_card(pal)
                        .overflow_hidden()
                        .children(rows)
                        .into_any_element()
                })
                .into_any_element(),
        )
    }


    /// 汇总除 `exclude_name` 外当前所有已绑定的全局热键串，供主流冲突一键推荐避让内部重复
    pub(in crate::views::settings_view) fn collect_occupied_hotkey_strings(
        &self,
        exclude_name: &str,
    ) -> Vec<String> {
        let mut out = Vec::new();
        if !self.hotkeys_list.is_empty() {
            for item in &self.hotkeys_list {
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if name.eq_ignore_ascii_case(exclude_name) {
                    continue;
                }
                if let Some(sc) = item.get("shortcut").and_then(Value::as_str) {
                    let trimmed = sc.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
        } else if let Some(obj) = self.domains.get("hotkeys").and_then(Value::as_object) {
            for (name, val) in obj {
                if name.eq_ignore_ascii_case(exclude_name) {
                    continue;
                }
                if let Some(sc) = val.as_str() {
                    let trimmed = sc.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
        }
        out
    }

    /// 判定指定热键是否属于「仅会话生效」（如录屏中才武装的暂停/抓拍/静音热键）
    pub(in crate::views::settings_view) fn is_hotkey_session_only(&self, hotkey_name: &str) -> bool {
        if let Some(item) = self
            .hotkeys_list
            .iter()
            .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name))
        {
            let armed = item.get("armed").and_then(Value::as_bool).unwrap_or(true);
            let session_flag = item
                .get("sessionOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !armed || session_flag {
                return true;
            }
        }
        matches!(
            hotkey_name,
            "Record Pause" | "Record Snapshot" | "Mute System Audio" | "Mute Microphone"
        )
    }

    /// 读取指定热键是否由用户显式开启「全屏游戏内强制生效」
    pub(in crate::views::settings_view) fn is_hotkey_user_fullscreen_exempt(&self, hotkey_name: &str) -> bool {
        if let Some(flag) = self
            .hotkeys_list
            .iter()
            .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name))
            .and_then(|it| it.get("userFullscreenExempt"))
            .and_then(Value::as_bool)
        {
            return flag;
        }
        self.ui_values
            .get("_hk_fullscreen_exempt")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .any(|n| n.eq_ignore_ascii_case(hotkey_name))
            })
            .unwrap_or(false)
    }

    /// 读取当前全局全屏游戏自动避让策略（默认 "smart"）
    pub(in crate::views::settings_view) fn current_fullscreen_mode(&self) -> String {
        self.domains
            .get("general")
            .and_then(|g| g.get("fullscreenMode"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("smart")
            .to_string()
    }

    /// 渲染设置表单 `ControlKind::HotkeyRow` 控件（含全屏豁免徽章、裸单键避让提示与左右侧别一键切换）
    pub(in crate::views::settings_view) fn render_hotkey_row_control(
        &self,
        def: &'static SettingDef,
        val: &Value,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
            let hk_name = if !def.hotkey_or_action.is_empty() {
                def.hotkey_or_action
            } else {
                def.field_path
            };
            let raw = val.as_str().map(str::trim).unwrap_or("");
            let is_rec = self.recording_hotkey.as_deref() == Some(hk_name);
            let conflict = self.hotkey_conflicts.get(hk_name).cloned();
            let supports_excl = hotkey_supports_app_exclusion(hk_name);
            let excl_apps: Vec<String> = self
                .per_hotkey_exclusions
                .get(hk_name)
                .cloned()
                .unwrap_or_default();
            let user_fs_exempt = self.is_hotkey_user_fullscreen_exempt(hk_name);
            let fullscreen_mode = self.current_fullscreen_mode();
            let show_bare_single_hint = !raw.is_empty()
                && !is_rec
                && !user_fs_exempt
                && is_bare_single_key_hotkey(raw)
                && !fullscreen_mode.eq_ignore_ascii_case("off");
            let sided_suggestion = if !raw.is_empty() && !is_rec {
                sided_space_hotkey_suggestion(raw)
            } else {
                None
            };
            let is_session_only = self.is_hotkey_session_only(hk_name);
            let app_advisory = if !raw.is_empty() && !is_rec && conflict.is_none() {
                tools3000_settings_model::detect_mainstream_app_conflict(raw, is_session_only)
            } else {
                None
            };
            let app_recommended = app_advisory.and_then(|_| {
                let occupied = self.collect_occupied_hotkey_strings(hk_name);
                tools3000_settings_model::recommend_safe_hotkey_for_conflict(
                    hk_name,
                    raw,
                    &occupied,
                )
            });
            let setting_row_group = SharedString::from(format!("setting-row-{}", def.id));
            let hk_start = hk_name.to_string();
            let hk_clear = hk_name.to_string();
            let hk_excl_name = hk_name.to_string();
            let hk_side_name = hk_name.to_string();
            let hk_adv_name = hk_name.to_string();
            let hk_slot_tip = i18n::t_or_str(
                "",
                "点击录制新的全局快捷键 (Esc 取消)",
                "Click to record a new global shortcut (Esc to cancel)",
            );

            v_flex()
                .items_end_dir()
                .flex_shrink_0()
                .gap(px(5.0))
                .child(
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .flex_wrap()
                        .when(user_fs_exempt, |row| {
                            row.child(status_pill(
                                pal.success,
                                i18n::t_or("", "全屏强制生效", "Active in Fullscreen"),
                                pal,
                            ))
                        })
                        .when(supports_excl, |row| {
                            row.child(
                                render_visible_hotkey_exclusion_trigger(
                                    SharedString::from(format!("hk-excl-{}", def.id)),
                                    setting_row_group.clone(),
                                    &excl_apps,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_hotkey_exclusion_modal(hk_excl_name.clone(), cx);
                                })),
                            )
                        })
                        .child(
                            div()
                                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    hotkey_recorder_slot(
                                        SharedString::from(format!("hk-slot-{}", def.id)),
                                        is_rec,
                                        conflict.is_some(),
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(hk_slot_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if is_rec {
                                            this.cancel_hotkey_recording(cx);
                                        } else {
                                            this.begin_hotkey_recording(hk_start.clone(), window, cx);
                                        }
                                    }))
                                    .child(if is_rec {
                                        hotkey_recording_prompt(
                                            i18n::t_or(
                                                "",
                                                "请按下快捷键... (Esc 取消)",
                                                "Press shortcut... (Esc to cancel)",
                                            ),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else if raw.is_empty() {
                                        hotkey_empty_prompt(
                                            i18n::t_or(
                                                "",
                                                "未绑定 · 点击录制",
                                                "Unbound · Click to record",
                                            ),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else {
                                        kbd_combo(raw, pal).into_any_element()
                                    }),
                                ),
                        )
                        .when(!raw.is_empty() && !is_rec, |row| {
                            row.child(
                                icon_button(
                                    SharedString::from(format!("hk-clr-{}", def.id)),
                                    "x",
                                    i18n::t_or("", "清空此快捷键绑定", "Clear this shortcut"),
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_hotkey_binding(&hk_clear, "", cx);
                                })),
                            )
                        }),
                )
                .when(show_bare_single_hint, |col| {
                    col.child(
                        h_dir()
                            .max_w(px(480.0))
                            .gap(px(5.0))
                            .items_center()
                            .justify_end()
                            .child(
                                lucide_svg("info", 12.0)
                                    .flex_shrink_0()
                                    .text_color(pal.warning),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_end_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "裸单键在全屏游戏中默认避让；如需游戏内生效可点右侧避让按钮勾选豁免或改用组合键",
                                        "Bare single keys yield in fullscreen games by default; open the exclusion button to exempt it or use a combo key",
                                    )),
                            ),
                    )
                })
                .when_some(
                    if matches!(self.view_mode, SettingsViewMode::Advanced) {
                        sided_suggestion
                    } else {
                        None
                    },
                    |col, (target_combo, lbl_zh, lbl_en)| {
                    let hk_target = hk_side_name.clone();
                    col.child(
                        h_dir()
                            .max_w(px(480.0))
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .justify_end()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "未限定左右侧别，可切换为：",
                                        "Unsided modifier; switch to:",
                                    )),
                            )
                            .child(
                                selectable_chip(
                                    SharedString::from(format!("hk-side-{}", def.id)),
                                    i18n::t_or_str("", lbl_zh, lbl_en),
                                    false,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_hotkey_binding(&hk_target, target_combo, cx);
                                })),
                            ),
                    )
                })
                .when_some(app_advisory, |col, adv| {
                    let detail = i18n::t_str(adv.detail_key);
                    let rec_opt = app_recommended.clone();
                    let hk_target = hk_adv_name.clone();
                    col.child(
                        h_dir()
                            .max_w(px(560.0))
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .justify_end()
                            .child(
                                h_dir()
                                    .gap(px(4.5))
                                    .items_center()
                                    .child(
                                        lucide_svg("triangle-alert", 12.0)
                                            .flex_shrink_0()
                                            .text_color(pal.warning),
                                    )
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::lh_caption_px())
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.warning)
                                            .child(detail),
                                    ),
                            )
                            .when_some(rec_opt, |row_el, rec_combo| {
                                let chip_lbl = i18n::t_str("hotkeys.switchToRecommended")
                                    .replace("{{combo}}", &rec_combo);
                                let apply_combo = rec_combo.clone();
                                row_el.child(
                                    selectable_chip(
                                        SharedString::from(format!("hk-adv-{}", def.id)),
                                        chip_lbl,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hotkey_binding(&hk_target, &apply_combo, cx);
                                    })),
                                )
                            }),
                    )
                })
                .when_some(conflict, |col, msg| {
                    let conflict_text = fmt_bilingual(
                        "冲突：{{msg}}",
                        "Conflict: {{msg}}",
                        &[("msg", msg.as_str())],
                    );
                    col.child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .child(lucide_svg("circle-alert", 12.5).text_color(pal.danger))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.danger)
                                    .child(conflict_text),
                            ),
                    )
                })
            .into_any_element()
    }
}

/// 判定热键绑定字符串是否为「裸单键」（无修饰键且非 `Double+` 双击修饰键）
pub(in crate::views::settings_view) fn is_bare_single_key_hotkey(combo: &str) -> bool {
    let trimmed = combo.trim();
    if trimmed.is_empty() || trimmed.contains('+') {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    !matches!(
        low.as_str(),
        "ctrl" | "control" | "lctrl" | "rctrl" | "alt" | "lalt" | "ralt"
            | "shift" | "lshift" | "rshift" | "win" | "lwin" | "rwin"
            | "meta" | "super" | "double"
    )
}

/// 若热键为未限定左右侧别的 `Alt+Space` / `Ctrl+Space`，返回一键切换至左侧修饰键的建议三元组
pub(in crate::views::settings_view) fn sided_space_hotkey_suggestion(
    combo: &str,
) -> Option<(&'static str, &'static str, &'static str)> {
    match combo.trim().to_ascii_lowercase().as_str() {
        "alt+space" => Some((
            "LAlt+Space",
            "仅限左 Alt (LAlt+Space)",
            "Left Alt only (LAlt+Space)",
        )),
        "ctrl+space" => Some((
            "LCtrl+Space",
            "仅限左 Ctrl (LCtrl+Space)",
            "Left Ctrl only (LCtrl+Space)",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_single_key_and_sided_space_helpers_match_expected_rules() {
        assert!(is_bare_single_key_hotkey("F1"));
        assert!(is_bare_single_key_hotkey("f12"));
        assert!(is_bare_single_key_hotkey("Pause"));
        assert!(is_bare_single_key_hotkey("Insert"));
        assert!(is_bare_single_key_hotkey("A"));
        assert!(!is_bare_single_key_hotkey(""));
        assert!(!is_bare_single_key_hotkey("Double+Ctrl"));
        assert!(!is_bare_single_key_hotkey("Ctrl+F1"));
        assert!(!is_bare_single_key_hotkey("Alt+Space"));
        assert!(!is_bare_single_key_hotkey("LAlt+Space"));
        assert!(!is_bare_single_key_hotkey("Shift"));

        assert_eq!(
            sided_space_hotkey_suggestion("Alt+Space").map(|x| x.0),
            Some("LAlt+Space")
        );
        assert_eq!(
            sided_space_hotkey_suggestion("ctrl+space").map(|x| x.0),
            Some("LCtrl+Space")
        );
        assert_eq!(sided_space_hotkey_suggestion("LAlt+Space"), None);
        assert_eq!(sided_space_hotkey_suggestion("RCtrl+Space"), None);
        assert_eq!(sided_space_hotkey_suggestion("Ctrl+Shift+Space"), None);
    }
}
