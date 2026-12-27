// ─────────────────────────────────────────────────────────────────────────────
// settings_control/search_integration.rs — 全局搜索外部接入工作台 (CLI / MCP / Everything IPC)
//
// 职责：
//   1. 渲染 AI 编程助手 MCP 接入工作台（标准 JSON / Claude Code / Terminal CLI 3 预设）与零信任护栏；
//   2. 渲染 CLI / MCP 允许访问根目录白名单与额外禁止访问路径卡片；
//   3. 渲染 Everything 1.4 IPC 3 态实时状态卡（冲突避让 / 活跃 + 查询计数 / 待机）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::dependent_group_banner;
use tools3000_settings_model::SettingsViewMode;

impl SettingsAppView {
    pub(super) fn render_search_integration_tab(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 允许根目录白名单与额外禁止路径：自动拆分后端分号串为现代化路径标签流 + 实时保存
        let allowed_roots_inp = self.get_or_create_input(
            "srch-ext-allowed-roots-add",
            &i18n::t_or_str(
                "",
                "输入或粘贴允许访问的根目录路径（如 D:\\Projects，支持分号批量）...",
                "Enter or paste allowed root directory (e.g. D:\\Projects)...",
            ),
            window,
            cx,
        );
        let excl_paths_inp = self.get_or_create_input(
            "srch-ext-exclude-paths-add",
            &i18n::t_or_str(
                "",
                "输入或粘贴额外禁止 CLI/MCP 访问的路径（如 C:\\Secrets，支持分号批量）...",
                "Enter or paste extra excluded path for CLI/MCP (e.g. C:\\Secrets)...",
            ),
            window,
            cx,
        );
        let search_dom = self.domains.get("search");
        let ext_api_enabled = search_dom
            .and_then(|v| v.get("externalApiEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ev_compat_enabled = search_dom
            .and_then(|v| v.get("everythingIpcCompat"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let backend_allowed = search_dom
            .and_then(|v| v.get("externalApiAllowedRoots"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_excl = search_dom
            .and_then(|v| v.get("externalApiExcludePaths"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let allowed_roots = parse_multi_windows_paths(&backend_allowed);
        let excl_paths = parse_multi_windows_paths(&backend_excl);
        let is_advanced = matches!(self.view_mode, SettingsViewMode::Advanced);

        let ipc_obj = self.control_pages.search_service_status.get("everythingIpc");
        let ipc_enabled = ipc_obj
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ipc_active = ipc_obj
            .and_then(|v| v.get("active"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ipc_conflict = ipc_obj
            .and_then(|v| v.get("conflictWithNativeEverything"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ipc_queries = ipc_obj
            .and_then(|v| v.get("handledQueries"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let cli_installed = self
            .control_pages.search_cli_info
            .get("installed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cli_version = self
            .control_pages.search_cli_info
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("");
        let exe_path = self
            .control_pages.search_cli_info
            .get("executablePath")
            .or_else(|| self.control_pages.search_cli_info.get("cliPath"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("tools3000-cli.exe")
            .to_string();

        // P0 致命 Bug 修复：MCP JSON 严格输出 {"mcpServers":{"tools3000-search":{"command":"<exe>","args":["mcp"]}}}
        let standard_mcp_json = serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "tools3000-search": {
                    "command": exe_path,
                    "args": ["mcp"]
                }
            }
        }))
        .unwrap_or_default();
        let claude_code_cmd = format!(
            "claude mcp add tools3000-search -- \"{exe_path}\" mcp"
        );
        let terminal_cmds: [(String, String); 3] = [
            (
                i18n::tr_zh_str("文件名与扩展名极速检索（JSON 输出）"),
                format!("\"{exe_path}\" search \"report\" --ext pdf,docx --limit 20 --json"),
            ),
            (
                i18n::tr_zh_str("穿透目录全文内容检索（含上下文片段）"),
                format!("\"{exe_path}\" content \"TODO\" --scope \"C:\\Projects\" --max-snippet-chars 200 --json"),
            ),
            (
                i18n::tr_zh_str("只读查询索引服务健康状态（绝不拉起服务）"),
                format!("\"{exe_path}\" status --no-start --json"),
            ),
        ];

        let active_preset = self
            .ui_strings
            .get("srch_integ_preset")
            .cloned()
            .unwrap_or_else(|| "mcp_json".to_string());
        let preset_tabs: [(&'static str, String); 3] = [
            ("mcp_json", "Cursor / Claude Desktop / Antigravity JSON".to_string()),
            ("claude_code", "Claude Code CLI".to_string()),
            ("terminal_cli", i18n::tr_zh_str("Terminal CLI (3 条命令)")),
        ];

        let allowed_add_inp_btn = allowed_roots_inp.clone();
        let excl_add_inp_btn = excl_paths_inp.clone();
        let allowed_for_add = allowed_roots.clone();
        let allowed_for_del = allowed_roots.clone();
        let excl_for_add = excl_paths.clone();
        let excl_for_del = excl_paths.clone();
        let mcp_copy = standard_mcp_json.clone();
        let cc_copy = claude_code_cmd.clone();

        v_flex()
            .gap(px(14.0))
            // 0. 顶部总开关控制卡（彻底反转因果倒置：先开总开关，下方 JSON 代码块、白名单与 IPC 状态按需展开）
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(12.0))
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "开启外部 CLI 与 MCP 本地管道",
                                                "Enable External CLI & MCP Pipe",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "允许命令行工具与 AI 编程助手只读检索本机文件索引",
                                                "Allow CLI tools and AI coding assistants read-only access to local file index",
                                            )),
                                    ),
                            )
                            .child(
                                Switch::new("srch-top-ext-api-sw")
                                    .checked(ext_api_enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "externalApiEnabled", json!(*checked));
                                        this.invoke_host_action_and_refresh(
                                            "search.saveSettings",
                                            json!({ "externalApiEnabled": *checked }),
                                            if *checked {
                                                i18n::t_or_str("", "已开启外部 CLI 与 MCP 本地管道", "Enabled external CLI & MCP local pipe")
                                            } else {
                                                i18n::t_or_str("", "已关闭外部 CLI 与 MCP 本地管道", "Disabled external CLI & MCP local pipe")
                                            },
                                            "search",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(12.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "兼容 Everything 1.4 IPC 查询桥",
                                                "Everything 1.4 IPC Compatibility Bridge",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "让 Total Commander、Listary 等工具透明接入 Tools3000 索引",
                                                "Let tools supporting Everything IPC query Tools3000 seamlessly",
                                            )),
                                    ),
                            )
                            .child(
                                Switch::new("srch-top-ev-compat-sw")
                                    .checked(ev_compat_enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "everythingIpcCompat", json!(*checked));
                                        this.invoke_host_action_and_refresh(
                                            "search.saveSettings",
                                            json!({ "everythingIpcCompat": *checked }),
                                            if *checked {
                                                i18n::t_or_str("", "已开启 Everything 1.4 IPC 兼容桥", "Enabled Everything 1.4 IPC bridge")
                                            } else {
                                                i18n::t_or_str("", "已关闭 Everything 1.4 IPC 兼容桥", "Disabled Everything 1.4 IPC bridge")
                                            },
                                            "search",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!ext_api_enabled && !ev_compat_enabled, |card| {
                        card.child(dependent_group_banner(
                            "srch-integ-closed-hint",
                            if is_advanced {
                                i18n::t_or(
                                    "",
                                    "开启上方任一开关后，将自动展开对应的接入配置与目录权限管理",
                                    "Enable either switch above to reveal setup snippets and directory access rules",
                                )
                            } else {
                                i18n::t_or(
                                    "",
                                    "开启上方任一开关后，将自动展开对应的接入配置与目录权限管理（日常使用无需开启）",
                                    "Enable either switch above to reveal setup snippets and directory access rules (optional for daily use)",
                                )
                            },
                            None,
                            true,
                            pal,
                            None,
                        ))
                    }),
            )
            // 1. CLI / MCP 接入工作台 + 3 预设 Tab + 零信任安全护栏（仅总开关开启时展开）
            .when(ext_api_enabled, |root| {
                root.child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("AI 编程助手 MCP 接入与 CLI 命令行工具")),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "srch-cli-exe-path",
                                            i18n::tr_zh_fmt_str("已探测可执行文件：{{exe_path}}", &[("exe_path", &format!("{}", exe_path))]),
                                            11.8,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(status_pill(
                                if cli_installed { pal.success } else { pal.text_muted },
                                if cli_installed {
                                    if cli_version.is_empty() {
                                        i18n::tr_zh_str("CLI 已就绪")
                                    } else {
                                        format!("CLI v{cli_version}")
                                    }
                                } else {
                                    i18n::tr_zh_str("未检测到 CLI")
                                },
                                pal,
                            )),
                    )
                    // 零信任安全护栏横幅
                    .child(notice_banner(
                        "shield",
                        pal.success,
                        i18n::tr_zh_str("零信任本地只读安全护栏已永久锁定"),
                        i18n::t_or_str(
                            "",
                            "外部 CLI / MCP 通道仅开放只读检索能力、严格按需启动绝不偷跑，且在底层永久硬拦截 .ssh / .aws / .env / 私钥与各类敏感凭据目录。",
                            "External CLI / MCP is strictly read-only and on-demand, permanently blocking .ssh, .aws, .env, private keys, and sensitive credential folders.",
                        ),
                        pal,
                    ))
                    // 3 预设切换分段器
                    .child(
                        segmented_track(pal)
                            .w_full()
                            .flex_wrap()
                            .children(preset_tabs.iter().map(|(pid, plbl)| {
                                let next_p = (*pid).to_string();
                                segmented_item(
                                    SharedString::from(format!("srch-ipre-{pid}")),
                                    plbl.clone(),
                                    active_preset == *pid,
                                    26.0,
                                    pal,
                                )
                                .flex_1()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings.insert("srch_integ_preset".into(), next_p.clone());
                                    cx.notify();
                                }))
                            })),
                    )
                    // 预设内容区（取消截断，全部采用多行完整可读等宽代码块）
                    .child(match active_preset.as_str() {
                        "claude_code" => v_flex()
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
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("在终端中运行以下命令，即可将 Tools3000 全盘搜索注册为 Claude Code 的原生 MCP Server：")),
                                    )
                                    .child(
                                        std_button("srch-cp-cc", i18n::tr_zh_str("一键复制"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.copyText",
                                                    json!({ "text": cc_copy }),
                                                    i18n::tr_zh_str("已复制 Claude Code MCP 注册命令"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(12.0))
                                    .py(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .whitespace_normal()
                                    .child(claude_code_cmd),
                            )
                            .into_any_element(),
                        "terminal_cli" => v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .children(terminal_cmds.into_iter().enumerate().map(|(ci, (desc, cmd))| {
                                let cp = cmd.clone();
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p(px(11.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(desc.clone()),
                                            )
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("srch-cp-tcli-{ci}")),
                                                    i18n::tr_zh_str("复制命令"),
                                                    BTN_H_COMPACT,
                                                )
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("copy"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.copyText",
                                                        json!({ "text": cp }),
                                                        i18n::tr_zh_fmt_str("已复制命令：{{desc}}", &[("desc", &format!("{}", desc))]),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .whitespace_normal()
                                            .child(cmd),
                                    )
                            }))
                            .into_any_element(),
                        _ => v_flex()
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
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("粘贴到 Cursor / Claude Desktop / Antigravity 的 MCP 配置文件中（标准 args: [\"mcp\"]）：")),
                                    )
                                    .child(
                                        std_button("srch-cp-mcp-json", i18n::tr_zh_str("复制完整 JSON"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.copyText",
                                                    json!({ "text": mcp_copy }),
                                                    i18n::tr_zh_str("已复制标准 MCP Server JSON 配置"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p(px(12.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(2.5))
                                    .children(standard_mcp_json.lines().map(|line| {
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .whitespace_normal()
                                            .child(line.to_string())
                                    })),
                            )
                            .into_any_element(),
                    }),
            )
            // 2. 外部 API 访问白名单与排除策略卡片（现代化路径标签流 + 一体化添加/浏览 + 自动分号串实时落盘）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("CLI / MCP 访问白名单与额外排除策略")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("细粒度收紧 AI 助手与命令行工具可检索的目录边界")),
                            ),
                    )
                    // 2.1 允许访问根目录白名单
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
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("允许访问根目录白名单")),
                                            )
                                            .child(micro_tag(
                                                if allowed_roots.is_empty() {
                                                    i18n::t_or_str(
                                                        "",
                                                        "留空表示不限范围",
                                                        "Empty = unrestricted",
                                                    )
                                                } else {
                                                    fmt_bilingual(
                                                        "{{count}} 个根目录",
                                                        "{{count}} roots",
                                                        &[("count", &allowed_roots.len().to_string())],
                                                    )
                                                },
                                                !allowed_roots.is_empty(),
                                                pal,
                                            )),
                                    ),
                            )
                            .when(!allowed_roots.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(allowed_roots.into_iter().enumerate().map(
                                            |(i, path)| {
                                                let path_rm = path.clone();
                                                let cur_list = allowed_for_del.clone();
                                                let rm_tip = SharedString::from(i18n::t_or_str(
                                                    "",
                                                    "移除此根目录",
                                                    "Remove root directory",
                                                ));
                                                let rm_btn = entity_chip_remove_btn(
                                                    SharedString::from(format!(
                                                        "srch-ext-allowed-del-{i}"
                                                    )),
                                                    pal,
                                                )
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(rm_tip.clone()).build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = cur_list.clone();
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&path_rm));
                                                    let joined = join_semicolon_paths(&next);
                                                    let dom = this
                                                        .domains
                                                        .entry("search".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "externalApiAllowedRoots",
                                                        json!(joined),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "externalApiAllowedRoots": joined }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已移除允许访问根目录",
                                                            "Removed allowed root directory",
                                                        ),
                                                        "search",
                                                        cx,
                                                    );
                                                }));
                                                removable_entity_chip(
                                                    "folder",
                                                    path,
                                                    true,
                                                    360.0,
                                                    pal,
                                                    rm_btn,
                                                )
                                            },
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t3k_input(&allowed_roots_inp, BTN_H_STANDARD).cleanable(true)),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                std_button(
                                                    "srch-ext-allowed-add-btn",
                                                    i18n::t_or("", "添加", "Add"),
                                                    BTN_H_STANDARD,
                                                )
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("plus"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let raw = allowed_add_inp_btn.read(cx).value().to_string();
                                                    let parsed = parse_multi_windows_paths(&raw);
                                                    if parsed.is_empty() {
                                                        this.toast_text = Some((
                                                            i18n::t_or_str(
                                                                "",
                                                                "请输入或浏览选择一个有效目录路径",
                                                                "Please enter or browse a valid directory path",
                                                            ),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let (next, added, dup, _) = merge_excluded_paths(
                                                        &allowed_for_add,
                                                        &parsed,
                                                        usize::MAX,
                                                    );
                                                    allowed_add_inp_btn
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    if added > 0 {
                                                        let joined = join_semicolon_paths(&next);
                                                        let dom = this
                                                            .domains
                                                            .entry("search".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(
                                                            dom,
                                                            "externalApiAllowedRoots",
                                                            json!(joined),
                                                        );
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "externalApiAllowedRoots": joined }),
                                                            fmt_bilingual(
                                                                "已添加 {{count}} 个允许访问根目录",
                                                                "Added {{count}} allowed root directory(s)",
                                                                &[("count", &added.to_string())],
                                                            ),
                                                            "search",
                                                            cx,
                                                        );
                                                    } else if dup > 0 {
                                                        this.toast_text = Some((
                                                            i18n::t_or_str(
                                                                "",
                                                                "所输入的目录均已在白名单中",
                                                                "All entered paths are already in the allowlist",
                                                            ),
                                                            false,
                                                        ));
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    "srch-ext-allowed-browse-btn",
                                                    i18n::tr_zh_str("浏览目录"),
                                                    BTN_H_STANDARD,
                                                )
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("folder-open"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str(
                                                                "请从主程序启动以浏览选择要排除索引的目录",
                                                            ),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "search.browseExcludeDirectory",
                                                        json!({}),
                                                        move |v| {
                                                            push_control_async(
                                                                "srch_browse_ext_allowed",
                                                                v,
                                                                &dirty,
                                                            );
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                            ),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 2.2 额外禁止访问路径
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
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("额外禁止访问路径")),
                                            )
                                            .child(micro_tag(
                                                if excl_paths.is_empty() {
                                                    i18n::t_or_str(
                                                        "",
                                                        "仅默认敏感凭据护栏",
                                                        "Default guardrails only",
                                                    )
                                                } else {
                                                    fmt_bilingual(
                                                        "{{count}} 条禁止路径",
                                                        "{{count}} excluded",
                                                        &[("count", &excl_paths.len().to_string())],
                                                    )
                                                },
                                                !excl_paths.is_empty(),
                                                pal,
                                            )),
                                    ),
                            )
                            .when(!excl_paths.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(excl_paths.into_iter().enumerate().map(
                                            |(i, path)| {
                                                let path_rm = path.clone();
                                                let cur_list = excl_for_del.clone();
                                                let rm_tip = SharedString::from(i18n::t_or_str(
                                                    "",
                                                    "移除此禁止路径",
                                                    "Remove excluded path",
                                                ));
                                                let rm_btn = entity_chip_remove_btn(
                                                    SharedString::from(format!(
                                                        "srch-ext-excl-del-{i}"
                                                    )),
                                                    pal,
                                                )
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(rm_tip.clone()).build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = cur_list.clone();
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&path_rm));
                                                    let joined = join_semicolon_paths(&next);
                                                    let dom = this
                                                        .domains
                                                        .entry("search".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "externalApiExcludePaths",
                                                        json!(joined),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "externalApiExcludePaths": joined }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已移除额外禁止访问路径",
                                                            "Removed extra excluded path",
                                                        ),
                                                        "search",
                                                        cx,
                                                    );
                                                }));
                                                removable_entity_chip(
                                                    "folder",
                                                    path,
                                                    true,
                                                    360.0,
                                                    pal,
                                                    rm_btn,
                                                )
                                            },
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t3k_input(&excl_paths_inp, BTN_H_STANDARD).cleanable(true)),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                std_button(
                                                    "srch-ext-excl-add-btn",
                                                    i18n::t_or("", "添加", "Add"),
                                                    BTN_H_STANDARD,
                                                )
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("plus"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let raw = excl_add_inp_btn.read(cx).value().to_string();
                                                    let parsed = parse_multi_windows_paths(&raw);
                                                    if parsed.is_empty() {
                                                        this.toast_text = Some((
                                                            i18n::t_or_str(
                                                                "",
                                                                "请输入或浏览选择一个有效目录路径",
                                                                "Please enter or browse a valid directory path",
                                                            ),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let (next, added, dup, _) = merge_excluded_paths(
                                                        &excl_for_add,
                                                        &parsed,
                                                        usize::MAX,
                                                    );
                                                    excl_add_inp_btn
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    if added > 0 {
                                                        let joined = join_semicolon_paths(&next);
                                                        let dom = this
                                                            .domains
                                                            .entry("search".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(
                                                            dom,
                                                            "externalApiExcludePaths",
                                                            json!(joined),
                                                        );
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "externalApiExcludePaths": joined }),
                                                            fmt_bilingual(
                                                                "已添加 {{count}} 条额外禁止访问路径",
                                                                "Added {{count}} extra excluded path(s)",
                                                                &[("count", &added.to_string())],
                                                            ),
                                                            "search",
                                                            cx,
                                                        );
                                                    } else if dup > 0 {
                                                        this.toast_text = Some((
                                                            i18n::t_or_str(
                                                                "",
                                                                "所输入的路径均已在禁止列表中",
                                                                "All entered paths are already excluded",
                                                            ),
                                                            false,
                                                        ));
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    "srch-ext-excl-browse-btn",
                                                    i18n::tr_zh_str("浏览目录"),
                                                    BTN_H_STANDARD,
                                                )
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("folder-open"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str(
                                                                "请从主程序启动以浏览选择要排除索引的目录",
                                                            ),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "search.browseExcludeDirectory",
                                                        json!({}),
                                                        move |v| {
                                                            push_control_async(
                                                                "srch_browse_ext_excl",
                                                                v,
                                                                &dirty,
                                                            );
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                            ),
                                    ),
                            ),
                    ),
            )
            })
            // 3. Everything 1.4 IPC 3 态实时状态卡（仅兼容桥开关开启或底层已活跃时展开）
            .when(ev_compat_enabled || ipc_enabled || ipc_active, |root| {
                root.child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("Everything 1.4 IPC 兼容桥状态")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("让 Total Commander、Listary 等支持 Everything IPC 的工具透明接入 Tools3000 索引")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(if ipc_conflict {
                                        status_pill(pal.warning, i18n::tr_zh_str("冲突自动避让"), pal)
                                    } else if ipc_active {
                                        pulsing_status_pill("srch-ev-ipc-dot", pal.success, i18n::tr_zh_str("IPC 桥接活跃"), pal)
                                    } else if ipc_enabled || ev_compat_enabled {
                                        status_pill(pal.accent, i18n::tr_zh_str("已开启 · 等待唤醒"), pal)
                                    } else {
                                        status_pill(pal.text_muted, i18n::tr_zh_str("IPC 桥未开启"), pal)
                                    })
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str("已处理查询 {{ipc_queries}} 次", &[("ipc_queries", &format!("{}", ipc_queries))]),
                                        ipc_queries > 0,
                                        pal,
                                    )),
                            ),
                    )
                    .when(ipc_conflict, |c| {
                        c.child(notice_banner(
                            "circle-alert",
                            pal.warning,
                            i18n::tr_zh_str("检测到本机正在运行原生 Everything 进程，已自动静默避让"),
                            i18n::tr_zh_str("为防止 WM_COPYDATA 窗口类冲突，Tools3000 已主动让出 Everything IPC 槽位；关闭原生 Everything 后将自动接管。"),
                            pal,
                        ))
                    }),
                )
            })
            .into_any_element()
    }
}
