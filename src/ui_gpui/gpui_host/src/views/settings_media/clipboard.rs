// ─────────────────────────────────────────────────────────────────────────────
// settings_media/clipboard.rs — 历史剪贴板行为与隐私排除名单双页签工作台 (clipboard)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 历史剪贴板常见密码管理器一键补全预设（仅展示尚未加入名单的条目）
pub(super) const CLIPBOARD_PASSWORD_MANAGER_PRESETS: &[&str] = &[
    "KeePass.exe",
    "1Password.exe",
    "Bitwarden.exe",
    "Enpass.exe",
    "LastPass.exe",
];


/// 剪贴板排除进程名规范化（剥除首尾引号与路径前缀，保留可读品牌大小写，如 `KeePass.exe` / `1Password.exe`）
pub(super) fn normalize_clipboard_exe_token(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_string()
}

/// 判断两个剪贴板排除进程名是否等价（对齐 C++ `ClipboardManager::isExcludedProcessName`：忽略大小写及可选 `.exe` 后缀）
pub(super) fn clipboard_exe_same(a: &str, b: &str) -> bool {
    let na = a.trim().to_ascii_lowercase();
    let nb = b.trim().to_ascii_lowercase();
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let stem_a = na.strip_suffix(".exe").unwrap_or(&na);
    let stem_b = nb.strip_suffix(".exe").unwrap_or(&nb);
    stem_a == stem_b
}

/// 拆分并保序去重剪贴板排除进程输入串（支持逗号/分号/换行批量录入）
pub(super) fn parse_clipboard_excluded_input(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', ';', '，', '；', '\n', '\r']) {
        let tok = normalize_clipboard_exe_token(part);
        if !tok.is_empty() && !out.iter().any(|x: &String| clipboard_exe_same(x, &tok)) {
            out.push(tok);
        }
    }
    out
}

/// 兼容解析剪贴板 `excludedApps` 字段（同时支持后端默认逗号字符串与 JSON 字符串数组形态，保留品牌大小写）
pub(super) fn parse_clipboard_excluded_apps(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for tok in parse_clipboard_excluded_input(s) {
                        if !out.iter().any(|x: &String| clipboard_exe_same(x, &tok)) {
                            out.push(tok);
                        }
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            out = parse_clipboard_excluded_input(s);
        }
        _ => {}
    }
    out
}


/// 乐观同步剪贴板定位与尺寸关联字段（确保编辑 fixedX/fixedY、单双栏或弹窗宽度后同页状态即时一致）
pub(in crate::views::settings_view) fn sync_clipboard_optimistic_fields(
    dom: &mut Value,
    def: &'static SettingDef,
    normalized: &Value,
) {
    if def.domain != "clipboard" {
        return;
    }
    match def.id {
        "clip-fixed-x" | "clip-fixed-y" => {
            write_dotted_value(dom, "hasFixedAnchor", json!(true));
            write_dotted_value(dom, "fixedMonitorDevice", json!(""));
        }
        "clip-win-w" => {
            if let Some(w) = normalized.as_i64() {
                let show_preview = dom
                    .get("showPreviewPane")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let minimal = dom
                    .get("minimalMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !show_preview || minimal {
                    write_dotted_value(dom, "singlePaneWidthDip", json!(w.clamp(380, 1200)));
                } else {
                    write_dotted_value(dom, "splitPaneWidthDip", json!(w.clamp(560, 2400)));
                }
            }
        }
        "clip-preview-pane" | "clip-minimal" => {
            let locked = dom
                .get("lockWindowBounds")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !locked {
                let show_preview = dom
                    .get("showPreviewPane")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let minimal = dom
                    .get("minimalMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let next_w = if !show_preview || minimal {
                    dom.get("singlePaneWidthDip")
                        .and_then(Value::as_i64)
                        .unwrap_or(420)
                        .clamp(380, 1200)
                } else {
                    dom.get("splitPaneWidthDip")
                        .and_then(Value::as_i64)
                        .unwrap_or(760)
                        .clamp(560, 2400)
                };
                write_dotted_value(dom, "windowWidthDip", json!(next_w));
            }
        }
        _ => {}
    }
}

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 历史剪贴板工作台 (clipboard) — 双页签高定重构 (behavior / privacy)
    // ═══════════════════════════════════════════════════════════════════════════
    fn clipboard_stats_snapshot(&self) -> (u64, u64, u64, u64) {
        let total = self
            .clipboard_stats
            .get("totalCount")
            .or_else(|| self.clipboard_stats.get("total"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let pinned = self
            .clipboard_stats
            .get("pinnedCount")
            .or_else(|| self.clipboard_stats.get("pinned"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let images = self
            .clipboard_stats
            .get("imageCount")
            .or_else(|| self.clipboard_stats.get("images"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let db_bytes = self
            .clipboard_stats
            .get("diskBytes")
            .or_else(|| self.clipboard_stats.get("contentBytes"))
            .or_else(|| self.clipboard_stats.get("dbSizeBytes"))
            .or_else(|| self.clipboard_stats.get("storageBytes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        (total, pinned, images, db_bytes)
    }

    fn ensure_clipboard_excl_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Entity<InputState> {
        const KEY: &str = "clip-excl-add-input";
        let ph = i18n::t_or(
            "",
            "输入进程名（如 KeePass.exe，支持逗号批量添加）",
            "Enter process name (e.g. KeePass.exe, comma-separated)",
        );
        if let Some(existing) = self.text_inputs.get(KEY).cloned() {
            self.sync_cached_input_placeholder(KEY, &existing, ph, window, cx);
            return existing;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph.clone()));
        self.text_inputs.insert(KEY.to_string(), input.clone());
        self.text_input_placeholders.insert(KEY.to_string(), ph);
        input
    }

    fn persist_clipboard_excluded_apps(
        &mut self,
        next: Vec<String>,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        // C++ `clipboard.updateSettings` 严格按逗号分隔字符串持久化 `excludedApps`
        let csv = next.join(",");
        let dom = self
            .domains
            .entry("clipboard".to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "excludedApps", json!(csv.clone()));
        self.invoke_host_action_and_refresh(
            "clipboard.updateSettings",
            json!({ "excludedApps": csv }),
            toast,
            "clipboard",
            cx,
        );
    }

    fn merge_clipboard_excluded_raw(&mut self, raw: &str, cx: &mut Context<Self>) -> bool {
        let incoming = parse_clipboard_excluded_input(raw);
        if incoming.is_empty() {
            return false;
        }
        let mut cur = parse_clipboard_excluded_apps(
            self.domains
                .get("clipboard")
                .and_then(|d| d.get("excludedApps")),
        );
        let mut added = Vec::new();
        for tok in incoming {
            if !cur.iter().any(|x| clipboard_exe_same(x, &tok)) {
                cur.push(tok.clone());
                added.push(tok);
            }
        }
        if added.is_empty() {
            let existing_label = raw.trim();
            self.toast_text = Some((
                fmt_bilingual(
                    "{{apps}} 已在剪贴板排除名单中",
                    "{{apps}} already in clipboard exclusion list",
                    &[("apps", existing_label)],
                ),
                false,
            ));
            cx.notify();
            return true;
        }
        let joined = added.join(", ");
        self.persist_clipboard_excluded_apps(
            cur,
            fmt_bilingual(
                "已将 {{apps}} 加入剪贴板排除名单",
                "Added {{apps}} to clipboard exclusion list",
                &[("apps", &joined)],
            ),
            cx,
        );
        true
    }

    fn submit_clipboard_excluded_input(
        &mut self,
        input: &gpui_kit::Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = input.read(cx).value().to_string();
        if !self.merge_clipboard_excluded_raw(&raw, cx) {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "请输入要排除的进程名（如 KeePass.exe）",
                    "Enter a process name to exclude (e.g. KeePass.exe)",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(in crate::views::settings_view) fn render_clipboard_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 统一消费原生屏幕准星抓窗 / 运行窗口选择器回传结果 (`picked_app:clipboard_excl`)
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:clipboard_excl") {
            let _ = self.merge_clipboard_excluded_raw(&proc_raw, cx);
        }

        match self.active_sub_tab.as_str() {
            "privacy" => self
                .render_clipboard_privacy_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => self
                .render_clipboard_behavior_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
        }
    }

    /// Tab 1 (`behavior`): 极简单行顶部概览条（含可折叠粘贴队列用法微提示）+ 条件固定坐标锚点卡片
    fn render_clipboard_behavior_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (total, pinned, images, db_bytes) = self.clipboard_stats_snapshot();
        let queue_help_open = self
            .ui_flags
            .get("clip_queue_help_open")
            .copied()
            .unwrap_or(false);

        let clip_dom = self.domains.get("clipboard");
        let has_fixed_anchor = clip_dom
            .and_then(|v| v.get("hasFixedAnchor"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let fixed_mon_raw = clip_dom
            .and_then(|v| v.get("fixedMonitorDevice"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let fixed_mon = format_monitor_device_label(fixed_mon_raw);
        let fixed_x = clip_dom
            .and_then(|v| v.get("fixedX"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let fixed_y = clip_dom
            .and_then(|v| v.get("fixedY"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let win_w = clip_dom
            .and_then(|v| v.get("windowWidthDip"))
            .and_then(Value::as_i64)
            .unwrap_or(760);
        let win_h = clip_dom
            .and_then(|v| v.get("windowHeightDip"))
            .and_then(Value::as_i64)
            .unwrap_or(560);
        let pos_mode = clip_dom
            .and_then(|v| v.get("windowPositionMode"))
            .and_then(Value::as_str)
            .unwrap_or("follow_mouse");
        let is_fixed_pos_mode = pos_mode == "fixed";
        let remember_density_per_cat = clip_dom
            .and_then(|v| v.get("rememberDensityPerCategory"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let density_override_count = clip_dom
            .and_then(|v| v.get("listDensityByCategory"))
            .and_then(Value::as_object)
            .map(|m| m.len())
            .unwrap_or(0);

        let hk_dom = self.domains.get("hotkeys");
        let read_queue_hk = |hk_name: &str, clip_field: &str, fallback: &str| -> String {
            hk_dom
                .and_then(|h| h.get(hk_name))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    clip_dom
                        .and_then(|c| c.get(clip_field))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or(fallback)
                .to_string()
        };
        let hk_q_record = read_queue_hk(
            "Toggle Paste Queue Recording",
            "pasteQueueRecordHotkey",
            "Alt+Shift+Q",
        );
        let hk_q_next = read_queue_hk("Paste Queue Next", "pasteQueuePasteHotkey", "Alt+Q");
        let hk_q_autofill = read_queue_hk("Paste Queue Auto-Fill Tab", "pasteQueueAutoFillHotkey", "");

        let total_str = total.to_string();
        let pinned_str = pinned.to_string();
        let images_str = images.to_string();
        let max_items = clip_dom
            .and_then(|v| v.get("maxItems"))
            .and_then(Value::as_u64)
            .unwrap_or(5000);
        let total_cap_label = if max_items == 0 {
            format!("{total_str} / ∞")
        } else {
            format!("{total_str} / {max_items}")
        };
        let sep_dot = || {
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child("·")
        };
        let step_badge = |num: &'static str| {
            div()
                .size(px(18.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(hex_alpha(pal.accent_hex, if pal.dark { 0x33 } else { 0x1F }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .tabular_nums()
                .child(num)
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 极简单行顶部概览条（52px 紧凑卡片：左侧实时指标流 + 右侧 3 枚利落动作 + 默认折叠粘贴队列指引）
            .child(
                elevated_card(pal)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(52.0))
                            .px(px(14.0))
                            .py(px(10.0))
                            .flex()
                            .when(is_narrow, |d| d.flex_col().items_start_dir())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        lucide_svg("clipboard-list", 14.0)
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条历史",
                                                "{{n}} items",
                                                &[("n", &total_cap_label)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条置顶",
                                                "{{n}} pinned",
                                                &[("n", &pinned_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 张图片",
                                                "{{n}} images",
                                                &[("n", &images_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(format_bytes_human(db_bytes)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-open-now",
                                            i18n::t_or_str("", "立即呼出", "Open Now"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("clipboard-list"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.showWindow",
                                                json!({}),
                                                i18n::tr_zh_str("已呼出历史剪贴板窗口"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-open-dir",
                                            i18n::t_or_str("", "打开目录", "Open Folder"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.openDataDir",
                                                json!({}),
                                                i18n::tr_zh_str("已打开剪贴板数据库存储目录"),
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    ),
            )
            // 低频「粘贴队列（顺序接力粘贴）」使用 `collapsible_section_card` 默认折叠，保持首屏清爽直达呼出热键与日常行为
            .child({
                let queue_sub = fmt_bilingual(
                    "录制 {{rec}} · 顺序粘贴 {{next}}（批量摘录与顺序填表）",
                    "Record {{rec}} · Paste Next {{next}} (sequential copy & form fill)",
                    &[
                        ("rec", hk_q_record.as_str()),
                        ("next", hk_q_next.as_str()),
                    ],
                );
                let queue_body = queue_help_open.then(|| {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(12.0))
                        .bg(pal.surface_elevated)
                        .items_start_dir()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(step_badge("1"))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "开启连续录制：按",
                                            "Start queue recording: press",
                                        )),
                                )
                                .child(kbd_combo_compact(&hk_q_record, pal))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or("", "并依次", "then press")),
                                )
                                .child(kbd_combo_compact("Ctrl+C", pal))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "收集多项入队",
                                            "repeatedly to collect items",
                                        )),
                                ),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(step_badge("2"))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "顺序粘贴下一项：按",
                                            "Paste next item: press",
                                        )),
                                )
                                .child(kbd_combo_compact(&hk_q_next, pal))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "逐条粘贴（不影响正常 Ctrl+V）",
                                            "one by one (without affecting normal Ctrl+V)",
                                        )),
                                ),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(step_badge("3"))
                                .when(!hk_q_autofill.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or(
                                                "",
                                                "一键 Tab 自动填表：按",
                                                "Auto-fill with Tab: press",
                                            )),
                                    )
                                    .child(kbd_combo_compact(&hk_q_autofill, pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or(
                                                "",
                                                "或点击悬浮胶囊连续填表",
                                                "or click the floating capsule",
                                            )),
                                    )
                                })
                                .when(hk_q_autofill.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or(
                                                "",
                                                "一键 Tab 自动填表：点击悬浮胶囊或在下方绑定快捷键连续填表",
                                                "Auto-fill with Tab: click the floating capsule or bind a shortcut below",
                                            )),
                                    )
                                }),
                        )
                        .into_any_element()
                });
                collapsible_section_card(
                    "clip-queue-help-toggle",
                    "list",
                    i18n::t_or("", "粘贴队列（顺序接力粘贴）", "Paste Queue (Sequential Paste)"),
                    Some(SharedString::from(queue_sub)),
                    Some(i18n::t_or("", "用法指引", "Guide")),
                    queue_help_open,
                    pal,
                    cx.listener(move |this, _, _, cx| {
                        this.ui_flags
                            .insert("clip_queue_help_open".into(), !queue_help_open);
                        cx.notify();
                    }),
                    queue_body,
                )
            })
            // 当开启「按分类独立记忆列表密度」且存在分类覆写时，提供精炼的一键重置入口
            .when(remember_density_per_cat && density_override_count > 0, |col| {
                let cnt_str = density_override_count.to_string();
                col.child(
                    elevated_card(pal)
                        .px(px(14.0))
                        .py(px(10.0))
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
                                        .flex_wrap()
                                        .gap(px(7.0))
                                        .child(lucide_svg("list", 14.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(fmt_bilingual(
                                                    "当前已有 {{count}} 个剪贴板分类使用独立列表密度记忆",
                                                    "{{count}} clipboard categories currently use custom list density",
                                                    &[("count", &cnt_str)],
                                                )),
                                        ),
                                )
                                .child(
                                    std_button(
                                        "clip-rst-cat-density",
                                        i18n::t_or_str("", "重置各分类密度", "Reset Category Densities"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "clipboard.updateSettings",
                                            json!({ "resetListDensityByCategory": true }),
                                            i18n::t_or_str(
                                                "",
                                                "已重置所有分类的独立列表密度，恢复继承默认密度",
                                                "Reset all per-category list densities to default",
                                            ),
                                            "clipboard",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
            // 仅当「窗口弹出位置」选为 fixed 时展示固定坐标锚点卡片
            .when(is_fixed_pos_mode, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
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
                                        .flex_wrap()
                                        .child(
                                            lucide_svg("monitor", 14.0).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("固定窗口坐标锚点与一键捕获")),
                                        )
                                        .child(status_pill(
                                            if has_fixed_anchor {
                                                pal.success
                                            } else {
                                                pal.text_muted
                                            },
                                            if has_fixed_anchor {
                                                i18n::tr_zh_str("已记录固定锚点")
                                            } else {
                                                i18n::tr_zh_str("尚未捕获锚点")
                                            },
                                            pal,
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .items_center()
                                        .when(has_fixed_anchor, |r| {
                                            r.when(!fixed_mon.is_empty(), |rr| {
                                                rr.child(inline_code_pill(fixed_mon.clone(), pal))
                                            })
                                            .child(
                                                inline_code_pill(
                                                    i18n::tr_zh_fmt_str(
                                                        "坐标 ({{fixed_x}}, {{fixed_y}})",
                                                        &[
                                                            ("fixed_x", &format!("{}", fixed_x)),
                                                            ("fixed_y", &format!("{}", fixed_y)),
                                                        ],
                                                    ),
                                                    pal,
                                                )
                                                .tabular_nums(),
                                            )
                                            .child(
                                                inline_code_pill(
                                                    format!("{win_w}×{win_h} dp"),
                                                    pal,
                                                )
                                                .tabular_nums(),
                                            )
                                        }),
                                ),
                        )
                        .child(flat_divider(pal))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "clip-cap-pos",
                                        i18n::tr_zh_str("捕获当前位置"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("pin"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.call_rpc_media_cb(
                                            "clipboard.captureFixedPlacement",
                                            json!({}),
                                            5000,
                                            window,
                                            cx,
                                            |view, resp, _, cx| {
                                                if let Some(s) = resp.get("settings")
                                                    && let Some(obj) = s.as_object() {
                                                        let dom = view
                                                            .domains
                                                            .entry("clipboard".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        for (k, v) in obj {
                                                            write_dotted_value(dom, k, v.clone());
                                                        }
                                                    }
                                                let captured = resp
                                                    .get("captured")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                if captured {
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已将当前剪贴板窗口位置与尺寸记录为固定锚点"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("clipboard", cx);
                                                } else {
                                                    view.invoke_host_action(
                                                        "clipboard.showWindow",
                                                        json!({}),
                                                        i18n::tr_zh_str("已为您打开剪贴板窗口，请拖动到目标位置后再次点击捕获"),
                                                        cx,
                                                    );
                                                }
                                            },
                                        );
                                    })),
                                )
                                .child(
                                    std_button(
                                        "clip-rst-pos",
                                        i18n::tr_zh_str("重置弹出位置"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "clipboard.resetPlacement",
                                            json!({}),
                                            i18n::tr_zh_str("已重置剪贴板多屏位置锚点与默认尺寸"),
                                            "clipboard",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
    }

    /// Tab 2 (`privacy`): 顶部数据维护与隐私护栏紧凑条 + 世界级「排除监听应用」实体标签流卡片
    fn render_clipboard_privacy_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (total, pinned, _images, db_bytes) = self.clipboard_stats_snapshot();
        let clip_dom = self.domains.get("clipboard");
        let max_items = clip_dom
            .and_then(|d| d.get("maxItems"))
            .and_then(Value::as_u64)
            .unwrap_or(5000);
        let capture_images = clip_dom
            .and_then(|d| d.get("captureImages"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max_img_storage_mb = clip_dom
            .and_then(|d| d.get("maxImageStorageMb"))
            .and_then(Value::as_u64)
            .unwrap_or(1024);
        let image_disk_bytes = self
            .clipboard_stats
            .get("imageDiskBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total_cap_str = if max_items == 0 {
            format!("{total} / ∞")
        } else {
            format!("{total} / {max_items}")
        };
        let pinned_str = pinned.to_string();
        let unlimited_str = format!(
            "{} (∞)",
            i18n::t_or("clipboard.unlimitedLabel", "无限制", "Unlimited")
        );
        let capacity_presets: &[(u64, &str)] = &[
            (5_000, "5,000"),
            (50_000, "50,000"),
            (200_000, "200,000"),
            (1_000_000, "1,000,000"),
            (0, ""),
        ];
        let img_quota_presets: &[(u64, &str)] = &[
            (512, "512 MB"),
            (1024, "1 GB"),
            (4096, "4 GB"),
            (10240, "10 GB"),
            (0, ""),
        ];

        let excluded_apps = parse_clipboard_excluded_apps(
            self.domains
                .get("clipboard")
                .and_then(|d| d.get("excludedApps")),
        );
        let excl_count_str = excluded_apps.len().to_string();

        // 仅展示尚未加入名单的常见密码管理器，全部已加则自动隐藏不占空间
        let missing_presets: Vec<&'static str> = CLIPBOARD_PASSWORD_MANAGER_PRESETS
            .iter()
            .copied()
            .filter(|preset| !excluded_apps.iter().any(|cur| clipboard_exe_same(cur, preset)))
            .collect();

        let excl_input = self.ensure_clipboard_excl_input(window, cx);
        let excl_input_key = excl_input.clone();
        let excl_input_btn = excl_input.clone();

        let sep_dot = || {
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child("·")
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 卡片 1：顶部数据维护与清理紧凑条 + 底部克制单行隐私护栏微注
            .child(
                elevated_card(pal)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(52.0))
                            .px(px(14.0))
                            .py(px(10.0))
                            .flex()
                            .when(is_narrow, |d| d.flex_col().items_start_dir())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        lucide_svg("hard-drive", 14.0).text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条记录",
                                                "{{n}} records",
                                                &[("n", &total_cap_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条置顶",
                                                "{{n}} pinned",
                                                &[("n", &pinned_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(if image_disk_bytes > 0 && max_img_storage_mb > 0 {
                                                format!(
                                                    "{} (IMG {} / {} MB)",
                                                    format_bytes_human(db_bytes),
                                                    format_bytes_human(image_disk_bytes),
                                                    max_img_storage_mb
                                                )
                                            } else {
                                                format_bytes_human(db_bytes)
                                            }),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-priv-open-dir",
                                            i18n::tr_zh_str("打开数据目录"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.openDataDir",
                                                json!({}),
                                                i18n::tr_zh_str("已打开剪贴板数据库存储目录"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-clear-unpinned",
                                            i18n::tr_zh_str("清空非置顶"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(total <= pinned)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "clipboard.clearHistory",
                                                json!({ "keepPinned": true }),
                                                6000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::tr_zh_str("清空非置顶记录失败")
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    let removed = resp
                                                        .get("removed")
                                                        .and_then(Value::as_u64)
                                                        .unwrap_or(0);
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str(
                                                            "已清理 {{removed}} 条未置顶剪贴板历史记录",
                                                            &[("removed", &format!("{}", removed))],
                                                        ),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("clipboard", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-clear-all",
                                            i18n::t_or_str("", "清空全部", "Clear All"),
                                            BTN_H_COMPACT,
                                        )
                                        .danger()
                                        .flex_shrink_0()
                                        .disabled(total == 0)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("确认清空全部剪贴板历史（含置顶）？"),
                                                i18n::tr_zh_str("此操作将永久删除本地历史数据库中的全部文本、图片与已置顶收藏条目，且不可恢复。"),
                                                i18n::tr_zh_str("确认全部清空"),
                                                true,
                                                "clipboard.clearHistory",
                                                json!({ "keepPinned": false }),
                                                i18n::tr_zh_str("已清空全部剪贴板历史记录（含置顶条目）"),
                                                "clipboard",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .px(px(14.0))
                            .py(px(10.0))
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .child(i18n::t_or(
                                                "clipboard.capacityPresetLabel",
                                                "历史容量快选",
                                                "Capacity Presets",
                                            )),
                                    )
                                    .children(capacity_presets.iter().map(|&(preset_val, raw_lbl)| {
                                        let active = max_items == preset_val;
                                        let lbl = if preset_val == 0 {
                                            unlimited_str.clone()
                                        } else {
                                            raw_lbl.to_string()
                                        };
                                        let btn = std_button(
                                            SharedString::from(format!("clip-cap-preset-{preset_val}")),
                                            lbl,
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0();
                                        let btn = if active { btn.primary() } else { btn.outline() };
                                        btn.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(def) = tools3000_settings_model::find_setting_by_id("clip-max-items") {
                                                this.commit_setting(def, json!(preset_val), cx);
                                            }
                                        }))
                                    })),
                            )
                            .when(capture_images, |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .whitespace_nowrap()
                                                .child(i18n::t_or(
                                                    "clipboard.imageQuotaPresetLabel",
                                                    "图片配额快选",
                                                    "Image Quota Presets",
                                                )),
                                        )
                                        .children(img_quota_presets.iter().map(|&(quota_mb, raw_lbl)| {
                                            let active = max_img_storage_mb == quota_mb;
                                            let lbl = if quota_mb == 0 {
                                                unlimited_str.clone()
                                            } else {
                                                raw_lbl.to_string()
                                            };
                                            let btn = std_button(
                                                SharedString::from(format!("clip-img-quota-preset-{quota_mb}")),
                                                lbl,
                                                BTN_H_COMPACT,
                                            )
                                            .flex_shrink_0();
                                            let btn = if active { btn.primary() } else { btn.outline() };
                                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(def) = tools3000_settings_model::find_setting_by_id("clip-max-img-storage") {
                                                    this.commit_setting(def, json!(quota_mb), cx);
                                                }
                                            }))
                                        })),
                                )
                            }),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(14.0))
                            .py(px(8.0))
                            .bg(pal.surface_elevated)
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                lucide_svg("shield-check", 13.0)
                                    .flex_shrink_0()
                                    .text_color(pal.success),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "原生遵循 Windows 系统剪贴板隐私保护规范，自动避让受保护密码字段",
                                        "Follows native Windows clipboard privacy standards and automatically skips protected password fields",
                                    )),
                            ),
                    ),
            )
            // 卡片 2：世界级「排除监听应用」实体标签流卡片（彻底取代原始逗号长文本框）
            .child(
                elevated_card(pal)
                    .p(px(15.0))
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
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                lucide_svg("shield", 14.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .tabular_nums()
                                                    .child(fmt_bilingual(
                                                        "排除监听应用（{{count}}）",
                                                        "Excluded Apps ({{count}})",
                                                        &[("count", &excl_count_str)],
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "来自名单内进程的复制内容将不会记录到剪贴板历史，点击标签右侧 × 可立即移除",
                                                "Copies from listed processes will never be saved to clipboard history; click × to remove",
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-excl-screen-pick",
                                            i18n::tr_zh_str("屏幕准星抓窗"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("crosshair"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_native_screen_window_pick(
                                                "clipboard_excl",
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-excl-pick-win",
                                            i18n::t_or_str(
                                                "",
                                                "从运行窗口选择",
                                                "Pick Running Window",
                                            ),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("app-window"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_window_picker_modal(
                                                "clipboard_excl",
                                                i18n::t_or_str(
                                                    "",
                                                    "选择剪贴板排除监听应用",
                                                    "Select Excluded Apps for Clipboard",
                                                ),
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 实体标签流主体
                    .child(if excluded_apps.is_empty() {
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "当前未排除任何进程；可使用右上角抓窗、下方一键补全或手动输入进程名添加。",
                                "No excluded processes yet. Use the window picker above, quick-add presets below, or enter a process name.",
                            ))
                            .into_any_element()
                    } else {
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(excluded_apps.into_iter().enumerate().map(|(idx, proc_name)| {
                                let rem_name = proc_name.clone();
                                let rm_tip = i18n::tr_zh("移出排除名单");
                                let icon_el = app_icon_badge(
                                    get_cached_process_icon(&proc_name),
                                    "shield",
                                    16.0,
                                    pal.text_muted,
                                );
                                removable_entity_chip_custom_icon(
                                    icon_el,
                                    proc_name,
                                    true,
                                    220.0,
                                    pal,
                                    entity_chip_remove_btn(
                                        SharedString::from(format!("clip-excl-rm-{idx}")),
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next: Vec<String> = parse_clipboard_excluded_apps(
                                            this.domains
                                                .get("clipboard")
                                                .and_then(|d| d.get("excludedApps")),
                                        )
                                        .into_iter()
                                        .filter(|x| !clipboard_exe_same(x, &rem_name))
                                        .collect();
                                        this.persist_clipboard_excluded_apps(
                                            next,
                                            fmt_bilingual(
                                                "已将 {{app}} 移出剪贴板排除名单",
                                                "Removed {{app}} from clipboard exclusion list",
                                                &[("app", &rem_name)],
                                            ),
                                            cx,
                                        );
                                    })),
                                )
                            }))
                            .into_any_element()
                    })
                    .child(flat_divider(pal))
                    // 底部一体化紧凑添加栏 + 常见密码管理器一键补全微胶囊（仅显示未加入项）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .on_key_down(cx.listener(
                                                move |this,
                                                      ev: &gpui_kit::KeyDownEvent,
                                                      window,
                                                      cx| {
                                                    let key = ev.keystroke.key.as_str();
                                                    let m = ev.keystroke.modifiers;
                                                    if (key == "enter" || key == "return")
                                                        && !m.control
                                                        && !m.alt
                                                        && !m.shift
                                                        && !m.platform
                                                    {
                                                        this.submit_clipboard_excluded_input(
                                                            &excl_input_key,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ))
                                            .child(
                                                crate::ui_primitives::t3k_input(
                                                    &excl_input,
                                                    BTN_H_STANDARD,
                                                )
                                                .cleanable(true),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "clip-excl-add-btn",
                                            i18n::t_or_str("", "添加", "Add"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.submit_clipboard_excluded_input(
                                                &excl_input_btn,
                                                window,
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .when(!missing_presets.is_empty(), |box_el| {
                                box_el.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "常见密码管理器一键补全：",
                                                    "Quick-add password managers:",
                                                )),
                                        )
                                        .children(missing_presets.into_iter().enumerate().map(
                                            |(pi, preset_name)| {
                                                let add_tip = SharedString::from(fmt_bilingual(
                                                    "点击将 {{app}} 加入排除名单",
                                                    "Click to add {{app}} to exclusion list",
                                                    &[("app", preset_name)],
                                                ));
                                                h_dir()
                                                    .id(SharedString::from(format!(
                                                        "clip-excl-preset-{pi}"
                                                    )))
                                                    .h(px(24.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .cursor_pointer()
                                                    .text_color(pal.text_secondary)
                                                    .hover(move |s| {
                                                        s.bg(pal.wash)
                                                            .border_color(pal.border_subtle)
                                                            .text_color(pal.accent_text)
                                                    })
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(add_tip.clone()).build(w, cx)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let _ = this.merge_clipboard_excluded_raw(
                                                            preset_name,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lucide_svg("plus", 11.0))
                                                    .child(
                                                        div()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(ltr_isolate(preset_name)),
                                                    )
                                            },
                                        )),
                                )
                            }),
                    ),
            )
    }

}
