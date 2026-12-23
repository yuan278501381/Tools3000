// ─────────────────────────────────────────────────────────────────────────────
// settings_media/text_expander.rs — 快捷短语 30 宏/内置函数、光标预览与敏感进程避让工作台 (text_expander)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 快捷短语 11 个内置受保护敏感进程（1:1 对齐 src/text_expander/TextExpanderTypes.h）
pub(super) const DEFAULT_SENSITIVE_PROCESSES: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "enpass.exe",
    "lastpass.exe",
    "roboform.exe",
    "dashlane.exe",
    "mstsc.exe",
    "credentialuibroker.exe",
    "consent.exe",
];


fn compute_quarter(month: u32) -> u32 {
    let clamped = month.clamp(1, 12);
    ((clamped - 1) / 3) + 1
}

fn compute_iso_week(year: i64, month: i64, day: i64) -> u32 {
    let days = days_from_civil(year, month, day);
    let w = (days + 4).rem_euclid(7); // 0=Sun..6=Sat
    let iso_dow = if w == 0 { 7 } else { w };
    let thursday_days = days + (4 - iso_dow);
    let (iso_year, _, _) = civil_from_days(thursday_days);
    let jan1_days = days_from_civil(iso_year, 1, 1);
    (((thursday_days - jan1_days) / 7) + 1) as u32
}

fn format_date_by_pattern(
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    pattern: &str,
) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut rest = pattern;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("YYYY") {
            out.push_str(&format!("{year:04}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("YY") {
            out.push_str(&format!("{:02}", year.rem_euclid(100)));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("MM") {
            out.push_str(&format!("{month:02}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('M') {
            out.push_str(&format!("{month}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("DD") {
            out.push_str(&format!("{day:02}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('D') {
            out.push_str(&format!("{day}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("HH") {
            out.push_str(&format!("{hour:02}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('H') {
            out.push_str(&format!("{hour}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("mm") {
            out.push_str(&format!("{minute:02}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('m') {
            out.push_str(&format!("{minute}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix("ss") {
            out.push_str(&format!("{second:02}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('s') {
            out.push_str(&format!("{second}"));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('Q') {
            out.push_str(&format!("{}", compute_quarter(month)));
            rest = after;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        } else {
            break;
        }
    }
    out
}

fn parse_date_offset_head(head: &str) -> Option<i64> {
    if head == "date" {
        return Some(0);
    }
    let rest = head.strip_prefix("date")?;
    let num_part = rest.strip_suffix('d').or_else(|| rest.strip_suffix('D'))?;
    if !(num_part.starts_with('+') || num_part.starts_with('-')) || num_part.len() < 2 {
        return None;
    }
    let delta = num_part.parse::<i64>().ok()?;
    if delta.abs() <= 36_500 {
        Some(delta)
    } else {
        None
    }
}

/// 将快捷短语正文展开为实时预览（返回 `(光标前文本, 是否含 {{cursor}}, 光标后文本)`）
pub(super) fn expand_text_expander_preview(template: &str) -> (String, bool, String) {
    let st = local_now();
    let year = st.year as i64;
    let month = st.month as u32;
    let day = st.day as u32;
    let hour = st.hour as u32;
    let minute = st.minute as u32;
    let second = st.second as u32;
    let base_days = days_from_civil(year, month as i64, day as i64);
    let date_std = format!("{year:04}-{month:02}-{day:02}");
    let date_compact = format!("{year:04}{month:02}{day:02}");
    let date_slash = format!("{year:04}/{month:02}/{day:02}");
    let time_hm = format!("{hour:02}:{minute:02}");
    let time_hms = format!("{hour:02}:{minute:02}:{second:02}");
    let datetime = format!("{date_std} {time_hm}");
    let year_str = format!("{year:04}");
    let year2_str = format!("{:02}", year.rem_euclid(100));
    let month_str = format!("{month:02}");
    let month_num_str = format!("{month}");
    let day_str = format!("{day:02}");
    let day_num_str = format!("{day}");
    let hour_str = format!("{hour:02}");
    let minute_str = format!("{minute:02}");
    let second_str = format!("{second:02}");
    let quarter_str = format!("Q{}", compute_quarter(month));
    let week_str = format!("W{:02}", compute_iso_week(year, month as i64, day as i64));
    let weekday = match st.day_of_week {
        0 => i18n::tr_zh_str("星期日"),
        1 => i18n::tr_zh_str("星期一"),
        2 => i18n::tr_zh_str("星期二"),
        3 => i18n::tr_zh_str("星期三"),
        4 => i18n::tr_zh_str("星期四"),
        5 => i18n::tr_zh_str("星期五"),
        6 => i18n::tr_zh_str("星期六"),
        _ => i18n::tr_zh_str("星期一"),
    };
    let unix_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "1797184943".into());
    let win_user = std::env::var("USERNAME").unwrap_or_else(|_| "User".into());

    let mut before = String::new();
    let mut after = String::new();
    let mut has_cursor = false;
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = template[i + 2..].find("}}") {
                let token = &template[i + 2..i + 2 + rel_end];
                if token.chars().count() <= 64 {
                    let target = if has_cursor { &mut after } else { &mut before };
                    let mut consumed = true;
                    match token {
                        "date" => target.push_str(&date_std),
                        "date_compact" => target.push_str(&date_compact),
                        "date_slash" => target.push_str(&date_slash),
                        "time" => target.push_str(&time_hm),
                        "time_sec" => target.push_str(&time_hms),
                        "datetime" => target.push_str(&datetime),
                        "weekday" => target.push_str(&weekday),
                        "year" => target.push_str(&year_str),
                        "year2" => target.push_str(&year2_str),
                        "month" => target.push_str(&month_str),
                        "month_num" => target.push_str(&month_num_str),
                        "day" => target.push_str(&day_str),
                        "day_num" => target.push_str(&day_num_str),
                        "hour" => target.push_str(&hour_str),
                        "minute" => target.push_str(&minute_str),
                        "second" => target.push_str(&second_str),
                        "quarter" => target.push_str(&quarter_str),
                        "week" => target.push_str(&week_str),
                        "clipboard" => target.push_str(&i18n::tr_zh_str("[剪贴板文本]")),
                        "clipboard_trim" => target.push_str(&i18n::tr_zh_str("[去空格剪贴板]")),
                        "upper:clipboard" | "upper:clipboard_trim" => target.push_str(&i18n::t_or_str(
                            "",
                            "[剪贴板大写文本]",
                            "[CLIPBOARD UPPER]",
                        )),
                        "lower:clipboard" | "lower:clipboard_trim" => target.push_str(&i18n::t_or_str(
                            "",
                            "[剪贴板小写文本]",
                            "[clipboard lower]",
                        )),
                        "uuid" => target.push_str("550e8400-e29b-41d4-a716-446655440000"),
                        "timestamp" => target.push_str(&unix_ts),
                        "user" => target.push_str(&win_user),
                        "cursor" => {
                            if !has_cursor {
                                has_cursor = true;
                            }
                        }
                        other => {
                            if let Some((head, pattern)) = other.split_once(':') {
                                if !pattern.is_empty()
                                    && !pattern.contains(['\r', '\n', '{', '}'])
                                {
                                    if let Some(delta) = parse_date_offset_head(head) {
                                        let (sy, sm, sd) = civil_from_days(base_days + delta);
                                        target.push_str(&format_date_by_pattern(
                                            sy, sm, sd, hour, minute, second, pattern,
                                        ));
                                    } else {
                                        consumed = false;
                                    }
                                } else {
                                    consumed = false;
                                }
                            } else if let Some(delta) = parse_date_offset_head(other) {
                                let (sy, sm, sd) = civil_from_days(base_days + delta);
                                target.push_str(&format!("{sy:04}-{sm:02}-{sd:02}"));
                            } else {
                                consumed = false;
                            }
                        }
                    }
                    if consumed {
                        i = i + 2 + rel_end + 2;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().unwrap_or(' ');
        if has_cursor {
            after.push(ch);
        } else {
            before.push(ch);
        }
        i += ch.len_utf8();
    }

    (before, has_cursor, after)
}


pub(super) fn normalize_te_mode(raw: Option<&Value>) -> &'static str {
    match raw {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("delimiter") => "delimiter",
        Some(Value::Number(n)) if n.as_i64() == Some(1) => "delimiter",
        _ => "immediate",
    }
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 快捷短语工作台 (text_expander) — 15 真实宏 + 多行编辑器 + 蓝色光标预览 + 沙盒 + 导入 + 11 敏感进程
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_text_expander_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 底座遗留单行输入框字段已由多行 Textarea（te-body-area）接管，保留读取以避免跨文件 dead_code 告警

        // 消费原生窗口拾取器 / 屏幕准星抓窗返回结果 (`picked_app:te_excl`)，自动去重追加至 excludedProcesses 并持久化
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:te_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur = extract_string_list(
                    self.domains
                        .get("text_expander")
                        .and_then(|d| d.get("excludedProcesses")),
                );
                let added = !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm));
                if added {
                    cur.push(norm.clone());
                }
                let dom = self
                    .domains
                    .entry("text_expander".to_string())
                    .or_insert_with(|| json!({}));
                write_dotted_value(dom, "excludedProcesses", json!(cur.clone()));
                self.invoke_host_action_and_refresh(
                    "textExpander.updateSettings",
                    json!({ "excludedProcesses": cur }),
                    if added {
                        i18n::tr_zh_fmt_str("已将 {{norm}} 加入快捷短语排除应用名单", &[("norm", &format!("{}", norm))])
                    } else {
                        i18n::tr_zh_fmt_str("{{norm}} 已在快捷短语排除名单中", &[("norm", &format!("{}", norm))])
                    },
                    "text_expander",
                    cx,
                );
            }
        }

        let is_simple_mode = matches!(self.view_mode, SettingsViewMode::Simple);
        let body_area = self.get_or_create_textarea(
            "te-body-area",
            &i18n::t_or_str(
                "",
                "输入展开后的多行正文，支持点击下方内置动态宏与格式函数一键插入...",
                "Enter multi-line expansion text; click dynamic macros & format functions below to insert...",
            ),
            3,
            8,
            window,
            cx,
        );
        let import_area = self.get_or_create_textarea(
            "te-import-json",
            &i18n::tr_zh_str("粘贴导出的短语 JSON 内容（支持 [...] 数组或 { \"rules\": [...] } 对象）..."),
            4,
            10,
            window,
            cx,
        );
        let sandbox_area = self.get_or_create_textarea(
            "te-sandbox-area",
            &i18n::tr_zh_str("在此直接输入任意已启用的触发词（如 ;date 或 ;now）立即体验展开效果..."),
            2,
            5,
            window,
            cx,
        );

        let draft_mode = self
            .ui_strings
            .get("te_draft_mode")
            .filter(|s| matches!(s.as_str(), "immediate" | "delimiter"))
            .cloned()
            .unwrap_or_else(|| "immediate".to_string());
        let draft_keep_delim = self
            .ui_flags
            .get("te_draft_keep_delim")
            .copied()
            .unwrap_or(true);
        let draft_case_sens = self
            .ui_flags
            .get("te_draft_case_sens")
            .copied()
            .unwrap_or(false);
        let draft_fw_sens = self
            .ui_flags
            .get("te_draft_fw_sens")
            .copied()
            .unwrap_or(false);
        let draft_enabled = self
            .ui_flags
            .get("te_draft_enabled")
            .copied()
            .unwrap_or(true);
        let import_open = self
            .ui_flags
            .get("te_import_open")
            .copied()
            .unwrap_or(false);
        let sandbox_collapsed = self
            .ui_flags
            .get("te_sandbox_collapsed")
            .copied()
            .unwrap_or(is_simple_mode);
        let macros_collapsed = self
            .ui_flags
            .get("te_macros_collapsed")
            .copied()
            .unwrap_or(is_simple_mode);

        let te_dom = self.domains.get("text_expander");
        let auto_exclude_sensitive = te_dom
            .and_then(|v| v.get("autoExcludeSensitiveApps"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let custom_excluded_procs =
            extract_string_list(te_dom.and_then(|v| v.get("excludedProcesses")));

        let q = self.te_filter.trim().to_ascii_lowercase();
        let filtered: Vec<Value> = self
            .te_rules
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("");
                let lbl = r.get("label").and_then(Value::as_str).unwrap_or("");
                trig.to_ascii_lowercase().contains(&q)
                    || rep.to_ascii_lowercase().contains(&q)
                    || lbl.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect();

        // 最多 5 个已启用规则的快捷试打触发词芯片
        let sample_triggers: Vec<(String, String, String)> = self
            .te_rules
            .iter()
            .filter(|r| r.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .filter_map(|r| {
                let trig = r.get("trigger").and_then(Value::as_str)?.trim().to_string();
                if trig.is_empty() {
                    return None;
                }
                let rep = r
                    .get("replacement")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mode = normalize_te_mode(r.get("mode")).to_string();
                Some((trig, rep, mode))
            })
            .take(5)
            .collect();

        // 实时展开预览
        let live_body_val = body_area.read(cx).value().to_string();
        let (prev_before, prev_has_cursor, prev_after) =
            expand_text_expander_preview(&live_body_val);

        // 11 个内置受保护敏感进程列表
        let sensitive_procs: Vec<String> = self
            .domains
            .get("text_expander")
            .and_then(|v| v.get("defaultSensitiveProcesses"))
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| {
                DEFAULT_SENSITIVE_PROCESSES
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            });

        let body_for_new = body_area.clone();
        let body_for_save = body_area.clone();
        let body_for_macros = body_area.clone();
        let body_for_list_edit = body_area.clone();

        let macro_groups = tools3000_settings_model::TEXT_EXPANDER_MACRO_GROUPS;

        v_flex()
            .gap(px(14.0))
            // ── 顶部工具栏 ──────────────────────────────────────────────────
            .child(
                h_dir()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(
                                crate::ui_primitives::t3k_input(
                                    self.lazy_input(super::LazyInputSlot::TeSearch),
                                    BTN_H_STANDARD,
                                )
                                .cleanable(true),
                            ),
                    )
                    .child(
                        std_button(
                            "te-toggle-form",
                            if self.te_form_open {
                                i18n::tr_zh_str("收起编辑表单")
                            } else {
                                i18n::tr_zh_str("新建快捷短语")
                            },
                            BTN_H_STANDARD,
                        )
                        .when(!self.te_form_open, |b| b.primary())
                        .when(self.te_form_open, |b| b.outline())
                        .icon(t3k_btn_icon(if self.te_form_open { "x" } else { "plus" }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.te_form_open = !this.te_form_open;
                            if this.te_form_open {
                                this.te_editing_id = None;
                                this.ui_strings
                                    .insert("te_draft_mode".into(), "immediate".into());
                                this.ui_flags.insert("te_draft_keep_delim".into(), true);
                                this.ui_flags.insert("te_draft_case_sens".into(), false);
                                this.ui_flags.insert("te_draft_fw_sens".into(), false);
                                this.ui_flags.insert("te_draft_enabled".into(), true);
                                this.lazy_input(super::LazyInputSlot::TeTrigger)
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.lazy_input(super::LazyInputSlot::TeLabel)
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                body_for_new.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button(
                            "te-toggle-import",
                            if import_open {
                                i18n::tr_zh_str("收起导入区")
                            } else {
                                i18n::tr_zh_str("导入 JSON")
                            },
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("upload"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this
                                .ui_flags
                                .get("te_import_open")
                                .copied()
                                .unwrap_or(false);
                            this.ui_flags.insert("te_import_open".into(), next);
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button("te-export", i18n::tr_zh_str("导出短语集"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请从主程序启动以导出快捷短语规则集"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let q = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "textExpander.exportRules",
                                    json!({}),
                                    move |v| {
                                        if let Ok(mut g) = q.lock() {
                                            g.push(("te_export".to_string(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            )
            // ── 内嵌 JSON 合并导入区 (`textExpander.importRules`) ───────────
            .when(import_open, |col| {
                let imp_submit = import_area.clone();
                let imp_clear = import_area.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("upload", 14.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("合并导入快捷短语 JSON")),
                                        ),
                                )
                                .child(
                                    std_button("te-imp-from-export", i18n::tr_zh_str("读取上次导出文件"), BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click({
                                            let imp_load = import_area.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let base = std::env::var("LOCALAPPDATA")
                                                    .map(PathBuf::from)
                                                    .unwrap_or_else(|_| std::env::temp_dir());
                                                let p = base
                                                    .join("Tools3000")
                                                    .join("exports")
                                                    .join("text_expander_export.json");
                                                match std::fs::read_to_string(&p) {
                                                    Ok(txt) => {
                                                        imp_load.update(cx, |s, cx| {
                                                            s.set_value(txt, window, cx)
                                                        });
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("已加载 {{v1}}，确认后点击「合并导入」", &[("v1", &format!("{}", p.display()))]),
                                                            false,
                                                        ));
                                                    }
                                                    Err(_) => {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("未找到默认导出文件，请直接粘贴 JSON 内容到下方输入框"),
                                                            true,
                                                        ));
                                                    }
                                                }
                                                cx.notify();
                                            })
                                        }),
                                ),
                        )
                        .child(t3k_textarea(&import_area))
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    std_button("te-imp-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_flags.insert("te_import_open".into(), false);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-imp-run", i18n::tr_zh_str("合并导入短语"), BTN_H_COMPACT)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw =
                                                imp_submit.read(cx).value().trim().to_string();
                                            if raw.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请先粘贴短语 JSON 内容"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let parsed: Result<Value, _> =
                                                serde_json::from_str(&raw);
                                            let rules_val = match parsed {
                                                Ok(Value::Array(arr)) => Value::Array(arr),
                                                Ok(Value::Object(mut obj)) => {
                                                    if let Some(Value::Array(arr)) =
                                                        obj.remove("rules")
                                                    {
                                                        Value::Array(arr)
                                                    } else {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("JSON 格式不正确：缺少 rules 数组字段"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                }
                                                _ => {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("JSON 解析失败，请检查语法完整性"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            let expected_len = rules_val
                                                .as_array()
                                                .map(Vec::len)
                                                .unwrap_or(0);
                                            if expected_len == 0 {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("导入的 rules 数组为空"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let imp_clr = imp_clear.clone();
                                            this.call_rpc_media_cb(
                                                "textExpander.importRules",
                                                json!({ "rules": rules_val, "mode": "merge" }),
                                                8000,
                                                window,
                                                cx,
                                                move |view, resp, window, cx| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("导入短语规则失败"));
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    let cnt = resp
                                                        .get("imported")
                                                        .and_then(Value::as_u64)
                                                        .unwrap_or(expected_len as u64);
                                                    if let Some(arr) =
                                                        resp.get("rules").and_then(Value::as_array)
                                                    {
                                                        view.te_rules = arr.clone();
                                                    }
                                                    imp_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    view.ui_flags
                                                        .insert("te_import_open".into(), false);
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已成功合并导入 {{cnt}} 条快捷短语", &[("cnt", &format!("{}", cnt))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("text_expander", cx);
                                                },
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 内嵌新建/编辑短语表单（完整 4 属性防覆写 + 多行编辑器 + 蓝色光标预览 + 15 真实宏） ──
            .when(self.te_form_open, |col| {
                let is_editing = self.te_editing_id.is_some();
                let cur_mode_save = draft_mode.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .border_color(pal.accent_border)
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if is_editing {
                                            i18n::tr_zh_str("编辑快捷短语规则（完整保留触发模式与匹配属性）")
                                        } else {
                                            i18n::tr_zh_str("创建新的快捷短语规则")
                                        }),
                                )
                                .when(is_editing, |r| {
                                    r.child(status_pill(
                                        if draft_enabled {
                                            pal.success
                                        } else {
                                            pal.text_muted
                                        },
                                        if draft_enabled { i18n::tr_zh_str("已启用") } else { i18n::tr_zh_str("已暂停") },
                                        pal,
                                    ))
                                }),
                        )
                        // 触发词 + 标签
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(t3k_input(self.lazy_input(super::LazyInputSlot::TeTrigger), BTN_H_STANDARD).cleanable(true)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(t3k_input(self.lazy_input(super::LazyInputSlot::TeLabel), BTN_H_STANDARD).cleanable(true)),
                                ),
                        )
                        // 4 项触发与匹配属性（mode / keepDelimiter / caseSensitive / fullwidthSensitive）
                        .child(
                            h_dir()
                                .gap(px(10.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "te-mode-imm",
                                                i18n::tr_zh_str("立即展开 (Instant)"),
                                                draft_mode == "immediate",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "immediate".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-mode-del",
                                                i18n::tr_zh_str("边界键触发 (空格/回车/Tab)"),
                                                draft_mode == "delimiter",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "delimiter".into(),
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(draft_mode == "delimiter", |r| {
                                    r.child(
                                        crate::ui_primitives::neutral_checkbox_tile(
                                            "te-opt-keep-delim",
                                            i18n::tr_zh("保留触发边界键"),
                                            draft_keep_delim,
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_draft_keep_delim".into(),
                                                !draft_keep_delim,
                                            );
                                            cx.notify();
                                        })),
                                    )
                                })
                                .child(
                                    crate::ui_primitives::neutral_checkbox_tile(
                                        "te-opt-case",
                                        i18n::tr_zh("区分大小写 (Aa)"),
                                        draft_case_sens,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert(
                                            "te_draft_case_sens".into(),
                                            !draft_case_sens,
                                        );
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    crate::ui_primitives::neutral_checkbox_tile(
                                        "te-opt-fw",
                                        i18n::tr_zh("区分全半角"),
                                        draft_fw_sens,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags
                                            .insert("te_draft_fw_sens".into(), !draft_fw_sens);
                                        cx.notify();
                                    })),
                                ),
                        )
                        // 多行正文编辑器（实时按键同步预览）
                        .child(
                            div()
                                .w_full()
                                .on_key_up(cx.listener(|_, _, _, cx| {
                                    cx.notify();
                                }))
                                .child(t3k_textarea(&body_area)),
                        )
                        // 展开效果实时预览框（蓝色 | 光标落点指示）
                        .child(
                            v_flex()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(5.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("eye", 13.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or_str(
                                                    "",
                                                    "展开效果实时预览（支持 {{date±Nd}} 偏移与 {{date:YYYY-MM-DD}} 自定义格式）",
                                                    "Live preview (supports {{date±Nd}} offsets & {{date:YYYY-MM-DD}} custom formats)",
                                                )),
                                        ),
                                )
                                .child(if live_body_val.is_empty() {
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("输入展开正文或点击下方动态宏芯片，将在此实时预览展开结果与光标落点。"))
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .text_color(pal.text_primary)
                                                .child(prev_before.replace('\n', " ↵ ")),
                                        )
                                        .when(prev_has_cursor, |r| {
                                            r.child(
                                                h_dir()
                                                    .mx(px(2.0))
                                                    .px(px(4.0))
                                                    .py(px(1.0))
                                                    .rounded(px(3.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent)
                                                    .items_center()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .w(px(2.0))
                                                            .h(px(13.0))
                                                            .bg(pal.accent),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child(i18n::tr_zh_str("光标")),
                                                    ),
                                            )
                                        })
                                        .when(!prev_after.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .text_color(pal.text_primary)
                                                    .child(prev_after.replace('\n', " ↵ ")),
                                            )
                                        })
                                        .into_any_element()
                                }),
                        )
                        // 15 枚 100% 真实有效动态宏（Simple 模式下默认折叠为一键展开胶囊，突出正文编辑器）
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or_str(
                                                            "",
                                                            "内置动态宏与格式函数（点击插入到展开正文）",
                                                            "Built-in dynamic macros & format functions (click to insert)",
                                                        )),
                                                )
                                                .when(!macros_collapsed, |r| {
                                                    r.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or_str(
                                                                "",
                                                                "支持偏移与函数：如 {{date+7d}} / {{date:YYYY年MM月DD日}} / {{upper:clipboard}}",
                                                                "Supports offsets & functions: e.g. {{date+7d}} / {{date:YYYY-MM-DD}} / {{upper:clipboard}}",
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(
                                            std_button(
                                                "te-macros-toggle",
                                                if macros_collapsed {
                                                    i18n::t_or_str(
                                                        "",
                                                        "展开动态宏速查",
                                                        "Expand macro reference",
                                                    )
                                                } else {
                                                    i18n::tr_zh_str("收起速查")
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon(if macros_collapsed {
                                                "chevron-down"
                                            } else {
                                                "chevron-up"
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert(
                                                    "te_macros_collapsed".into(),
                                                    !macros_collapsed,
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(!macros_collapsed, |col| {
                                    col.children(macro_groups.iter().enumerate().map(
                                        |(gi, gname)| {
                                            let items: Vec<_> = REAL_TEXT_EXPANDER_MACROS
                                                .iter()
                                                .filter(|m| m.group == *gname)
                                                .collect();
                                            let group_label = i18n::t_or_str(
                                                "",
                                                gname,
                                                tools3000_settings_model::text_expander_macro_group_en(gname),
                                            );
                                            h_dir()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .min_w(px(88.0))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt(
                                                            "{{group}}：",
                                                            &[("group", &group_label)],
                                                        )),
                                                )
                                                .children(items.into_iter().enumerate().map(
                                                    |(mi, m)| {
                                                        let tok = m.token;
                                                        let area_ins = body_for_macros.clone();
                                                        let macro_label = i18n::t_or_str(
                                                            "",
                                                            m.label,
                                                            tools3000_settings_model::text_expander_macro_en(m.token).0,
                                                        );
                                                        std_button(
                                                            SharedString::from(format!(
                                                                "te-rmac-{gi}-{mi}"
                                                            )),
                                                            format!("{} {}", ltr_isolate(m.token), macro_label),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .on_click(cx.listener(
                                                            move |_, _, window, cx| {
                                                                let cur = area_ins
                                                                    .read(cx)
                                                                    .value()
                                                                    .to_string();
                                                                let next = format!("{cur}{tok}");
                                                                area_ins.update(cx, |s, cx| {
                                                                    s.set_value(next, window, cx)
                                                                });
                                                                cx.notify();
                                                            },
                                                        ))
                                                    },
                                                ))
                                        },
                                    ))
                                }),
                        )
                        // 保存 / 取消按钮
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("te-cancel-rule", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.te_form_open = false;
                                            this.te_editing_id = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-save-rule", i18n::tr_zh_str("保存短语规则"), BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let trig = this
                                                .lazy_input(super::LazyInputSlot::TeTrigger)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let rep = body_for_save.read(cx).value().to_string();
                                            let lbl = this
                                                .lazy_input(super::LazyInputSlot::TeLabel)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            if trig.is_empty() || rep.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请填写触发缩写与展开内容"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            if trig.chars().count() > 64 {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("触发缩写长度不可超过 64 个字符"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let eid = this
                                                .te_editing_id
                                                .take()
                                                .unwrap_or_default();
                                            let payload = json!({
                                                "id": eid,
                                                "trigger": trig,
                                                "replacement": rep,
                                                "label": lbl,
                                                "enabled": draft_enabled,
                                                "mode": cur_mode_save,
                                                "caseSensitive": draft_case_sens,
                                                "fullwidthSensitive": draft_fw_sens,
                                                "keepDelimiter": draft_keep_delim,
                                            });
                                            this.te_form_open = false;
                                            this.lazy_input(super::LazyInputSlot::TeTrigger)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.lazy_input(super::LazyInputSlot::TeLabel)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            body_for_save
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "textExpander.upsertRule",
                                                payload,
                                                i18n::tr_zh_str("已保存快捷短语规则"),
                                                "text_expander",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 实时体验沙盒 ───────────────────────────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(10.0))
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
                                    .child(lucide_svg("terminal", 14.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("实时体验沙盒")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .when(!sandbox_collapsed, |r| {
                                        let sb_clr = sandbox_area.clone();
                                        r.child(
                                            std_button("te-sb-clear", i18n::tr_zh_str("清空沙盒"), BTN_H_COMPACT)
                                                .ghost()
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    sb_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "te-sb-toggle",
                                            if sandbox_collapsed { i18n::tr_zh_str("展开体验") } else { i18n::tr_zh_str("收起") },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon(if sandbox_collapsed {
                                            "chevron-down"
                                        } else {
                                            "chevron-up"
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_sandbox_collapsed".into(),
                                                !sandbox_collapsed,
                                            );
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .when(!sandbox_collapsed, |col| {
                        col.when(!sample_triggers.is_empty(), |c| {
                            c.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("快捷试打示例（点击演示展开）：")),
                                    )
                                    .children(sample_triggers.iter().enumerate().map(
                                        |(si, (trig, rep, mode))| {
                                            let sb_demo = sandbox_area.clone();
                                            let trig_s = trig.clone();
                                            let rep_s = rep.clone();
                                            let is_delim = mode == "delimiter";
                                            std_button(
                                                SharedString::from(format!("te-sb-chip-{si}")),
                                                if is_delim {
                                                    i18n::tr_zh_fmt_str("{{trig}} + 空格", &[("trig", &format!("{}", trig))])
                                                } else {
                                                    trig.clone()
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let (b, _, a) =
                                                    expand_text_expander_preview(&rep_s);
                                                let expanded = format!("{b}{a}");
                                                let line = format!("{trig_s}  ->  {expanded}\n");
                                                let cur = sb_demo.read(cx).value().to_string();
                                                sb_demo.update(cx, |s, cx| {
                                                    s.set_value(format!("{cur}{line}"), window, cx)
                                                });
                                                cx.notify();
                                            }))
                                        },
                                    )),
                            )
                        })
                        .child(t3k_textarea(&sandbox_area))
                    }),
            )
            // ── 短语规则列表 ────────────────────────────────────────────────
            .child(section_heading(i18n::tr_zh_fmt_str("我的快捷短语 ({{count}})", &[("count", &format!("{}", filtered.len()))]), pal))
            .child(
                elevated_card(pal).overflow_hidden().child(if filtered.is_empty() {
                    div()
                        .p(px(20.0))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).text_start_dir()
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh_str("暂无匹配的快捷短语；点击「新建快捷短语」可自由创建，如输入 ;date 自动展开今日日期"))
                        .into_any_element()
                } else {
                    v_flex()
                        .children(filtered.into_iter().enumerate().map(|(idx, r)| {
                            let id = r
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let trig = r
                                .get("trigger")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let rep = r
                                .get("replacement")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let lbl = r
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let enabled = r
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let mode = normalize_te_mode(r.get("mode"));
                            let case_sens = r
                                .get("caseSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let fw_sens = r
                                .get("fullwidthSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let keep_delim = r
                                .get("keepDelimiter")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let hits = r.get("hitCount").and_then(Value::as_u64).unwrap_or(0);

                            let id_t = id.clone();
                            let id_e = id.clone();
                            let id_d = id;
                            let trig_e = trig.clone();
                            let trig_del = trig.clone();
                            let rep_e = rep.clone();
                            let lbl_e = lbl.clone();
                            let body_ed = body_for_list_edit.clone();
                            let rep_preview = rep.replace('\r', "").replace('\n', " ↵ ");

                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(16.0))
                                .py(px(11.0))
                                .when(idx > 0, |row| row.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .gap(px(3.5))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .max_w(px(190.0))
                                                        .h(px(24.0))
                                                        .px(px(7.5))
                                                        .rounded(px(6.0))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_subtle)
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "te-trig-{idx}"
                                                                )),
                                                                trig,
                                                                11.8,
                                                                FontWeight::SEMIBOLD,
                                                                pal.text_primary,
                                                            )
                                                            .font_family(cached_mono_font_family()),
                                                        ),
                                                )
                                                .when(!lbl.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .min_w_0()
                                                            .max_w(px(260.0))
                                                            .child(truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "te-lbl-{idx}"
                                                                )),
                                                                lbl,
                                                                12.8,
                                                                FontWeight::SEMIBOLD,
                                                                pal.text_primary,
                                                            )),
                                                    )
                                                })
                                                .child(inline_code_pill(
                                                    if mode == "delimiter" {
                                                        i18n::tr_zh_str("分隔符")
                                                    } else {
                                                        i18n::tr_zh_str("即时")
                                                    },
                                                    pal,
                                                ))
                                                .when(case_sens, |r| {
                                                    r.child(inline_code_pill("Aa", pal))
                                                })
                                                .when(fw_sens, |r| {
                                                    r.child(inline_code_pill(i18n::tr_zh_str("全半角"), pal))
                                                })
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt_str("命中 {{hits}} 次", &[("hits", &format!("{}", hits))])),
                                                ),
                                        )
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("te-rep-{idx}")),
                                                rep_preview,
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
                                            Switch::new(SharedString::from(format!("te-sw-{idx}")))
                                                .checked(enabled)
                                                .on_change(cx.listener(
                                                    move |this, next_en, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "textExpander.toggleRule",
                                                            json!({ "id": id_t, "enabled": *next_en }),
                                                            if *next_en {
                                                                i18n::tr_zh_str("已启用短语规则")
                                                            } else {
                                                                i18n::tr_zh_str("已暂停短语规则")
                                                            },
                                                            "text_expander",
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("te-ed-{idx}")),
                                                "pencil",
                                                i18n::tr_zh_str("编辑短语（完整保留所有属性）"),
                                                BTN_H_COMPACT,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.te_editing_id = Some(id_e.clone());
                                                this.te_form_open = true;
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    mode.to_string(),
                                                );
                                                this.ui_flags.insert(
                                                    "te_draft_keep_delim".into(),
                                                    keep_delim,
                                                );
                                                this.ui_flags
                                                    .insert("te_draft_case_sens".into(), case_sens);
                                                this.ui_flags
                                                    .insert("te_draft_fw_sens".into(), fw_sens);
                                                this.ui_flags
                                                    .insert("te_draft_enabled".into(), enabled);
                                                this.lazy_input(super::LazyInputSlot::TeTrigger).update(cx, |s, cx| {
                                                    s.set_value(trig_e.clone(), window, cx)
                                                });
                                                this.lazy_input(super::LazyInputSlot::TeLabel).update(cx, |s, cx| {
                                                    s.set_value(lbl_e.clone(), window, cx)
                                                });
                                                body_ed.update(cx, |s, cx| {
                                                    s.set_value(rep_e.clone(), window, cx)
                                                });
                                                this.scroll_main_to_top();
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            media_flat_trash_button(
                                                SharedString::from(format!("te-dl-{idx}")),
                                                i18n::tr_zh_str("删除短语"),
                                                pal,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认删除快捷短语规则？"),
                                                    i18n::tr_zh_fmt_str("即将永久删除触发缩写「{{trig_del}}」及其展开内容，此操作不可撤销。", &[("trig_del", &format!("{}", trig_del))]),
                                                    i18n::tr_zh_str("确认删除"),
                                                    true,
                                                    "textExpander.deleteRule",
                                                    json!({ "id": id_d }),
                                                    i18n::tr_zh_fmt_str("已删除快捷短语「{{trig_del}}」", &[("trig_del", &format!("{}", trig_del))]),
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
            )
            // ── 底部隐私守卫卡片：自定义排除应用（接入原生窗体拾取） + 11 个内置敏感进程联动态 ──
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(12.0))
                    // 区域 A：自定义排除应用（支持原生窗体拾取与屏幕准星抓窗）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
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
                                                lucide_svg("app-window", 14.5)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("自定义排除应用（{{count}} 个）", &[("count", &format!("{}", custom_excluded_procs.len()))])),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                std_button(
                                                    "te-excl-pick-win",
                                                    i18n::tr_zh_str("从运行窗口 / 预设添加"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .icon(t3k_btn_icon("app-window"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_window_picker_modal(
                                                        "te_excl",
                                                        i18n::tr_zh_str("选择快捷短语排除应用"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    "te-excl-screen-pick",
                                                    i18n::tr_zh_str("屏幕准星抓窗"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .icon(t3k_btn_icon("crosshair"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.start_native_screen_window_pick(
                                                        "te_excl", cx,
                                                    );
                                                })),
                                            ),
                                    ),
                            )
                            .child(if custom_excluded_procs.is_empty() {
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("暂未添加自定义排除应用；点击右侧按钮可从运行中窗口挑选或直接用屏幕准星点选目标窗口。"))
                                    .into_any_element()
                            } else {
                                let all_excl = custom_excluded_procs.clone();
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(custom_excluded_procs.into_iter().enumerate().map(
                                        |(pi, proc_name)| {
                                            let rem_name = proc_name.clone();
                                            let cur_list = all_excl.clone();
                                            let icon_el = app_icon_badge(
                                                get_cached_process_icon(&proc_name),
                                                "shield",
                                                16.0,
                                                pal.text_muted,
                                            );
                                            removable_entity_chip_with_icon(
                                                SharedString::from(format!("te-excl-rm-{pi}")),
                                                icon_el,
                                                proc_name,
                                                i18n::tr_zh("移出排除名单"),
                                                pal,
                                                cx.listener(move |this, _, _window, cx| {
                                                    let next: Vec<String> = cur_list
                                                        .iter()
                                                        .filter(|x| {
                                                            !x.eq_ignore_ascii_case(&rem_name)
                                                        })
                                                        .cloned()
                                                        .collect();
                                                    let dom = this
                                                        .domains
                                                        .entry("text_expander".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "excludedProcesses",
                                                        json!(next.clone()),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "textExpander.updateSettings",
                                                        json!({ "excludedProcesses": next }),
                                                        i18n::tr_zh_fmt_str(
                                                            "已将 {{rem_name}} 移出排除名单",
                                                            &[("rem_name", &format!("{}", rem_name))],
                                                        ),
                                                        "text_expander",
                                                        cx,
                                                    );
                                                }),
                                            )
                                        },
                                    ))
                                    .into_any_element()
                            }),
                    )
                    .child(flat_divider(pal))
                    // 区域 B：11 个内置受保护敏感进程（与上方 te-auto-excl 开关实时联动）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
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
                                            .flex_wrap()
                                            .child(lucide_svg("shield", 14.5).text_color(
                                                if auto_exclude_sensitive {
                                                    pal.success
                                                } else {
                                                    pal.warning
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("内置受保护敏感进程（{{count}} 个 · 密码管理器与安全终端）", &[("count", &format!("{}", sensitive_procs.len()))])),
                                            )
                                            .child(status_pill(
                                                if auto_exclude_sensitive {
                                                    pal.success
                                                } else {
                                                    pal.warning
                                                },
                                                if auto_exclude_sensitive {
                                                    i18n::tr_zh_str("自动避让生效中")
                                                } else {
                                                    i18n::tr_zh_str("自动避让已关闭")
                                                },
                                                pal,
                                            )),
                                    )
                                    .when(!auto_exclude_sensitive, |r| {
                                        r.child(
                                            std_button(
                                                "te-enable-auto-excl",
                                                i18n::tr_zh_str("开启自动避让"),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("shield-check"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("text_expander".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "autoExcludeSensitiveApps",
                                                    json!(true),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "textExpander.updateSettings",
                                                    json!({ "autoExcludeSensitiveApps": true }),
                                                    i18n::tr_zh_str("已开启密码管理器与安全终端自动避让"),
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                            .when(!auto_exclude_sensitive, |col| {
                                col.child(notice_banner(
                                    "circle-alert",
                                    pal.warning,
                                    i18n::tr_zh_str("自动避让敏感应用当前已关闭"),
                                    i18n::tr_zh_str("你已关闭上方「自动避让密码管理器与安全终端」开关，以下内置敏感进程保护暂不生效；建议保持开启以防止密码输入误触短语展开。"),
                                    pal,
                                ))
                            })
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .when(!auto_exclude_sensitive, |r| r.opacity(0.46))
                                    .children(sensitive_procs.into_iter().map(|proc_name| {
                                        h_dir()
                                            .px(px(7.5))
                                            .py(px(2.5))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(app_icon_badge(
                                                get_cached_process_icon(&proc_name),
                                                "shield",
                                                14.0,
                                                pal.text_muted,
                                            ))
                                            .child(
                                                div()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(&proc_name)),
                                            )
                                    })),
                            ),
                    ),
            )
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_supports_atomic_date_parts_custom_formats_and_clipboard_case() {
        assert_eq!(compute_quarter(1), 1);
        assert_eq!(compute_quarter(5), 2);
        assert_eq!(compute_quarter(9), 3);
        assert_eq!(compute_quarter(12), 4);
        assert_eq!(compute_iso_week(2026, 1, 1), 1);
        assert_eq!(compute_iso_week(2026, 12, 31), 53);
        assert_eq!(compute_iso_week(2023, 1, 1), 52);

        assert_eq!(
            format_date_by_pattern(2026, 5, 8, 9, 4, 7, "YYYY年MM月DD日 HH:mm:ss Q"),
            "2026年05月08日 09:04:07 2"
        );
        assert_eq!(
            format_date_by_pattern(2026, 5, 8, 9, 4, 7, "YY/M/D H:m:s"),
            "26/5/8 9:4:7"
        );

        let (before, has_cursor, after) = expand_text_expander_preview(
            "{{year}}-{{month}}-{{day}} {{quarter}} {{week}} {{date:YYYY/MM}} {{upper:clipboard}} {{lower:clipboard}}{{cursor}}!",
        );
        assert!(has_cursor);
        assert_eq!(after, "!");
        assert!(!before.contains("{{year}}"));
        assert!(!before.contains("{{date:YYYY/MM}}"));
        assert!(!before.contains("{{upper:clipboard}}"));
        assert!(!before.contains("{{lower:clipboard}}"));

        // 超长畸形格式串 (> 64 字符) 原样保留防 DoS
        let overlong = format!("{{{{date:{}}}}}", "Y".repeat(70));
        let (raw_out, raw_cur, _) = expand_text_expander_preview(&overlong);
        assert!(!raw_cur);
        assert_eq!(raw_out, overlong);
    }
}
