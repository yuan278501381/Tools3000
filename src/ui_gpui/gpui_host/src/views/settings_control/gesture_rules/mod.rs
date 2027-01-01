// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_rules/mod.rs — 鼠标手势规则 Master-Detail 工作台入口
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use gpui_kit::component::input::InputState;
use gpui_kit::Entity;

mod rules_table;
mod scope_and_triggers;
mod target_tree;

/// 统计任意 Profile 下的规则条数
pub(super) fn profile_count_of(profiles: &[Value], pname: &str) -> Option<usize> {
    profiles.iter().find_map(|p| {
        if p.get("name").and_then(Value::as_str) == Some(pname) {
            Some(
                p.get("mappings")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0),
            )
        } else {
            None
        }
    })
}

#[derive(Clone)]
pub(super) struct GestureRulesCtx {
    pub(super) gst_search_inp: Entity<InputState>,
    pub(super) gst_code_inp: Entity<InputState>,
    pub(super) gst_scope_proc_inp: Entity<InputState>,
    pub(super) gst_scope_cls_inp: Entity<InputState>,
    pub(super) gst_scope_title_inp: Entity<InputState>,
    pub(super) gst_scope_name_inp: Entity<InputState>,
    pub(super) selected_target: String,
    pub(super) selected_rule_pair: Option<(usize, Value)>,
    pub(super) target_title: String,
    pub(super) target_subtitle: String,
    pub(super) target_icon: &'static str,
    pub(super) is_disabled_target: bool,
    pub(super) active_profile: Option<Value>,
    pub(super) active_profile_name: String,
    pub(super) active_trigger_states: Value,
    pub(super) mappings: Vec<Value>,
    pub(super) total_mappings: usize,
    pub(super) total_enabled_triggers: usize,
    pub(super) enabled_edge_triggers: usize,
    pub(super) edge_triggers_open: bool,
    pub(super) global_mappings: Vec<Value>,
    pub(super) inherit_filter: String,
    pub(super) inherit_summary: super::gesture_shapes::InheritanceSummaryCounts,
    pub(super) filtered_mappings: Vec<(usize, Value)>,
    pub(super) inherited_filtered: Vec<Value>,
    pub(super) running_procs: Vec<(String, String)>,
    pub(super) rules_all: Vec<Value>,
    pub(super) disabled_rules: Vec<(usize, Value)>,
    pub(super) custom_app_rules: Vec<(usize, Value)>,
    pub(super) has_browser_profile: bool,
    pub(super) global_cnt: usize,
    pub(super) browser_cnt: usize,
    pub(super) desktop_cnt: Option<usize>,
    pub(super) taskbar_cnt: Option<usize>,
    pub(super) cat_specs: [(&'static str, String); 9],
    pub(super) rocker_globally_enabled: bool,
    pub(super) has_any_enabled_rocker: bool,
}

/// 精简规则列表中的冗长描述文本，避免与左侧手势轨迹/动作名称重复导致行行 `...` 截断
pub(super) fn condense_gesture_rule_desc(raw_desc: &str, action_name: &str) -> String {
    let t = raw_desc.trim();
    if t.is_empty() || t.eq_ignore_ascii_case(action_name.trim()) { return String::new(); }
    let prefixes = [
        i18n::t_or_str("", "按住右键向上滚动滚轮", "Hold right button and scroll up to "),
        i18n::t_or_str("", "按住右键向下滚动滚轮", "Hold right button and scroll down to "),
        i18n::t_or_str("", "按住右键", "Hold right button to "),
    ];
    let s = prefixes.iter().find_map(|p| t.strip_prefix(p.as_str())).unwrap_or(t).trim();
    if s.is_empty() || s.eq_ignore_ascii_case(action_name.trim()) { String::new() } else { s.to_string() }
}

impl SettingsAppView {
    /// 鼠标手势 Tab 1「手势规则」世界级 Master-Detail 工作台：
    /// 左侧作用目标树（全局 / 免打扰禁用 / 指定应用 / 特殊区域）+ 右侧一体化目标头栏、紧凑触发药丸条与列对齐手势表
    pub(super) fn render_gesture_rules_master_detail(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 预先初始化本页输入控件并按需拉取 32 点自由形状轨迹库
        self.ensure_gesture_shapes_loaded(cx);
        let gst_search_inp = self.get_or_create_input(
            "gst-search-query",
            &i18n::tr_zh_str("搜索手势方向、动作名称或快捷键..."),
            window,
            cx,
        );
        self.ensure_gesture_editor_inputs(window, cx);
        let gst_code_inp = self.get_or_create_input(
            "gst-edit-code",
            &i18n::tr_zh_str("手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）"),
            window,
            cx,
        );
        if let Some(captured) = self.ui_values.remove("gst_screen_record_captured")
            && let Some(code_str) = captured
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let owned = code_str.to_string();
                gst_code_inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                self.gesture_editor_open = true;
            }

        let gst_scope_proc_inp = self.get_or_create_input(
            "gst-scope-proc",
            &i18n::tr_zh_str("目标进程名（如 chrome.exe / code.exe）"),
            window,
            cx,
        );
        let gst_scope_cls_inp = self.get_or_create_input(
            "gst-scope-winclass",
            &i18n::tr_zh_str("可选窗口类名（如 CabinetWClass，留空则匹配该进程全部窗口）"),
            window,
            cx,
        );
        let gst_scope_title_inp = self.get_or_create_input(
            "gst-scope-wintitle",
            &i18n::t_or_str(
                "",
                "窗口标题匹配（可选，如 *YouTube* / *Figma*）",
                "Window title match (optional, e.g. *YouTube* / *Figma*)",
            ),
            window,
            cx,
        );
        let gst_scope_name_inp = self.get_or_create_input(
            "gst-scope-name",
            &i18n::tr_zh_str("显示名称（如 Google Chrome，可选）"),
            window,
            cx,
        );

        let live_search = gst_search_inp.read(cx).value().to_string();
        if live_search != self.gesture_search_query {
            self.gesture_search_query = live_search;
        }

        let gdom = self.domains.get("gesture");
        let (paused, pause_rem_secs, ignore_next_active) =
            resolve_gesture_pause_status(gdom, self.gesture_state_synced_ms, now_epoch_ms());
        if pause_rem_secs > 0 {
            self.ensure_gesture_pause_countdown_ticker(cx);
        }
        let pause_menu_open = *self.ui_flags.get("gst_pause_menu_open").unwrap_or(&false);

        // 解析当前统一选中目标（"global" | "special:desktop" | "special:taskbar" | "profile:<name>" | "rule:<id>"）
        let mut selected_target = self
            .ui_strings
            .get("gst_selected_target")
            .cloned()
            .unwrap_or_else(|| "global".to_string());

        // 若选中的 rule 已被删除则安全回落到 global
        let selected_rule_pair: Option<(usize, Value)> = selected_target
            .strip_prefix("rule:")
            .and_then(|rid| {
                self.gesture_scope_rules
                    .iter()
                    .enumerate()
                    .find(|(_, r)| r.get("id").and_then(Value::as_str) == Some(rid))
                    .map(|(i, r)| (i, r.clone()))
            });
        if selected_target.starts_with("rule:") && selected_rule_pair.is_none() {
            selected_target = "global".to_string();
            self.ui_strings.insert("gst_selected_target".into(), "global".into());
        }

        // 计算目标标题、副标、图标、是否免打扰，以及绑定的 Profile 名
        let (target_title, target_subtitle, target_icon, is_disabled_target, target_profile_name) =
            if let Some((_, ref r)) = selected_rule_pair {
                let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("");
                let win_cls = r.get("windowClass").and_then(Value::as_str).unwrap_or("");
                let win_title = r
                    .get("windowTitle")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let rname = r
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(if !proc_n.is_empty() {
                        proc_n
                    } else if !win_title.is_empty() {
                        win_title
                    } else {
                        win_cls
                    });
                let eff = r.get("effect").and_then(Value::as_i64).unwrap_or(1);
                let mmode = parse_scope_match_mode(r.get("matchMode"));
                let prof_ref = r.get("profileName").and_then(Value::as_str).unwrap_or("");
                let mut sub_parts: Vec<String> = Vec::new();
                if !proc_n.is_empty() {
                    sub_parts.push(proc_n.to_string());
                }
                if !win_title.is_empty() {
                    sub_parts.push(fmt_bilingual(
                        "标题 {{title}}",
                        "Title {{title}}",
                        &[("title", win_title)],
                    ));
                }
                if !win_cls.is_empty() {
                    sub_parts.push(i18n::tr_zh_fmt_str(
                        "窗口类 {{win_cls}}",
                        &[("win_cls", win_cls)],
                    ));
                }
                let base_sub = if sub_parts.is_empty() {
                    i18n::tr_zh_str("应用专属作用域规则")
                } else {
                    sub_parts.join(" · ")
                };
                let sub = match mmode {
                    2 => format!("{} · {}", base_sub, i18n::t_or_str("", "正则 (Regex)", "Regex")),
                    1 => format!("{} · {}", base_sub, i18n::t_or_str("", "通配符", "Wildcard")),
                    _ => base_sub,
                };
                let icon = if eff == 1 { "shield" } else { gesture_target_icon(proc_n) };
                let bound_prof = if !prof_ref.is_empty() {
                    prof_ref.to_string()
                } else {
                    format!("app_{}", normalize_exe_name(proc_n))
                };
                (rname.to_string(), sub, icon, eff == 1, bound_prof)
            } else if selected_target == "special:desktop" {
                (
                    i18n::tr_zh_str("Windows 桌面"),
                    i18n::tr_zh_str("光标位于桌面空白区域时独立生效（Progman / WorkerW）"),
                    "monitor",
                    false,
                    "special_desktop".to_string(),
                )
            } else if selected_target == "special:taskbar" {
                (
                    i18n::tr_zh_str("Windows 任务栏"),
                    i18n::tr_zh_str("光标位于任务栏区域时独立生效（Shell_TrayWnd）"),
                    "layout-grid",
                    false,
                    "special_taskbar".to_string(),
                )
            } else if let Some(pname) = selected_target.strip_prefix("profile:") {
                let sub = if pname == "browser" {
                    i18n::tr_zh_str("在 Chrome / Edge / Firefox 等主流浏览器中自动优先匹配")
                } else {
                    i18n::tr_zh_fmt_str("独立手势配置：{{pname}}", &[("pname", pname)])
                };
                (
                    gesture_profile_display_name(pname),
                    sub,
                    gesture_target_icon(pname),
                    false,
                    pname.to_string(),
                )
            } else {
                (
                    i18n::tr_zh_str("全局默认"),
                    i18n::tr_zh_str("对所有未单独配置专属规则的窗口默认生效"),
                    "globe",
                    false,
                    "default".to_string(),
                )
            };

        if !is_disabled_target && self.gesture_active_profile_name != target_profile_name {
            self.gesture_active_profile_name = target_profile_name.clone();
        }

        let active_profile = self
            .gesture_profiles
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(target_profile_name.as_str()))
            .cloned();
        let active_profile_name = target_profile_name.clone();
        let active_trigger_states = active_profile
            .as_ref()
            .and_then(|p| p.get("triggerStates"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mappings: Vec<Value> = active_profile
            .as_ref()
            .and_then(|p| p.get("mappings"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total_mappings = mappings.len();

        // 计算 17 项触发器启用数与边缘触发器启用数
        let total_enabled_triggers = GESTURE_TRIGGER_SPECS
            .iter()
            .filter(|(tid, _, _)| {
                resolve_trigger_effective_enabled(active_profile.as_ref(), tid, &mappings).0
            })
            .count();
        let enabled_edge_triggers = GESTURE_EDGE_TRIGGER_GROUPS
            .iter()
            .flat_map(|(_, items)| items.iter())
            .filter(|(tid, _)| {
                resolve_trigger_effective_enabled(active_profile.as_ref(), tid, &mappings).0
            })
            .count();
        let edge_triggers_open = *self.ui_flags.get("gst_edge_triggers_open").unwrap_or(&false);

        let super::gesture_shapes::GestureRulesTableView {
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
        } = self.prepare_gesture_rules_table_view(&active_profile_name, &mappings);

        let running_procs = unique_running_processes(&self.open_windows);
        let rules_all = self.gesture_scope_rules.clone();
        let disabled_rules: Vec<(usize, Value)> = rules_all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("effect").and_then(Value::as_i64).unwrap_or(1) == 1)
            .map(|(i, r)| (i, r.clone()))
            .collect();
        let custom_app_rules: Vec<(usize, Value)> = rules_all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("effect").and_then(Value::as_i64).unwrap_or(1) != 1)
            .map(|(i, r)| (i, r.clone()))
            .collect();
        let has_browser_profile = profile_count_of(&self.gesture_profiles, "browser").is_some();
        let global_cnt = profile_count_of(&self.gesture_profiles, "default").unwrap_or(0);
        let browser_cnt = profile_count_of(&self.gesture_profiles, "browser").unwrap_or(0);
        let desktop_cnt = profile_count_of(&self.gesture_profiles, "special_desktop");
        let taskbar_cnt = profile_count_of(&self.gesture_profiles, "special_taskbar");

        let cat_specs: [(&'static str, String); 9] = [
            ("all", i18n::tr_zh_str("全部")),
            ("right", i18n::tr_zh_str("右键")),
            ("shape", i18n::t_or_str("", "形状", "Shapes")),
            ("rocker", i18n::t_or_str("gesture.category.rocker", "摇杆", "Rocker")),
            ("suffix", i18n::t_or_str("", "组合", "Combos")),
            ("middle", i18n::tr_zh_str("中键")),
            ("xbutton", i18n::tr_zh_str("侧键")),
            ("edge", i18n::tr_zh_str("边缘")),
            ("wheel", i18n::tr_zh_str("滚轮")),
        ];
        let rocker_globally_enabled = self
            .domains
            .get("gesture")
            .and_then(|v| v.get("enableRockerGestures"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let has_any_enabled_rocker = mappings.iter().any(|m| {
            m.get("enabled").and_then(Value::as_bool).unwrap_or(true)
                && m.get("gestureCode")
                    .and_then(Value::as_str)
                    .map(is_rocker_gesture_code)
                    .unwrap_or(false)
        });

        let ctx = GestureRulesCtx {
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
            active_profile_name: active_profile_name.clone(),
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
        };
        let target_sidebar_card = self.render_gesture_target_sidebar(pal, is_narrow, &ctx, cx);
        let right_detail_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .when(self.gesture_add_scope_open, |col| {
                col.child(self.render_gesture_add_scope_card(pal, is_narrow, &ctx, cx))
            })
            .child(self.render_gesture_target_header_card(pal, is_narrow, &ctx, cx))
            .when(ctx.is_disabled_target, |col| {
                col.child(self.render_gesture_disabled_target_card(pal, &ctx, cx))
            })
            .when(!ctx.is_disabled_target, |col| {
                col.child(self.render_gesture_trigger_strip_card(pal, &ctx, cx))
                    .child(self.render_gesture_rules_table_card(pal, is_narrow, &ctx, window, cx))
            });
        let prof_export_top = active_profile_name.clone();
        let prof_reset_top = active_profile_name.clone();
        v_flex()
            .gap(px(12.0))
            // 顶部紧凑状态与临时控制栏：未暂停时提供低调的「临时暂停 ▾」「忽略下一次」与导入/导出；暂停或单次忽略时升级为清晰语义恢复横幅
            .child(if paused || ignore_next_active {
                let is_timed = paused && pause_rem_secs > 0;
                let is_ignore_only = !paused && ignore_next_active;
                let accent_c = if is_ignore_only { pal.accent } else { pal.warning };
                let icon_name = if is_timed {
                    "alarm-clock"
                } else if is_ignore_only {
                    "eye-off"
                } else {
                    "pause"
                };
                let headline = if is_timed {
                    i18n::t_or_str("", "鼠标手势已定时暂停", "Mouse gestures are temporarily paused")
                } else if is_ignore_only {
                    i18n::t_or_str(
                        "",
                        "已开启「忽略下一次手势」",
                        "Ignoring the next mouse gesture",
                    )
                } else {
                    i18n::tr_zh_str("鼠标手势当前已临时暂停")
                };
                let subline = if is_ignore_only {
                    i18n::t_or_str(
                        "",
                        "下一次鼠标操作将原样放行，触发一次后自动恢复正常识别",
                        "The very next drag passes through natively, then recognition resumes automatically",
                    )
                } else {
                    i18n::tr_zh_str("右键与侧键已恢复为系统原生拖拽")
                };
                elevated_card(pal)
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_color(accent_c)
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
                                    .child(lucide_svg(icon_name, 15.0).text_color(accent_c))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(headline),
                                    )
                                    .when(is_timed, |r| {
                                        r.child(
                                            div()
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(99.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.warning)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(pal.text_primary)
                                                .child(format_countdown_mmss(pause_rem_secs)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(subline),
                                    ),
                            )
                            .child(
                                std_button(
                                    "gst-resume-paused",
                                    i18n::t_or_str("", "立即恢复", "Resume Now"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .icon(t3k_btn_icon("play"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_flags.insert("gst_pause_menu_open".into(), false);
                                    let dom = this
                                        .domains
                                        .entry("gesture".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "paused", json!(false));
                                    write_dotted_value(dom, "pauseRemainingSec", json!(0));
                                    write_dotted_value(dom, "pauseRemainingSeconds", json!(0));
                                    write_dotted_value(dom, "pauseRemainingMs", json!(0));
                                    write_dotted_value(dom, "pausedUntilMs", json!(0));
                                    write_dotted_value(dom, "ignoreNext", json!(false));
                                    this.gesture_state_synced_ms = now_epoch_ms();
                                    this.invoke_host_action_and_refresh(
                                        "gesture.pauseForMinutes",
                                        json!({ "minutes": 0 }),
                                        i18n::tr_zh_str("已恢复鼠标手势识别"),
                                        "gesture",
                                        cx,
                                    );
                                })),
                            ),
                    )
                    .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "gst-timed-pause-trigger",
                                    i18n::t_or_str("", "临时暂停 ▾", "Pause Temporarily ▾"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !*this
                                        .ui_flags
                                        .get("gst_pause_menu_open")
                                        .unwrap_or(&false);
                                    this.ui_flags.insert("gst_pause_menu_open".into(), next);
                                    cx.notify();
                                })),
                            )
                            .when(pause_menu_open, |row| {
                                row.child(
                                    h_dir()
                                        .gap(px(4.0))
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .items_center()
                                        .children([
                                            (5u64, i18n::t_or_str("", "暂停 5 分钟", "Pause 5 min")),
                                            (15u64, i18n::t_or_str("", "暂停 15 分钟", "Pause 15 min")),
                                            (30u64, i18n::t_or_str("", "暂停 30 分钟", "Pause 30 min")),
                                        ].into_iter().map(|(mins, lbl)| {
                                            let mins_s = mins.to_string();
                                            std_button(
                                                SharedString::from(format!("gst-pause-min-{mins}")),
                                                lbl,
                                                22.0,
                                            )
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert("gst_pause_menu_open".into(), false);
                                                let dom = this
                                                    .domains
                                                    .entry("gesture".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "paused", json!(true));
                                                write_dotted_value(dom, "pauseRemainingSec", json!(mins * 60));
                                                write_dotted_value(dom, "pauseRemainingSeconds", json!(mins * 60));
                                                write_dotted_value(dom, "ignoreNext", json!(false));
                                                this.gesture_state_synced_ms = now_epoch_ms();
                                                this.ensure_gesture_pause_countdown_ticker(cx);
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.pauseForMinutes",
                                                    json!({ "minutes": mins }),
                                                    fmt_bilingual(
                                                        "已临时暂停鼠标手势 {{m}} 分钟",
                                                        "Mouse gestures paused for {{m}} minutes",
                                                        &[("m", mins_s.as_str())],
                                                    ),
                                                    "gesture",
                                                    cx,
                                                );
                                            }))
                                        })),
                                )
                            })
                            .child(
                                std_button(
                                    "gst-ignore-next-btn",
                                    i18n::t_or_str("", "忽略下一次", "Ignore Next"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("eye-off"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_flags.insert("gst_pause_menu_open".into(), false);
                                    let dom = this
                                        .domains
                                        .entry("gesture".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "ignoreNext", json!(true));
                                    this.invoke_host_action_and_refresh(
                                        "gesture.ignoreNext",
                                        json!({}),
                                        i18n::t_or_str(
                                            "",
                                            "已开启：将自动放行下一次鼠标手势",
                                            "Next mouse gesture will be ignored",
                                        ),
                                        "gesture",
                                        cx,
                                    );
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                std_button(
                                    "gst-top-import-pack",
                                    i18n::t_or_str("", "导入手势包", "Import Pack"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_gesture_import_profile(cx);
                                })),
                            )
                            .child(
                                std_button(
                                    "gst-top-reset-presets",
                                    i18n::t_or_str("", "恢复默认预置", "Reset Default Presets"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let is_builtin_prof = matches!(
                                        prof_reset_top.as_str(),
                                        "default" | "browser" | "special_desktop" | "special_taskbar"
                                    );
                                    let target_prof = if is_builtin_prof {
                                        prof_reset_top.as_str()
                                    } else {
                                        "all"
                                    };
                                    this.invoke_host_action_and_refresh(
                                        "gesture.resetDefaultPresets",
                                        json!({ "profile": target_prof }),
                                        i18n::t_or_str(
                                            "",
                                            "已恢复完整出厂默认手势预置方案",
                                            "Default gesture presets restored",
                                        ),
                                        "gesture",
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "gst-top-export-pack",
                                    i18n::t_or_str("", "导出当前", "Export Current"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("upload"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.trigger_gesture_export_profile(prof_export_top.clone(), cx);
                                })),
                            ),
                    )
                    .into_any_element()
            })
            .when(!self.elevated, |col| {
                col.child(notice_banner(
                    "shield",
                    pal.warning,
                    i18n::tr_zh_str("当前以标准用户权限运行"),
                    i18n::tr_zh_str("在任务管理器、管理员终端等高权限窗口上，Windows 会拦截非提权进程的鼠标手势；如需全局生效可在常规设置中开启管理员运行。"),
                    pal,
                ))
            })
            // 左右 Master-Detail 工作台主体（窄屏自动上下堆叠）
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir().items_start())
                    .gap(px(14.0))
                    .child(target_sidebar_card)
                    .child(right_detail_col),
            )
            .into_any_element()
    }

}
