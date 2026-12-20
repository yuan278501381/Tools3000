// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners.rs — 屏幕触发角 5 模式交互式显示器工作台 (hotcorner)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use super::trigger_corners_model::{
    apply_optimistic_clear_zone, apply_optimistic_zone_action, build_clear_zone_payload,
    build_monitor_override_payload, build_zone_batch_update_payload, build_zone_update_payload,
    find_trigger_spec, find_zone_spec, parse_detected_monitors, parse_hotzone_action,
    resolve_monitor_scope_mode, summarize_zone_bindings, MonitorScopeModeUi, HOT_TRIGGERS,
    HOT_ZONES, SHARED_MONITOR_SCOPE, UI_KEY_MONITOR_SCOPE, UI_KEY_TRIGGER, UI_KEY_ZONE,
    WHEEL_PAIR_PRESETS,
};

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
    // 3. 屏幕触发角与贴边可视化工作台 (hotcorner — #359 & #360)
    //    - 支持多显示器三态作用域（全部共用 / 单屏继承 / 单屏独立 / 单屏禁用 + 从共用复制）
    //    - 3x3 阳极氧化铝合金显示器 8 热区舞台（4 角 + 4 边）
    //    - 6 大交互模态（悬停 / 左键 / 右键 / 中键 / 上滚 / 下滚）+ 3 组滚轮成对一键预设
    //    - 5 模动作编辑器（内置功能 / 模拟快捷键 / 启动应用 / 终端命令 / Lua 脚本）
    //    - 0 行改动 settings_view.rs，全部 UI 选态寄存于 self.ui_strings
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
                "-- 触发角与贴边 Lua 脚本示例（兼容旧版 easy.* / tools3000.*）\nt3k.toast(\"Hot zone triggered!\")",
                "-- Hot zone Lua script example (compatible with legacy easy.* / tools3000.*)\nt3k.toast(\"Hot zone triggered!\")",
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

        let detected_monitors = parse_detected_monitors(&self.domains);
        let raw_scope = self
            .ui_strings
            .get(UI_KEY_MONITOR_SCOPE)
            .cloned()
            .unwrap_or_else(|| SHARED_MONITOR_SCOPE.to_string());
        let sel_scope = if raw_scope == SHARED_MONITOR_SCOPE
            || detected_monitors.iter().any(|m| m.id == raw_scope)
        {
            raw_scope
        } else {
            SHARED_MONITOR_SCOPE.to_string()
        };
        let is_shared_scope = sel_scope == SHARED_MONITOR_SCOPE;
        let cur_mon_mode = resolve_monitor_scope_mode(&self.domains, &sel_scope);
        let mon_is_disabled = !is_shared_scope && cur_mon_mode == MonitorScopeModeUi::Disabled;

        let sel_zone_key = self
            .ui_strings
            .get(UI_KEY_ZONE)
            .cloned()
            .filter(|k| HOT_ZONES.iter().any(|z| z.key == k))
            .unwrap_or_else(|| self.selected_hotcorner.to_string());
        let zone_spec = find_zone_spec(&sel_zone_key);
        let sel_zone: &'static str = zone_spec.key;
        let sel_zone_title = i18n::t_or_str("", zone_spec.label_zh, zone_spec.label_en);

        let sel_trig_key = self
            .ui_strings
            .get(UI_KEY_TRIGGER)
            .cloned()
            .filter(|k| HOT_TRIGGERS.iter().any(|t| t.key == k))
            .unwrap_or_else(|| "hover".to_string());
        let trig_spec = find_trigger_spec(&sel_trig_key);
        let sel_trig: &'static str = trig_spec.key;
        let sel_trig_title = i18n::t_or_str("", trig_spec.label_zh, trig_spec.label_en);

        let slot_sync_key = format!("{sel_scope}:{sel_zone}:{sel_trig}");
        let sel_parsed = parse_hotzone_action(&self.domains, &sel_scope, sel_zone, sel_trig);
        let sel_configured = sel_parsed.kind != HotCornerActionKind::None;
        let sel_active_hotkey = (sel_parsed.kind == HotCornerActionKind::Hotkey)
            .then(|| sel_parsed.hotkey.clone());
        let sel_builtin_idx = if sel_parsed.kind == HotCornerActionKind::Builtin {
            sel_parsed.builtin_idx
        } else {
            -1
        };
        let hk_recording_hc = self.inline_hotkey_target.as_deref() == Some("hc-hotkey");

        let mode_state_key = format!("hc_mode:{slot_sync_key}");
        let active_mode = self
            .ui_strings
            .get(&mode_state_key)
            .cloned()
            .unwrap_or_else(|| sel_parsed.mode_key().to_string());

        // 按当前作用域 + 热区 + 模态水合各输入框（不打断用户输入）
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-cmd-param:{slot_sync_key}"),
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
            &format!("hc-run-path:{slot_sync_key}"),
            &sel_parsed.program_path,
            &hc_run_path_inp,
            window,
            cx,
        );
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-run-args:{slot_sync_key}"),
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
            &format!("hc-shell-cmd:{slot_sync_key}"),
            &sel_parsed.shell_cmd,
            &hc_shell_inp,
            window,
            cx,
        );
        sync_textarea_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-lua-script:{slot_sync_key}"),
            &sel_parsed.lua_script,
            &hc_lua_area,
            window,
            cx,
        );

        let domains_snap = self.domains.clone();
        let sel_current_lbl = format_hotcorner_action_label(&domains_snap, &sel_parsed);
        let (sel_zone_count, _) = summarize_zone_bindings(&domains_snap, &sel_scope, sel_zone);

        // 供各类点击回调克隆的上下文
        let scope_pick = sel_scope.clone();
        let scope_param = sel_scope.clone();
        let scope_qhk = sel_scope.clone();
        let scope_ks = sel_scope.clone();
        let scope_run = sel_scope.clone();
        let scope_shell = sel_scope.clone();
        let scope_lua = sel_scope.clone();
        let scope_clear_slot = sel_scope.clone();
        let scope_clear_zone = sel_scope.clone();
        let scope_wheel = sel_scope.clone();
        let slot_key_param = slot_sync_key.clone();
        let slot_key_run = slot_sync_key.clone();
        let slot_key_shell = slot_sync_key.clone();
        let slot_key_lua = slot_sync_key.clone();

        let title_pick = format!("{sel_zone_title} · {sel_trig_title}");
        let title_param = title_pick.clone();
        let title_qhk = title_pick.clone();
        let title_ks = title_pick.clone();
        let title_run = title_pick.clone();
        let title_shell = title_pick.clone();
        let title_lua = title_pick.clone();
        let title_clear_slot = title_pick.clone();
        let title_clear_zone = sel_zone_title.clone();
        let title_wheel = sel_zone_title.clone();

        let hc_param_for_pick = hc_param_inp.clone();
        let hc_param_for_save = hc_param_inp.clone();
        let hc_param_for_dis = hc_param_inp.clone();
        let hc_param_for_qhk = hc_param_inp.clone();
        let hc_param_for_ks = hc_param_inp.clone();
        let hc_run_path_dis = hc_run_path_inp.clone();
        let hc_run_args_dis = hc_run_args_inp.clone();
        let hc_shell_dis = hc_shell_inp.clone();
        let hc_lua_dis = hc_lua_area.clone();
        let hc_run_path_save = hc_run_path_inp.clone();
        let hc_run_args_save = hc_run_args_inp.clone();
        let hc_shell_save = hc_shell_inp.clone();
        let hc_lua_save = hc_lua_area.clone();

        // 预先构建内置功能选择器（仅内置功能模式渲染）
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
                        "commandParam": cur_param,
                    });
                    if cur_param.is_empty() {
                        if let Some(m) = obj.as_object_mut() {
                            m.insert("commandParam".into(), json!(""));
                        }
                    }
                    let dom = this
                        .domains
                        .entry("hotcorner".to_string())
                        .or_insert_with(|| json!({}));
                    apply_optimistic_zone_action(dom, &scope_pick, sel_zone, sel_trig, obj.clone());
                    let payload = build_zone_update_payload(&scope_pick, sel_zone, sel_trig, obj);
                    let tip = if (cid == 39 || cid == 40 || cid == 55) && cur_param.is_empty() {
                        i18n::tr_zh_fmt_str(
                            "已选择「{{name}}」，请继续在下方点选或填写目标参数并保存",
                            &[("name", &clbl)],
                        )
                    } else {
                        fmt_bilingual(
                            "已将{{corner}}动作设为：{{action}}",
                            "Bound {{corner}} to: {{action}}",
                            &[("corner", &title_pick), ("action", &clbl)],
                        )
                    };
                    this.invoke_host_action_and_refresh(
                        "hotcorner.updateSettings",
                        payload,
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

        // 8 热区舞台卡片构造器
        let render_zone_tile = |zkey: &'static str, cx: &mut Context<Self>| {
            let zspec = find_zone_spec(zkey);
            let active = sel_zone == zkey;
            let (cnt, first_opt) = summarize_zone_bindings(&domains_snap, &sel_scope, zkey);
            let summary = if let Some((ftrig, fparsed)) = first_opt {
                let act_lbl = format_hotcorner_action_label(&domains_snap, &fparsed);
                if cnt > 1 {
                    let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                    format!("{t_lbl}: {act_lbl} (+{})", cnt - 1)
                } else {
                    let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                    format!("{t_lbl}: {act_lbl}")
                }
            } else {
                i18n::t_or_str("", "未设置", "Unbound")
            };
            let z_title = i18n::t_or_str("", zspec.label_zh, zspec.label_en);
            let configured = cnt > 0;

            let scope_click = sel_scope.clone();
            let domains_click = domains_snap.clone();
            let param_c = hc_param_inp.clone();
            let run_p_c = hc_run_path_inp.clone();
            let run_a_c = hc_run_args_inp.clone();
            let sh_c = hc_shell_inp.clone();
            let lua_c = hc_lua_area.clone();

            v_flex()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .flex_1()
                .min_w_0()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .bg(if active { pal.accent_soft } else { pal.surface_bg })
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(if configured {
                            pal.border_strong
                        } else {
                            pal.border_subtle
                        })
                        .hover(move |s| s.border_color(pal.accent_border))
                })
                .gap(px(2.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ui_strings.insert(UI_KEY_ZONE.into(), zkey.to_string());
                    if matches!(zkey, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
                        this.selected_hotcorner = zkey;
                    }
                    // 优先落到当前热区首个已绑定模态，若全空则保留当前模态（边热区默认优先左键/滚轮，角热区默认悬停）
                    let (_, first_b) = summarize_zone_bindings(&domains_click, &scope_click, zkey);
                    let next_trig = first_b
                        .map(|(t, _)| t.key)
                        .unwrap_or_else(|| if zspec.is_corner { "hover" } else { "leftClick" });
                    this.ui_strings
                        .insert(UI_KEY_TRIGGER.into(), next_trig.to_string());
                    let parsed =
                        parse_hotzone_action(&domains_click, &scope_click, zkey, next_trig);
                    let next_slot = format!("{scope_click}:{zkey}:{next_trig}");
                    this.ui_strings
                        .insert(format!("hc_mode:{next_slot}"), parsed.mode_key().to_string());
                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                        .update(cx, |s, cx| s.set_value(parsed.hotkey.clone(), window, cx));
                    let b_p = if parsed.kind == HotCornerActionKind::Builtin {
                        parsed.param.clone()
                    } else {
                        String::new()
                    };
                    let r_a = if parsed.kind == HotCornerActionKind::Run {
                        parsed.param.clone()
                    } else {
                        String::new()
                    };
                    param_c.update(cx, |s, cx| s.set_value(b_p.clone(), window, cx));
                    run_p_c.update(cx, |s, cx| s.set_value(parsed.program_path.clone(), window, cx));
                    run_a_c.update(cx, |s, cx| s.set_value(r_a.clone(), window, cx));
                    sh_c.update(cx, |s, cx| s.set_value(parsed.shell_cmd.clone(), window, cx));
                    lua_c.update(cx, |s, cx| s.set_value(parsed.lua_script.clone(), window, cx));
                    this.text_input_last_backend
                        .insert(format!("hc-cmd-param:{next_slot}"), b_p);
                    this.text_input_last_backend
                        .insert(format!("hc-run-path:{next_slot}"), parsed.program_path);
                    this.text_input_last_backend
                        .insert(format!("hc-run-args:{next_slot}"), r_a);
                    this.text_input_last_backend
                        .insert(format!("hc-shell-cmd:{next_slot}"), parsed.shell_cmd);
                    this.text_input_last_backend
                        .insert(format!("hc-lua-script:{next_slot}"), parsed.lua_script);
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                .child(z_title),
                        )
                        .child(if configured {
                            div()
                                .px(px(5.0))
                                .py(px(0.5))
                                .rounded(px(99.0))
                                .bg(if active { pal.accent } else { pal.success })
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(gpui_kit::white())
                                .child(cnt.to_string())
                                .into_any_element()
                        } else {
                            div()
                                .size(px(6.0))
                                .flex_shrink_0()
                                .rounded(px(99.0))
                                .bg(if active { pal.accent } else { pal.border_strong })
                                .into_any_element()
                        }),
                )
                .child(
                    truncated_text_with_tooltip(
                        SharedString::from(format!("hc-zone-lbl-{zkey}")),
                        summary,
                        crate::typography::TYPE_CAPTION,
                        FontWeight::MEDIUM,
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

        let cur_monitor_info = detected_monitors.iter().find(|m| m.id == sel_scope).cloned();
        let (pw, ph) = cur_monitor_info
            .as_ref()
            .filter(|m| m.width > 0 && m.height > 0)
            .map(|m| (m.width as u32, m.height as u32))
            .unwrap_or_else(crate::window_shell::primary_monitor_physical_resolution);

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
                            .child(i18n::t_or_str(
                                "",
                                "屏幕触发角与贴边可视化工作台",
                                "Hot Corners & Screen Edges Studio",
                            )),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(fmt_bilingual(
                                "支持 4 个屏幕角落 + 4 条屏幕边缘共 8 大热区，每个热区均可分别绑定悬停、左/右/中键点击及上下滚轮共 6 种交互模态（共 {{count}} 项内置动作、组合键、应用、终端或 Lua）",
                                "Configure 8 screen zones (4 corners + 4 edges) across 6 triggers (hover, left/right/middle click, wheel up/down) with {{count}} built-in commands, shortcuts, apps, shell, or Lua",
                                &[("count", &active_cmd_cnt.to_string())],
                            )),
                    ),
            )
            // 总开关未开启时的清晰提示横幅
            .when(hc_disabled, |card| {
                card.child(notice_banner(
                    "info",
                    pal.warning,
                    i18n::t_or_str("", "屏幕触发角与贴边总开关尚未开启", "Hot Corners & Edges is turned off"),
                    i18n::t_or_str(
                        "",
                        "上方总开关尚未开启，开启后四角与四边热区即刻生效；您仍可先提前配置好各个热区的动作。",
                        "Turn on the master switch above to activate; you can pre-configure all zones now.",
                    ),
                    pal,
                ))
            })
            // ── 多显示器作用域切换栏 ──
            .when(!detected_monitors.is_empty(), |card| {
                let shared_active = is_shared_scope;
                card.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.0))
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(6.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or_str("", "配置范围：", "Monitor Scope:")),
                                )
                                .child(
                                    h_dir()
                                        .id("hc-scope-shared")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .gap(px(5.0))
                                        .items_center()
                                        .rounded(px(99.0))
                                        .cursor_pointer()
                                        .bg(if shared_active { pal.accent_soft } else { pal.surface_bg })
                                        .border_1()
                                        .border_color(if shared_active { pal.accent } else { pal.border_subtle })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                UI_KEY_MONITOR_SCOPE.into(),
                                                SHARED_MONITOR_SCOPE.into(),
                                            );
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("monitors", 12.5).text_color(if shared_active {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(if shared_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if shared_active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .child(i18n::t_or_str("", "全部显示器共用", "Shared (All Monitors)")),
                                        ),
                                )
                                .children(detected_monitors.iter().map(|mon| {
                                    let active = sel_scope == mon.id;
                                    let mode = resolve_monitor_scope_mode(&domains_snap, &mon.id);
                                    let mode_badge = match mode {
                                        MonitorScopeModeUi::Inherit => i18n::t_or_str("", "继承", "Inherit"),
                                        MonitorScopeModeUi::Custom => i18n::t_or_str("", "独立", "Custom"),
                                        MonitorScopeModeUi::Disabled => i18n::t_or_str("", "禁用", "Off"),
                                    };
                                    let mon_id_click = mon.id.clone();
                                    let label = if mon.is_primary {
                                        format!(
                                            "{} ({}) · {}×{}",
                                            mon.display_name,
                                            i18n::t_or_str("", "主屏", "Primary"),
                                            mon.width,
                                            mon.height
                                        )
                                    } else {
                                        format!("{} · {}×{}", mon.display_name, mon.width, mon.height)
                                    };
                                    h_dir()
                                        .id(SharedString::from(format!("hc-scope-mon-{}", mon.index)))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .gap(px(5.0))
                                        .items_center()
                                        .rounded(px(99.0))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                        .border_1()
                                        .border_color(if active { pal.accent } else { pal.border_subtle })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_strings
                                                .insert(UI_KEY_MONITOR_SCOPE.into(), mon_id_click.clone());
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("monitor", 12.0).text_color(if active {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }))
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
                                                .child(label),
                                        )
                                        .child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(match mode {
                                                    MonitorScopeModeUi::Custom => pal.accent,
                                                    MonitorScopeModeUi::Disabled => pal.danger,
                                                    MonitorScopeModeUi::Inherit => pal.wash_strong,
                                                })
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(match mode {
                                                    MonitorScopeModeUi::Inherit => pal.text_muted,
                                                    _ => gpui_kit::white(),
                                                })
                                                .child(mode_badge),
                                        )
                                })),
                        )
                        // 当选中某台物理显示器时，展示三态策略条 + 「从共用复制」按钮
                        .when(!is_shared_scope, |box_el| {
                            let scope_inherit = sel_scope.clone();
                            let scope_custom = sel_scope.clone();
                            let scope_disable = sel_scope.clone();
                            let scope_copy = sel_scope.clone();
                            let mon_modes: [(MonitorScopeModeUi, String); 3] = [
                                (MonitorScopeModeUi::Inherit, i18n::t_or_str("", "继承共用规则", "Inherit Shared")),
                                (MonitorScopeModeUi::Custom, i18n::t_or_str("", "本屏独立配置", "Custom Per-Monitor")),
                                (MonitorScopeModeUi::Disabled, i18n::t_or_str("", "此屏禁用热区", "Disable On Monitor")),
                            ];
                            box_el.child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        segmented_track(pal).flex_wrap().children(mon_modes.into_iter().map(|(m, lbl)| {
                                            let is_cur = cur_mon_mode == m;
                                            let target_mon = match m {
                                                MonitorScopeModeUi::Inherit => scope_inherit.clone(),
                                                MonitorScopeModeUi::Custom => scope_custom.clone(),
                                                MonitorScopeModeUi::Disabled => scope_disable.clone(),
                                            };
                                            let lbl_toast = lbl.clone();
                                            segmented_item(
                                                SharedString::from(format!("hc-mon-mode-{}", m.as_str())),
                                                lbl,
                                                is_cur,
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let payload = build_monitor_override_payload(&target_mon, m, false);
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    payload,
                                                    fmt_bilingual(
                                                        "已将当前显示器切换为：{{mode}}",
                                                        "Monitor mode set to: {{mode}}",
                                                        &[("mode", lbl_toast.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            }))
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "hc-mon-copy-shared",
                                            i18n::t_or_str("", "从共用复制并独立编辑", "Copy Shared Rules"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("copy"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let payload = build_monitor_override_payload(
                                                &scope_copy,
                                                MonitorScopeModeUi::Custom,
                                                true,
                                            );
                                            this.invoke_host_action_and_refresh(
                                                "hotcorner.updateSettings",
                                                payload,
                                                i18n::t_or_str(
                                                    "",
                                                    "已从共用配置复制到当前显示器",
                                                    "Copied shared rules to this monitor",
                                                ),
                                                "hotcorner",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                        }),
                )
            })
            .when(mon_is_disabled, |card| {
                card.child(notice_banner(
                    "info",
                    pal.danger,
                    i18n::t_or_str("", "当前显示器已单独禁用所有触发角与贴边", "Hot zones disabled on this monitor"),
                    i18n::t_or_str(
                        "",
                        "此屏目前处于静默态；若需恢复，请切回「继承共用规则」或「本屏独立配置」。",
                        "Switch back to Inherit Shared or Custom Per-Monitor to re-enable.",
                    ),
                    pal,
                ))
            })
            // ── 3x3 阳极氧化铝合金显示器 8 热区可视化舞台 ──
            .child({
                let (mon_w, mon_h) = compute_monitor_mockup_size(
                    pw,
                    ph,
                    if is_narrow { 380.0 } else { 520.0 },
                    306.0,
                );
                let aspect = format_monitor_aspect_badge(pw, ph);
                let scope_caption = if let Some(ref m) = cur_monitor_info {
                    format!("{} · {}×{} ({})", m.display_name, pw, ph, aspect)
                } else {
                    i18n::tr_zh_fmt_str(
                        "主显示器比例 · {{pw}}×{{ph}} ({{aspect}})",
                        &[
                            ("pw", &pw.to_string()),
                            ("ph", &ph.to_string()),
                            ("aspect", &aspect),
                        ],
                    )
                };
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(px(10.0))
                    .gap(px(8.0))
                    .justify_between()
                    // 上排：左上角 | 上边缘 | 右上角
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(render_zone_tile("topLeft", cx))
                            .child(render_zone_tile("topEdge", cx))
                            .child(render_zone_tile("topRight", cx)),
                    )
                    // 中排：左边缘 | 中央当前热区状态卡 | 右边缘
                    .child(
                        h_flex()
                            .w_full()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(render_zone_tile("leftEdge", cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(3.0))
                                    .px(px(6.0))
                                    .child(lucide_svg("monitor-up", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(format!("{sel_zone_title} · {sel_trig_title}")),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "hc-stage-center-summary",
                                            sel_current_lbl.clone(),
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .max_w(px(150.0)),
                                    ),
                            )
                            .child(render_zone_tile("rightEdge", cx)),
                    )
                    // 下排：左下角 | 下边缘 | 右下角
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(render_zone_tile("bottomLeft", cx))
                            .child(render_zone_tile("bottomEdge", cx))
                            .child(render_zone_tile("bottomRight", cx)),
                    );
                aluminum_monitor_mockup(mon_w, mon_h, Some(scope_caption), screen_body, pal)
                    .when(hc_disabled || mon_is_disabled, |el| el.opacity(0.58))
            })
            .child(flat_divider(pal))
            // ── 6 大交互模态切换条 + 选中热区动作配置区 ──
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
                                            .child(fmt_bilingual(
                                                "配置「{{zone}}」· {{trig}} 动作",
                                                "Configure {{zone}} · {{trig}}",
                                                &[
                                                    ("zone", sel_zone_title.as_str()),
                                                    ("trig", sel_trig_title.as_str()),
                                                ],
                                            )),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str(
                                            "当前：{{sel_current_lbl}}",
                                            &[("sel_current_lbl", sel_current_lbl.as_str())],
                                        ),
                                        sel_configured,
                                        pal,
                                    )),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "hc-disable-slot",
                                            i18n::t_or_str("", "清除此模态", "Clear Trigger"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            hc_param_for_dis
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
                                            apply_optimistic_zone_action(
                                                dom,
                                                &scope_clear_slot,
                                                sel_zone,
                                                sel_trig,
                                                obj.clone(),
                                            );
                                            let payload = build_zone_update_payload(
                                                &scope_clear_slot,
                                                sel_zone,
                                                sel_trig,
                                                obj,
                                            );
                                            this.invoke_host_action_and_refresh(
                                                "hotcorner.updateSettings",
                                                payload,
                                                fmt_bilingual(
                                                    "已清除 {{slot}} 触发动作",
                                                    "Cleared action for {{slot}}",
                                                    &[("slot", title_clear_slot.as_str())],
                                                ),
                                                "hotcorner",
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(sel_zone_count > 1, |row| {
                                        row.child(
                                            std_button(
                                                "hc-clear-zone-all",
                                                i18n::t_or_str("", "清空此热区", "Clear Zone"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("trash-2"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                apply_optimistic_clear_zone(
                                                    dom,
                                                    &scope_clear_zone,
                                                    sel_zone,
                                                );
                                                let payload = build_clear_zone_payload(
                                                    &scope_clear_zone,
                                                    sel_zone,
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    payload,
                                                    fmt_bilingual(
                                                        "已清空「{{zone}}」全部 6 项交互模态",
                                                        "Cleared all triggers on {{zone}}",
                                                        &[("zone", title_clear_zone.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            ),
                    )
                    // 6 大交互模态分段条（悬停 / 左键 / 右键 / 中键 / 上滚 / 下滚）
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(HOT_TRIGGERS.iter().map(|trig| {
                                let active = sel_trig == trig.key;
                                let parsed_t = parse_hotzone_action(
                                    &domains_snap,
                                    &sel_scope,
                                    sel_zone,
                                    trig.key,
                                );
                                let bound = parsed_t.kind != HotCornerActionKind::None;
                                let t_label = i18n::t_or_str("", trig.label_zh, trig.label_en);
                                let tkey = trig.key;
                                let scope_t = sel_scope.clone();
                                let param_t = hc_param_inp.clone();
                                let run_p_t = hc_run_path_inp.clone();
                                let run_a_t = hc_run_args_inp.clone();
                                let sh_t = hc_shell_inp.clone();
                                let lua_t = hc_lua_area.clone();
                                h_dir()
                                    .id(SharedString::from(format!("hc-trig-{sel_zone}-{tkey}")))
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if active {
                                        pal.accent
                                    } else if bound {
                                        pal.border_strong
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| s.border_color(pal.accent_border))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ui_strings
                                            .insert(UI_KEY_TRIGGER.into(), tkey.to_string());
                                        let next_slot = format!("{scope_t}:{sel_zone}:{tkey}");
                                        this.ui_strings.insert(
                                            format!("hc_mode:{next_slot}"),
                                            parsed_t.mode_key().to_string(),
                                        );
                                        this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                            .update(cx, |s, cx| {
                                                s.set_value(parsed_t.hotkey.clone(), window, cx)
                                            });
                                        let b_p = if parsed_t.kind == HotCornerActionKind::Builtin {
                                            parsed_t.param.clone()
                                        } else {
                                            String::new()
                                        };
                                        let r_a = if parsed_t.kind == HotCornerActionKind::Run {
                                            parsed_t.param.clone()
                                        } else {
                                            String::new()
                                        };
                                        param_t.update(cx, |s, cx| s.set_value(b_p.clone(), window, cx));
                                        run_p_t.update(cx, |s, cx| {
                                            s.set_value(parsed_t.program_path.clone(), window, cx)
                                        });
                                        run_a_t.update(cx, |s, cx| s.set_value(r_a.clone(), window, cx));
                                        sh_t.update(cx, |s, cx| {
                                            s.set_value(parsed_t.shell_cmd.clone(), window, cx)
                                        });
                                        lua_t.update(cx, |s, cx| {
                                            s.set_value(parsed_t.lua_script.clone(), window, cx)
                                        });
                                        this.text_input_last_backend
                                            .insert(format!("hc-cmd-param:{next_slot}"), b_p);
                                        this.text_input_last_backend.insert(
                                            format!("hc-run-path:{next_slot}"),
                                            parsed_t.program_path.clone(),
                                        );
                                        this.text_input_last_backend
                                            .insert(format!("hc-run-args:{next_slot}"), r_a);
                                        this.text_input_last_backend.insert(
                                            format!("hc-shell-cmd:{next_slot}"),
                                            parsed_t.shell_cmd.clone(),
                                        );
                                        this.text_input_last_backend.insert(
                                            format!("hc-lua-script:{next_slot}"),
                                            parsed_t.lua_script.clone(),
                                        );
                                        cx.notify();
                                    }))
                                    .child(lucide_svg(trig.icon, 12.5).text_color(if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }))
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
                                                pal.text_primary
                                            })
                                            .child(t_label),
                                    )
                                    .when(bound, |el| {
                                        el.child(
                                            div()
                                                .size(px(6.0))
                                                .rounded(px(99.0))
                                                .bg(pal.success),
                                        )
                                    })
                            })),
                    )
                    // 滚轮模态专属：3 组「一键成对绑定滚轮上下」极客预设
                    .when(sel_trig == "wheelUp" || sel_trig == "wheelDown", |col| {
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .p(px(9.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or_str(
                                            "",
                                            "滚轮上下一键成对绑定：",
                                            "Quick Wheel Pair Presets:",
                                        )),
                                )
                                .children(WHEEL_PAIR_PRESETS.iter().map(|preset| {
                                    let p_title = i18n::t_or_str("", preset.title_zh, preset.title_en);
                                    let p_desc = i18n::t_or_str("", preset.desc_zh, preset.desc_en);
                                    let p_title_toast = p_title.clone();
                                    let scope_w = scope_wheel.clone();
                                    let z_title_w = title_wheel.clone();
                                    let up_k = preset.up_hotkey;
                                    let dn_k = preset.down_hotkey;
                                    h_dir()
                                        .id(SharedString::from(format!("hc-wheel-pair-{sel_zone}-{}", preset.id)))
                                        .px(px(9.0))
                                        .py(px(4.5))
                                        .gap(px(6.0))
                                        .items_center()
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let up_obj = json!({
                                                "actionType": "hotkey",
                                                "commandIndex": -1,
                                                "keyStroke": up_k,
                                                "commandParam": "",
                                            });
                                            let dn_obj = json!({
                                                "actionType": "hotkey",
                                                "commandIndex": -1,
                                                "keyStroke": dn_k,
                                                "commandParam": "",
                                            });
                                            let dom = this
                                                .domains
                                                .entry("hotcorner".to_string())
                                                .or_insert_with(|| json!({}));
                                            apply_optimistic_zone_action(
                                                dom,
                                                &scope_w,
                                                sel_zone,
                                                "wheelUp",
                                                up_obj.clone(),
                                            );
                                            apply_optimistic_zone_action(
                                                dom,
                                                &scope_w,
                                                sel_zone,
                                                "wheelDown",
                                                dn_obj.clone(),
                                            );
                                            let payload = build_zone_batch_update_payload(
                                                &scope_w,
                                                sel_zone,
                                                json!({
                                                    "wheelUp": up_obj,
                                                    "wheelDown": dn_obj,
                                                }),
                                            );
                                            this.invoke_host_action_and_refresh(
                                                "hotcorner.updateSettings",
                                                payload,
                                                fmt_bilingual(
                                                    "已为「{{zone}}」成对绑定滚轮：{{preset}}",
                                                    "Bound wheel pair on {{zone}}: {{preset}}",
                                                    &[
                                                        ("zone", z_title_w.as_str()),
                                                        ("preset", p_title_toast.as_str()),
                                                    ],
                                                ),
                                                "hotcorner",
                                                cx,
                                            );
                                        }))
                                        .child(lucide_svg("sparkles", 12.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(p_title),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(p_desc),
                                        )
                                })),
                        )
                    })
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
                                        SharedString::from(format!("hc-mode-{sel_zone}-{sel_trig}-{mid}")),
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
                                                .child(i18n::tr_zh_fmt_str(
                                                    "{{target_kind}}（点选上方芯片后点击右侧保存生效）",
                                                    &[("target_kind", target_kind.as_str())],
                                                )),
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
                                                                format!("hc-cmd-param:{slot_key_param}"),
                                                                param_val.clone(),
                                                            );
                                                            let dom = this
                                                                .domains
                                                                .entry("hotcorner".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            apply_optimistic_zone_action(
                                                                dom,
                                                                &scope_param,
                                                                sel_zone,
                                                                sel_trig,
                                                                obj.clone(),
                                                            );
                                                            let payload = build_zone_update_payload(
                                                                &scope_param,
                                                                sel_zone,
                                                                sel_trig,
                                                                obj,
                                                            );
                                                            let resolved = resolve_builtin_param_display(
                                                                &this.domains,
                                                                sel_builtin_idx,
                                                                &param_val,
                                                            );
                                                            let toast_msg = if resolved.is_empty() {
                                                                i18n::tr_zh_fmt_str(
                                                                    "已更新{{corner}}内置命令参数",
                                                                    &[("corner", &title_param)],
                                                                )
                                                            } else {
                                                                i18n::tr_zh_fmt_str(
                                                                    "已为{{corner}}绑定目标：{{target}}",
                                                                    &[("corner", &title_param), ("target", &resolved)],
                                                                )
                                                            };
                                                            this.invoke_host_action_and_refresh(
                                                                "hotcorner.updateSettings",
                                                                payload,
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
                                            let title_i = title_qhk.clone();
                                            let scope_i = scope_qhk.clone();
                                            let p_clr = hc_param_for_qhk.clone();
                                            let hover_bg = pal.accent_soft;
                                            let hover_border = pal.accent;
                                            h_dir()
                                                .id(SharedString::from(format!("hc-qhk-{sel_zone}-{sel_trig}-{qi}")))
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
                                                    apply_optimistic_zone_action(
                                                        dom,
                                                        &scope_i,
                                                        sel_zone,
                                                        sel_trig,
                                                        obj.clone(),
                                                    );
                                                    let payload = build_zone_update_payload(
                                                        &scope_i,
                                                        sel_zone,
                                                        sel_trig,
                                                        obj,
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "hotcorner.updateSettings",
                                                        payload,
                                                        i18n::tr_zh_fmt_str(
                                                            "已为{{corner}}绑定组合键 {{hotkey}}（{{label}}）",
                                                            &[("corner", &title_i), ("hotkey", ks_str), ("label", &lbl_str)],
                                                        ),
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
                                                        if hk_recording_hc {
                                                            i18n::tr_zh_str("请按键... (Esc取消)")
                                                        } else {
                                                            i18n::tr_zh_str("录制按键")
                                                        },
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
                                                    apply_optimistic_zone_action(
                                                        dom,
                                                        &scope_ks,
                                                        sel_zone,
                                                        sel_trig,
                                                        obj.clone(),
                                                    );
                                                    let payload = build_zone_update_payload(
                                                        &scope_ks,
                                                        sel_zone,
                                                        sel_trig,
                                                        obj,
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "hotcorner.updateSettings",
                                                        payload,
                                                        i18n::tr_zh_fmt_str(
                                                            "已为{{corner}}绑定快捷键 {{hotkey}}",
                                                            &[("corner", &title_ks), ("hotkey", &ks)],
                                                        ),
                                                        "hotcorner",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // ── 模式 3：启动应用 ──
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
                                                    "触发此热区模态时直接启动目标程序并附带上述参数",
                                                    "Launches the target application with optional arguments on this trigger",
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
                                                let obj = json!({
                                                    "actionType": "run",
                                                    "programPath": path,
                                                    "commandParam": args,
                                                });
                                                this.text_input_last_backend.insert(
                                                    format!("hc-run-path:{slot_key_run}"),
                                                    path.clone(),
                                                );
                                                this.text_input_last_backend.insert(
                                                    format!("hc-run-args:{slot_key_run}"),
                                                    args.clone(),
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                apply_optimistic_zone_action(
                                                    dom,
                                                    &scope_run,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj.clone(),
                                                );
                                                let payload = build_zone_update_payload(
                                                    &scope_run,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj,
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    payload,
                                                    fmt_bilingual(
                                                        "已将{{corner}}设为启动应用：{{app}}",
                                                        "Bound {{corner}} to launch: {{app}}",
                                                        &[("corner", title_run.as_str()), ("app", path.as_str())],
                                                    ),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 模式 4：终端命令 ──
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
                                                let obj = json!({
                                                    "actionType": "shell",
                                                    "shellCommand": cmd,
                                                });
                                                this.text_input_last_backend.insert(
                                                    format!("hc-shell-cmd:{slot_key_shell}"),
                                                    cmd.clone(),
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                apply_optimistic_zone_action(
                                                    dom,
                                                    &scope_shell,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj.clone(),
                                                );
                                                let payload = build_zone_update_payload(
                                                    &scope_shell,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj,
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    payload,
                                                    fmt_bilingual(
                                                        "已为{{corner}}绑定终端命令",
                                                        "Bound shell command to {{corner}}",
                                                        &[("corner", title_shell.as_str())],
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
                                            "支持任意 CMD / PowerShell 命令行指令，触发热区后静默派发执行",
                                            "Supports any CMD or PowerShell command dispatched on this hot zone trigger",
                                        )),
                                ),
                        )
                    })
                    // ── 模式 5：Lua 脚本 ──
                    .when(active_mode == "lua", |col| {
                        let hc_lua_snip = hc_lua_area.clone();
                        const HC_T3K_SNIPPETS: &[(&str, &str)] = &[
                            ("toast", "t3k.toast(\"Hot zone triggered!\")"),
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
                                                let obj = json!({
                                                    "actionType": "lua",
                                                    "luaScript": script,
                                                });
                                                this.text_input_last_backend.insert(
                                                    format!("hc-lua-script:{slot_key_lua}"),
                                                    script.clone(),
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                apply_optimistic_zone_action(
                                                    dom,
                                                    &scope_lua,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj.clone(),
                                                );
                                                let payload = build_zone_update_payload(
                                                    &scope_lua,
                                                    sel_zone,
                                                    sel_trig,
                                                    obj,
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    payload,
                                                    fmt_bilingual(
                                                        "已为{{corner}}绑定 Lua 脚本",
                                                        "Bound Lua script to {{corner}}",
                                                        &[("corner", title_lua.as_str())],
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
