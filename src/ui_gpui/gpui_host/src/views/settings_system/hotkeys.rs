// ─────────────────────────────────────────────────────────────────────────────
// settings_system/hotkeys.rs — 快捷键中心与 7 大场景功能内快捷键全景工作台 (hotkeys)
//
// 架构职责（GitHub Issue #511 4 项已确认决策 A）：
//   1. 默认聚焦「全局热键」视图（清爽排查冲突不刷屏），顶部提供「全局热键 / 功能内快捷键」分段切换；
//   2. 顶部搜索框非空时自动进入全量穿透检索模式，同时检索全局热键 + 全部 7 大场景功能内快捷键，
//      每行通过作用域胶囊清晰区分生效范围；
//   3. 「功能内快捷键」按 7 大场景可折叠手风琴分组，严格区分可自定义（原地录制/选片）与内置只读速查；
//   4. 每条全局热键与功能内快捷键行尾统一提供低调高质感矢量跳转按钮，直达所属功能设置页并自动压栈，
//      目标页顶部立即浮现「返回快捷键一览」微晶横幅。
// ─────────────────────────────────────────────────────────────────────────────

use std::rc::Rc;

use crate::filter_bar::{FacetBarMode, FacetDimensionSpec, FacetOptionSpec, FacetTone};
use crate::ui_primitives::kbd_combo_compact;
use super::contextual_hotkeys_catalog::{
    entries_for_scene, matches_contextual_query, resolve_global_hotkey_target_page,
    ContextualBindingKind, ContextualHotkeyEntry, ContextualSceneId, CONTEXTUAL_HOTKEY_CATALOG,
    CONTEXTUAL_SCENES,
};
use super::nav_return_stack::{
    HK_ACTIVE_TAB_UI_KEY, HK_SAVED_SEARCH_UI_KEY, NAV_PENDING_HK_SEARCH_UI_KEY,
};
use super::*;

const HK_CTX_KIND_FILTER_UI_KEY: &str = "hk_ctx_kind_filter";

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

fn scene_scope_tone(scene: ContextualSceneId, pal: GpuiPalette) -> Hsla {
    match scene {
        ContextualSceneId::Capture | ContextualSceneId::Pin => pal.accent,
        ContextualSceneId::Search | ContextualSceneId::QuickLook => pal.success,
        ContextualSceneId::Clipboard | ContextualSceneId::Todo => pal.warning,
        ContextualSceneId::PicasaViewer => pal.accent_text,
    }
}

fn scene_expand_flag_key(scene: ContextualSceneId) -> String {
    format!("hk_scene_open_{}", scene.key())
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

/// 决策 4A 统一行尾「前往所属功能设置」低调高质感矢量跳转按钮（Lucide `arrow-up-right`）
fn render_jump_to_feature_button(
    id: impl Into<ElementId>,
    row_group: SharedString,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = i18n::tr_zh_str("前往所属功能设置");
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
                .bg(pal.accent_soft)
                .border_color(pal.accent_border)
                .text_color(pal.accent_text)
        })
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(
            lucide_svg("arrow-up-right", crate::typography::scale_dim(13.5))
                .text_color(pal.text_muted),
        )
}

/// 内置只读速查条目专属精致矢量「内置」微胶囊（0 Emoji，清晰表明只读不写入配置）
fn render_builtin_readonly_badge(pal: GpuiPalette) -> Div {
    h_dir()
        .px(crate::typography::spx(6.5))
        .py(crate::typography::spx(1.5))
        .flex_shrink_0()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(crate::typography::spx(3.5))
        .items_center()
        .child(
            lucide_svg("lock", crate::typography::scale_dim(10.5))
                .flex_shrink_0()
                .text_color(pal.text_muted),
        )
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_muted)
                .child(i18n::tr_zh_str("内置")),
        )
}

/// 内置只读快捷键 3D 键帽展示（多组替代键以轻盈 `/` 分隔，始终保持物理键盘 LTR 顺序）
fn render_readonly_key_combos(combos: &[&str], pal: GpuiPalette) -> Div {
    let use_compact = combos.len() > 1;
    let mut row = h_flex()
        .items_center()
        .justify_end()
        .flex_wrap()
        .gap(crate::typography::spx(5.0));
    for (idx, combo) in combos.iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("/"),
            );
        }
        row = row.child(if use_compact {
            kbd_combo_compact(combo, pal)
        } else {
            kbd_combo(combo, pal)
        });
    }
    row
}

/// 顶部「全局热键 / 功能内快捷键」分段视图切换项（与全站 `segmented_track` 同源）
fn render_hotkey_view_tab_item(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: String,
    count: usize,
    active: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let fg = if active { pal.text_primary } else { pal.text_secondary };
    let el = h_dir()
        .id(id)
        .h(crate::typography::spx(BTN_H_COMPACT))
        .px(crate::typography::spx(12.0))
        .flex_shrink_0()
        .rounded(crate::typography::spx(5.0))
        .gap(crate::typography::spx(6.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .whitespace_nowrap()
        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(fg);

    let el = if active {
        el.bg(pal.control_active)
            .border_1()
            .border_color(pal.border_hairline)
            .shadow(crate::ui_primitives::pill_shadows(pal.dark))
    } else {
        el.hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
    };

    el.child(
        lucide_svg(icon_name, crate::typography::scale_dim(13.5))
            .flex_shrink_0()
            .text_color(if active { pal.accent_text } else { pal.text_muted }),
    )
    .child(label)
    .child(
        div()
            .px(crate::typography::spx(6.0))
            .py(crate::typography::spx(1.0))
            .rounded(px(999.0))
            .bg(if active { pal.accent_soft } else { pal.wash })
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .tabular_nums()
            .text_color(if active { pal.accent_text } else { pal.text_muted })
            .child(count.to_string()),
    )
}

/// 顶部分段模式与穿透检索显示策略（纯函数，便于单测守护）
fn resolve_hotkey_sections_visibility(
    active_tab: &str,
    query: &str,
) -> (bool, bool, bool) {
    let penetrating = !query.trim().is_empty();
    if penetrating {
        (true, true, true)
    } else if active_tab == "contextual" {
        (false, false, true)
    } else {
        (false, true, false)
    }
}

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 快捷键中心工作台 (hotkeys) — 分层视图 + 全量穿透检索 + 7 场景手风琴 + 一键直达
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
            &i18n::tr_zh_str("搜索全局热键、功能内快捷键或按键组合（如 Alt+Q、Ctrl++）..."),
            window,
            cx,
        );
        // 若从目标设置页点击「返回快捷键一览」弹栈归来，自动无损回填跳转前的搜索词
        if let Some(pending_query) = self.ui_strings.remove(NAV_PENDING_HK_SEARCH_UI_KEY) {
            search_inp.update(cx, |st, cx| {
                st.set_value(pending_query, window, cx);
            });
        }
        let raw_query = search_inp.read(cx).value().to_string();
        self.ui_strings
            .insert(HK_SAVED_SEARCH_UI_KEY.into(), raw_query.clone());
        let query = raw_query.trim().to_ascii_lowercase();

        let active_tab = self
            .ui_strings
            .get(HK_ACTIVE_TAB_UI_KEY)
            .cloned()
            .filter(|t| t == "contextual")
            .unwrap_or_else(|| "global".to_string());
        let (is_penetrating_search, show_global_section, show_contextual_section) =
            resolve_hotkey_sections_visibility(&active_tab, &query);

        let health_filter = self
            .ui_strings
            .get("hk_health_filter")
            .cloned()
            .filter(|v| v != "contextual")
            .unwrap_or_else(|| "all".to_string());
        let ctx_kind_filter = self
            .ui_strings
            .get(HK_CTX_KIND_FILTER_UI_KEY)
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let fullscreen_mode = self.current_fullscreen_mode();

        // 结构化全局热键列表（离线时降级读取 domains["hotkeys"]）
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
            force_hook: bool,
            suspected_occupant: String,
            suggested_alternatives: Vec<String>,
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
                let force_hook = item.get("forceHook").and_then(Value::as_bool).unwrap_or(false);
                let suspected_occupant = item
                    .get("suspectedOccupant")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let suggested_alternatives =
                    super::hotkey_conflict_ui::parse_suggested_alternatives(item);
                Some(HotkeyRowData {
                    raw_name,
                    display_name,
                    shortcut,
                    conflict,
                    conflict_internal,
                    conflict_with,
                    session_only,
                    user_fullscreen_exempt,
                    force_hook,
                    suspected_occupant,
                    suggested_alternatives,
                })
            })
            .collect();

        // 全局热键健康与 7 域实时计数
        let cnt_all_global = all_hk_rows.len();
        let cnt_all_contextual = CONTEXTUAL_HOTKEY_CATALOG.len();
        let cnt_active = all_hk_rows
            .iter()
            .filter(|r| !r.shortcut.is_empty() && !r.conflict && !r.session_only)
            .count();
        let cnt_session = all_hk_rows.iter().filter(|r| r.session_only).count();
        let cnt_conf_int = all_hk_rows.iter().filter(|r| r.conflict && r.conflict_internal).count();
        let cnt_conf_ext = all_hk_rows.iter().filter(|r| r.conflict && !r.conflict_internal).count();
        let cnt_unbound = all_hk_rows.iter().filter(|r| r.shortcut.is_empty()).count();

        let mut domain_counts: HashMap<&'static str, usize> = HashMap::new();
        for (dom_spec, rows) in group_hotkey_names(&all_hk_rows, |r| &r.raw_name) {
            *domain_counts.entry(hotkey_domain_key(dom_spec.id)).or_insert(0) += rows.len();
        }

        let mut domain_options = vec![FacetOptionSpec::always(
            "all",
            i18n::t_or("filterBar.allDomains", "全部功能域", "All domains"),
            Some(cnt_all_global),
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
                    FacetOptionSpec::always("all", i18n::tr_zh("全部"), Some(cnt_all_global)),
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

        let global_scope_label = i18n::tr_zh_str("全局生效");
        let global_scope_lower = global_scope_label.to_ascii_lowercase();

        // 过滤全局热键（穿透搜索态全量匹配不遗漏，常规态应用健康与功能域筛选）
        let filtered_hk: Vec<HotkeyRowData> = all_hk_rows
            .into_iter()
            .filter(|r| {
                if is_penetrating_search {
                    return true;
                }
                match health_filter.as_str() {
                    "active" => !r.shortcut.is_empty() && !r.conflict && !r.session_only,
                    "session_only" => r.session_only,
                    "conflict_internal" => r.conflict && r.conflict_internal,
                    "conflict_external" => r.conflict && !r.conflict_internal,
                    "unbound" => r.shortcut.is_empty(),
                    _ => true,
                }
            })
            .filter(|r| {
                if query.is_empty() {
                    return true;
                }
                r.display_name.to_ascii_lowercase().contains(&query)
                    || r.raw_name.to_ascii_lowercase().contains(&query)
                    || r.shortcut.to_ascii_lowercase().contains(&query)
                    || global_scope_lower.contains(&query)
                    || "global".contains(&query)
            })
            .collect();

        let grouped_raw = group_hotkey_names(&filtered_hk, |r| &r.raw_name);
        let grouped: Vec<_> = grouped_raw
            .into_iter()
            .filter(|(dom_spec, _)| {
                is_penetrating_search
                    || self.hotkey_filter_domain == "all"
                    || self.hotkey_filter_domain == hotkey_domain_key(dom_spec.id)
            })
            .collect();
        let matched_global_count: usize = grouped.iter().map(|(_, rows)| rows.len()).sum();

        // 预计算 7 大场景匹配到的功能内快捷键（供穿透搜索计数与渲染复用）
        let matched_ctx_scenes = self.collect_matched_contextual_scenes(
            &query,
            if is_penetrating_search {
                "all"
            } else {
                ctx_kind_filter.as_str()
            },
        );
        let matched_ctx_count: usize = matched_ctx_scenes.iter().map(|(_, list)| list.len()).sum();

        let all_scenes_expanded = CONTEXTUAL_SCENES.iter().all(|s| {
            self.ui_flags
                .get(&scene_expand_flag_key(s.id))
                .copied()
                .unwrap_or(s.id.default_expanded())
        });

        let clear_inp = search_inp.clone();
        let clear_inp_empty = search_inp.clone();
        let facet_trigger = if !is_penetrating_search && active_tab == "global" {
            facet_ui.trigger.take()
        } else {
            None
        };
        let facet_signal = if !is_penetrating_search && active_tab == "global" {
            facet_ui.signal_strip.take()
        } else {
            None
        };

        let mut root = v_flex()
            .gap(crate::typography::spx(14.0))
            // 1. 顶部分段视图切换器（全局热键 / 功能内快捷键）+ 上下文操作栏
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(crate::typography::spx(10.0))
                    .child(
                        segmented_track(pal)
                            .child(
                                render_hotkey_view_tab_item(
                                    "hk-tab-global",
                                    "command",
                                    i18n::tr_zh_str("全局热键"),
                                    cnt_all_global,
                                    active_tab == "global",
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert(HK_ACTIVE_TAB_UI_KEY.into(), "global".into());
                                    cx.notify();
                                })),
                            )
                            .child(
                                render_hotkey_view_tab_item(
                                    "hk-tab-contextual",
                                    "keyboard",
                                    i18n::tr_zh_str("功能内快捷键"),
                                    cnt_all_contextual,
                                    active_tab == "contextual",
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert(HK_ACTIVE_TAB_UI_KEY.into(), "contextual".into());
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(if active_tab == "global" || is_penetrating_search {
                        h_dir()
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "hk-reload-btn",
                                    i18n::tr_zh_str("重新检测冲突"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("refresh-cw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if is_ipc_connected() {
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "hotkey.reconcile", json!({}), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_hotkey_reconciled".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                        this.fetch_rpc_into(
                                            "_hotkey_exclusions",
                                            "hotkey.getExclusions",
                                            json!({}),
                                            cx,
                                        );
                                        this.fetch_rpc_into(
                                            "capture",
                                            "capture.getSettings",
                                            json!({}),
                                            cx,
                                        );
                                        this.fetch_rpc_into(
                                            "search",
                                            "search.getSettings",
                                            json!({}),
                                            cx,
                                        );
                                    } else {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str("已重新扫描全部全局热键注册状态"),
                                            false,
                                        ));
                                    }
                                    cx.notify();
                                })),
                            )
                            .child(
                                std_button(
                                    "hk-open-gexcl-pick",
                                    i18n::tr_zh_str("从屏幕抓取 / 排除应用"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("crosshair"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_window_picker_modal(
                                        "global_excl",
                                        i18n::tr_zh_str("选择全局热键免打扰进程"),
                                        cx,
                                    );
                                })),
                            )
                            .into_any_element()
                    } else {
                        h_dir()
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                selectable_chip(
                                    "hk-ctx-kind-all",
                                    i18n::tr_zh_str("全部"),
                                    ctx_kind_filter == "all",
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert(HK_CTX_KIND_FILTER_UI_KEY.into(), "all".into());
                                    cx.notify();
                                })),
                            )
                            .child(
                                selectable_chip(
                                    "hk-ctx-kind-editable",
                                    i18n::tr_zh_str("可自定义"),
                                    ctx_kind_filter == "editable",
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.insert(
                                        HK_CTX_KIND_FILTER_UI_KEY.into(),
                                        "editable".into(),
                                    );
                                    cx.notify();
                                })),
                            )
                            .child(
                                selectable_chip(
                                    "hk-ctx-kind-builtin",
                                    i18n::tr_zh_str("内置"),
                                    ctx_kind_filter == "builtin",
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert(HK_CTX_KIND_FILTER_UI_KEY.into(), "builtin".into());
                                    cx.notify();
                                })),
                            )
                            .child(
                                std_button(
                                    "hk-ctx-expand-toggle",
                                    if all_scenes_expanded {
                                        i18n::tr_zh_str("全部收起")
                                    } else {
                                        i18n::tr_zh_str("全部展开")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if all_scenes_expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let target_open = !all_scenes_expanded;
                                    for scene in CONTEXTUAL_SCENES {
                                        this.ui_flags
                                            .insert(scene_expand_flag_key(scene.id), target_open);
                                    }
                                    cx.notify();
                                })),
                            )
                            .into_any_element()
                    }),
            )
            // 2. 全量穿透搜索框 + 全局页签专属「筛选」Portal 下拉
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .gap(crate::typography::spx(8.0))
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(560.0))
                            .child(t3k_input(&search_inp, BTN_H_COMPACT).cleanable(true)),
                    )
                    .when_some(facet_trigger, |bar, el| bar.child(el)),
            )
            // 3. 全局视图按需浮现的异常诊断与激活筛选条（常态健康且未筛选时 0 像素隐身）
            .when_some(facet_signal, |col, el| col.child(el))
            // 4. 全量穿透搜索状态提示条（搜索框非空时自动浮现，明确告知跨视图实时检索命中数）
            .when(is_penetrating_search, |col| {
                let summary_text = i18n::tr_zh_fmt_str(
                    "已跨全局热键与 7 大场景全量穿透检索：命中 {{global_count}} 条全局热键、{{ctx_count}} 条功能内快捷键",
                    &[
                        ("global_count", &matched_global_count.to_string()),
                        ("ctx_count", &matched_ctx_count.to_string()),
                    ],
                );
                col.child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(crate::typography::spx(12.0))
                        .py(crate::typography::spx(8.0))
                        .rounded(crate::typography::spx(R_CARD))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(crate::typography::spx(8.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w(px(200.0))
                                .gap(crate::typography::spx(7.0))
                                .items_center()
                                .child(
                                    lucide_svg("search", crate::typography::scale_dim(13.5))
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(pal.text_secondary)
                                        .child(summary_text),
                                ),
                        )
                        .child(
                            std_button(
                                "hk-clear-penetrating-search",
                                i18n::tr_zh_str("清空搜索"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                clear_inp.update(cx, |st, cx| {
                                    st.set_value(String::new(), window, cx);
                                });
                                this.ui_strings
                                    .insert(HK_SAVED_SEARCH_UI_KEY.into(), String::new());
                                cx.notify();
                            })),
                        ),
                )
            });

        // 5. 全量穿透搜索无任何命中时的统一空态卡片
        if is_penetrating_search && matched_global_count == 0 && matched_ctx_count == 0 {
            return root.child(
                elevated_card(pal)
                    .p(crate::typography::spx(24.0))
                    .gap(crate::typography::spx(10.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("全局热键与全部功能内快捷键中均未找到匹配项")),
                    )
                    .child(
                        std_button(
                            "hk-empty-clear-search",
                            i18n::tr_zh_str("清空搜索"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .icon(t3k_btn_icon("x"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            clear_inp_empty.update(cx, |st, cx| {
                                st.set_value(String::new(), window, cx);
                            });
                            this.ui_strings
                                .insert(HK_SAVED_SEARCH_UI_KEY.into(), String::new());
                            cx.notify();
                        })),
                    ),
            );
        }

        // 6. 全局热键 7 域卡片区（默认视图 & 穿透搜索上部）
        if show_global_section {
            if is_penetrating_search && matched_global_count > 0 {
                root = root.child(
                    h_dir()
                        .pt(crate::typography::spx(2.0))
                        .gap(crate::typography::spx(6.0))
                        .items_center()
                        .child(
                            lucide_svg("command", crate::typography::scale_dim(14.0))
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(pal.text_primary)
                                .child(format!(
                                    "{} ({})",
                                    i18n::tr_zh_str("全局热键"),
                                    matched_global_count
                                )),
                        ),
                );
            }

            let rendered_groups = grouped.len();
            for (dom_spec, rows) in grouped {
                let dom_icon = hotkey_domain_icon(dom_spec.icon);
                root = root
                    .child(
                        h_dir()
                            .pt(crate::typography::spx(4.0))
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .child(
                                lucide_svg(dom_icon, crate::typography::scale_dim(13.5))
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(format!(
                                        "{} ({})",
                                        i18n::t_or_str("", dom_spec.title_zh, dom_spec.title_en),
                                        rows.len()
                                    )),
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
                                let nav_name = raw_name.clone();
                                let is_recording =
                                    self.recording_hotkey.as_deref() == Some(raw_name.as_str());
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
                                let app_advisory =
                                    if !row.shortcut.is_empty() && !is_recording && !row.conflict {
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
                                let scope_badge_label = global_scope_label.clone();

                                h_dir()
                                    .group(row_group.clone())
                                    .w_full()
                                    .min_w_0()
                                    .min_h(crate::typography::spx(52.0))
                                    .px(crate::typography::spx(16.0))
                                    .py(crate::typography::spx(8.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(crate::typography::spx(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .gap(crate::typography::spx(3.0))
                                            .child(
                                                h_dir()
                                                    .min_w_0()
                                                    .gap(crate::typography::spx(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!(
                                                            "hk-name-{raw_name}"
                                                        )),
                                                        row.display_name.clone(),
                                                        13.0,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    ))
                                                    .when(is_penetrating_search, |r| {
                                                        r.child(status_pill(
                                                            pal.accent,
                                                            scope_badge_label.clone(),
                                                            pal,
                                                        ))
                                                    })
                                                    .when(row.user_fullscreen_exempt, |r| {
                                                        r.child(status_pill(
                                                            pal.success,
                                                            i18n::t_or(
                                                                "",
                                                                "全屏强制生效",
                                                                "Active in Fullscreen",
                                                            ),
                                                            pal,
                                                        ))
                                                    })
                                                    .when(
                                                        row.force_hook && !row.shortcut.is_empty(),
                                                        |r| {
                                                            r.child(
                                                                self.render_force_hook_active_badges(
                                                                    &raw_name, pal, cx,
                                                                ),
                                                            )
                                                        },
                                                    )
                                                    .when(row.session_only, |r| {
                                                        r.child(status_pill(
                                                            pal.warning,
                                                            i18n::tr_zh_str("仅会话生效"),
                                                            pal,
                                                        ))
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
                                                        .gap(crate::typography::spx(4.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg(
                                                                "info",
                                                                crate::typography::scale_dim(12.0),
                                                            )
                                                            .flex_shrink_0()
                                                            .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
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
                                                            .gap(crate::typography::spx(6.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(
                                                                        crate::typography::fpx(
                                                                            crate::typography::TYPE_CAPTION,
                                                                        ),
                                                                    )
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
                                                                    SharedString::from(format!(
                                                                        "hk-sys-side-{raw_name}"
                                                                    )),
                                                                    i18n::t_or_str(
                                                                        "", lbl_zh, lbl_en,
                                                                    ),
                                                                    false,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.apply_hotkey_binding(
                                                                            &side_name,
                                                                            target_combo,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when_some(app_advisory, |c, adv| {
                                                let detail = i18n::t_str(adv.detail_key);
                                                let rec_opt = app_recommended.clone();
                                                let target_hk = adv_name.clone();
                                                c.child(
                                                    h_dir()
                                                        .gap(crate::typography::spx(6.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            lucide_svg(
                                                                "triangle-alert",
                                                                crate::typography::scale_dim(12.0),
                                                            )
                                                            .flex_shrink_0()
                                                            .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.warning)
                                                                .child(detail),
                                                        )
                                                        .when_some(rec_opt, |row_el, rec_combo| {
                                                            let chip_lbl = i18n::t_str(
                                                                "hotkeys.switchToRecommended",
                                                            )
                                                            .replace("{{combo}}", &rec_combo);
                                                            let apply_combo = rec_combo.clone();
                                                            row_el.child(
                                                                selectable_chip(
                                                                    SharedString::from(format!(
                                                                        "hk-sys-adv-{raw_name}"
                                                                    )),
                                                                    chip_lbl,
                                                                    false,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.apply_hotkey_binding(
                                                                            &target_hk,
                                                                            &apply_combo,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                )
                                            })
                                            .when(row.conflict && !row.conflict_with.is_empty(), |c| {
                                                c.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!(
                                                            "hk-conf-{raw_name}"
                                                        )),
                                                        i18n::tr_zh_fmt_str(
                                                            "冲突对象：{{v1}}",
                                                            &[("v1", &row.conflict_with)],
                                                        ),
                                                        12.0,
                                                        FontWeight::MEDIUM,
                                                        pal.danger,
                                                    )
                                                    .w_full(),
                                                )
                                            })
                                            .when(
                                                row.conflict
                                                    && !row.conflict_internal
                                                    && !is_recording
                                                    && !row.shortcut.is_empty(),
                                                |c| {
                                                    c.child(
                                                        self.render_external_conflict_resolution_bar(
                                                            &raw_name,
                                                            &row.suspected_occupant,
                                                            &row.suggested_alternatives,
                                                            pal,
                                                            cx,
                                                        ),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(crate::typography::spx(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .on_mouse_down(
                                                        gpui_kit::MouseButton::Left,
                                                        |_, _, cx| {
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .child(
                                                        hotkey_recorder_slot(
                                                            SharedString::from(format!(
                                                                "hk-rec-{raw_name}"
                                                            )),
                                                            is_recording,
                                                            row.conflict,
                                                            pal,
                                                        )
                                                        .tooltip(|w, cx| {
                                                            Tooltip::new(i18n::tr_zh_str(
                                                                "点击录制或修改全局快捷键",
                                                            ))
                                                            .build(w, cx)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                if is_recording {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_hotkey_recording(
                                                                        rec_name.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(if is_recording {
                                                            sys_hotkey_recording_prompt(
                                                                i18n::tr_zh_str("请按下组合键..."),
                                                                pal,
                                                            )
                                                            .into_any_element()
                                                        } else if row.shortcut.is_empty() {
                                                            sys_hotkey_empty_prompt(
                                                                i18n::tr_zh_str("未绑定 · 点击录制"),
                                                                pal,
                                                            )
                                                            .into_any_element()
                                                        } else {
                                                            kbd_combo(&row.shortcut, pal)
                                                                .into_any_element()
                                                        }),
                                                    ),
                                            )
                                            // 右对齐固定宽度「避让应用」操作轨
                                            .child(
                                                h_dir()
                                                    .w(px(HOTKEY_EXCLUSION_RAIL_WIDTH_PX))
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(supports_excl, |slot| {
                                                        slot.child(
                                                            render_visible_hotkey_exclusion_trigger(
                                                                SharedString::from(format!(
                                                                    "hk-excl-{raw_name}"
                                                                )),
                                                                row_group.clone(),
                                                                &excl_apps,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.open_hotkey_exclusion_modal(
                                                                        excl_name.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    }),
                                            )
                                            .child(if !row.shortcut.is_empty() {
                                                sys_flat_trash_button(
                                                    SharedString::from(format!(
                                                        "hk-clr-{raw_name}"
                                                    )),
                                                    i18n::tr_zh_str("清空此快捷键"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_hotkey_binding(&clr_name, "", cx);
                                                }))
                                                .into_any_element()
                                            } else {
                                                div()
                                                    .w(crate::typography::spx(26.0))
                                                    .flex_shrink_0()
                                                    .into_any_element()
                                            })
                                            // 决策 4A：低调高质感矢量跳转按钮，直达所属功能设置并自动压栈
                                            .child(
                                                render_jump_to_feature_button(
                                                    SharedString::from(format!(
                                                        "hk-jump-{raw_name}"
                                                    )),
                                                    row_group.clone(),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let (target_page, target_sub_tab) =
                                                        resolve_global_hotkey_target_page(
                                                            &nav_name,
                                                        );
                                                    this.navigate_with_return_context(
                                                        target_page,
                                                        target_sub_tab,
                                                        i18n::tr_zh_str("快捷键一览"),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            })),
                    );
            }

            if !is_penetrating_search && rendered_groups == 0 {
                if facet_ui.plan.active_filter_count > 0 {
                    root = root.child(facet_ui.render_empty_banner(pal));
                } else {
                    root = root.child(
                        elevated_card(pal)
                            .p(crate::typography::spx(24.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("当前筛选条件下暂无匹配的全局快捷键")),
                            ),
                    );
                }
            }
        }

        // 7. 7 大场景可折叠功能内快捷键手风琴区（功能内页签 & 穿透搜索下部）
        if show_contextual_section && (!is_penetrating_search || matched_ctx_count > 0) {
            if is_penetrating_search && matched_ctx_count > 0 {
                root = root.child(
                    h_dir()
                        .pt(crate::typography::spx(4.0))
                        .gap(crate::typography::spx(6.0))
                        .items_center()
                        .child(
                            lucide_svg("keyboard", crate::typography::scale_dim(14.0))
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(pal.text_primary)
                                .child(format!(
                                    "{} ({})",
                                    i18n::tr_zh_str("功能内快捷键"),
                                    matched_ctx_count
                                )),
                        ),
                );
            }
            root = root.child(self.render_contextual_scenes_section(
                &matched_ctx_scenes,
                is_penetrating_search,
                pal,
                cx,
            ));
        }

        // 8. 单层精致折叠式全局免打扰排除应用名单（仅在常规「全局热键」视图底部展示）
        if !is_penetrating_search && active_tab == "global" {
            root = root.child(
                elevated_card(pal)
                    .p(crate::typography::spx(14.0))
                    .gap(crate::typography::spx(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .gap(crate::typography::spx(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(crate::typography::spx(8.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("shield", crate::typography::scale_dim(14.5))
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("全局免打扰排除应用名单")),
                                    )
                                    .child(status_pill(
                                        pal.text_muted,
                                        i18n::tr_zh_fmt_str(
                                            "{{count}} 个进程",
                                            &[(
                                                "count",
                                                &format!("{}", self.global_exclusions.len()),
                                            )],
                                        ),
                                        pal,
                                    )),
                            )
                            .child(
                                std_button(
                                    "hk-toggle-gexcl",
                                    if self.hotkey_exclusions_open {
                                        i18n::tr_zh_str("收起名单")
                                    } else {
                                        i18n::tr_zh_str("展开编辑")
                                    },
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
            );
        }

        root
    }

    /// 读取设置模型单项当前生效字符串与默认值（供可自定义功能内快捷键实时同步与检索复用）
    fn read_contextual_setting_pair(&self, setting_id: &str) -> (String, String) {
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
    }

    /// 按 7 大场景顺序收集符合当前搜索词与种类筛选的功能内快捷键条目
    fn collect_matched_contextual_scenes(
        &self,
        query_lower: &str,
        kind_filter: &str,
    ) -> Vec<(ContextualSceneId, Vec<&'static ContextualHotkeyEntry>)> {
        let mut out = Vec::with_capacity(CONTEXTUAL_SCENES.len());
        for scene in CONTEXTUAL_SCENES {
            let matched: Vec<&'static ContextualHotkeyEntry> = entries_for_scene(scene.id)
                .into_iter()
                .filter(|entry| match kind_filter {
                    "editable" => entry.is_editable(),
                    "builtin" => !entry.is_editable(),
                    _ => true,
                })
                .filter(|entry| {
                    let live = match entry.kind {
                        ContextualBindingKind::EditableHotkey { setting_id, .. }
                        | ContextualBindingKind::EditableChoice { setting_id } => {
                            let (cur, _) = self.read_contextual_setting_pair(setting_id);
                            Some(cur)
                        }
                        ContextualBindingKind::BuiltinReadOnly { .. } => None,
                    };
                    matches_contextual_query(entry, query_lower, live.as_deref())
                })
                .collect();
            if !matched.is_empty() {
                out.push((scene.id, matched));
            }
        }
        out
    }

    /// 渲染 7 大场景可折叠手风琴分组（穿透搜索态自动展开，常规态记忆每组折叠状态）
    fn render_contextual_scenes_section(
        &self,
        matched_scenes: &[(ContextualSceneId, Vec<&'static ContextualHotkeyEntry>)],
        auto_expand: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if matched_scenes.is_empty() {
            return elevated_card(pal)
                .p(crate::typography::spx(22.0))
                .items_center()
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh_str("当前筛选条件下暂无匹配的功能内快捷键")),
                )
                .into_any_element();
        }

        let mut stack = v_flex().w_full().min_w_0().gap(crate::typography::spx(10.0));
        for (scene_id, entries) in matched_scenes {
            let scene_spec = CONTEXTUAL_SCENES
                .iter()
                .find(|s| s.id == *scene_id)
                .unwrap_or(&CONTEXTUAL_SCENES[0]);
            let flag_key = scene_expand_flag_key(scene_spec.id);
            let expanded = auto_expand
                || self
                    .ui_flags
                    .get(&flag_key)
                    .copied()
                    .unwrap_or(scene_spec.id.default_expanded());
            let editable_cnt = entries.iter().filter(|e| e.is_editable()).count();
            let count_badge: SharedString = if editable_cnt > 0 {
                i18n::tr_zh_fmt_str(
                    "{{total}} 项 · {{editable}} 项可改键",
                    &[
                        ("total", &entries.len().to_string()),
                        ("editable", &editable_cnt.to_string()),
                    ],
                )
                .into()
            } else {
                i18n::tr_zh_fmt_str("{{total}} 项", &[("total", &entries.len().to_string())]).into()
            };

            let toggle_key = flag_key.clone();
            let cur_expanded = expanded;
            let header = collapsible_section_header(
                SharedString::from(format!("hk-scene-hdr-{}", scene_spec.id.key())),
                scene_spec.icon,
                i18n::tr_zh(scene_spec.title_zh),
                Some(i18n::tr_zh(scene_spec.subtitle_zh)),
                Some(count_badge),
                expanded,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ui_flags.insert(toggle_key.clone(), !cur_expanded);
                cx.notify();
            }));

            let mut card = elevated_card(pal).child(header);
            if expanded {
                let mut rows_col = v_flex().w_full().min_w_0();
                for (idx, entry) in entries.iter().enumerate() {
                    rows_col = rows_col.child(self.render_contextual_hotkey_row(
                        entry,
                        idx > 0,
                        pal,
                        cx,
                    ));
                }
                card = card.child(flat_divider(pal)).child(rows_col);
            }
            stack = stack.child(card);
        }

        stack.into_any_element()
    }

    /// 渲染单条功能内快捷键行（统一作用域胶囊、内置/可自定义交互与行尾设置页直达按钮）
    fn render_contextual_hotkey_row(
        &self,
        entry: &'static ContextualHotkeyEntry,
        show_top_divider: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let entry_id = entry.id;
        let row_group = SharedString::from(format!("ctx-row-{entry_id}"));
        let scope_tone = scene_scope_tone(entry.scene, pal);
        let (target_page, target_sub_tab) = entry.resolve_target_page();

        let right_control: gpui_kit::AnyElement = match entry.kind {
            ContextualBindingKind::EditableHotkey {
                setting_id,
                allow_single_key,
            } => {
                let (cur, dft) = self.read_contextual_setting_pair(setting_id);
                let target_key = format!("setting:{setting_id}");
                let is_rec = self.inline_hotkey_target.as_deref() == Some(target_key.as_str());
                let modified = !dft.is_empty() && cur != dft;
                let dft_reset = dft.clone();
                let slot_tip = if setting_id == "srch-preview-sc" {
                    i18n::tr_zh_str("点击录制快速预览快捷键")
                } else {
                    i18n::t_or_str(
                        "",
                        "点击录制键盘键、鼠标中键或侧键 (Esc 取消)",
                        "Click to record key, middle click, or mouse X1/X2 (Esc to cancel)",
                    )
                };
                let rec_prompt = if setting_id == "srch-preview-sc" {
                    i18n::tr_zh_str("请按下快捷键...")
                } else {
                    i18n::t_or_str(
                        "",
                        "请按键 / 鼠标中键 / 侧键...",
                        "Press key / Middle / X1 / X2...",
                    )
                };

                h_dir()
                    .flex_shrink_0()
                    .gap(crate::typography::spx(6.0))
                    .items_center()
                    .child(
                        div()
                            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                hotkey_recorder_slot(
                                    SharedString::from(format!("ctx-hk-{setting_id}")),
                                    is_rec,
                                    false,
                                    pal,
                                )
                                .tooltip(move |w, cx| Tooltip::new(slot_tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if is_rec {
                                        this.cancel_hotkey_recording(cx);
                                    } else {
                                        this.begin_inline_hotkey_recording(
                                            target_key.clone(),
                                            allow_single_key,
                                            window,
                                            cx,
                                        );
                                    }
                                }))
                                .child(if is_rec {
                                    sys_hotkey_recording_prompt(rec_prompt, pal).into_any_element()
                                } else if cur.is_empty() {
                                    sys_hotkey_empty_prompt(
                                        i18n::tr_zh_str("未设置 · 点击录制"),
                                        pal,
                                    )
                                    .into_any_element()
                                } else {
                                    kbd_combo(&cur, pal).into_any_element()
                                }),
                            ),
                    )
                    .when(modified, |r| {
                        r.child(
                            std_button(
                                SharedString::from(format!("ctx-rst-{setting_id}")),
                                i18n::tr_zh_str("恢复默认"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(def) = find_setting_by_id(setting_id) {
                                    this.commit_setting(def, json!(dft_reset), cx);
                                }
                            })),
                        )
                    })
                    .into_any_element()
            }
            ContextualBindingKind::EditableChoice { setting_id } => {
                let (cur, _) = self.read_contextual_setting_pair(setting_id);
                let choices = find_setting_by_id(setting_id)
                    .map(|d| d.choices)
                    .unwrap_or(&[]);
                h_dir()
                    .flex_shrink_0()
                    .gap(crate::typography::spx(5.0))
                    .flex_wrap()
                    .children(choices.iter().enumerate().map(|(ci, opt)| {
                        let val = opt.value;
                        let lbl = i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en);
                        let active = if val.is_empty() {
                            cur.is_empty() || cur.eq_ignore_ascii_case("disabled")
                        } else {
                            cur.eq_ignore_ascii_case(val)
                        };
                        let next_v = val.to_string();
                        selectable_chip(
                            SharedString::from(format!("ctx-choice-{setting_id}-{ci}")),
                            lbl,
                            active,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(def) = find_setting_by_id(setting_id) {
                                this.commit_setting(def, json!(next_v), cx);
                            }
                        }))
                    }))
                    .into_any_element()
            }
            ContextualBindingKind::BuiltinReadOnly { key_combos } => {
                render_readonly_key_combos(key_combos, pal).into_any_element()
            }
        };

        h_dir()
            .group(row_group.clone())
            .w_full()
            .min_w_0()
            .min_h(crate::typography::spx(48.0))
            .px(crate::typography::spx(16.0))
            .py(crate::typography::spx(10.0))
            .when(show_top_divider, |r| r.border_t_1().border_color(pal.divider))
            .hover(move |s| s.bg(pal.wash))
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(crate::typography::spx(10.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(210.0))
                    .gap(crate::typography::spx(2.5))
                    .child(
                        h_dir()
                            .min_w_0()
                            .gap(crate::typography::spx(6.5))
                            .items_center()
                            .flex_wrap()
                            .child(truncated_text_with_tooltip(
                                SharedString::from(format!("ctx-title-{entry_id}")),
                                i18n::tr_zh_str(entry.title_zh),
                                13.0,
                                FontWeight::MEDIUM,
                                pal.text_primary,
                            ))
                            .child(status_pill(
                                scope_tone,
                                i18n::tr_zh_str(entry.scope_zh()),
                                pal,
                            ))
                            .when(!entry.is_editable(), |r| {
                                r.child(render_builtin_readonly_badge(pal))
                            }),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("ctx-desc-{entry_id}")),
                            i18n::tr_zh_str(entry.desc_zh),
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
                    .gap(crate::typography::spx(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(right_control)
                    .child(
                        render_jump_to_feature_button(
                            SharedString::from(format!("ctx-jump-{entry_id}")),
                            row_group,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate_with_return_context(
                                target_page,
                                target_sub_tab,
                                i18n::tr_zh_str("快捷键一览"),
                                cx,
                            );
                        })),
                    ),
            )
            .into_any_element()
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
        let is_force_hook = self.is_hotkey_force_hook(hk_name);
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
                    .when(is_force_hook && !raw.is_empty(), |row| {
                        row.child(status_pill(
                            pal.accent,
                            i18n::tr_zh_str("钩子接管"),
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
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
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
                },
            )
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
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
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

    #[test]
    fn view_tab_and_penetrating_search_visibility_rules_match_decision_1a() {
        // 默认全局热键视图：不刷屏展示功能内快捷键
        assert_eq!(
            resolve_hotkey_sections_visibility("global", ""),
            (false, true, false)
        );
        // 切换至功能内快捷键页签：聚焦 7 大场景手风琴
        assert_eq!(
            resolve_hotkey_sections_visibility("contextual", "   "),
            (false, false, true)
        );
        // 搜索框非空时：无论当前在哪个页签，均实时全量穿透全局 + 功能内
        assert_eq!(
            resolve_hotkey_sections_visibility("global", "贴图"),
            (true, true, true)
        );
        assert_eq!(
            resolve_hotkey_sections_visibility("contextual", "Alt+Q"),
            (true, true, true)
        );
    }
}
