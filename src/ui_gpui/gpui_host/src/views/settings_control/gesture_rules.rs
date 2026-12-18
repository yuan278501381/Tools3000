// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_rules.rs — 鼠标手势规则 Master-Detail 目标树与规则表工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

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
        // 预先初始化本页输入控件（供新建/编辑手势与添加应用规则复用）
        let gst_search_inp = self.get_or_create_input(
            "gst-search-query",
            &i18n::tr_zh_str("搜索手势方向、动作名称或快捷键..."),
            window,
            cx,
        );
        let gst_code_inp = self.get_or_create_input(
            "gst-edit-code",
            &i18n::tr_zh_str("手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）"),
            window,
            cx,
        );
        if let Some(captured) = self.ui_values.remove("gst_screen_record_captured") {
            if let Some(code_str) = captured
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let owned = code_str.to_string();
                gst_code_inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                self.gesture_editor_open = true;
            }
        }
        let _ = self.get_or_create_input("gst-edit-name", &i18n::tr_zh_str("动作显示名称（如 关闭标签页 / 区域截图）"), window, cx);
        let _ = self.get_or_create_input("gst-edit-desc", &i18n::tr_zh_str("动作说明备注（可选）"), window, cx);
        let _ = self.get_or_create_input("gst-edit-keystroke", &i18n::tr_zh_str("组合键（如 Alt+Left / Ctrl+W / Win+Tab）"), window, cx);
        let _ = self.get_or_create_input("gst-edit-builtin-cmd", &i18n::tr_zh_str("输入内置命令编号（0-56），或点击下方常用命令选择"), window, cx);
        let _ = self.get_or_create_input("gst-edit-builtin-param", &i18n::t_or_str("", "可选命令参数（分屏布局 / 工作区 / 动作流 ID）", "Optional param (layout / workspace / workflow ID)"), window, cx);
        let _ = self.get_or_create_input("gst-edit-prog-path", &i18n::tr_zh_str("程序路径或命令（如 notepad.exe / C:\\...）"), window, cx);
        let _ = self.get_or_create_input("gst-edit-prog-args", &i18n::tr_zh_str("启动参数（可选）"), window, cx);
        let _ = self.get_or_create_input("gst-edit-match-cmdline", &i18n::tr_zh_str("可选命令行 / Profile 匹配关键字"), window, cx);
        let _ = self.get_or_create_input("gst-edit-match-title", &i18n::tr_zh_str("可选窗口标题匹配关键字"), window, cx);
        let _ = self.get_or_create_input("gst-edit-shell-workdir", &i18n::tr_zh_str("自定义工作目录（如 D:\\Projects，支持 {{dir}}）"), window, cx);
        let _ = self.get_or_create_textarea("gst-edit-shell-cmd-area", &i18n::tr_zh_str("多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}）"), 3, 8, window, cx);
        let _ = self.get_or_create_textarea(
            "gst-edit-lua-area",
            &i18n::t_or_str(
                "gesture.lua.placeholder",
                "-- Lua 本地自动化脚本示例（兼容旧版 easy.* / tools3000.*）\nt3k.toast(\"Hello from Tools3000!\")",
                "-- Lua local automation script example (compatible with legacy easy.* / tools3000.*)\nt3k.toast(\"Hello from Tools3000!\")",
            ),
            4,
            12,
            window,
            cx,
        );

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

        // 统计任意 Profile 下的规则条数
        let profile_count_of = |profiles: &[Value], pname: &str| -> Option<usize> {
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
        };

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
                        &[("win_cls", &format!("{}", win_cls))],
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
                    i18n::tr_zh_fmt_str("独立手势配置：{{pname}}", &[("pname", &format!("{}", pname))])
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

        let search_q = self.gesture_search_query.trim().to_ascii_lowercase();
        let filter_cat = self.gesture_filter_cat;
        let filtered_mappings: Vec<(usize, Value)> = mappings
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
                if !gesture_mapping_matches_category(code, filter_cat) {
                    return false;
                }
                if search_q.is_empty() {
                    return true;
                }
                let action = m.get("action").unwrap_or(&Value::Null);
                let (aname, abdg, adet) = format_gesture_action_summary(action, &self.domains);
                let adesc = localize_gesture_preset_text(
                    action.get("description").and_then(Value::as_str).unwrap_or(""),
                );
                let (pfx, track) = format_gesture_code_pretty(code);
                code.to_ascii_lowercase().contains(&search_q)
                    || pfx.to_ascii_lowercase().contains(&search_q)
                    || track.to_ascii_lowercase().contains(&search_q)
                    || aname.to_ascii_lowercase().contains(&search_q)
                    || abdg.to_ascii_lowercase().contains(&search_q)
                    || adet.to_ascii_lowercase().contains(&search_q)
                    || adesc.to_ascii_lowercase().contains(&search_q)
            })
            .map(|(i, m)| (i, m.clone()))
            .collect();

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

        let cat_specs: [(&'static str, String); 8] = [
            ("all", i18n::tr_zh_str("全部")),
            ("right", i18n::tr_zh_str("右键")),
            ("rocker", i18n::t_or_str("gesture.category.rocker", "摇杆", "Rocker")),
            ("suffix", i18n::t_or_str("gesture.category.suffix", "末端组合", "Suffix Combo")),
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

        let target_sidebar_card = elevated_card(pal)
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
            );

        // ── 构建右侧「添加/编辑应用目标」内联折叠卡（原生屏幕准星抓窗 + 常见软件预设 + 窗口标题匹配 + 运行中窗口卡片） ──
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

        // ── 构建右侧详情主区 ──
        let prof_batch = active_profile_name.clone();
        let right_detail_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            // 添加应用规则折叠表单
            .when(self.gesture_add_scope_open, |col| {
                col.child(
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
                                                    i18n::tr_zh_fmt_str("{{wtitle}}\n进程：{{proc_n}}", &[("wtitle", &format!("{}", wtitle)), ("proc_n", &format!("{}", proc_n))])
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
                                        .child(Input::new(&gst_scope_proc_inp).cleanable(true)),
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
                                        .child(Input::new(&gst_scope_name_inp).cleanable(true)),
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
                                .child(Input::new(&gst_scope_title_inp).cleanable(true)),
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
                                    .child(Input::new(&gst_scope_cls_inp).cleanable(true)),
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
                                                    i18n::tr_zh_fmt_str("已为 {{disp_name}} 创建专属手势配置", &[("disp_name", &format!("{}", disp_name))])
                                                } else {
                                                    i18n::tr_zh_fmt_str("已将 {{disp_name}} 加入手势免打扰", &[("disp_name", &format!("{}", disp_name))])
                                                },
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 目标头栏卡片（清晰显示“正在配置谁” + 策略切换或录制新手势入口）
            .child({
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
            })
            // ── 分支 A：若当前目标处于免打扰禁用态，呈现简洁空态说明卡 ──
            .when(is_disabled_target, |col| {
                let rule_opt_restore = selected_rule_pair.clone();
                let rules_restore = rules_all.clone();
                col.child(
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
                                .child(i18n::tr_zh_fmt_str("「{{target_title}}」已开启手势免打扰", &[("target_title", &format!("{}", target_title))])),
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
                        }),
                )
            })
            // ── 分支 B：正常手势配置态（紧凑触发药丸条 + 列对齐手势规则表） ──
            .when(!is_disabled_target, |col| {
                // 1. 紧凑「触发方式」图标药丸条（彻底告别 17 行竖墙与晦涩三态词）
                let trigger_strip_card = elevated_card(pal)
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
                                                i18n::tr_zh_fmt_str("已关闭「{{trig_lbl}}」触发", &[("trig_lbl", &format!("{}", trig_lbl))])
                                            } else {
                                                i18n::tr_zh_fmt_str("已开启「{{trig_lbl}}」触发", &[("trig_lbl", &format!("{}", trig_lbl))])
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
                                                            i18n::tr_zh_fmt_str("已关闭「{{trig_lbl}}」", &[("trig_lbl", &format!("{}", trig_lbl))])
                                                        } else {
                                                            i18n::tr_zh_fmt_str("已开启「{{trig_lbl}}」", &[("trig_lbl", &format!("{}", trig_lbl))])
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
                    });

                // 2. 清晰列对齐的「手势规则表」卡片（双击即编辑、无 #编号、实体键帽、悬停排序）
                let viewport_w_f32: f32 = window.viewport_size().width.into();
                let sidebar_collapsed = self
                    .sidebar_user_collapsed
                    .unwrap_or(viewport_w_f32 < 900.0);
                let table_mode = resolve_gesture_table_layout_mode(
                    viewport_w_f32,
                    sidebar_collapsed,
                    is_narrow,
                    crate::typography::current_ui_scale_factor(),
                );
                let use_wide_5col = table_mode == GestureTableLayoutMode::WideFiveCol;
                let use_medium_2row = table_mode == GestureTableLayoutMode::MediumStackedContent;
                let use_narrow_card = table_mode == GestureTableLayoutMode::NarrowCard;
                let col_track_w = crate::typography::spx(if use_wide_5col { 158.0 } else { 146.0 });
                let col_exec_w = crate::typography::spx(186.0);
                let col_sw_w = crate::typography::spx(56.0);
                let col_ops_w = crate::typography::spx(104.0);
                let col_right_combined_w = crate::typography::spx(152.0);

                let rules_table_card = elevated_card(pal)
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(15.0))
                    .gap(px(10.0))
                    // 工具栏：分类筛选 + 搜索框 + （应用规则模式下的录制按钮）
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                            .gap(px(8.0))
                            .child(
                                segmented_track(pal).flex_wrap().children(cat_specs.iter().map(|(cid, lbl)| {
                                    let active = self.gesture_filter_cat == *cid;
                                    let next_cat = *cid;
                                    segmented_item(
                                        SharedString::from(format!("gst-cat-{cid}")),
                                        lbl.clone(),
                                        active,
                                        24.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.gesture_filter_cat = next_cat;
                                        cx.notify();
                                    }))
                                })),
                            )
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(150.0))
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&gst_search_inp).cleanable(true)))
                                    .child(
                                        std_button(
                                            "gst-tbl-import",
                                            i18n::t_or_str("", "导入", "Import"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_gesture_import_profile(cx);
                                        })),
                                    )
                                    .child({
                                        let prof_exp = active_profile_name.clone();
                                        std_button(
                                            "gst-tbl-export",
                                            i18n::t_or_str("", "导出", "Export"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("upload"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_gesture_export_profile(prof_exp.clone(), cx);
                                        }))
                                    })
                                    .when(selected_rule_pair.is_some(), |r| {
                                        r.child(
                                            std_button("gst-toggle-editor-app", i18n::tr_zh_str("录制新手势"), BTN_H_COMPACT)
                                                .primary()
                                                .icon(t3k_btn_icon("plus"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_new_gesture_editor(window, cx);
                                                })),
                                        )
                                    }),
                            ),
                    )
                    // 仅在「摇杆」分类视图下展开：经典鼠标摇杆方案一键套用卡片区（其他分类零噪点）
                    .when(self.gesture_filter_cat == "rocker", |card| {
                        let prof_dis = active_profile_name.clone();
                        let maps_dis = mappings.clone();
                        let trigs_dis = active_trigger_states.clone();
                        let prof_for_presets = active_profile_name.clone();
                        let maps_for_presets = mappings.clone();
                        let trigs_for_presets = active_trigger_states.clone();
                        let cols = if is_narrow { 1usize } else { 2usize };

                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                // 标题行：左图标 + 标题 + 简明说明；右柔和「停用全部摇杆」按钮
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
                                                .items_center()
                                                .gap(px(9.0))
                                                .child(
                                                    div()
                                                        .size(px(30.0))
                                                        .flex_shrink_0()
                                                        .rounded(px(8.0))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            lucide_svg("mouse-pointer-click", 15.0)
                                                                .text_color(pal.accent_text),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(1.5))
                                                        .child(
                                                            div()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or(
                                                                    "gesture.rocker.presetsPanelTitle",
                                                                    "经典鼠标摇杆方案 · 一键套用至当前配置",
                                                                    "Classic Rocker Presets · One-Click Apply",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_start_dir()
                                                                .whitespace_normal()
                                                                .line_height(crate::typography::spx(17.0))
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "gesture.rocker.presetsPanelSubtitle",
                                                                    "支持按住不松连续轻点；不同应用或浏览器可分别套用独立方案，不影响其他手势",
                                                                    "Supports repeated clicks while held; apply distinct presets per app without altering other gestures",
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            std_button(
                                                "gst-rocker-disable-all",
                                                i18n::t_or_str(
                                                    "gesture.rocker.disableAllBtn",
                                                    "停用全部摇杆",
                                                    "Disable All Rockers",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("ban"))
                                            .disabled(!has_any_enabled_rocker)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let (next_maps, changed) =
                                                    disable_all_rocker_mappings(&maps_dis);
                                                if changed == 0 {
                                                    return;
                                                }
                                                if let Some(prof) =
                                                    this.gesture_profiles.iter_mut().find(|p| {
                                                        p.get("name").and_then(Value::as_str)
                                                            == Some(prof_dis.as_str())
                                                    })
                                                {
                                                    if let Some(obj) = prof.as_object_mut() {
                                                        obj.insert(
                                                            "mappings".into(),
                                                            Value::Array(next_maps.clone()),
                                                        );
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateProfile",
                                                    json!({
                                                        "name": prof_dis,
                                                        "mappings": next_maps,
                                                        "triggerStates": trigs_dis,
                                                    }),
                                                    i18n::t_or_str(
                                                        "gesture.rocker.disabledAllToast",
                                                        "已停用当前配置中的全部摇杆手势",
                                                        "Disabled all rocker gestures in the current profile",
                                                    ),
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                // 响应式 2 列（窄屏单列）经典摇杆方案卡片网格
                                .child(
                                    v_flex().w_full().min_w_0().gap(px(8.0)).children(
                                        ROCKER_SCENARIO_PRESETS.chunks(cols).map(|row| {
                                            let pad = cols.saturating_sub(row.len());
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .children(row.iter().map(|preset| {
                                                    let is_matched = rocker_globally_enabled
                                                        && matches_rocker_scenario_preset(
                                                            &maps_for_presets,
                                                            preset,
                                                        );
                                                    let title_txt = i18n::t_or_str(
                                                        preset.title_i18n_key,
                                                        preset.title_zh,
                                                        preset.title_en,
                                                    );
                                                    let summary_txt = i18n::t_or_str(
                                                        preset.summary_i18n_key,
                                                        preset.summary_zh,
                                                        preset.summary_en,
                                                    );
                                                    let title_for_toast = title_txt.clone();
                                                    let prof_p = prof_for_presets.clone();
                                                    let maps_p = maps_for_presets.clone();
                                                    let trigs_p = trigs_for_presets.clone();
                                                    let preset_ref = *preset;

                                                    v_flex()
                                                        .id(SharedString::from(format!(
                                                            "gst-rocker-preset-{}",
                                                            preset.id
                                                        )))
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(12.0))
                                                        .py(px(10.0))
                                                        .rounded(px(10.0))
                                                        .gap(px(6.0))
                                                        .cursor_pointer()
                                                        .border_1()
                                                        .when(is_matched, |el| {
                                                            el.bg(pal.accent_soft)
                                                                .border_color(pal.accent_border)
                                                        })
                                                        .when(!is_matched, |el| {
                                                            el.bg(pal.surface_elevated)
                                                                .border_color(pal.border_hairline)
                                                                .hover(move |s| {
                                                                    s.bg(pal.wash)
                                                                        .border_color(pal.border_subtle)
                                                                })
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let (next_maps, has_enabled_rule) =
                                                                apply_rocker_scenario_preset_to_mappings(
                                                                    &maps_p,
                                                                    &preset_ref,
                                                                );
                                                            let next_trigs =
                                                                ensure_right_trigger_not_disabled(
                                                                    &trigs_p,
                                                                );
                                                            let was_rocker_on = this
                                                                .domains
                                                                .get("gesture")
                                                                .and_then(|v| {
                                                                    v.get("enableRockerGestures")
                                                                })
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            if has_enabled_rule {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("gesture".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "enableRockerGestures",
                                                                    json!(true),
                                                                );
                                                                if !was_rocker_on
                                                                    && is_ipc_connected()
                                                                {
                                                                    call_rpc_fire_and_forget(
                                                                        "settings",
                                                                        "gesture.updateSettings",
                                                                        json!({ "enableRockerGestures": true }),
                                                                    );
                                                                }
                                                            }
                                                            if let Some(prof) = this
                                                                .gesture_profiles
                                                                .iter_mut()
                                                                .find(|p| {
                                                                    p.get("name")
                                                                        .and_then(Value::as_str)
                                                                        == Some(prof_p.as_str())
                                                                })
                                                            {
                                                                if let Some(obj) =
                                                                    prof.as_object_mut()
                                                                {
                                                                    obj.insert(
                                                                        "mappings".into(),
                                                                        Value::Array(
                                                                            next_maps.clone(),
                                                                        ),
                                                                    );
                                                                    obj.insert(
                                                                        "triggerStates".into(),
                                                                        next_trigs.clone(),
                                                                    );
                                                                }
                                                            }
                                                            let toast_msg = i18n::tf_str(
                                                                "gesture.rocker.presetAppliedToast",
                                                                &[("name", title_for_toast.as_str())],
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "gesture.updateProfile",
                                                                json!({
                                                                    "name": prof_p,
                                                                    "mappings": next_maps,
                                                                    "triggerStates": next_trigs,
                                                                }),
                                                                toast_msg,
                                                                "gesture",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            h_dir()
                                                                .w_full()
                                                                .min_w_0()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .child(
                                                                    h_dir()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .items_center()
                                                                        .gap(px(7.5))
                                                                        .child(
                                                                            div()
                                                                                .size(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .rounded(px(7.0))
                                                                                .bg(if is_matched {
                                                                                    pal.accent
                                                                                } else {
                                                                                    pal.wash
                                                                                })
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(
                                                                                    lucide_svg(
                                                                                        preset.icon,
                                                                                        14.0,
                                                                                    )
                                                                                    .text_color(
                                                                                        if is_matched {
                                                                                            pal.on_accent
                                                                                        } else {
                                                                                            pal.text_secondary
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .whitespace_normal()
                                                                                .text_start_dir()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                .text_color(if is_matched {
                                                                                    pal.accent_text
                                                                                } else {
                                                                                    pal.text_primary
                                                                                })
                                                                                .child(title_txt),
                                                                        ),
                                                                )
                                                                .when(is_matched, |r| {
                                                                    r.child(calm_dot_badge(
                                                                        i18n::t_or_str(
                                                                            "gesture.rocker.presetActiveBadge",
                                                                            "当前生效",
                                                                            "Active",
                                                                        ),
                                                                        pal.accent,
                                                                        pal,
                                                                    ))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .line_height(crate::typography::spx(17.5))
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if is_matched {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                })
                                                                .child(summary_txt),
                                                        )
                                                }))
                                                .children((0..pad).map(|_| div().flex_1().min_w_0()))
                                        }),
                                    ),
                                ),
                        )
                    })
                    // 容器自适应列头锚点：宽容器呈 5 列对齐表；中容器呈 3 列（轨迹 | 动作与执行内容 | 开关与操作）；窄容器切卡片无表头
                    .when(!use_narrow_card && !filtered_mappings.is_empty(), |card| {
                        let shown_str = filtered_mappings.len().to_string();
                        let total_str = total_mappings.to_string();
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(6.0))
                                .pt(px(2.0))
                                .pb(px(4.0))
                                .border_b_1()
                                .border_color(pal.divider)
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(col_track_w)
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("手势轨迹")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_fmt_str(
                                            "动作名称（{{shown}}/{{total}}）",
                                            &[("shown", &shown_str), ("total", &total_str)],
                                        )),
                                )
                                .when(use_wide_5col, |hdr| {
                                    hdr.child(
                                        div()
                                            .w(col_exec_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("执行内容")),
                                    )
                                    .child(
                                        div()
                                            .w(col_sw_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("启用")),
                                    )
                                    .child(
                                        div()
                                            .w(col_ops_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .text_end_dir()
                                            .child(i18n::tr_zh_str("操作")),
                                    )
                                })
                                .when(use_medium_2row, |hdr| {
                                    hdr.child(
                                        div()
                                            .w(col_right_combined_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .text_end_dir()
                                            .child(i18n::tr_zh_str("操作")),
                                    )
                                }),
                        )
                    })
                    // 手势映射列表行
                    .child(if filtered_mappings.is_empty() {
                        div()
                            .py(px(20.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_center()
                            .child(if total_mappings == 0 {
                                i18n::tr_zh_str("当前目标暂无手势规则；点击「录制新手势」即可直接在屏幕上绘制添加")
                            } else {
                                i18n::tr_zh_str("当前筛选条件下没有匹配的手势规则")
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .children(filtered_mappings.into_iter().enumerate().map(|(row_idx, (orig_idx, m))| {
                                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("").to_string();
                                let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let instant = m.get("instantExecute").and_then(Value::as_bool).unwrap_or(false);
                                let silent = m.get("silentToast").and_then(Value::as_bool).unwrap_or(false);
                                let action_val = m.get("action").cloned().unwrap_or_else(|| json!({}));
                                let atype = action_val.get("type").and_then(Value::as_i64).unwrap_or(-1);
                                let (aname, abdg, adet) = format_gesture_action_summary(&action_val, &self.domains);
                                let adesc = localize_gesture_preset_text(
                                    action_val
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .unwrap_or(""),
                                );
                                let (pfx, pretty_track) = format_gesture_code_pretty(&code);
                                let track_badge = compact_gesture_badge(&pfx, &pretty_track);
                                let row_is_rocker = is_rocker_gesture_code(&code);

                                let prof_sw = active_profile_name.clone();
                                let maps_sw = mappings.clone();
                                let trigs_sw = active_trigger_states.clone();
                                let code_sw = code.clone();
                                let prof_up = active_profile_name.clone();
                                let prof_dn = active_profile_name.clone();
                                let prof_del = active_profile_name.clone();
                                let maps_del = mappings.clone();
                                let trigs_del = active_trigger_states.clone();
                                let del_label = aname.clone();

                                let code_edit_btn = code.clone();
                                let action_edit_btn = action_val.clone();
                                let code_edit_dbl = code.clone();
                                let action_edit_dbl = action_val.clone();

                                let row_hover_key = format!("{active_profile_name}:{orig_idx}");
                                let is_row_hovered = self
                                    .ui_strings
                                    .get("_gst_hover_row")
                                    .map(|s| s == &row_hover_key)
                                    .unwrap_or(false);
                                let rhk_enter = row_hover_key.clone();

                                let show_detail_text = !adet.is_empty() && adet != aname;
                                let exec_content_el: AnyElement =
                                    if atype == 0 && !adet.is_empty() && adet != i18n::tr_zh_str("未配置按键") {
                                        kbd_combo_compact(&adet, pal).into_any_element()
                                    } else {
                                        h_dir()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(calm_dot_badge(
                                                abdg,
                                                match atype {
                                                    0 => pal.accent,
                                                    2 => pal.success,
                                                    3 => pal.warning,
                                                    6 => pal.text_secondary,
                                                    _ => pal.text_muted,
                                                },
                                                pal,
                                            ))
                                            .when(show_detail_text, |r| {
                                                r.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("gst-det-{orig_idx}")),
                                                        adet,
                                                        crate::typography::TYPE_CAPTION,
                                                        FontWeight::MEDIUM,
                                                        pal.text_secondary,
                                                    )
                                                    .flex_1(),
                                                )
                                            })
                                            .into_any_element()
                                    };

                                let switch_el = div()
                                    .when(use_wide_5col, |d| d.w(col_sw_w).flex_shrink_0())
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .child(
                                        Switch::new(SharedString::from(format!("gst-m-sw-{orig_idx}")))
                                            .small()
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut next_maps = maps_sw.clone();
                                                if let Some(obj) = next_maps.get_mut(orig_idx).and_then(Value::as_object_mut) {
                                                    obj.insert("enabled".into(), json!(*next_en));
                                                }
                                                let next_trigs = if *next_en {
                                                    ensure_trigger_enabled_for_code(&trigs_sw, &code_sw)
                                                } else {
                                                    trigs_sw.clone()
                                                };
                                                let enabled_rocker = *next_en && is_rocker_gesture_code(&code_sw);
                                                if enabled_rocker {
                                                    let was_rocker_on = this
                                                        .domains
                                                        .get("gesture")
                                                        .and_then(|v| v.get("enableRockerGestures"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let dom = this
                                                        .domains
                                                        .entry("gesture".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "enableRockerGestures", json!(true));
                                                    if !was_rocker_on && is_ipc_connected() {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "gesture.updateSettings",
                                                            json!({ "enableRockerGestures": true }),
                                                        );
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateProfile",
                                                    json!({
                                                        "name": prof_sw,
                                                        "mappings": next_maps,
                                                        "triggerStates": next_trigs,
                                                    }),
                                                    if enabled_rocker {
                                                        i18n::t_or_str(
                                                            "gesture.rocker.enabledAutoActivated",
                                                            "已启用双键摇杆手势并自动激活摇杆总开关",
                                                            "Enabled rocker gesture and automatically activated Rocker Gestures",
                                                        )
                                                    } else if *next_en {
                                                        i18n::tr_zh_str("已启用该手势规则")
                                                    } else {
                                                        i18n::tr_zh_str("已停用该手势规则")
                                                    },
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                    );

                                let ops_el = h_dir()
                                    .when(use_wide_5col, |d| d.w(col_ops_w).flex_shrink_0())
                                    .justify_end()
                                    .gap(px(2.0))
                                    .items_center()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .when(is_row_hovered && orig_idx > 0, |r| {
                                        r.child(
                                            icon_button(
                                                SharedString::from(format!("gst-m-up-{orig_idx}")),
                                                "arrow-up",
                                                i18n::tr_zh_str("上移顺序"),
                                                24.0,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.reorderMappings",
                                                    json!({
                                                        "profile": prof_up,
                                                        "fromIndex": orig_idx,
                                                        "toIndex": orig_idx - 1,
                                                    }),
                                                    i18n::tr_zh_str("已上移手势顺序"),
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .when(is_row_hovered && orig_idx + 1 < total_mappings, |r| {
                                        r.child(
                                            icon_button(
                                                SharedString::from(format!("gst-m-dn-{orig_idx}")),
                                                "arrow-down",
                                                i18n::tr_zh_str("下移顺序"),
                                                24.0,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.reorderMappings",
                                                    json!({
                                                        "profile": prof_dn,
                                                        "fromIndex": orig_idx,
                                                        "toIndex": orig_idx + 1,
                                                    }),
                                                    i18n::tr_zh_str("已下移手势顺序"),
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        icon_button(
                                            SharedString::from(format!("gst-m-ed-{orig_idx}")),
                                            "pencil",
                                            i18n::tr_zh_str("编辑手势（也可直接双击行）"),
                                            24.0,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_edit_gesture_editor(
                                                orig_idx,
                                                code_edit_btn.clone(),
                                                action_edit_btn.clone(),
                                                instant,
                                                silent,
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        ctrl_flat_trash_button(
                                            SharedString::from(format!("gst-m-del-{orig_idx}")),
                                            i18n::tr_zh_str("删除此手势规则"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next_maps = maps_del.clone();
                                            if orig_idx < next_maps.len() {
                                                next_maps.remove(orig_idx);
                                            }
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("确认删除手势规则"),
                                                i18n::tr_zh_fmt_str("确定要从当前配置中移除手势「{{del_label}}」吗？此操作无法撤销。", &[("del_label", &format!("{}", del_label))]),
                                                i18n::tr_zh_str("确认删除"),
                                                true,
                                                "gesture.updateProfile",
                                                json!({
                                                    "name": prof_del,
                                                    "mappings": next_maps,
                                                    "triggerStates": trigs_del,
                                                }),
                                                i18n::tr_zh_str("已删除该手势规则"),
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    );

                                let title_badges_row = h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if enabled { pal.text_primary } else { pal.text_muted })
                                            .child(aname),
                                    )
                                    .when(instant, |r| r.child(calm_dot_badge(i18n::tr_zh_str("即时"), pal.warning, pal)))
                                    .when(silent, |r| r.child(micro_tag(i18n::tr_zh_str("静默"), false, pal)));

                                div()
                                    .id(SharedString::from(format!("gst-rule-row-{orig_idx}")))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px(px(6.0))
                                    .py(px(7.5))
                                    .rounded(px(R_CONTROL))
                                    .when(row_idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered {
                                            this.ui_strings.insert("_gst_hover_row".into(), rhk_enter.clone());
                                            cx.notify();
                                        } else if this.ui_strings.get("_gst_hover_row").map(String::as_str) == Some(rhk_enter.as_str()) {
                                            this.ui_strings.remove("_gst_hover_row");
                                            cx.notify();
                                        }
                                    }))
                                    // 支持直接双击整行打开编辑弹窗（对齐 WebView2 高效手感）
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                                            if ev.click_count >= 2 {
                                                this.open_edit_gesture_editor(
                                                    orig_idx,
                                                    code_edit_dbl.clone(),
                                                    action_edit_dbl.clone(),
                                                    instant,
                                                    silent,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                    .flex()
                                    .when(use_narrow_card, |d| d.flex_col())
                                    .when(!use_narrow_card, |d| d.flex_row_dir().items_center())
                                    .gap(px(10.0))
                                    // 列 1：动态手势预览 + 紧贴的触发方式/方向短标签
                                    .child(
                                        h_dir()
                                            .when(!use_narrow_card, |d| d.w(col_track_w).flex_shrink_0().overflow_hidden())
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(render_gesture_stroke_preview(
                                                SharedString::from(format!(
                                                    "gst-row-anim-{active_profile_name}-{orig_idx}-{code}"
                                                )),
                                                &code,
                                                GesturePreviewOptions {
                                                    width: 70.0,
                                                    height: 36.0,
                                                    animate: is_row_hovered,
                                                    dimmed: !enabled,
                                                    highlighted: is_row_hovered,
                                                    show_studio_grid: false,
                                                },
                                                pal,
                                            ))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .when(row_is_rocker, |r| {
                                                        r.child(
                                                            lucide_svg("mouse-pointer-click", 12.0)
                                                                .text_color(if enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                        )
                                                    })
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "gst-track-bdg-{orig_idx}"
                                                            )),
                                                            track_badge,
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            if enabled {
                                                                pal.text_secondary
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                        )
                                                        .flex_1(),
                                                    ),
                                            ),
                                    )
                                    // 列 2 + 右侧区域：中容器 (MediumStackedContent) 双行承载键帽与描述，宽容器独立 5 列
                                    .map(|row| {
                                        if use_medium_2row {
                                            row.child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(4.0))
                                                    .child(title_badges_row)
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(exec_content_el)
                                                            .when(!adesc.is_empty(), |r| {
                                                                r.child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .text_color(pal.text_muted)
                                                                        .child(adesc),
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .w(col_right_combined_w)
                                                    .flex_shrink_0()
                                                    .justify_end()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(switch_el)
                                                    .child(ops_el),
                                            )
                                        } else {
                                            row.child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(2.0))
                                                    .child(title_badges_row)
                                                    .when(!adesc.is_empty(), |col| {
                                                        col.child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(adesc),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .when(use_wide_5col, |d| d.w(col_exec_w).flex_shrink_0().overflow_hidden())
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(exec_content_el),
                                            )
                                            .child(switch_el)
                                            .child(ops_el)
                                        }
                                    })
                            }))
                            .into_any_element()
                    });

                col.child(trigger_strip_card).child(rules_table_card)
            });

        let prof_export_top = active_profile_name.clone();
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
