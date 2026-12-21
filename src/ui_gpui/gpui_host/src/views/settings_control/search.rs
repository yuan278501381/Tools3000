// ─────────────────────────────────────────────────────────────────────────────
// settings_control/search.rs — 全局快速搜索设置工作台（索引诊断 / 驱动器 / 排除 / MCP / 语法手册）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const MAX_CUSTOM_EXCLUDED_PATHS: usize = 48;

fn normalize_exclude_vol_key(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    let b = s.as_bytes();
    if b.is_empty() { return None; }
    if b[0].is_ascii_alphabetic() && (b.len() == 1 || (b.len() == 2 && matches!(b[1], b':' | b'\\' | b'/')) || (b.len() == 3 && b[1] == b':' && matches!(b[2], b'\\' | b'/'))) {
        return Some((b[0] as char).to_ascii_uppercase().to_string());
    }
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        if s[4..].as_bytes().get(..7).is_some_and(|h| h.eq_ignore_ascii_case(b"Volume{")) { return None; }
        s = &s[4..];
    }
    let sb = s.as_bytes();
    if sb.len() < 2 || !sb[0].is_ascii_alphabetic() || sb[1] != b':' || (sb.len() > 2 && !matches!(sb[2], b'\\' | b'/')) { return None; }
    let mut norm = format!("{}:", (sb[0] as char).to_ascii_uppercase());
    let mut prev = false;
    for ch in s[2..].chars() {
        let c = if ch == '/' { '\\' } else { ch };
        if c == '\\' { if !prev { norm.push('\\'); prev = true; } } else { norm.push(c); prev = false; }
    }
    while norm.len() > 3 && norm.ends_with('\\') { norm.pop(); }
    Some(if norm.len() <= 3 { (sb[0] as char).to_ascii_uppercase().to_string() } else { norm.to_lowercase() })
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 全局快速搜索工作台 (search)
    //    Tab `service`: 5态架构诊断 + 双维度内存 + 安装MFT服务 + 可勾选驱动器 + 48条排除目录 + 4类全文扩展名管理
    //    Tab `integration`: 修复标准 MCP JSON + 3预设Tab + 允许根目录/排除路径策略 + Everything IPC 3态
    //    Tab `syntax`: 3大表全量语法与正则速查手册（含一键复制）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_search_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        match self.active_sub_tab.as_str() {
            "general" | "" => {
                let st = &self.search_service_status;
                let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
                elevated_card(pal)
                    .px(px(14.0))
                    .py(px(10.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .min_h(px(28.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(if running {
                                        calm_dot_badge(i18n::tr_zh_str("索引服务在线"), pal.success, pal)
                                    } else {
                                        calm_dot_badge(
                                            i18n::t_or_str(
                                                "",
                                                "按需待机 · 0 MB 零驻留",
                                                "On-Demand · 0 MB Standby",
                                            ),
                                            pal.text_muted,
                                            pal,
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .text_start_dir()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "7 类结果拖拽排序与网页搜索引擎请在搜索窗右上角设置中实时同步微调",
                                                "Adjust 7-category ordering & web search engines live in the Search window settings",
                                            )),
                                    ),
                            )
                            .child(
                                std_button(
                                    "srch-gen-open-now",
                                    i18n::t_or("", "立即呼出搜索", "Open Search"),
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .primary()
                                .icon(t3k_btn_icon("search"))
                                .on_click(|_, _, _| {
                                    push_host_command(HostUiCommand::ShowSearch {
                                        initial_query: None,
                                        folder_scope: None,
                                        is_toggle: false,
                                    });
                                }),
                            ),
                    )
                    .into_any_element()
            }
            "service" => {
                let srch_custom_ext_inp = self.get_or_create_input(
                    "srch-custom-ext-input",
                    &i18n::tr_zh_str("添加自定义全文检索扩展名（如 .vue; .svelte; .prisma，支持分号/逗号批量）"),
                    window,
                    cx,
                );

                let st = &self.search_service_status;
                let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
                let ws_bytes = st.get("workingSetBytes").and_then(Value::as_u64).unwrap_or(0);
                let priv_bytes = st.get("privateBytes").and_then(Value::as_u64).unwrap_or(0);
                let mft_drives = st.get("mftDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let fallback_drives = st.get("fallbackDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let scm_installed = st
                    .get("scmServiceInstalled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let index_backend = st
                    .get("indexBackend")
                    .and_then(Value::as_str)
                    .unwrap_or("standby");
                let raw_run_mode = st
                    .get("serviceRunMode")
                    .and_then(Value::as_str)
                    .unwrap_or("standby");
                let run_mode_zh = match raw_run_mode {
                    "scm_system" => i18n::tr_zh_str("Windows 系统服务 (SCM)"),
                    "portable_process" => i18n::tr_zh_str("便携独立子进程"),
                    _ if scm_installed => i18n::tr_zh_str("Windows 系统服务 (待机)"),
                    _ => i18n::tr_zh_str("便携按需待机"),
                };

                // 5 态架构诊断描述（彻底消灭 scm_system / portable_process 裸英文枚举）
                let (diag_title, diag_desc, diag_tone, highlight_install_mft) = if running {
                    match index_backend {
                        "directory_walk" => (
                            i18n::tr_zh_str("目录扫描降级模式（建议安装系统 MFT 服务）"),
                            i18n::tr_zh_str("当前以标准用户目录遍历扫描文件，速度和增量追踪弱于底层 NTFS MFT。点击「安装系统 MFT 服务」完成一次性 UAC 授权即可升级为毫秒级 USN 实时监听。"),
                            pal.warning,
                            true,
                        ),
                        "mixed" => (
                            i18n::tr_zh_fmt_str("混合索引引擎（{{mft_drives}} 卷 MFT/USN · {{fallback_drives}} 卷目录扫描）", &[("mft_drives", &format!("{}", mft_drives)), ("fallback_drives", &format!("{}", fallback_drives))]),
                            i18n::tr_zh_fmt_str("NTFS 卷走高速 MFT + USN 实时追踪，其余非 NTFS/外接分区自动走目录扫描兜底 · 运行架构：{{run_mode_zh}}。", &[("run_mode_zh", &format!("{}", run_mode_zh))]),
                            pal.accent,
                            false,
                        ),
                        _ => (
                            i18n::tr_zh_fmt_str("NTFS MFT + USN 极速实时引擎在线（{{mft_drives}} 卷）", &[("mft_drives", &format!("{}", mft_drives))]),
                            i18n::tr_zh_fmt_str("零延迟监听文件系统变更，严格按需唤醒 · 运行架构：{{run_mode_zh}}。", &[("run_mode_zh", &format!("{}", run_mode_zh))]),
                            pal.success,
                            !scm_installed,
                        ),
                    }
                } else if scm_installed {
                    (
                        i18n::tr_zh_str("Windows 系统 MFT 服务已就绪 · 按需待机"),
                        i18n::t_or_str(
                            "",
                            "严格遵循 DEMAND_START 生命周期，未呼出搜索前保持 0 MB 物理内存零驻留；首次呼出毫秒唤醒。",
                            "Strictly obeys DEMAND_START: keeps 0 MB resident memory before search is opened, and wakes in milliseconds on first use.",
                        ),
                        pal.success,
                        false,
                    )
                } else {
                    (
                        i18n::tr_zh_str("便携按需待机（尚未安装系统 MFT 服务）"),
                        i18n::t_or_str(
                            "",
                            "当前处于免安装便携模式（0 MB 驻留）。推荐执行一次性 UAC 安装系统 MFT 服务，以后日常无需管理员权限即可享受全盘 NTFS MFT 极速搜索。",
                            "Running in portable on-demand mode (0 MB resident). Installing the system MFT service once via UAC enables full-disk NTFS MFT search without daily elevation.",
                        ),
                        pal.accent,
                        true,
                    )
                };

                let search_dom = self.domains.get("search");
                let enabled_drives_raw = search_dom
                    .and_then(|v| v.get("enabledDrives"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let mut all_drive_letters: Vec<String> = Vec::new();
                for d in &self.search_drives {
                    if d.get("isMountPoint").and_then(Value::as_bool).unwrap_or(false) { continue; }
                    if let Some(ch) = d.get("letter").and_then(Value::as_str).filter(|s| !s.is_empty())
                        .or_else(|| d.get("path").and_then(Value::as_str)).and_then(|s| s.chars().next())
                    {
                        let l = ch.to_ascii_uppercase().to_string();
                        if !all_drive_letters.iter().any(|x| x.eq_ignore_ascii_case(&l)) { all_drive_letters.push(l); }
                    }
                }
                let enabled_drive_set: Vec<String> = if enabled_drives_raw.is_empty() {
                    all_drive_letters.clone()
                } else {
                    enabled_drives_raw
                        .split([',', ';'])
                        .map(|s| s.trim().trim_end_matches([':', '\\']).to_ascii_uppercase())
                        .filter(|s| !s.is_empty())
                        .collect()
                };
                let excluded_index_drives: Vec<String> = search_dom
                    .and_then(|v| v.get("indexExcludeDrives"))
                    .or_else(|| st.get("excludedDrives"))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).filter_map(normalize_exclude_vol_key).collect())
                    .unwrap_or_default();
                let vol_stats_slice: &[Value] = st.get("volumes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);

                let exclude_hidden = search_dom
                    .and_then(|v| {
                        v.get("excludeHidden")
                            .or_else(|| v.pointer("/uiPreferences/excludeHidden"))
                    })
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let exclude_system = search_dom
                    .and_then(|v| {
                        v.get("excludeSystem")
                            .or_else(|| v.pointer("/uiPreferences/excludeSystem"))
                    })
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let excluded_dirs: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("customExcludedPaths")
                            .or_else(|| v.pointer("/uiPreferences/customExcludedPaths"))
                            .or_else(|| v.get("excludedPaths"))
                            .or_else(|| v.get("excludeDirs"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                let custom_formats: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("customContentFormats")
                            .or_else(|| v.pointer("/uiPreferences/customContentFormats"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let disabled_formats: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("disabledContentFormats")
                            .or_else(|| v.pointer("/uiPreferences/disabledContentFormats"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();

                v_flex()
                    .gap(px(14.0))
                    // 1. 索引服务实时监控与 5 态架构诊断卡
                    .child(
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
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("全盘 NTFS MFT 索引服务监控")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "严格按需启动 (DEMAND_START)，未呼出搜索前零后台内存驻留",
                                                        "Strictly DEMAND_START with zero background RAM before search is invoked",
                                                    )),
                                            ),
                                    )
                                    .child(if running {
                                        pulsing_status_pill("srch-svc-dot", pal.success, i18n::tr_zh_str("索引服务在线"), pal)
                                    } else {
                                        status_pill(pal.text_muted, i18n::tr_zh_str("0 MB · 已停止待机"), pal)
                                    }),
                            )
                            // 5 态架构诊断条
                            .child(notice_banner(
                                if highlight_install_mft { "circle-alert" } else { "shield" },
                                diag_tone,
                                diag_title,
                                diag_desc,
                                pal,
                            ))
                            // 操作按钮栏
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("srch-btn-start", i18n::tr_zh_str("启动服务"), BTN_H_STANDARD)
                                            .when(!highlight_install_mft, |b| b.primary())
                                            .when(highlight_install_mft, |b| b.outline())
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("当前为独立预览模式，请通过 Tools3000.exe 主程序启动索引服务"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q_toast = this.pending_toasts.clone();
                                                let q_act = this.pending_action_results.clone();
                                                let dirty = this.async_dirty.clone();
                                                call_rpc("settings", "search.windowShown", json!({}), move |_| {
                                                    call_rpc("settings", "search.warmup", json!({}), move |val| {
                                                        let err_raw = val
                                                            .get("error")
                                                            .or_else(|| val.get("errorMessage"))
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("");
                                                        let msg = if !err_raw.is_empty() {
                                                            (friendly_backend_error(err_raw), true)
                                                        } else {
                                                            (i18n::tr_zh_str("已按需拉起全盘 NTFS 索引服务"), false)
                                                        };
                                                        if let Ok(mut g) = q_toast.lock() {
                                                            g.push(msg);
                                                        }
                                                        if let Ok(mut g) = q_act.lock() {
                                                            g.push(("_refresh_page:search".to_string(), val));
                                                        }
                                                        dirty.store(true, Ordering::Release);
                                                    });
                                                });
                                                this.notify_async_dirty();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-install-mft", i18n::tr_zh_str("安装系统 MFT 服务 (一次性 UAC)"), BTN_H_STANDARD)
                                            .when(highlight_install_mft, |b| b.primary())
                                            .when(!highlight_install_mft, |b| b.outline())
                                            .icon(t3k_btn_icon("shield"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.installSystemService",
                                                    json!({}),
                                                    i18n::tr_zh_str("已完成 Windows 系统 MFT 索引服务注册（保持按需启动零驻留）"),
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-refresh", i18n::tr_zh_str("刷新状态"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                                                this.fetch_rpc_into("_search_drives", "search.getDrives", json!({}), cx);
                                                this.fetch_rpc_into("_search_cli", "search.getExternalCliInfo", json!({}), cx);
                                                this.toast_text = Some((i18n::tr_zh_str("已刷新索引服务与磁盘实时状态"), false));
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-trim", i18n::tr_zh_str("释放内存"), BTN_H_STANDARD)
                                            .outline()
                                            .disabled(!running)
                                            .icon(t3k_btn_icon("memory-stick"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.trimMemory",
                                                    json!({}),
                                                    i18n::tr_zh_str("已收缩索引服务物理工作集内存"),
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-stop", i18n::tr_zh_str("停止服务"), BTN_H_STANDARD)
                                            .outline()
                                            .disabled(!running)
                                            .icon(t3k_btn_icon("power"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.stopService",
                                                    json!({}),
                                                    i18n::tr_zh_str("已停止索引服务并释放全部工作集内存"),
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-rebuild", i18n::tr_zh_str("重建索引"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.rebuildIndex",
                                                    json!({}),
                                                    i18n::tr_zh_str("已开始重新构建全盘文件索引"),
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "srch-btn-open",
                                            i18n::t_or_str("", "呼出搜索", "Open Search"),
                                            BTN_H_STANDARD,
                                        )
                                            .ghost()
                                            .icon(t3k_btn_icon("search"))
                                            .on_click(|_, _, _| {
                                                push_host_command(HostUiCommand::ShowSearch {
                                                    initial_query: None,
                                                    folder_scope: None,
                                                    is_toggle: false,
                                                });
                                            }),
                                    ),
                            )
                            // 内嵌 4 列等宽服务遥测槽（与新版内存策略页美学 100% 统一，告别 4 张零散大白卡）
                            .child({
                                let ws_val = if running {
                                    format_bytes_human(ws_bytes)
                                } else {
                                    i18n::tr_zh_str("0 MB · 已停止")
                                };
                                let ws_sub = if running {
                                    i18n::tr_zh_str("常驻物理页占用")
                                } else {
                                    i18n::tr_zh_str("按需待机零内存")
                                };
                                let priv_val = if running {
                                    format_bytes_human(priv_bytes)
                                } else {
                                    i18n::tr_zh_str("0 MB · 已停止")
                                };
                                let vol_val = if running {
                                    if fallback_drives > 0 {
                                        i18n::tr_zh_fmt_str(
                                            "{{mft_drives}} MFT / {{fallback_drives}} 扫描",
                                            &[
                                                ("mft_drives", &format!("{}", mft_drives)),
                                                ("fallback_drives", &format!("{}", fallback_drives)),
                                            ],
                                        )
                                    } else {
                                        i18n::tr_zh_fmt_str(
                                            "{{mft_drives}} 个 MFT 卷",
                                            &[("mft_drives", &format!("{}", mft_drives))],
                                        )
                                    }
                                } else {
                                    i18n::tr_zh_fmt_str(
                                        "{{count}} 个本机分区",
                                        &[("count", &format!("{}", self.search_drives.len()))],
                                    )
                                };
                                let vol_sub = if scm_installed {
                                    i18n::tr_zh_str("SCM 系统服务已安装")
                                } else {
                                    i18n::tr_zh_str("未注册系统服务")
                                };
                                let make_slot = |lbl: String, val: String, sub: Option<String>, accent: bool, divider: bool| {
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .px(px(12.0))
                                        .py(px(10.0))
                                        .gap(px(2.5))
                                        .when(divider && !is_narrow, |d| {
                                            d.border_start_1().border_color(pal.border_hairline)
                                        })
                                        .when(divider && is_narrow, |d| {
                                            d.border_t_1().border_color(pal.border_hairline)
                                        })
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .truncate()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(lbl),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .truncate()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::BOLD)
                                                .tabular_nums()
                                                .text_color(if accent { pal.accent_text } else { pal.text_primary })
                                                .child(val),
                                        )
                                        .when_some(sub, |col, s| {
                                            col.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(s),
                                            )
                                        })
                                };
                                div()
                                    .w_full()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_hidden()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .child(make_slot(
                                        i18n::tr_zh_str("物理工作集 (Working Set)"),
                                        ws_val,
                                        Some(ws_sub),
                                        running,
                                        false,
                                    ))
                                    .child(make_slot(
                                        i18n::tr_zh_str("专用提交内存 (Private)"),
                                        priv_val,
                                        Some(i18n::tr_zh_str("进程独占虚拟提交量")),
                                        false,
                                        true,
                                    ))
                                    .child(make_slot(
                                        i18n::tr_zh_str("实时索引卷分布"),
                                        vol_val,
                                        Some(vol_sub),
                                        false,
                                        true,
                                    ))
                                    .child(make_slot(
                                        i18n::tr_zh_str("服务运行架构"),
                                        run_mode_zh,
                                        None,
                                        false,
                                        true,
                                    ))
                            }),
                    )
                    // 3. 可勾选的本机磁盘驱动器过滤卡片（含卷标 / FS / 总容量 / 剩余容量 / 全选反选）
                    .child({
                        let letters_all_btn = all_drive_letters.clone();
                        let letters_inv_btn = all_drive_letters.clone();
                        let enabled_inv_btn = enabled_drive_set.clone();
                        elevated_card(pal)
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("索引驱动器范围 ({{count}} / {{count_2}} 已勾选)", &[("count", &format!("{}", enabled_drive_set.len())), ("count_2", &format!("{}", all_drive_letters.len()))])),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("左侧勾选控制搜索查询范围；右侧按钮可一键排除底层索引并释放坏道盘/冷盘句柄")),
                                            ),
                                    )
                                    .when(!self.search_drives.is_empty(), |r| {
                                        r.child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(
                                                    std_button("srch-drv-all", i18n::tr_zh_str("全选"), BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let joined = letters_all_btn.join(",");
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "enabledDrives", json!(joined));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "enabledDrives": joined }),
                                                                i18n::tr_zh_str("已全选所有本机驱动器参与索引"),
                                                                "search",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    std_button("srch-drv-inv", i18n::tr_zh_str("反选"), BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let inverted: Vec<String> = letters_inv_btn
                                                                .iter()
                                                                .filter(|l| !enabled_inv_btn.iter().any(|e| e.eq_ignore_ascii_case(l)))
                                                                .cloned()
                                                                .collect();
                                                            if inverted.is_empty() {
                                                                this.toast_text = Some((i18n::tr_zh_str("至少需保留 1 个驱动器参与索引"), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let joined = inverted.join(",");
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "enabledDrives", json!(joined));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "enabledDrives": joined }),
                                                                i18n::tr_zh_str("已反选索引驱动器范围"),
                                                                "search",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                    }),
                            )
                            .child(if self.search_drives.is_empty() {
                                div()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("暂未探测到本机磁盘驱动器列表，点击上方「刷新状态」重试"))
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .children(self.search_drives.iter().enumerate().map(|(di, d)| {
                                        let is_mount_point = d.get("isMountPoint").and_then(Value::as_bool).unwrap_or(false);
                                        let path = d.get("path").and_then(Value::as_str).unwrap_or("C:\\");
                                        let display_path = d.get("displayPath").and_then(Value::as_str).filter(|s| !s.is_empty())
                                            .unwrap_or_else(|| if is_mount_point { path.trim_end_matches(['\\', '/']) } else { path });
                                        let letter = (if is_mount_point { d.get("hostDriveLetter") } else { d.get("letter") })
                                            .and_then(Value::as_str).and_then(|s| s.chars().next())
                                            .or_else(|| path.chars().next()).unwrap_or('C').to_ascii_uppercase().to_string();
                                        let volume_key = d.get("volumeKey").and_then(Value::as_str).and_then(normalize_exclude_vol_key)
                                            .or_else(|| if is_mount_point { normalize_exclude_vol_key(display_path) } else { None })
                                            .unwrap_or_else(|| letter.clone());
                                        let fs = d.get("fileSystem").and_then(Value::as_str).unwrap_or("NTFS");
                                        let label = d.get("volumeLabel").and_then(Value::as_str).unwrap_or("");
                                        let total_b = d.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let free_b = d.get("freeBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let used_ratio = if total_b > 0 { ((total_b.saturating_sub(free_b)) as f32 / total_b as f32).clamp(0.0, 1.0) } else { 0.0 };
                                        let checked = enabled_drive_set.iter().any(|e| e.eq_ignore_ascii_case(&letter));
                                        let vol_info = vol_stats_slice.iter().find(|v| {
                                            v.get("volumeKey").and_then(Value::as_str).filter(|s| !s.is_empty())
                                                .or_else(|| v.get("drive").and_then(Value::as_str))
                                                .and_then(normalize_exclude_vol_key)
                                                .is_some_and(|k| k.eq_ignore_ascii_case(&volume_key))
                                        });
                                        let is_index_excluded = excluded_index_drives.iter().any(|e| e.eq_ignore_ascii_case(&volume_key))
                                            || vol_info.and_then(|v| v.get("excluded")).and_then(Value::as_bool).unwrap_or(false);
                                        let scan_status_text: Option<String> = if !is_index_excluded && running {
                                            vol_info.and_then(|v| {
                                                let done = v.get("done").and_then(Value::as_bool).unwrap_or(true);
                                                let ph = v.get("phase").and_then(Value::as_str).unwrap_or("idle");
                                                if done || ph == "idle" || ph == "excluded" { return None; }
                                                let rate = v.get("recordsPerSec").and_then(Value::as_u64).unwrap_or(0);
                                                let eta = v.get("etaSeconds").and_then(Value::as_u64).unwrap_or(0);
                                                if rate > 0 && eta > 0 {
                                                    let rate_s = if rate >= 1000 { format!("{:.1}k", rate as f64 / 1000.0) } else { format!("{rate}") };
                                                    let eta_s = if eta >= 60 { format!("{}m {}s", eta / 60, eta % 60) } else { format!("{eta}s") };
                                                    Some(i18n::tr_zh_fmt_str("扫描中 · {{rate}}/s · 约 {{eta}}", &[("rate", &rate_s), ("eta", &eta_s)]))
                                                } else if rate > 0 {
                                                    let rate_s = if rate >= 1000 { format!("{:.1}k", rate as f64 / 1000.0) } else { format!("{rate}") };
                                                    Some(i18n::tr_zh_fmt_str("扫描中 · {{rate}}/s", &[("rate", &rate_s)]))
                                                } else {
                                                    Some(i18n::tr_zh_str("扫描索引中..."))
                                                }
                                            })
                                        } else {
                                            None
                                        };
                                        let letter_clk = letter.clone();
                                        let vol_key_clk = volume_key.clone();
                                        let disp_idx_clk = display_path.to_string();
                                        let set_clk = enabled_drive_set.clone();
                                        let all_clk = all_drive_letters.clone();
                                        let excl_clk = excluded_index_drives.clone();

                                        h_dir()
                                            .min_h(px(46.0))
                                            .px(px(16.0))
                                            .py(px(8.0))
                                            .border_t_1()
                                            .border_color(pal.divider)
                                            .hover(move |s| s.bg(pal.wash))
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                h_dir()
                                                    .id(SharedString::from(format!("srch-drv-row-{di}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(10.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if is_mount_point {
                                                            this.toast_text = Some((i18n::tr_zh_fmt_str("目录挂载卷随宿主盘符 {{letter}}: 纳入搜索范围；如需独立停用，请点击右侧「排除索引」", &[("letter", &letter_clk)]), false));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let mut next = set_clk.clone();
                                                        if checked {
                                                            if next.len() <= 1 {
                                                                this.toast_text = Some((i18n::tr_zh_str("至少需保留 1 个驱动器参与索引"), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            next.retain(|x| !x.eq_ignore_ascii_case(&letter_clk));
                                                        } else if !next.iter().any(|x| x.eq_ignore_ascii_case(&letter_clk)) {
                                                            next.push(letter_clk.clone());
                                                        }
                                                        next.sort_by_key(|l| all_clk.iter().position(|a| a.eq_ignore_ascii_case(l)).unwrap_or(99));
                                                        let joined = next.join(",");
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "enabledDrives", json!(joined));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "enabledDrives": joined }),
                                                            if checked {
                                                                i18n::tr_zh_fmt_str("已取消索引驱动器 {{letter_clk}}:", &[("letter_clk", &format!("{}", letter_clk))])
                                                            } else {
                                                                i18n::tr_zh_fmt_str("已启用索引驱动器 {{letter_clk}}:", &[("letter_clk", &format!("{}", letter_clk))])
                                                            },
                                                            "search",
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(18.0))
                                                            .flex_shrink_0()
                                                            .rounded(px(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .bg(if checked { pal.accent } else { pal.surface_bg })
                                                            .border_1()
                                                            .border_color(if checked { pal.accent } else { pal.border_strong })
                                                            .when(is_mount_point, |b| b.opacity(0.65))
                                                            .when(checked, |b| b.child(lucide_svg("check", 12.0).text_color(pal.on_accent))),
                                                    )
                                                    .child(
                                                        lucide_svg(if is_mount_point { "folder-symlink" } else { "hard-drive" }, 15.0)
                                                            .flex_shrink_0()
                                                            .text_color(if is_index_excluded { pal.warning } else if checked { pal.accent_text } else { pal.text_muted }),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(2.0))
                                                            .child(
                                                                h_dir()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .gap(px(6.0))
                                                                    .items_center()
                                                                    .flex_wrap()
                                                                    .child(
                                                                        truncated_text_with_tooltip(
                                                                            SharedString::from(format!("srch-drv-lbl-{di}")),
                                                                            if label.is_empty() { ltr_isolate(display_path).to_string() } else { format!("{} ({label})", ltr_isolate(display_path)) },
                                                                            12.8,
                                                                            FontWeight::SEMIBOLD,
                                                                            if checked && !is_index_excluded { pal.text_primary } else { pal.text_muted },
                                                                        )
                                                                        .max_w(px(300.0)),
                                                                    )
                                                                    .child(micro_tag(fs, fs.eq_ignore_ascii_case("NTFS"), pal))
                                                                    .when(is_mount_point, |r| r.child(micro_tag(i18n::tr_zh_str("目录挂载卷"), true, pal)))
                                                                    .when(is_index_excluded, |r| r.child(micro_tag(i18n::tr_zh_str("已排除索引"), false, pal)))
                                                                    .when_some(scan_status_text, |r, txt| {
                                                                        r.child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(pal.accent_text).child(txt))
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w(px(150.0))
                                                                    .h(px(4.0))
                                                                    .rounded(px(99.0))
                                                                    .bg(pal.control_track)
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(px((150.0 * used_ratio).max(4.0)))
                                                                            .bg(if used_ratio > 0.90 { pal.danger } else if checked && !is_index_excluded { pal.accent } else { pal.text_muted }),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(
                                                        v_flex()
                                                            .flex_shrink_0()
                                                            .items_end()
                                                            .gap(px(1.5))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(i18n::tr_zh_fmt_str("剩余 {{size}}", &[("size", &format!("{}", format_bytes_human(free_b)))])),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_fmt_str("总容量 {{size}}", &[("size", &format!("{}", format_bytes_human(total_b)))])),
                                                            ),
                                                    )
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("srch-drv-idx-{di}")),
                                                            if is_index_excluded { i18n::tr_zh_str("恢复索引") } else { i18n::tr_zh_str("排除索引") },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .when(is_index_excluded, |b| b.primary())
                                                        .when(!is_index_excluded, |b| b.outline())
                                                        .icon(t3k_btn_icon(if is_index_excluded { "play" } else { "ban" }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next_excl = excl_clk.clone();
                                                            if is_index_excluded {
                                                                next_excl.retain(|x| !x.eq_ignore_ascii_case(&vol_key_clk));
                                                            } else if !next_excl.iter().any(|x| x.eq_ignore_ascii_case(&vol_key_clk)) {
                                                                next_excl.push(vol_key_clk.clone());
                                                            }
                                                            next_excl.sort_by_key(|k| (k.len() != 1, k.to_lowercase()));
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "indexExcludeDrives", json!(next_excl));
                                                            let toast = match (is_mount_point, is_index_excluded) {
                                                                (true, true) => i18n::tr_zh_fmt_str("已恢复目录挂载卷 {{path}} 的底层索引", &[("path", &disp_idx_clk)]),
                                                                (true, false) => i18n::tr_zh_fmt_str("已排除目录挂载卷 {{path}} 的底层索引并释放句柄", &[("path", &disp_idx_clk)]),
                                                                (false, true) => i18n::tr_zh_fmt_str("已恢复驱动器 {{letter}}: 的底层索引", &[("letter", &vol_key_clk)]),
                                                                (false, false) => i18n::tr_zh_fmt_str("已排除驱动器 {{letter}}: 的底层索引并释放句柄", &[("letter", &vol_key_clk)]),
                                                            };
                                                            this.invoke_host_action_and_refresh("search.setIndexExcludeDrives", json!({ "indexExcludeDrives": next_excl }), toast, "search", cx);
                                                        })),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            })
                    })
                    // 4. 升级版排除目录与隐私屏蔽管理器（N/48 计数、批量粘贴、自动归一化、清空全部、excludeHidden 开关）
                    .child({
                        let dirs_len = excluded_dirs.len();
                        let has_dirs = dirs_len > 0;
                        let dirs_add = excluded_dirs.clone();
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(11.0))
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
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("排除索引目录与隐私屏蔽")),
                                            )
                                            .child(micro_tag(
                                                format!("{dirs_len} / {MAX_CUSTOM_EXCLUDED_PATHS}"),
                                                dirs_len >= MAX_CUSTOM_EXCLUDED_PATHS,
                                                pal,
                                            )),
                                    )
                                    .when(has_dirs, |r| {
                                        r.child(
                                            std_button("srch-excl-clear-all", i18n::tr_zh_str("清空全部"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("trash-2"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_confirm_modal(
                                                        i18n::tr_zh_str("清空自定义排除目录"),
                                                        i18n::tr_zh_str("确定要移除全部自定义排除索引目录吗？移除后这些路径将重新参与检索。"),
                                                        i18n::tr_zh_str("确认清空"),
                                                        true,
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": [] }),
                                                        i18n::tr_zh_str("已清空全部自定义排除目录"),
                                                        "search",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            )
                            // excludeHidden & excludeSystem 双独立开关（与 Alt+Space 搜索窗 100% 一致）
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_hidden()
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .px(px(12.0))
                                            .py(px(9.0))
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_start_dir()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh_str("排除隐藏文件")),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "屏蔽带有隐藏 (Hidden) 属性的目录和文件，避免搜索结果被缓存文件干扰",
                                                                "Hide files and folders with the Hidden attribute from search results",
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("srch-excl-hidden-sw")
                                                    .checked(exclude_hidden)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "excludeHidden", json!(*checked));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "excludeHidden": *checked }),
                                                            if *checked {
                                                                i18n::t_or_str("", "已开启排除隐藏文件", "Excluded hidden files")
                                                            } else {
                                                                i18n::t_or_str("", "已关闭排除隐藏文件", "Included hidden files")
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
                                            .px(px(12.0))
                                            .py(px(9.0))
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
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "排除系统保护文件",
                                                                "Exclude System Protected Files",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "屏蔽带有系统 (System) 属性的受保护文件与系统核心目录",
                                                                "Hide OS-protected files and folders with the System attribute",
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("srch-excl-system-sw")
                                                    .checked(exclude_system)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "excludeSystem", json!(*checked));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "excludeSystem": *checked }),
                                                            if *checked {
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "已开启排除系统保护文件",
                                                                    "Excluded system protected files",
                                                                )
                                                            } else {
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "已关闭排除系统保护文件",
                                                                    "Included system protected files",
                                                                )
                                                            },
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // 浏览目录直接加入 + 分号/换行批量粘贴加入
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::SearchExcl)).cleanable(true)))
                                    .child(
                                        std_button("srch-excl-browse", i18n::tr_zh_str("浏览并加入..."), BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("请从主程序启动以浏览选择要排除索引的目录"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let dirty = this.async_dirty.clone();
                                                call_rpc("settings", "search.browseExcludeDirectory", json!({}), move |v| {
                                                    push_control_async("srch_browse_excl", v, &dirty);
                                                });
                                                this.notify_async_dirty();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-excl-add", i18n::tr_zh_str("归一化加入"), BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = this.lazy_input(super::LazyInputSlot::SearchExcl).read(cx).value().to_string();
                                                let parsed = parse_multi_windows_paths(&raw);
                                                if parsed.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("请输入或粘贴目录路径（支持用分号 ; 或换行批量添加多条路径）"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let (next, added, dup, capped) = merge_excluded_paths(
                                                    &dirs_add,
                                                    &parsed,
                                                    MAX_CUSTOM_EXCLUDED_PATHS,
                                                );
                                                this.lazy_input(super::LazyInputSlot::SearchExcl).update(cx, |s, cx| s.set_value("", window, cx));
                                                if added > 0 {
                                                    let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "customExcludedPaths", json!(next));
                                                    let msg = if capped {
                                                        i18n::tr_zh_fmt_str("已添加 {{added}} 个目录（已达 {{MAX_CUSTOM_EXCLUDED_PATHS}} 条上限，多余条目已忽略）", &[("added", &format!("{}", added)), ("MAX_CUSTOM_EXCLUDED_PATHS", &format!("{}", MAX_CUSTOM_EXCLUDED_PATHS))])
                                                    } else {
                                                        i18n::tr_zh_fmt_str("已归一化添加 {{added}} 个排除索引目录", &[("added", &format!("{}", added))])
                                                    };
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": next }),
                                                        msg,
                                                        "search",
                                                        cx,
                                                    );
                                                } else if capped {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("排除目录数量已达上限（{{MAX_CUSTOM_EXCLUDED_PATHS}} 条）", &[("MAX_CUSTOM_EXCLUDED_PATHS", &format!("{}", MAX_CUSTOM_EXCLUDED_PATHS))]),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                } else if dup > 0 {
                                                    this.toast_text = Some((i18n::tr_zh_str("所输入的路径均已在排除列表中"), false));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("提示：支持粘贴带引号路径及分号 `;` / 换行批量多路径，自动统一为标准反斜杠格式并大小写去重。")),
                            )
                            .child(if !has_dirs {
                                h_dir()
                                    .p(px(12.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 18.0).text_color(pal.accent_text))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("隐私护盾已就绪 · 暂未添加自定义排除目录")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "在此添加的私密文件夹将被全链路屏蔽：文件名搜索、文档全文检索、CLI 与 MCP AI 查询均无法触及。",
                                                        "Folders listed here are blocked end-to-end across filename search, full-text search, CLI, and MCP AI queries.",
                                                    )),
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                let all_dirs = excluded_dirs.clone();
                                v_flex()
                                    .child(flat_divider(pal))
                                    .children(excluded_dirs.into_iter().enumerate().map(|(i, dir)| {
                                        let dir_rm = dir.clone();
                                        let list_now = all_dirs.clone();
                                        h_dir()
                                            .h(px(34.0))
                                            .px(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                            .hover(move |s| s.bg(pal.wash))
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("folder", 14.0)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("srch-excl-path-{i}")),
                                                            dir,
                                                            12.2,
                                                            FontWeight::MEDIUM,
                                                            pal.text_primary,
                                                        )
                                                        .flex_1(),
                                                    ),
                                            )
                                            .child(
                                                ctrl_flat_trash_button(
                                                    SharedString::from(format!("srch-excl-del-{i}")),
                                                    i18n::tr_zh_str("移除排除目录"),
                                                    pal,
                                                )
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = list_now.clone();
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&dir_rm));
                                                    let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "customExcludedPaths", json!(next));
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": next }),
                                                        i18n::tr_zh_str("已移除搜索排除目录"),
                                                        "search",
                                                        cx,
                                                    );
                                                })),
                                            )
                                    }))
                                    .into_any_element()
                            })
                    })
                    // 5. 全文检索扩展名管理器（155 种单一事实源 4 大分类默认折叠手风琴 + 自定义扩展名增删）
                    .child({
                        let cust_add = custom_formats.clone();
                        let dis_add = disabled_formats.clone();
                        let ext_inp_save = srch_custom_ext_inp.clone();
                        let cust_list_copy = custom_formats.clone();
                        let dis_list_copy = disabled_formats.clone();
                        let total_builtin_formats = builtin_content_format_count();
                        let enabled_builtin_formats: usize = SEARCH_CONTENT_FORMAT_CATEGORIES
                            .iter()
                            .flat_map(|cat| cat.extensions.iter())
                            .filter(|e| !disabled_formats.iter().any(|d| d.eq_ignore_ascii_case(e)))
                            .count();
                        let all_fmt_expanded = SEARCH_CONTENT_FORMAT_CATEGORIES.iter().all(|cat| {
                            *self
                                .ui_flags
                                .get(&format!("srch_fmt_exp_{}", cat.id))
                                .unwrap_or(&false)
                        });
                        elevated_card(pal)
                            .p(px(16.0))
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
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(i18n::tr_zh_str("全文检索 (content:) 支持格式管理")),
                                                    )
                                                    .child(micro_tag(
                                                        ltr_isolate(&format!(
                                                            "{enabled_builtin_formats} / {total_builtin_formats}"
                                                        ))
                                                        .to_string(),
                                                        enabled_builtin_formats > 0,
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("点击大类开关或单个扩展名芯片即可精细控制正文穿透扫描范围，支持增删自定义扩展名")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                std_button(
                                                    "srch-fmt-toggle-all",
                                                    if all_fmt_expanded {
                                                        i18n::t_or("changelog.collapseAll", "全部收起", "Collapse all")
                                                    } else {
                                                        i18n::t_or("changelog.expandAll", "全部展开", "Expand all")
                                                    },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next_open = !all_fmt_expanded;
                                                    for cat in SEARCH_CONTENT_FORMAT_CATEGORIES {
                                                        this.ui_flags
                                                            .insert(format!("srch_fmt_exp_{}", cat.id), next_open);
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                std_button("srch-fmt-reset", i18n::tr_zh_str("恢复默认格式"), BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "disabledContentFormats", json!([]));
                                                        write_dotted_value(dom, "uiPreferences.disabledContentFormats", json!([]));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({
                                                                "disabledContentFormats": [],
                                                                "uiPreferences": {
                                                                    "disabledContentFormats": []
                                                                }
                                                            }),
                                                            fmt_bilingual(
                                                                "已恢复全部 {{count}} 种内置全文检索扩展名为默认启用",
                                                                "Re-enabled all {{count}} built-in content formats",
                                                                &[("count", &total_builtin_formats.to_string())],
                                                            ),
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // 4 大常用类别默认折叠手风琴（共享 155 种单一事实源）
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .children(SEARCH_CONTENT_FORMAT_CATEGORIES.iter().map(|cat| {
                                        let cid = cat.id;
                                        let cname_disp =
                                            i18n::t_or_str(cat.label_key, cat.label_zh, cat.label_en);
                                        let cname_sw = cname_disp.clone();
                                        let cicon = cat.icon_id;
                                        let exts = cat.extensions;
                                        let enabled_cnt = exts
                                            .iter()
                                            .filter(|e| !disabled_formats.iter().any(|d| d.eq_ignore_ascii_case(e)))
                                            .count();
                                        let cat_any_enabled = enabled_cnt > 0;
                                        let dis_cat = disabled_formats.clone();
                                        let expand_key = format!("srch_fmt_exp_{cid}");
                                        let is_exp = *self.ui_flags.get(&expand_key).unwrap_or(&false);

                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .px(px(11.0))
                                            .py(px(8.0))
                                            .gap(px(8.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .id(SharedString::from(format!("srch-fmt-cat-hd-{cid}")))
                                                            .flex_1()
                                                            .min_w_0()
                                                            .cursor_pointer()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_flags.insert(expand_key.clone(), !is_exp);
                                                                cx.notify();
                                                            }))
                                                            .child(
                                                                lucide_svg(
                                                                    if is_exp { "chevron-down" } else { icon_chevron_forward() },
                                                                    13.5,
                                                                )
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                            )
                                                            .child(
                                                                lucide_svg(cicon, 14.0)
                                                                    .flex_shrink_0()
                                                                    .text_color(pal.accent_text),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_start_dir()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(cname_disp),
                                                            )
                                                            .child(micro_tag(
                                                                ltr_isolate(&format!("{enabled_cnt} / {}", exts.len()))
                                                                    .to_string(),
                                                                cat_any_enabled,
                                                                pal,
                                                            )),
                                                    )
                                                    .child(
                                                        Switch::new(SharedString::from(format!("srch-fmt-cat-sw-{cid}")))
                                                            .checked(cat_any_enabled)
                                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                                let mut next_dis = dis_cat.clone();
                                                                if *next_en {
                                                                    next_dis.retain(|d| {
                                                                        !exts.iter().any(|e| e.eq_ignore_ascii_case(d))
                                                                    });
                                                                } else {
                                                                    for e in exts {
                                                                        if !next_dis.iter().any(|d| d.eq_ignore_ascii_case(e)) {
                                                                            next_dis.push((*e).to_string());
                                                                        }
                                                                    }
                                                                }
                                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                                write_dotted_value(dom, "uiPreferences.disabledContentFormats", json!(next_dis));
                                                                this.invoke_host_action_and_refresh(
                                                                    "search.saveSettings",
                                                                    json!({
                                                                        "disabledContentFormats": next_dis,
                                                                        "uiPreferences": {
                                                                            "disabledContentFormats": next_dis
                                                                        }
                                                                    }),
                                                                    if *next_en {
                                                                        i18n::tr_zh_fmt_str("已启用「{{name}}」全文检索", &[("name", &cname_sw)])
                                                                    } else {
                                                                        i18n::tr_zh_fmt_str("已停用「{{name}}」全文检索", &[("name", &cname_sw)])
                                                                    },
                                                                    "search",
                                                                    cx,
                                                                );
                                                            })),
                                                    ),
                                            )
                                            .when(is_exp, |card| {
                                                card.child(flat_divider(pal)).child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .children(exts.iter().map(|ext| {
                                                            let ext_s = *ext;
                                                            let is_en = !disabled_formats
                                                                .iter()
                                                                .any(|d| d.eq_ignore_ascii_case(ext_s));
                                                            let dis_now = disabled_formats.clone();
                                                            selectable_chip(
                                                                SharedString::from(format!("srch-ext-{cid}-{ext_s}")),
                                                                format!(".{ext_s}"),
                                                                is_en,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next_dis = dis_now.clone();
                                                                if is_en {
                                                                    if !next_dis.iter().any(|d| d.eq_ignore_ascii_case(ext_s)) {
                                                                        next_dis.push(ext_s.to_string());
                                                                    }
                                                                } else {
                                                                    next_dis.retain(|d| !d.eq_ignore_ascii_case(ext_s));
                                                                }
                                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                                write_dotted_value(dom, "uiPreferences.disabledContentFormats", json!(next_dis));
                                                                this.invoke_host_action_and_refresh(
                                                                    "search.saveSettings",
                                                                    json!({
                                                                        "disabledContentFormats": next_dis,
                                                                        "uiPreferences": {
                                                                            "disabledContentFormats": next_dis
                                                                        }
                                                                    }),
                                                                    if is_en {
                                                                        i18n::tr_zh_fmt_str("已排除 .{{ext}} 全文检索", &[("ext", ext_s)])
                                                                    } else {
                                                                        i18n::tr_zh_fmt_str("已启用 .{{ext}} 全文检索", &[("ext", ext_s)])
                                                                    },
                                                                    "search",
                                                                    cx,
                                                                );
                                                            }))
                                                        })),
                                                )
                                            })
                                    })),
                            )
                            // 自定义扩展名增删区
                            .child(flat_divider(pal))
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_fmt_str("自定义文本扩展名 ({{count}})", &[("count", &format!("{}", custom_formats.len()))])),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().flex_1().min_w_0().child(Input::new(&srch_custom_ext_inp).cleanable(true)))
                                            .child(
                                                std_button("srch-custom-ext-add", i18n::tr_zh_str("添加扩展名"), BTN_H_STANDARD)
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let raw = ext_inp_save.read(cx).value().to_string();
                                                        let mut next_cust = cust_add.clone();
                                                        let mut next_dis = dis_add.clone();
                                                        let mut added_cnt = 0usize;
                                                        for tok in raw.split([',', ';', ' ', '\t', '\r', '\n']) {
                                                            let clean = tok
                                                                .trim()
                                                                .trim_start_matches('*')
                                                                .trim_start_matches('.')
                                                                .to_ascii_lowercase();
                                                            if clean.is_empty()
                                                                || clean.len() > 16
                                                                || !clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                                                            {
                                                                continue;
                                                            }
                                                            if !next_cust.iter().any(|x| x == &clean) {
                                                                next_cust.push(clean.clone());
                                                                added_cnt += 1;
                                                            }
                                                            next_dis.retain(|x| x != &clean);
                                                        }
                                                        if added_cnt == 0 {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("请输入有效的扩展名（如 log、prisma、mdx），可逗号/分号分隔"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        ext_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "customContentFormats", json!(next_cust));
                                                        write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                        write_dotted_value(dom, "uiPreferences.customContentFormats", json!(next_cust));
                                                        write_dotted_value(dom, "uiPreferences.disabledContentFormats", json!(next_dis));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({
                                                                "customContentFormats": next_cust,
                                                                "disabledContentFormats": next_dis,
                                                                "uiPreferences": {
                                                                    "customContentFormats": next_cust,
                                                                    "disabledContentFormats": next_dis,
                                                                }
                                                            }),
                                                            i18n::tr_zh_fmt_str("已添加 {{added_cnt}} 个自定义全文检索扩展名", &[("added_cnt", &format!("{}", added_cnt))]),
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!custom_formats.is_empty(), |col| {
                                        col.child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(custom_formats.into_iter().enumerate().map(|(i, ext)| {
                                                    let ext_rm = ext.clone();
                                                    let list_now = cust_list_copy.clone();
                                                    let dis_now = dis_list_copy.clone();
                                                    let rm_tip = SharedString::from(i18n::t_or_str(
                                                        "",
                                                        "移除自定义扩展名",
                                                        "Remove custom extension",
                                                    ));
                                                    let rm_btn = entity_chip_remove_btn(
                                                        SharedString::from(format!("srch-cext-del-{i}")),
                                                        pal,
                                                    )
                                                    .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next_cust = list_now.clone();
                                                        next_cust.retain(|x| !x.eq_ignore_ascii_case(&ext_rm));
                                                        let mut next_dis = dis_now.clone();
                                                        next_dis.retain(|x| !x.eq_ignore_ascii_case(&ext_rm));
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "customContentFormats", json!(next_cust));
                                                        write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                        write_dotted_value(dom, "uiPreferences.customContentFormats", json!(next_cust));
                                                        write_dotted_value(dom, "uiPreferences.disabledContentFormats", json!(next_dis));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({
                                                                "customContentFormats": next_cust,
                                                                "disabledContentFormats": next_dis,
                                                                "uiPreferences": {
                                                                    "customContentFormats": next_cust,
                                                                    "disabledContentFormats": next_dis,
                                                                }
                                                            }),
                                                            i18n::tr_zh_fmt_str("已删除自定义扩展名 .{{ext_rm}}", &[("ext_rm", &format!("{}", ext_rm))]),
                                                            "search",
                                                            cx,
                                                        );
                                                    }));
                                                    removable_entity_chip(
                                                        "file-text",
                                                        format!(".{ext}"),
                                                        true,
                                                        160.0,
                                                        pal,
                                                        rm_btn,
                                                    )
                                                })),
                                        )
                                    }),
                            )
                    })
                    .into_any_element()
            }
            "integration" => {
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
                let backend_allowed = self
                    .domains
                    .get("search")
                    .and_then(|v| v.get("externalApiAllowedRoots"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let backend_excl = self
                    .domains
                    .get("search")
                    .and_then(|v| v.get("externalApiExcludePaths"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let allowed_roots = parse_multi_windows_paths(&backend_allowed);
                let excl_paths = parse_multi_windows_paths(&backend_excl);

                let ipc_obj = self.search_service_status.get("everythingIpc");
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
                    .search_cli_info
                    .get("installed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let cli_version = self
                    .search_cli_info
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let exe_path = self
                    .search_cli_info
                    .get("executablePath")
                    .or_else(|| self.search_cli_info.get("cliPath"))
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
                    // 1. CLI / MCP 接入工作台 + 3 预设 Tab + 零信任安全护栏
                    .child(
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
                                i18n::tr_zh_str("外部 CLI / MCP 通道仅开放只读检索能力、严格遵守 DEMAND_START 按需启动绝不偷跑，且在底层永久硬拦截 .ssh / .aws / .env / 私钥与各类敏感凭据目录。"),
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
                                                    .child(Input::new(&allowed_roots_inp).cleanable(true)),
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
                                                    .child(Input::new(&excl_paths_inp).cleanable(true)),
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
                    // 3. Everything 1.4 IPC 3 态实时状态卡（冲突避让 / 活跃 + 查询计数 / 待机）
                    .child(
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
                                            } else if ipc_enabled {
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
                    .into_any_element()
            }
            "syntax" => {
                // 表 1：运算符与组合（7 条）
                let ops_rows: [(String, &'static str, String); 7] = [
                    (i18n::tr_zh_str("空格 (AND)"), "report 2026", i18n::tr_zh_str("同时匹配多个词项（默认逻辑与）")),
                    ("| / OR".to_string(), "ext:jpg | ext:png", i18n::tr_zh_str("逻辑或，满足任意一个条件即命中")),
                    ("! / NOT".to_string(), "report !draft", i18n::tr_zh_str("逻辑非，排除包含指定词项的文件")),
                    ("\" \"".to_string(), "\"Program Files\"", i18n::tr_zh_str("英文双引号精确匹配含空格的完整短语")),
                    ("*".to_string(), "*.tsx / *2026*.pdf", i18n::tr_zh_str("通配任意长度的零个或多个字符")),
                    ("?".to_string(), "log_202?.txt", i18n::tr_zh_str("通配单个任意字符")),
                    ("\\ / /".to_string(), "gzml\\user", i18n::tr_zh_str("跨目录路径通配，原生支持中文拼音与正反斜杠")),
                ];
                // 表 2：过滤器与修饰符（覆盖全部 17 项核心过滤器与修饰符）
                let filter_rows: [(String, &'static str, String); 17] = [
                    ("ext:".to_string(), "ext:pdf;docx;xlsx", i18n::tr_zh_str("按一个或多个扩展名精确过滤（分号分隔）")),
                    ("file:".to_string(), "file: README", i18n::tr_zh_str("仅匹配文件，排除所有文件夹")),
                    ("folder: / dir:".to_string(), "folder: build", i18n::tr_zh_str("仅匹配文件夹目录，排除普通文件")),
                    ("path:".to_string(), "path:windows\\system32", i18n::tr_zh_str("在完整父路径 + 文件名中匹配关键词")),
                    ("parent: / p:".to_string(), "parent:src\\views", i18n::tr_zh_str("限定直接父目录路径匹配（支持拼音缩写）")),
                    ("c:\\ / d:\\".to_string(), "d:\\projects\\ *.rs", i18n::tr_zh_str("限定在指定磁盘盘符或目录下检索")),
                    ("exact:".to_string(), "exact:Cargo.toml", i18n::tr_zh_str("严格完整文件名匹配，禁止子串模糊命中")),
                    ("content:".to_string(), "content:SELECT", i18n::tr_zh_str("穿透检索文档、代码、PDF、Office 与图纸正文")),
                    ("case: / cs:".to_string(), "case:Tools3000", i18n::tr_zh_str("严格区分英文字母大小写匹配")),
                    ("pinyin: / py:".to_string(), "pinyin:jh", i18n::tr_zh_str("显式开启中文全拼与拼音首字母检索")),
                    ("nopy:".to_string(), "nopy:wd", i18n::tr_zh_str("禁用本词项拼音匹配，仅按原始英文字母匹配")),
                    ("b: / bm:".to_string(), "b:github", i18n::tr_zh_str("离线检索 Edge / Chrome / Brave 浏览器书签")),
                    ("app:".to_string(), "app:code", i18n::tr_zh_str("离线速搜已安装应用与便携软件（不唤醒 MFT 服务）")),
                    ("cmd:".to_string(), "cmd:services", i18n::tr_zh_str("直达 35+ Windows 系统内置命令（如 env/hosts/taskmgr）")),
                    ("set:".to_string(), "set:display", i18n::tr_zh_str("直达 85+ Windows 系统设置项（如 wifi/proxy/bluetooth）")),
                    ("size:".to_string(), "size:>10mb / size:1mb..50mb", i18n::tr_zh_str("按文件大小筛选（支持 kb/mb/gb 与 > < .. 区间）")),
                    ("dm:".to_string(), "dm:today / dm:thisweek", i18n::tr_zh_str("按修改日期筛选（today/yesterday/thisweek/YYYY-MM）")),
                ];
                // 表 3：正则表达式速查手册（10 条，搭配 regex: 使用）
                let regex_rows: [(String, &'static str, String); 10] = [
                    ("a|b".to_string(), "regex:foo|bar", i18n::tr_zh_str("匹配 a 或 b 任意分支")),
                    (".".to_string(), "regex:v1.0", i18n::tr_zh_str("匹配除换行符外的任意单个字符")),
                    ("[abc]".to_string(), "regex:img_[123]", i18n::tr_zh_str("匹配方括号集合内任意单个字符")),
                    ("[^abc]".to_string(), "regex:^[^_]\\w+", i18n::tr_zh_str("否定字符集，匹配不在集合内的任意字符")),
                    ("[a-z] / [0-9]".to_string(), "regex:[0-9]{4}", i18n::tr_zh_str("字符范围匹配小写字母或数字")),
                    ("^".to_string(), "regex:^IMG_", i18n::tr_zh_str("锚定文件名起始位置")),
                    ("$".to_string(), "regex:\\.bak$", i18n::tr_zh_str("锚定文件名结束位置")),
                    ("* / + / ?".to_string(), "regex:app_\\d+\\.log", i18n::tr_zh_str("量词重复：0+ 次 (*) / 1+ 次 (+) / 0 或 1 次 (?)")),
                    ("{n} / {n,m}".to_string(), "regex:\\d{4,8}", i18n::tr_zh_str("精确重复 n 次，或重复 n 至 m 次")),
                    ("\\".to_string(), "regex:v1\\.2\\.0", i18n::tr_zh_str("转义正则特殊元字符（如 \\. 匹配真实小数点）")),
                ];

                let render_syntax_table = |id_pfx: &'static str,
                                           title: String,
                                           subtitle: String,
                                           rows: &[(String, &'static str, String)],
                                           cx: &mut Context<Self>| {
                    elevated_card(pal)
                        .overflow_hidden()
                        .child(
                            h_dir()
                                .px(px(16.0))
                                .py(px(11.0))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(subtitle),
                                        ),
                                )
                                .child(micro_tag(
                                    i18n::tr_zh_fmt_str("{{count}} 条", &[("count", &rows.len().to_string())]),
                                    false,
                                    pal,
                                )),
                        )
                        .children(rows.iter().enumerate().map(|(i, (syn, example, desc))| {
                            let ex_cp = (*example).to_string();
                            h_dir()
                                .w_full()
                                .px(px(16.0))
                                .py(px(9.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(kbd_cap(syn.as_str(), pal))
                                        .child(micro_tag(ltr_isolate(example).to_string(), true, pal)),
                                )
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .justify_end()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_end_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(desc.clone()),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("srch-syn-cp-{id_pfx}-{i}")),
                                                "copy",
                                                i18n::tr_zh_str("复制示例语法"),
                                                24.0,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.copyText",
                                                    json!({ "text": ex_cp }),
                                                    i18n::tr_zh_fmt_str("已复制搜索示例：{{value}}", &[("value", &ex_cp)]),
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                };

                v_flex()
                    .gap(px(14.0))
                    .child(render_syntax_table(
                        "ops",
                        i18n::tr_zh_str("表 1 · 逻辑运算符与路径通配符"),
                        i18n::tr_zh_str("自由组合与、或、非、精确短语与跨目录拼音通配"),
                        &ops_rows,
                        cx,
                    ))
                    .child(render_syntax_table(
                        "flt",
                        i18n::tr_zh_str("表 2 · 专业过滤器、作用域与内置指令前缀"),
                        i18n::tr_zh_str("支持扩展名、类型、路径、全文穿透、大小写、拼音、书签、应用/系统指令、体积与修改日期"),
                        &filter_rows,
                        cx,
                    ))
                    .child(render_syntax_table(
                        "rgx",
                        i18n::tr_zh_str("表 3 · 正则表达式速查手册 (搭配 regex: 前缀)"),
                        i18n::tr_zh_str("在搜索框中输入 regex:<模式> 即可使用完整正则语法精准定位文件"),
                        &regex_rows,
                        cx,
                    ))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

}
