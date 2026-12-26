// ─────────────────────────────────────────────────────────────────────────────
// settings_system/file_manager.rs — 常规设置：默认文件管理器协同卡片
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 离线兜底的常见文件管理器目录（联机时全量以 C++ detected 响应为准）
const FALLBACK_FILE_MANAGERS: &[(&str, &str)] = &[
    ("explorer", "Windows 资源管理器"),
    ("totalcmd", "Total Commander"),
    ("dopus", "Directory Opus"),
    ("onecommander", "OneCommander"),
    ("files", "Files App"),
    ("qdir", "Q-Dir"),
    ("xyplorer", "XYplorer"),
    ("freecommander", "FreeCommander XE"),
];

impl SettingsAppView {
    pub(super) fn render_file_manager_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fm_mode = self
            .file_manager_config
            .get("mode")
            .or_else(|| self.file_manager_config.pointer("/config/mode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let fm_preset_id = self
            .file_manager_config
            .get("presetId")
            .or_else(|| self.file_manager_config.pointer("/config/presetId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_name = self
            .file_manager_config
            .pointer("/effective/displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_source = self
            .file_manager_config
            .pointer("/effective/source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_fallback_reason = self
            .file_manager_config
            .pointer("/effective/fallbackReason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let fm_custom_exe_backend = self
            .file_manager_config
            .get("customExePath")
            .or_else(|| self.file_manager_config.pointer("/config/customExePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_custom_folder_args_backend = self
            .file_manager_config
            .get("customOpenFolderArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customOpenFolderArgs"))
            .and_then(Value::as_str)
            .unwrap_or("\"{path}\"")
            .to_string();
        let fm_custom_select_args_backend = self
            .file_manager_config
            .get("customSelectFileArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customSelectFileArgs"))
            .and_then(Value::as_str)
            .unwrap_or("/select,\"{path}\"")
            .to_string();

        // 惰性初始化 3 个自定义命令草稿输入框，仅首次或后端值发生变化时同步
        let exe_inp = self.get_or_create_input(
            "fm-custom-exe",
            &i18n::tr_zh_str("例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE"),
            window,
            cx,
        );
        let folder_args_inp = self.get_or_create_input(
            "fm-custom-folder-args",
            &i18n::tr_zh_str("打开目录参数，例如 \"{path}\""),
            window,
            cx,
        );
        let select_args_inp = self.get_or_create_input(
            "fm-custom-select-args",
            &i18n::tr_zh_str("选中文件参数，例如 /select,\"{path}\""),
            window,
            cx,
        );
        let backend_sig = format!(
            "{fm_custom_exe_backend}|{fm_custom_folder_args_backend}|{fm_custom_select_args_backend}"
        );
        if self.ui_strings.get("fm_custom_synced_sig").map(String::as_str) != Some(backend_sig.as_str()) {
            self.ui_strings.insert("fm_custom_synced_sig".into(), backend_sig);
            let e_v = fm_custom_exe_backend.clone();
            let f_v = fm_custom_folder_args_backend.clone();
            let s_v = fm_custom_select_args_backend.clone();
            exe_inp.update(cx, |st, cx| st.set_value(e_v, window, cx));
            folder_args_inp.update(cx, |st, cx| st.set_value(f_v, window, cx));
            select_args_inp.update(cx, |st, cx| st.set_value(s_v, window, cx));
        }

        // 3 态浏览分段器（默认跟随后端 mode，仅切视图不立即写后端）
        let default_tab = if fm_mode.eq_ignore_ascii_case("custom") {
            "custom"
        } else if fm_mode.eq_ignore_ascii_case("preset") {
            "preset"
        } else {
            "auto"
        };
        let browse_tab = self
            .ui_strings
            .get("fm_browse_tab")
            .cloned()
            .unwrap_or_else(|| default_tab.to_string());

        let fm_detected: Vec<Value> = self
            .file_manager_config
            .get("detected")
            .or_else(|| self.file_manager_config.get("detectedManagers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 构造动态管理器清单：联机时 100% 展示后端 detected 全量条目（含 11+ 款），离线时优雅兜底
        struct FmEntry {
            id: String,
            name: String,
            installed: bool,
            exe_path: String,
        }
        let entries: Vec<FmEntry> = if !fm_detected.is_empty() {
            fm_detected
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?.trim().to_string();
                    if id.is_empty() {
                        return None;
                    }
                    let name = item
                        .get("displayName")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    let installed = item
                        .get("installed")
                        .or_else(|| item.get("detected"))
                        .or_else(|| item.get("available"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let exe_path = item
                        .get("exePath")
                        .or_else(|| item.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(FmEntry {
                        id,
                        name,
                        installed,
                        exe_path,
                    })
                })
                .collect()
        } else {
            FALLBACK_FILE_MANAGERS
                .iter()
                .map(|(id, name)| FmEntry {
                    id: (*id).to_string(),
                    name: i18n::tr_zh_str(name),
                    installed: *id == "explorer",
                    exe_path: String::new(),
                })
                .collect()
        };
        let installed_count = entries.iter().filter(|e| e.installed).count();

        let effective_summary = if !fm_effective_name.is_empty() {
            let src_zh = match fm_effective_source.as_str() {
                "custom" => i18n::tr_zh_str("自定义命令"),
                "preset" => i18n::tr_zh_str("指定预设"),
                "auto" | "system" | "default" => i18n::tr_zh_str("自动探测"),
                "fallback" => i18n::tr_zh_str("安全回退"),
                _ => String::new(),
            };
            if src_zh.is_empty() {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}", &[("fm_effective_name", &format!("{}", fm_effective_name))])
            } else {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}（{{src_zh}}）", &[("fm_effective_name", &format!("{}", fm_effective_name)), ("src_zh", &format!("{}", src_zh))])
            }
        } else if fm_mode.eq_ignore_ascii_case("custom") && !fm_custom_exe_backend.is_empty() {
            i18n::tr_zh_fmt_str("当前自定义程序：{{fm_custom_exe_backend}}", &[("fm_custom_exe_backend", &format!("{}", fm_custom_exe_backend))])
        } else {
            i18n::tr_zh_str("当前模式：自动跟随系统默认文件管理器")
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("默认文件管理器协同")),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        i18n::tr_zh_fmt_str("已探测 {{installed_count}}/{{count}} 款", &[("installed_count", &format!("{}", installed_count)), ("count", &format!("{}", entries.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("用于搜索定位文件、截图历史打开目录与全局路径跳转")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("fm-refresh-detect", i18n::tr_zh_str("重新探测"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_file_manager",
                                            "general.getFileManagerConfig",
                                            json!({ "forceRefresh": true }),
                                            cx,
                                        );
                                        this.toast_text = Some((i18n::tr_zh_str("正在重新扫描本机已安装的文件管理器..."), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("fm-test-open", i18n::tr_zh_str("测试打开"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "general.testFileManager",
                                            json!({}),
                                            i18n::tr_zh_str("已使用当前生效的文件管理器打开测试目录"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 生效状态条 + 回退警告条
            .child(
                h_dir()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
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
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("folder-open", 14.0).text_color(pal.accent_text))
                            .child(
                                truncated_text_with_tooltip(
                                    "fm-effective-summary",
                                    effective_summary,
                                    12.4,
                                    FontWeight::MEDIUM,
                                    pal.text_primary,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(status_pill(
                        pal.text_muted,
                        match fm_mode.as_str() {
                            "custom" => i18n::tr_zh_str("模式：自定义命令"),
                            "preset" => i18n::tr_zh_str("模式：指定管理器"),
                            _ => i18n::tr_zh_str("模式：跟随系统"),
                        },
                        pal,
                    )),
            )
            .when(!fm_fallback_reason.is_empty(), |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x22 } else { 0x18 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, 0x70))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt_str("已触发安全回退：{{fm_fallback_reason}}", &[("fm_fallback_reason", &format!("{}", fm_fallback_reason))])),
                        ),
                )
            })
            // 3 态浏览分段器
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item("fm-tab-auto", i18n::tr_zh_str("跟随系统自动探测"), browse_tab == "auto", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "auto".into());
                                this.invoke_host_action_and_refresh(
                                    "general.updateFileManagerConfig",
                                    json!({ "mode": "auto" }),
                                    i18n::tr_zh_str("已切换为跟随系统自动探测文件管理器"),
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        segmented_item(
                            "fm-tab-preset",
                            i18n::tr_zh_fmt_str("已安装管理器 ({{count}})", &[("count", &format!("{}", entries.len()))]),
                            browse_tab == "preset",
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.insert("fm_browse_tab".into(), "preset".into());
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item("fm-tab-custom", i18n::tr_zh_str("自定义启动命令"), browse_tab == "custom", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                                cx.notify();
                            })),
                    ),
            )
            // 模式面板主体
            .child(match browse_tab.as_str() {
                "auto" => h_dir()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .gap(px(8.0))
                    .items_center()
                    .child(lucide_svg("sparkles", 14.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str("自动识别系统默认第三方文件管理器（如 Directory Opus、Files、OneCommander 等），未设置时回落至 Windows 资源管理器。")),
                    )
                    .into_any_element(),
                "custom" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("自定义可执行程序路径")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(t3k_input(&exe_inp, BTN_H_STANDARD).cleanable(true)))
                                    .child(
                                        std_button("fm-browse-custom-exe", i18n::tr_zh_str("浏览 EXE..."), BTN_H_STANDARD)
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text =
                                                        Some((i18n::tr_zh_str("独立预览模式无法打开本地文件选择器"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                this.fetch_rpc_into(
                                                    "__fm_browse_draft",
                                                    "general.browseFileManagerExe",
                                                    json!({}),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("打开目录启动参数")),
                                    )
                                    .child(t3k_input(&folder_args_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("定位选中文件启动参数")),
                                    )
                                    .child(t3k_input(&select_args_inp, BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("支持参数占位符：")),
                                    )
                                    .child(code_badge("{path}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("完整路径")))
                                    .child(code_badge("{dir}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("父目录")))
                                    .child(code_badge("{name}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("文件名"))),
                            )
                            .child(
                                std_button("fm-save-custom", i18n::tr_zh_str("保存并启用自定义程序"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let exe = exe_inp.read(cx).value().trim().to_string();
                                        if exe.is_empty() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("请先填写或浏览选择自定义文件管理器可执行文件 (.exe)"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let open_args = folder_args_inp.read(cx).value().trim().to_string();
                                        let sel_args = select_args_inp.read(cx).value().trim().to_string();
                                        this.invoke_host_action_and_refresh(
                                            "general.updateFileManagerConfig",
                                            json!({
                                                "mode": "custom",
                                                "customExePath": exe,
                                                "customOpenFolderArgs": open_args,
                                                "customSelectFileArgs": sel_args,
                                            }),
                                            i18n::tr_zh_str("已保存并启用自定义文件管理器"),
                                            "general",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element(),
                _ => h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(entries.into_iter().map(|entry| {
                        let active = fm_mode.eq_ignore_ascii_case("preset")
                            && fm_preset_id.eq_ignore_ascii_case(&entry.id);
                        let pid = entry.id.clone();
                        let display_name = entry.name.clone();
                        let label = if entry.installed {
                            i18n::tr_zh_fmt_str("{{name}} · 已安装", &[("name", &format!("{}", entry.name))])
                        } else {
                            entry.name.clone()
                        };
                        let tip_path = if entry.exe_path.is_empty() {
                            if entry.installed {
                                i18n::tr_zh_fmt_str("{{name}}（系统已探测可用）", &[("name", &format!("{}", entry.name))])
                            } else {
                                i18n::tr_zh_fmt_str("{{name}}（当前未探测到安装路径，选中后将按需探测或回退资源管理器）", &[("name", &format!("{}", entry.name))])
                            }
                        } else {
                            i18n::tr_zh_fmt_str("{{name}} · 路径：{{path}}", &[("name", &format!("{}", entry.name)), ("path", &format!("{}", entry.exe_path))])
                        };
                        selectable_chip(
                            SharedString::from(format!("fm-preset-{}", entry.id)),
                            label,
                            active,
                            pal,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_path.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.invoke_host_action_and_refresh(
                                "general.updateFileManagerConfig",
                                json!({ "mode": "preset", "presetId": pid }),
                                i18n::tr_zh_fmt_str("已切换默认文件管理器为：{{display_name}}", &[("display_name", &format!("{}", display_name))]),
                                "general",
                                cx,
                            );
                        }))
                    }))
                    .into_any_element(),
            })
    }
}
