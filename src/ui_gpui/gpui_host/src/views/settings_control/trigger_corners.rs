// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners.rs — 屏幕触发角 5 模式交互式显示器工作台 (hotcorner)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 屏幕触发角高频自定义组合键快捷预设
pub(super) const HOTCORNER_QUICK_HOTKEYS: &[(&str, &str)] = &[
    ("Win", "开始菜单"),
    ("Win+Tab", "任务视图"),
    ("Win+D", "显示桌面"),
    ("Win+E", "资源管理器"),
    ("Ctrl+Shift+Esc", "任务管理器"),
];

/// 全局搜索全文检索格式分类已统一收敛至 `tools3000_settings_model::SEARCH_CONTENT_FORMAT_CATEGORIES`（155 种单一事实源）。


/// 屏幕触发角 5 大动作模式（100% 兼容旧 builtin / keys 与新 run / shell / lua）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HotCornerActionKind {
    None,
    Builtin,
    Hotkey,
    Run,
    Shell,
    Lua,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedHotCornerAction {
    pub(super) kind: HotCornerActionKind,
    pub(super) builtin_idx: i64,
    pub(super) param: String,
    pub(super) hotkey: String,
    pub(super) program_path: String,
    pub(super) shell_cmd: String,
    pub(super) lua_script: String,
}

impl ParsedHotCornerAction {
    pub(super) fn none() -> Self {
        Self {
            kind: HotCornerActionKind::None,
            builtin_idx: -1,
            param: String::new(),
            hotkey: String::new(),
            program_path: String::new(),
            shell_cmd: String::new(),
            lua_script: String::new(),
        }
    }

    pub(super) fn mode_key(&self) -> &'static str {
        match self.kind {
            HotCornerActionKind::Hotkey => "hotkey",
            HotCornerActionKind::Run => "run",
            HotCornerActionKind::Shell => "shell",
            HotCornerActionKind::Lua => "lua",
            HotCornerActionKind::Builtin | HotCornerActionKind::None => "builtin",
        }
    }
}

pub(super) fn parse_hotcorner_raw_string(raw: &str, extra_param: &str) -> ParsedHotCornerAction {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedHotCornerAction::none();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("run:") {
        return ParsedHotCornerAction {
            kind: HotCornerActionKind::Run,
            program_path: trimmed[4..].trim().to_string(),
            param: extra_param.trim().to_string(),
            ..ParsedHotCornerAction::none()
        };
    }
    if lower.starts_with("shell:") {
        return ParsedHotCornerAction {
            kind: HotCornerActionKind::Shell,
            shell_cmd: trimmed[6..].trim().to_string(),
            ..ParsedHotCornerAction::none()
        };
    }
    if lower.starts_with("lua:") {
        return ParsedHotCornerAction {
            kind: HotCornerActionKind::Lua,
            lua_script: trimmed[4..].trim().to_string(),
            ..ParsedHotCornerAction::none()
        };
    }
    if lower.starts_with("hotkey:") {
        let ks = trimmed[7..].trim();
        return if ks.is_empty() {
            ParsedHotCornerAction::none()
        } else {
            ParsedHotCornerAction {
                kind: HotCornerActionKind::Hotkey,
                hotkey: ks.to_string(),
                ..ParsedHotCornerAction::none()
            }
        };
    }
    if lower.starts_with("keys:") {
        let ks = trimmed[5..].trim();
        return if ks.is_empty() {
            ParsedHotCornerAction::none()
        } else {
            ParsedHotCornerAction {
                kind: HotCornerActionKind::Hotkey,
                hotkey: ks.to_string(),
                ..ParsedHotCornerAction::none()
            }
        };
    }
    let builtin_part = if lower.starts_with("builtin:") {
        trimmed[8..].trim()
    } else {
        trimmed
    };
    let mapped = match builtin_part {
        "capture" => "10",
        "search" => "16",
        "translate" | "quick_translate" => "31",
        other => other,
    };
    let (idx_part, inline_param) = match mapped.split_once(':') {
        Some((l, r)) => (l.trim(), r.trim()),
        None => (mapped, ""),
    };
    if let Ok(idx) = idx_part.parse::<i64>() {
        if (0..=MAX_BUILTIN_COMMAND_ID).contains(&idx) {
            let final_param = if !extra_param.trim().is_empty() {
                extra_param.trim().to_string()
            } else {
                inline_param.to_string()
            };
            return ParsedHotCornerAction {
                kind: HotCornerActionKind::Builtin,
                builtin_idx: idx,
                param: final_param,
                ..ParsedHotCornerAction::none()
            };
        }
    }
    ParsedHotCornerAction::none()
}

/// 统一解析触发角配置（100% 兼容旧 builtin:/keys:/对象态与新 run:/shell:/lua: 动作态）
pub(super) fn parse_hotcorner_action(
    domains: &std::collections::HashMap<String, Value>,
    corner_key: &str,
) -> ParsedHotCornerAction {
    let Some(hdom) = domains.get("hotcorner") else {
        return ParsedHotCornerAction::none();
    };
    let top_param = hdom
        .get(&format!("{corner_key}Param"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let entry = hdom
        .pointer(&format!("/corners/{corner_key}"))
        .or_else(|| hdom.get(corner_key));
    let Some(c) = entry else {
        return ParsedHotCornerAction::none();
    };
    if let Some(s) = c.as_str() {
        return parse_hotcorner_raw_string(s, &top_param);
    }
    if let Some(obj) = c.as_object() {
        let at = obj
            .get("actionType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let obj_param = obj
            .get("commandParam")
            .or_else(|| obj.get("builtinParam"))
            .or_else(|| obj.get("programArgs"))
            .or_else(|| obj.get("args"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| top_param.clone());
        match at.as_str() {
            "none" => return ParsedHotCornerAction::none(),
            "hotkey" | "keystroke" | "keys" => {
                let ks = obj
                    .get("keyStroke")
                    .or_else(|| obj.get("hotkey"))
                    .or_else(|| obj.get("value"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let clean = ks
                    .strip_prefix("hotkey:")
                    .or_else(|| ks.strip_prefix("keys:"))
                    .unwrap_or(ks)
                    .trim();
                return if clean.is_empty() {
                    ParsedHotCornerAction::none()
                } else {
                    ParsedHotCornerAction {
                        kind: HotCornerActionKind::Hotkey,
                        hotkey: clean.to_string(),
                        ..ParsedHotCornerAction::none()
                    }
                };
            }
            "run" | "program" => {
                let raw_p = obj
                    .get("programPath")
                    .or_else(|| obj.get("path"))
                    .or_else(|| obj.get("value"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let clean = raw_p
                    .strip_prefix("run:")
                    .or_else(|| raw_p.strip_prefix("RUN:"))
                    .unwrap_or(raw_p)
                    .trim();
                return if clean.is_empty() {
                    ParsedHotCornerAction::none()
                } else {
                    ParsedHotCornerAction {
                        kind: HotCornerActionKind::Run,
                        program_path: clean.to_string(),
                        param: obj_param,
                        ..ParsedHotCornerAction::none()
                    }
                };
            }
            "shell" => {
                let raw_c = obj
                    .get("shellCommand")
                    .or_else(|| obj.get("command"))
                    .or_else(|| obj.get("value"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let clean = raw_c
                    .strip_prefix("shell:")
                    .or_else(|| raw_c.strip_prefix("SHELL:"))
                    .unwrap_or(raw_c)
                    .trim();
                return if clean.is_empty() {
                    ParsedHotCornerAction::none()
                } else {
                    ParsedHotCornerAction {
                        kind: HotCornerActionKind::Shell,
                        shell_cmd: clean.to_string(),
                        ..ParsedHotCornerAction::none()
                    }
                };
            }
            "lua" => {
                let raw_l = obj
                    .get("luaScript")
                    .or_else(|| obj.get("script"))
                    .or_else(|| obj.get("value"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let clean = raw_l
                    .strip_prefix("lua:")
                    .or_else(|| raw_l.strip_prefix("LUA:"))
                    .unwrap_or(raw_l)
                    .trim();
                return if clean.is_empty() {
                    ParsedHotCornerAction::none()
                } else {
                    ParsedHotCornerAction {
                        kind: HotCornerActionKind::Lua,
                        lua_script: clean.to_string(),
                        ..ParsedHotCornerAction::none()
                    }
                };
            }
            _ => {
                if let Some(idx) = obj.get("commandIndex").and_then(Value::as_i64) {
                    if (0..=MAX_BUILTIN_COMMAND_ID).contains(&idx) {
                        return ParsedHotCornerAction {
                            kind: HotCornerActionKind::Builtin,
                            builtin_idx: idx,
                            param: obj_param,
                            ..ParsedHotCornerAction::none()
                        };
                    }
                }
                if let Some(raw_cmd) = obj
                    .get("action")
                    .or_else(|| obj.get("command"))
                    .or_else(|| obj.get("value"))
                    .and_then(Value::as_str)
                {
                    return parse_hotcorner_raw_string(raw_cmd, &obj_param);
                }
            }
        }
    }
    ParsedHotCornerAction::none()
}

/// 格式化触发角显示标签（用于显示器四角胶囊与当前状态提示）
pub(super) fn format_hotcorner_action_label(
    domains: &std::collections::HashMap<String, Value>,
    parsed: &ParsedHotCornerAction,
) -> String {
    match parsed.kind {
        HotCornerActionKind::None => i18n::tr_zh_str("未配置"),
        HotCornerActionKind::Builtin => {
            let base = builtin_command_label(parsed.builtin_idx);
            let resolved = resolve_builtin_param_display(domains, parsed.builtin_idx, &parsed.param);
            if resolved.is_empty() {
                base
            } else {
                format!("{base} · {resolved}")
            }
        }
        HotCornerActionKind::Hotkey => {
            i18n::tr_zh_fmt_str("快捷键 · {{ks}}", &[("ks", parsed.hotkey.as_str())])
        }
        HotCornerActionKind::Run => {
            let short = parsed
                .program_path
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(parsed.program_path.as_str())
                .trim();
            fmt_bilingual("启动 · {{app}}", "Run · {{app}}", &[("app", short)])
        }
        HotCornerActionKind::Shell => {
            let first = parsed
                .shell_cmd
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let short: String = first.chars().take(24).collect();
            fmt_bilingual("终端 · {{cmd}}", "Shell · {{cmd}}", &[("cmd", short.as_str())])
        }
        HotCornerActionKind::Lua => {
            let first = parsed
                .lua_script
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Lua");
            let short: String = first.chars().take(24).collect();
            fmt_bilingual("Lua · {{code}}", "Lua · {{code}}", &[("code", short.as_str())])
        }
    }
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 屏幕触发角工作台 (hotcorner)
    //    - 升级交互式显示器示意图（带精细屏幕边框 + 底座 + 四角激活点）
    //    - 5 模式极简分段器切换：内置功能 / 模拟快捷键 / 启动应用 (run:) / 终端命令 (shell:) / Lua 脚本 (lua:)
    //    - 100% 兼容旧 "builtin:<id>" 与 "keys:<combo>" 回显，切换角落同步清空脏输入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_hotcorner_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let hc_param_inp = self.get_or_create_input(
            "hc-cmd-param",
            &i18n::tr_zh_str("目标分屏布局 ID 或工作区 ID（可在上方芯片一键点选）"),
            window,
            cx,
        );
        let hc_run_path_inp = self.get_or_create_input(
            "hc-run-path",
            &i18n::t_or_str(
                "",
                "程序路径或可执行文件名（如 notepad.exe / C:\\Program Files\\...）",
                "Application path or executable (e.g. notepad.exe / C:\\Program Files\\...)",
            ),
            window,
            cx,
        );
        let hc_run_args_inp = self.get_or_create_input(
            "hc-run-args",
            &i18n::t_or_str("", "启动参数（可选）", "Launch arguments (optional)"),
            window,
            cx,
        );
        let hc_shell_inp = self.get_or_create_input(
            "hc-shell-cmd",
            &i18n::t_or_str(
                "",
                "输入要执行的终端命令（如 wt.exe 或 powershell -Command ...）",
                "Enter terminal command (e.g. wt.exe or powershell -Command ...)",
            ),
            window,
            cx,
        );
        let hc_lua_area = self.get_or_create_textarea(
            "hc-lua-script",
            &i18n::t_or_str(
                "hotcorner.lua.placeholder",
                "-- 触发角 Lua 脚本示例（兼容旧版 easy.* / tools3000.*）\nt3k.toast(\"Hot corner triggered!\")",
                "-- Hot corner Lua script example (compatible with legacy easy.* / tools3000.*)\nt3k.toast(\"Hot corner triggered!\")",
            ),
            4,
            10,
            window,
            cx,
        );

        let active_cmd_cnt = Self::active_builtin_command_count();
        let hc_disabled = self
            .domains
            .get("hotcorner")
            .and_then(|d| d.get("enabled"))
            .and_then(Value::as_bool)
            == Some(false);

        let sel_corner = self.selected_hotcorner;
        let sel_title = match sel_corner {
            "topLeft" => i18n::tr_zh_str("左上角"),
            "topRight" => i18n::tr_zh_str("右上角"),
            "bottomLeft" => i18n::tr_zh_str("左下角"),
            _ => i18n::tr_zh_str("右下角"),
        };
        let sel_title_pick = sel_title.clone();
        let sel_title_dis = sel_title.clone();
        let sel_title_param = sel_title.clone();
        let sel_title_qhk = sel_title.clone();
        let sel_title_ks = sel_title.clone();
        let sel_title_run = sel_title.clone();
        let sel_title_shell = sel_title.clone();
        let sel_title_lua = sel_title.clone();

        let sel_parsed = parse_hotcorner_action(&self.domains, sel_corner);
        let sel_configured = sel_parsed.kind != HotCornerActionKind::None;
        let sel_active_hotkey = (sel_parsed.kind == HotCornerActionKind::Hotkey)
            .then(|| sel_parsed.hotkey.clone());
        let sel_builtin_idx = if sel_parsed.kind == HotCornerActionKind::Builtin {
            sel_parsed.builtin_idx
        } else {
            -1
        };
        let hk_recording_hc = self.inline_hotkey_target.as_deref() == Some("hc-hotkey");

        let mode_state_key = format!("hc_mode:{sel_corner}");
        let active_mode = self
            .ui_strings
            .get(&mode_state_key)
            .cloned()
            .unwrap_or_else(|| sel_parsed.mode_key().to_string());

        // 按当前选中角落同步各模式输入框（仅在后端值变更或首次加载时水合，不打断用户输入）
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-cmd-param:{sel_corner}"),
            if sel_parsed.kind == HotCornerActionKind::Builtin {
                &sel_parsed.param
            } else {
                ""
            },
            &hc_param_inp,
            window,
            cx,
        );
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-run-path:{sel_corner}"),
            &sel_parsed.program_path,
            &hc_run_path_inp,
            window,
            cx,
        );
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-run-args:{sel_corner}"),
            if sel_parsed.kind == HotCornerActionKind::Run {
                &sel_parsed.param
            } else {
                ""
            },
            &hc_run_args_inp,
            window,
            cx,
        );
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-shell-cmd:{sel_corner}"),
            &sel_parsed.shell_cmd,
            &hc_shell_inp,
            window,
            cx,
        );
        sync_textarea_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-lua-script:{sel_corner}"),
            &sel_parsed.lua_script,
            &hc_lua_area,
            window,
            cx,
        );

        let hc_param_for_pick = hc_param_inp.clone();
        let hc_param_for_save = hc_param_inp.clone();
        let hc_param_for_disable = hc_param_inp.clone();
        let hc_param_for_pill = hc_param_inp.clone();
        let hc_param_for_qhk = hc_param_inp.clone();
        let hc_param_for_ks = hc_param_inp.clone();
        let hc_run_path_pill = hc_run_path_inp.clone();
        let hc_run_args_pill = hc_run_args_inp.clone();
        let hc_shell_pill = hc_shell_inp.clone();
        let hc_lua_pill = hc_lua_area.clone();
        let hc_run_path_dis = hc_run_path_inp.clone();
        let hc_run_args_dis = hc_run_args_inp.clone();
        let hc_shell_dis = hc_shell_inp.clone();
        let hc_lua_dis = hc_lua_area.clone();
        let hc_run_path_save = hc_run_path_inp.clone();
        let hc_run_args_save = hc_run_args_inp.clone();
        let hc_shell_save = hc_shell_inp.clone();
        let hc_lua_save = hc_lua_area.clone();

        // 预先构建内置功能选择器（仅在内置功能模式下渲染，避免界面冗余）
        let hc_builtin_picker = if active_mode == "builtin" {
            Some(self.render_builtin_command_picker(
                "hc",
                sel_builtin_idx,
                Some(&hc_param_inp),
                None,
                None,
                None,
                Some(Box::new(move |this, cid, clbl, window, cx| {
                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    let cur_param = if cid == 39 || cid == 40 || cid == 55 {
                        hc_param_for_pick.read(cx).value().trim().to_string()
                    } else {
                        hc_param_for_pick.update(cx, |s, cx| s.set_value("", window, cx));
                        String::new()
                    };
                    let mut obj = json!({
                        "actionType": "builtin",
                        "commandIndex": cid as i64,
                        "keyStroke": "",
                    });
                    if !cur_param.is_empty() {
                        if let Some(m) = obj.as_object_mut() {
                            m.insert("commandParam".into(), json!(cur_param));
                        }
                    }
                    let dom = this
                        .domains
                        .entry("hotcorner".to_string())
                        .or_insert_with(|| json!({}));
                    write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                    write_dotted_value(dom, &format!("{sel_corner}Param"), json!(cur_param));
                    let tip = if (cid == 39 || cid == 40 || cid == 55) && cur_param.is_empty() {
                        i18n::tr_zh_fmt_str("已选择「{{name}}」，请继续在下方点选或填写目标参数并保存", &[("name", &clbl)])
                    } else {
                        i18n::tr_zh_fmt_str("已将{{corner}}动作设为：{{action}}", &[("corner", &sel_title_pick), ("action", &clbl)])
                    };
                    this.invoke_host_action_and_refresh(
                        "hotcorner.updateSettings",
                        json!({ "corners": { sel_corner: obj } }),
                        tip,
                        "hotcorner",
                        cx,
                    );
                })),
                pal,
                window,
                cx,
            ))
        } else {
            None
        };

        let domains_snap = self.domains.clone();
        let sel_current_lbl = format_hotcorner_action_label(&domains_snap, &sel_parsed);
        let render_corner_pill = |cid: &'static str, title: String, cx: &mut Context<Self>| {
            let active = self.selected_hotcorner == cid;
            let parsed_c = parse_hotcorner_action(&domains_snap, cid);
            let cur_lbl = format_hotcorner_action_label(&domains_snap, &parsed_c);
            let configured = parsed_c.kind != HotCornerActionKind::None;
            let ks_sync = parsed_c.hotkey.clone();
            let b_param_sync = if parsed_c.kind == HotCornerActionKind::Builtin {
                parsed_c.param.clone()
            } else {
                String::new()
            };
            let run_path_sync = parsed_c.program_path.clone();
            let run_args_sync = if parsed_c.kind == HotCornerActionKind::Run {
                parsed_c.param.clone()
            } else {
                String::new()
            };
            let shell_sync = parsed_c.shell_cmd.clone();
            let lua_sync = parsed_c.lua_script.clone();
            let next_mode_key = parsed_c.mode_key().to_string();

            let param_inp_click = hc_param_for_pill.clone();
            let run_p_click = hc_run_path_pill.clone();
            let run_a_click = hc_run_args_pill.clone();
            let sh_click = hc_shell_pill.clone();
            let lua_click = hc_lua_pill.clone();

            v_flex()
                .id(SharedString::from(format!("hc-stage-{cid}")))
                .flex_1()
                .px(px(10.0))
                .py(px(7.0))
                .min_w(px(92.0))
                .max_w(px(188.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .bg(pal.surface_bg)
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.border_color(pal.border_strong))
                })
                .gap(px(2.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected_hotcorner = cid;
                    this.ui_strings
                        .insert(format!("hc_mode:{cid}"), next_mode_key.clone());
                    // 切换角落时全量同步 5 套模式输入，杜绝任何脏值残留
                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                        .update(cx, |s, cx| s.set_value(ks_sync.clone(), window, cx));
                    param_inp_click.update(cx, |s, cx| s.set_value(b_param_sync.clone(), window, cx));
                    run_p_click.update(cx, |s, cx| s.set_value(run_path_sync.clone(), window, cx));
                    run_a_click.update(cx, |s, cx| s.set_value(run_args_sync.clone(), window, cx));
                    sh_click.update(cx, |s, cx| s.set_value(shell_sync.clone(), window, cx));
                    lua_click.update(cx, |s, cx| s.set_value(lua_sync.clone(), window, cx));
                    this.text_input_last_backend
                        .insert(format!("hc-cmd-param:{cid}"), b_param_sync.clone());
                    this.text_input_last_backend
                        .insert(format!("hc-run-path:{cid}"), run_path_sync.clone());
                    this.text_input_last_backend
                        .insert(format!("hc-run-args:{cid}"), run_args_sync.clone());
                    this.text_input_last_backend
                        .insert(format!("hc-shell-cmd:{cid}"), shell_sync.clone());
                    this.text_input_last_backend
                        .insert(format!("hc-lua-script:{cid}"), lua_sync.clone());
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { pal.accent_text } else { pal.text_muted })
                                .child(title),
                        )
                        .child(
                            div()
                                .size(px(6.5))
                                .flex_shrink_0()
                                .rounded(px(99.0))
                                .bg(if active {
                                    pal.accent
                                } else if configured {
                                    pal.success
                                } else {
                                    pal.border_strong
                                }),
                        ),
                )
                .child(
                    truncated_text_with_tooltip(
                        SharedString::from(format!("hc-stage-lbl-{cid}")),
                        cur_lbl,
                        crate::typography::TYPE_BODY,
                        FontWeight::SEMIBOLD,
                        if configured {
                            pal.text_primary
                        } else {
                            pal.text_muted
                        },
                    )
                    .w_full(),
                )
        };

        let hc_mode_tabs: [(&'static str, String); 5] = [
            ("builtin", i18n::tr_zh_str("内置功能")),
            ("hotkey", i18n::tr_zh_str("模拟快捷键")),
            ("run", i18n::tr_zh_str("启动应用")),
            ("shell", i18n::tr_zh_str("终端命令")),
            ("lua", i18n::tr_zh_str("Lua 脚本")),
        ];

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::tr_zh_str("桌面四角可视化配置")),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(fmt_bilingual(
                                "点击下方显示器任意角落，可自由配置 {{count}} 项内置功能、组合键、启动应用、终端命令或 Lua 脚本",
                                "Click any corner below to assign one of {{count}} built-in commands, shortcuts, apps, shell commands, or Lua scripts",
                                &[("count", &active_cmd_cnt.to_string())],
                            )),
                    ),
            )
            // 总开关未开启时的清晰提示横幅
            .when(hc_disabled, |card| {
                card.child(notice_banner(
                    "info",
                    pal.warning,
                    i18n::tr_zh_str("屏幕触发角总开关尚未开启"),
                    i18n::tr_zh_str("上方总开关尚未开启，开启后四角触发即刻生效；您仍可先提前配置好各个角落的动作。"),
                    pal,
                ))
            })
            // 交互式真实物理比例阳极氧化铝合金显示器示意图（按主屏真实宽高比 1:1 缩放）
            .child({
                let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
                let (mon_w, mon_h) = compute_monitor_mockup_size(
                    pw,
                    ph,
                    if is_narrow { 360.0 } else { 460.0 },
                    276.0,
                );
                let aspect = format_monitor_aspect_badge(pw, ph);
                let caption = Some(i18n::tr_zh_fmt_str("主显示器比例 · {{pw}}×{{ph}} ({{aspect}})", &[("pw", &format!("{}", pw)), ("ph", &format!("{}", ph)), ("aspect", &format!("{}", aspect))]));
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(px(12.0))
                    .justify_between()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.0))
                            .justify_between()
                            .child(render_corner_pill("topLeft", i18n::tr_zh_str("左上角"), cx))
                            .child(render_corner_pill("topRight", i18n::tr_zh_str("右上角"), cx)),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .justify_center()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                lucide_svg("monitor-up", 14.0)
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "hc-stage-editing-label",
                                    i18n::tr_zh_fmt_str("正在编辑：{{sel_title}} · {{sel_current_lbl}}", &[("sel_title", &format!("{}", sel_title)), ("sel_current_lbl", &format!("{}", sel_current_lbl))]),
                                    crate::typography::TYPE_CAPTION,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .max_w(px((mon_w - 48.0).max(120.0))),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.0))
                            .justify_between()
                            .child(render_corner_pill("bottomLeft", i18n::tr_zh_str("左下角"), cx))
                            .child(render_corner_pill("bottomRight", i18n::tr_zh_str("右下角"), cx)),
                    );
                aluminum_monitor_mockup(mon_w, mon_h, caption, screen_body, pal)
                    .when(hc_disabled, |el| el.opacity(0.58))
            })
            .child(flat_divider(pal))
            // 选中角落的 5 模分段器与清爽单模式表单
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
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
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_fmt_str("配置 {{sel_title}} 触发动作", &[("sel_title", &format!("{}", sel_title))])),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str("当前：{{sel_current_lbl}}", &[("sel_current_lbl", &format!("{}", sel_current_lbl))]),
                                        sel_configured,
                                        pal,
                                    )),
                            )
                            .child(
                                std_button("hc-disable-corner", i18n::tr_zh_str("禁用此角落（无动作）"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_param_for_disable
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_run_path_dis
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_run_args_dis
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_shell_dis
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_lua_dis
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        let obj = json!({
                                            "actionType": "none",
                                            "commandIndex": -1,
                                            "keyStroke": "",
                                            "commandParam": "",
                                        });
                                        let dom = this
                                            .domains
                                            .entry("hotcorner".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                        write_dotted_value(dom, sel_corner, json!(""));
                                        write_dotted_value(dom, &format!("{sel_corner}Param"), json!(""));
                                        this.invoke_host_action_and_refresh(
                                            "hotcorner.updateSettings",
                                            json!({ "corners": { sel_corner: obj } }),
                                            i18n::tr_zh_fmt_str("已禁用{{corner}}触发动作", &[("corner", &sel_title_dis)]),
                                            "hotcorner",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    // 5 模精致分段器（内置功能 / 模拟快捷键 / 启动应用 / 终端命令 / Lua 脚本）
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .child(
                                segmented_track(pal).flex_wrap().children(hc_mode_tabs.iter().map(|(mid, mlbl)| {
                                    let active = active_mode == *mid;
                                    let next_m = (*mid).to_string();
                                    let mkey = mode_state_key.clone();
                                    segmented_item(
                                        SharedString::from(format!("hc-mode-{sel_corner}-{mid}")),
                                        mlbl.clone(),
                                        active,
                                        26.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_strings.insert(mkey.clone(), next_m.clone());
                                        cx.notify();
                                    }))
                                })),
                            ),
                    )
                    // ── 模式 1：内置功能 ──
                    .when(active_mode == "builtin", |col| {
                        col.when_some(hc_builtin_picker, |c, el| c.child(el))
                            .when(sel_builtin_idx == 39 || sel_builtin_idx == 40 || sel_builtin_idx == 55, |c| {
                                let target_kind = if sel_builtin_idx == 39 {
                                    i18n::tr_zh_str("目标分屏布局参数")
                                } else if sel_builtin_idx == 40 {
                                    i18n::tr_zh_str("目标工作区参数")
                                } else {
                                    i18n::t_or_str("", "目标动作流 ID", "Target Workflow ID")
                                };
                                c.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_fmt_str("{{target_kind}}（点选上方芯片后点击右侧保存生效）", &[("target_kind", &format!("{}", target_kind))])),
                                        )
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
                                                        .child(Input::new(&hc_param_inp).cleanable(true)),
                                                )
                                                .child(
                                                    std_button("hc-save-cmd-param", i18n::tr_zh_str("保存目标参数"), BTN_H_STANDARD)
                                                        .flex_shrink_0()
                                                        .primary()
                                                        .icon(t3k_btn_icon("check"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let param_val = hc_param_for_save
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .to_string();
                                                            let obj = json!({
                                                                "actionType": "builtin",
                                                                "commandIndex": sel_builtin_idx,
                                                                "keyStroke": "",
                                                                "commandParam": param_val,
                                                            });
                                                            this.text_input_last_backend.insert(
                                                                format!("hc-cmd-param:{sel_corner}"),
                                                                param_val.clone(),
                                                            );
                                                            let dom = this
                                                                .domains
                                                                .entry("hotcorner".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                &format!("corners.{sel_corner}"),
                                                                obj.clone(),
                                                            );
                                                            let resolved = resolve_builtin_param_display(
                                                                &this.domains,
                                                                sel_builtin_idx,
                                                                &param_val,
                                                            );
                                                            let toast_msg = if resolved.is_empty() {
                                                                i18n::tr_zh_fmt_str("已更新{{corner}}内置命令参数", &[("corner", &sel_title_param)])
                                                            } else {
                                                                i18n::tr_zh_fmt_str("已为{{corner}}绑定目标：{{target}}", &[("corner", &sel_title_param), ("target", &resolved)])
                                                            };
                                                            this.invoke_host_action_and_refresh(
                                                                "hotcorner.updateSettings",
                                                                json!({ "corners": { sel_corner: obj } }),
                                                                toast_msg,
                                                                "hotcorner",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                            })
                    })
                    // ── 模式 2：模拟快捷键 ──
                    .when(active_mode == "hotkey", |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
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
                                                .child(i18n::tr_zh_str("高频系统组合键快捷绑定：")),
                                        )
                                        .children(HOTCORNER_QUICK_HOTKEYS.iter().enumerate().map(|(qi, (ks, lbl))| {
                                            let active = sel_active_hotkey
                                                .as_deref()
                                                .map(|x| x.eq_ignore_ascii_case(ks))
                                                .unwrap_or(false);
                                            let ks_str = *ks;
                                            let lbl_disp = i18n::tr_zh_str(lbl);
                                            let lbl_str = lbl_disp.clone();
                                            let sel_title_qhk_i = sel_title_qhk.clone();
                                            let p_clr = hc_param_for_qhk.clone();
                                            let hover_bg = pal.accent_soft;
                                            let hover_border = pal.accent;
                                            h_dir()
                                                .id(SharedString::from(format!("hc-qhk-{sel_corner}-{qi}")))
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .gap(px(6.0))
                                                .items_center()
                                                .rounded(px(8.0))
                                                .cursor_pointer()
                                                .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                                .border_1()
                                                .border_color(if active { pal.accent } else { pal.border_subtle })
                                                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                                        .update(cx, |s, cx| s.set_value(ks_str, window, cx));
                                                    p_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                                    let obj = json!({
                                                        "actionType": "hotkey",
                                                        "commandIndex": -1,
                                                        "keyStroke": ks_str,
                                                        "commandParam": "",
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("hotcorner".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                                    this.invoke_host_action_and_refresh(
                                                        "hotcorner.updateSettings",
                                                        json!({ "corners": { sel_corner: obj } }),
                                                        i18n::tr_zh_fmt_str("已为{{corner}}绑定组合键 {{hotkey}}（{{label}}）", &[("corner", &sel_title_qhk_i), ("hotkey", ks_str), ("label", &lbl_str)]),
                                                        "hotcorner",
                                                        cx,
                                                    );
                                                }))
                                                .child(kbd_combo_compact(ks_str, pal))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .child(lbl_disp),
                                                )
                                        })),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(200.0))
                                                .child(Input::new(self.lazy_input(super::LazyInputSlot::HotcornerKeystroke)).cleanable(true)),
                                        )
                                        .child(
                                            div()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .child(
                                                    std_button(
                                                        "hc-rec-hk",
                                                        if hk_recording_hc { i18n::tr_zh_str("请按键... (Esc取消)") } else { i18n::tr_zh_str("录制按键") },
                                                        BTN_H_STANDARD,
                                                    )
                                                    .flex_shrink_0()
                                                    .when(hk_recording_hc, |b| b.primary())
                                                    .when(!hk_recording_hc, |b| b.outline())
                                                    .icon(t3k_btn_icon("keyboard"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.inline_hotkey_target.as_deref() == Some("hc-hotkey") {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_inline_hotkey_recording("hc-hotkey", true, cx);
                                                        }
                                                    })),
                                                ),
                                        )
                                        .child(
                                            std_button("hc-apply-ks", i18n::tr_zh_str("绑定自定义组合键"), BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let ks = this
                                                        .lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    if ks.is_empty() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请先录制或输入要绑定的自定义按键（支持单 Win 键或任意组合键）"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    hc_param_for_ks
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    let obj = json!({
                                                        "actionType": "hotkey",
                                                        "commandIndex": -1,
                                                        "keyStroke": ks,
                                                        "commandParam": "",
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("hotcorner".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                                    this.invoke_host_action_and_refresh(
                                                        "hotcorner.updateSettings",
                                                        json!({ "corners": { sel_corner: obj } }),
                                                        i18n::tr_zh_fmt_str("已为{{corner}}绑定快捷键 {{hotkey}}", &[("corner", &sel_title_ks), ("hotkey", &ks)]),
                                                        "hotcorner",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // ── 模式 3：启动应用（存 "run:<path>" + 参数存 "*Param"） ──
                    .when(active_mode == "run", |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .w_full()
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
                                                        .child(i18n::t_or_str("", "应用程序路径或命令", "Application Path")),
                                                )
                                                .child(Input::new(&hc_run_path_inp).cleanable(true)),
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
                                                        .child(i18n::t_or_str("", "启动参数（可选）", "Arguments (Optional)")),
                                                )
                                                .child(Input::new(&hc_run_args_inp).cleanable(true)),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .justify_between()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or_str(
                                                    "",
                                                    "光标停靠该屏幕角落时直接启动目标软件并附带上述参数",
                                                    "Launches the target application with optional arguments when reaching this corner",
                                                )),
                                        )
                                        .child(
                                            std_button(
                                                "hc-save-run",
                                                i18n::t_or_str("", "保存启动应用", "Save App Action"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let path = hc_run_path_save.read(cx).value().trim().to_string();
                                                if path.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::t_or_str(
                                                            "",
                                                            "请填写要启动的程序路径或可执行文件名",
                                                            "Please enter an application path or executable name",
                                                        ),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let args = hc_run_args_save.read(cx).value().trim().to_string();
                                                let action_str = format!("run:{path}");
                                                let param_key = format!("{sel_corner}Param");
                                                this.text_input_last_backend
                                                    .insert(format!("hc-run-path:{sel_corner}"), path.clone());
                                                this.text_input_last_backend
                                                    .insert(format!("hc-run-args:{sel_corner}"), args.clone());
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, &format!("corners.{sel_corner}"), json!(action_str));
                                                write_dotted_value(dom, sel_corner, json!(action_str));
                                                write_dotted_value(dom, &param_key, json!(args));
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    json!({
                                                        sel_corner: action_str,
                                                        param_key: args,
                                                    }),
                                                    fmt_bilingual(
                                                        "已将{{corner}}设为启动应用：{{app}}",
                                                        "Bound {{corner}} to launch: {{app}}",
                                                        &[("corner", sel_title_run.as_str()), ("app", path.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 模式 4：终端命令（存 "shell:<cmd>"） ──
                    .when(active_mode == "shell", |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(220.0))
                                                .child(Input::new(&hc_shell_inp).cleanable(true)),
                                        )
                                        .child(
                                            std_button(
                                                "hc-save-shell",
                                                i18n::t_or_str("", "保存终端命令", "Save Shell Command"),
                                                BTN_H_STANDARD,
                                            )
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let cmd = hc_shell_save.read(cx).value().trim().to_string();
                                                if cmd.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::t_or_str(
                                                            "",
                                                            "请输入要执行的终端命令",
                                                            "Please enter a shell command",
                                                        ),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let action_str = format!("shell:{cmd}");
                                                let param_key = format!("{sel_corner}Param");
                                                this.text_input_last_backend
                                                    .insert(format!("hc-shell-cmd:{sel_corner}"), cmd.clone());
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, &format!("corners.{sel_corner}"), json!(action_str));
                                                write_dotted_value(dom, sel_corner, json!(action_str));
                                                write_dotted_value(dom, &param_key, json!(""));
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    json!({
                                                        sel_corner: action_str,
                                                        param_key: "",
                                                    }),
                                                    fmt_bilingual(
                                                        "已为{{corner}}绑定终端命令",
                                                        "Bound shell command to {{corner}}",
                                                        &[("corner", sel_title_shell.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or_str(
                                            "",
                                            "支持任意 CMD / PowerShell 命令行指令，到达触发角后静默派发执行",
                                            "Supports any CMD or PowerShell command dispatched when reaching this corner",
                                        )),
                                ),
                        )
                    })
                    // ── 模式 5：Lua 脚本（存 "lua:<script>"） ──
                    .when(active_mode == "lua", |col| {
                        let hc_lua_snip = hc_lua_area.clone();
                        const HC_T3K_SNIPPETS: &[(&str, &str)] = &[
                            ("toast", "t3k.toast(\"Hot corner triggered!\")"),
                            ("proc", "local p = t3k.window.getProcess()"),
                            ("clip", "local s = t3k.clipboard.getText()"),
                            ("keys", "t3k.keyboard.sendKeys(\"Ctrl+C\")"),
                        ];
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or_str(
                                            "hotcorner.lua.editorHint",
                                            "编写可信本地 Lua 自动化脚本（主命名空间 t3k.*，如 t3k.toast(...)；兼容旧版 easy.* / tools3000.*）",
                                            "Write a trusted local Lua automation script (primary namespace t3k.*, e.g. t3k.toast(...); compatible with legacy easy.* / tools3000.*)",
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "gesture.lua.quickApiLabel",
                                                    "常用 t3k.* 接口（点击插入）：",
                                                    "Quick t3k.* APIs (click to insert):",
                                                )),
                                        )
                                        .children(HC_T3K_SNIPPETS.iter().map(|&(sid, snippet)| {
                                            let area = hc_lua_snip.clone();
                                            div()
                                                .id(SharedString::from(format!("hc-lua-snip-{sid}")))
                                                .px(px(7.0))
                                                .py(px(2.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .cursor_pointer()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| {
                                                    s.bg(pal.wash)
                                                        .border_color(pal.accent_border)
                                                        .text_color(pal.accent_text)
                                                })
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    let cur = area.read(cx).value().to_string();
                                                    let next = if cur.trim().is_empty() {
                                                        snippet.to_string()
                                                    } else if cur.ends_with('\n') {
                                                        format!("{cur}{snippet}")
                                                    } else {
                                                        format!("{cur}\n{snippet}")
                                                    };
                                                    area.update(cx, |s, cx| s.set_value(next, window, cx));
                                                    cx.notify();
                                                }))
                                                .child(ltr_isolate(snippet))
                                        })),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .font_family(cached_mono_font_family())
                                        .child(Textarea::new(&hc_lua_area)),
                                )
                                .child(
                                    h_dir()
                                        .justify_end()
                                        .child(
                                            std_button(
                                                "hc-save-lua",
                                                i18n::t_or_str("", "保存 Lua 脚本", "Save Lua Script"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let script = hc_lua_save.read(cx).value().trim().to_string();
                                                if script.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::t_or_str(
                                                            "",
                                                            "请填写要执行的 Lua 脚本代码",
                                                            "Please enter Lua script code",
                                                        ),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let action_str = format!("lua:{script}");
                                                let param_key = format!("{sel_corner}Param");
                                                this.text_input_last_backend
                                                    .insert(format!("hc-lua-script:{sel_corner}"), script.clone());
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, &format!("corners.{sel_corner}"), json!(action_str));
                                                write_dotted_value(dom, sel_corner, json!(action_str));
                                                write_dotted_value(dom, &param_key, json!(""));
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    json!({
                                                        sel_corner: action_str,
                                                        param_key: "",
                                                    }),
                                                    fmt_bilingual(
                                                        "已为{{corner}}绑定 Lua 脚本",
                                                        "Bound Lua script to {{corner}}",
                                                        &[("corner", sel_title_lua.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    }),
            )
    }

}
