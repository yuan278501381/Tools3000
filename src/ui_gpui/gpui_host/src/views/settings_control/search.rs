// ─────────────────────────────────────────────────────────────────────────────
// settings_control/search.rs — 全局快速搜索设置工作台（索引诊断 / 驱动器 / 排除 / MCP / 语法手册）
// ─────────────────────────────────────────────────────────────────────────────

use super::search_folders::{
    derive_folder_label, folder_volume_key, format_count_with_commas, normalize_indexed_folder_path,
};
use super::*;
use tools3000_settings_model::SettingsViewMode;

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
    //    Tab `integration`: 委派至 search_integration.rs（MCP JSON + 白名单 + Everything IPC 3态）
    //    Tab `syntax`: 委派至 search_syntax.rs（3大表全量语法与正则速查手册）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_search_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);
        self.drain_folder_index_browse_queue(cx);

        match self.active_sub_tab.as_str() {
            "general" | "" => {
                let st = &self.control_pages.search_service_status;
                let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
                let top_banner = elevated_card(pal)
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
                                                "按需待机 · 0 MB",
                                                "On-Demand · 0 MB",
                                            ),
                                            pal.text_muted,
                                            pal,
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "srch-gen-open-syntax",
                                            i18n::t_or("", "语法速查", "Syntax Guide"),
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .ghost()
                                        .icon(t3k_btn_icon("file-text"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.active_sub_tab = "syntax".to_string();
                                            this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "srch-gen-open-now",
                                            i18n::t_or("", "打开搜索窗", "Open Search"),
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
                            ),
                    );
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    .child(top_banner)
                    .child(self.render_default_launch_scope_card(pal, cx))
                    .child(self.render_custom_shortcut_dirs_card(pal, window, cx))
                    .into_any_element()
            }
            "service" => {
                let srch_custom_ext_inp = self.get_or_create_input(
                    "srch-custom-ext-input",
                    &i18n::tr_zh_str("添加自定义全文检索扩展名（如 .vue; .svelte; .prisma，支持分号/逗号批量）"),
                    window,
                    cx,
                );
                let srch_indexed_folder_inp = self.get_or_create_input(
                    "srch-indexed-folder-input",
                    &i18n::t_or_str(
                        "",
                        "输入 UNC 网络路径（如 \\\\192.168.1.10\\Media）或自定义本地目录路径...",
                        "Enter UNC path (e.g. \\\\192.168.1.10\\Media) or custom folder path...",
                    ),
                    window,
                    cx,
                );

                let st = &self.control_pages.search_service_status;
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
                    "scm_system" => i18n::t_or_str("", "系统高速服务", "System Index Service"),
                    "portable_process" => i18n::tr_zh_str("便携独立子进程"),
                    _ if scm_installed => {
                        i18n::t_or_str("", "系统高速服务 (待机)", "System Index Service (Standby)")
                    }
                    _ => i18n::tr_zh_str("便携按需待机"),
                };

                // 5 态架构诊断描述（彻底消灭 scm_system / portable_process / DEMAND_START 黑话）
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
                            "严格按需启动，未呼出搜索前保持 0 MB 零驻留；首次呼出毫秒唤醒。",
                            "Starts strictly on demand with 0 MB resident memory before first use; wakes in milliseconds.",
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
                for d in &self.control_pages.search_drives {
                    if d.get("isMountPoint").and_then(Value::as_bool).unwrap_or(false) {
                        continue;
                    }
                    // 映射网络盘默认不自动全选纳入（防用户不知情扫爆 TB 级 NAS），由用户显式勾选启用
                    let is_net = d.get("isNetworkDrive").and_then(Value::as_bool).unwrap_or(false)
                        || d.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("remote"));
                    if is_net {
                        continue;
                    }
                    if let Some(ch) = d.get("letter").and_then(Value::as_str).filter(|s| !s.is_empty())
                        .or_else(|| d.get("path").and_then(Value::as_str)).and_then(|s| s.chars().next())
                    {
                        let l = ch.to_ascii_uppercase().to_string();
                        if !all_drive_letters.iter().any(|x| x.eq_ignore_ascii_case(&l)) { all_drive_letters.push(l); }
                    }
                }
                let indexed_folders: Vec<Value> = search_dom
                    .and_then(|v| v.get("indexedFolders"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let indexed_folder_statuses: Vec<Value> = st
                    .get("indexedFolderStatuses")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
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
                                                        "严格按需启动，未呼出搜索前保持零后台内存占用",
                                                        "Starts strictly on demand with zero background RAM before search is opened",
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
                            // 主操作栏：仅保留 3 个高频主按钮（启动/停止、重建索引、释放内存），杜绝 7 按钮挤压折行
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
                                            .gap(px(8.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(if running {
                                                std_button("srch-btn-stop", i18n::tr_zh_str("停止服务"), BTN_H_STANDARD)
                                                    .outline()
                                                    .icon(t3k_btn_icon("power"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "search.stopService",
                                                            json!({}),
                                                            i18n::tr_zh_str("已停止索引服务并释放全部工作集内存"),
                                                            "search",
                                                            cx,
                                                        );
                                                    }))
                                                    .into_any_element()
                                            } else {
                                                std_button("srch-btn-start", i18n::tr_zh_str("启动服务"), BTN_H_STANDARD)
                                                    .primary()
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
                                                    }))
                                                    .into_any_element()
                                            })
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
                                            ),
                                    )
                                    // 次级轻量运维动作（刷新状态 / 按需安装系统高速服务）
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .when(
                                                highlight_install_mft
                                                    || matches!(self.view_mode, SettingsViewMode::Advanced),
                                                |row| {
                                                    row.child(
                                                        std_button(
                                                            "srch-btn-install-mft",
                                                            i18n::t_or("", "安装高速索引服务", "Install Fast Index Service"),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .when(highlight_install_mft, |b| b.outline())
                                                        .when(!highlight_install_mft, |b| b.ghost())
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
                                                },
                                            )
                                            .child(
                                                std_button("srch-btn-refresh", i18n::tr_zh_str("刷新状态"), BTN_H_COMPACT)
                                                    .ghost()
                                                    .icon(t3k_btn_icon("refresh-cw"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                                                        this.fetch_rpc_into("_search_drives", "search.getDrives", json!({}), cx);
                                                        this.fetch_rpc_into("_search_cli", "search.getExternalCliInfo", json!({}), cx);
                                                        this.toast_text = Some((i18n::tr_zh_str("已刷新索引服务与磁盘实时状态"), false));
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                            // 内嵌 4 列等宽服务遥测槽（全面人话化，告别英文黑话）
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
                                        &[("count", &format!("{}", self.control_pages.search_drives.len()))],
                                    )
                                };
                                let vol_sub = if scm_installed {
                                    i18n::t_or_str("", "系统服务已就绪", "System service ready")
                                } else {
                                    i18n::t_or_str("", "便携免安装模式", "Portable mode")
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
                                        i18n::t_or_str("", "物理内存占用", "Physical Memory"),
                                        ws_val,
                                        Some(ws_sub),
                                        running,
                                        false,
                                    ))
                                    .child(make_slot(
                                        i18n::t_or_str("", "专用内存占用", "Private Memory"),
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
                                    .when(!self.control_pages.search_drives.is_empty(), |r| {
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
                            .child(if self.control_pages.search_drives.is_empty() {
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
                                    .children(self.control_pages.search_drives.iter().enumerate().map(|(di, d)| {
                                        let is_mount_point = d.get("isMountPoint").and_then(Value::as_bool).unwrap_or(false);
                                        let is_network_drive = d.get("isNetworkDrive").and_then(Value::as_bool).unwrap_or(false)
                                            || d.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("remote"));
                                        let net_online = d.get("online").and_then(Value::as_bool).unwrap_or(true);
                                        let remote_unc = d.get("remoteUnc").and_then(Value::as_str).unwrap_or("").to_string();
                                        let path = d.get("path").and_then(Value::as_str).unwrap_or("C:\\");
                                        let display_path = d.get("displayPath").and_then(Value::as_str).filter(|s| !s.is_empty())
                                            .unwrap_or_else(|| if is_mount_point { path.trim_end_matches(['\\', '/']) } else { path });
                                        let letter = (if is_mount_point { d.get("hostDriveLetter") } else { d.get("letter") })
                                            .and_then(Value::as_str).and_then(|s| s.chars().next())
                                            .or_else(|| path.chars().next()).unwrap_or('C').to_ascii_uppercase().to_string();
                                        let volume_key = d.get("volumeKey").and_then(Value::as_str).and_then(normalize_exclude_vol_key)
                                            .or_else(|| if is_mount_point { normalize_exclude_vol_key(display_path) } else { None })
                                            .unwrap_or_else(|| letter.clone());
                                        let fs = d.get("fileSystem").and_then(Value::as_str).unwrap_or(if is_network_drive { "SMB" } else { "NTFS" });
                                        let label = d.get("volumeLabel").and_then(Value::as_str).unwrap_or("");
                                        let total_b = d.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let free_b = d.get("freeBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let used_ratio = if total_b > 0 { ((total_b.saturating_sub(free_b)) as f32 / total_b as f32).clamp(0.0, 1.0) } else { 0.0 };

                                        let net_drive_root = format!("{letter}:\\");
                                        let net_vol_key = folder_volume_key(&net_drive_root);
                                        let net_folder_entry = if is_network_drive {
                                            indexed_folders.iter().find(|item| {
                                                item.get("path")
                                                    .and_then(Value::as_str)
                                                    .and_then(normalize_indexed_folder_path)
                                                    .is_some_and(|p| folder_volume_key(&p).eq_ignore_ascii_case(&net_vol_key))
                                            })
                                        } else {
                                            None
                                        };
                                        let net_folder_status = if is_network_drive {
                                            indexed_folder_statuses.iter().find(|s| {
                                                s.get("volumeKey").and_then(Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case(&net_vol_key))
                                                    || s.get("id").and_then(Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case(&net_vol_key))
                                            })
                                        } else {
                                            None
                                        };
                                        let checked = if is_network_drive {
                                            net_folder_entry.and_then(|e| e.get("enabled")).and_then(Value::as_bool).unwrap_or(false)
                                        } else {
                                            enabled_drive_set.iter().any(|e| e.eq_ignore_ascii_case(&letter))
                                        };
                                        let vol_info = if is_network_drive {
                                            None
                                        } else {
                                            vol_stats_slice.iter().find(|v| {
                                                v.get("volumeKey").and_then(Value::as_str).filter(|s| !s.is_empty())
                                                    .or_else(|| v.get("drive").and_then(Value::as_str))
                                                    .and_then(normalize_exclude_vol_key)
                                                    .is_some_and(|k| k.eq_ignore_ascii_case(&volume_key))
                                            })
                                        };
                                        let is_index_excluded = if is_network_drive {
                                            false
                                        } else {
                                            excluded_index_drives.iter().any(|e| e.eq_ignore_ascii_case(&volume_key))
                                                || vol_info.and_then(|v| v.get("excluded")).and_then(Value::as_bool).unwrap_or(false)
                                        };
                                        let scan_status_text: Option<String> = if is_network_drive && checked {
                                            net_folder_status.and_then(|s| {
                                                let ph = s.get("phase").and_then(Value::as_str).unwrap_or("idle");
                                                let scanned = s.get("scannedCount").and_then(Value::as_u64).unwrap_or(0);
                                                let fcnt = s.get("fileCount").and_then(Value::as_u64).unwrap_or(0);
                                                let has_cache = s.get("hasCachedIndex").and_then(Value::as_bool).unwrap_or(false);
                                                match ph {
                                                    "scanning" if scanned > 0 => Some(fmt_bilingual(
                                                        "扫描中 · {{count}} 项",
                                                        "Scanning · {{count}} items",
                                                        &[("count", &format_count_with_commas(scanned))],
                                                    )),
                                                    "scanning" => Some(i18n::t_or_str("", "扫描中...", "Scanning...")),
                                                    "watching" => Some(fmt_bilingual(
                                                        "实时监听中 · {{count}} 项",
                                                        "Watching · {{count}} items",
                                                        &[("count", &format_count_with_commas(fcnt))],
                                                    )),
                                                    "offline_cached" if has_cache => Some(fmt_bilingual(
                                                        "离线 · 缓存可用 ({{count}} 项)",
                                                        "Offline · Cached ({{count}})",
                                                        &[("count", &format_count_with_commas(fcnt))],
                                                    )),
                                                    "offline_cached" => Some(i18n::t_or_str("", "离线 · 待重连", "Offline · Waiting")),
                                                    _ => None,
                                                }
                                            })
                                        } else if !is_index_excluded && running {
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
                                        let folders_net_clk = indexed_folders.clone();
                                        let net_root_clk = net_drive_root.clone();
                                        let net_vk_clk = net_vol_key.clone();
                                        let net_unc_clk = remote_unc.clone();
                                        let net_label_clk = derive_folder_label(&net_drive_root, &remote_unc);
                                        let enabled_raw_clk = enabled_drives_raw.clone();

                                        let folders_net_btn = indexed_folders.clone();
                                        let net_root_btn = net_drive_root.clone();
                                        let net_vk_btn = net_vol_key.clone();
                                        let net_unc_btn = remote_unc.clone();
                                        let net_label_btn = net_label_clk.clone();
                                        let letter_net_btn = letter.clone();
                                        let set_net_btn = enabled_drive_set.clone();
                                        let enabled_raw_btn = enabled_drives_raw.clone();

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
                                                        if is_network_drive {
                                                            let mut next_folders = folders_net_clk.clone();
                                                            let next_enabled = !checked;
                                                            let mut found = false;
                                                            for item in &mut next_folders {
                                                                let matched = item.get("path")
                                                                    .and_then(Value::as_str)
                                                                    .and_then(normalize_indexed_folder_path)
                                                                    .is_some_and(|p| folder_volume_key(&p).eq_ignore_ascii_case(&net_vk_clk));
                                                                if matched {
                                                                    if let Some(obj) = item.as_object_mut() {
                                                                        obj.insert("enabled".into(), json!(next_enabled));
                                                                        if !net_unc_clk.is_empty() {
                                                                            obj.insert("remoteUnc".into(), json!(net_unc_clk));
                                                                        }
                                                                    }
                                                                    found = true;
                                                                    break;
                                                                }
                                                            }
                                                            if !found && next_enabled {
                                                                next_folders.push(json!({
                                                                    "id": net_vk_clk,
                                                                    "path": net_root_clk,
                                                                    "displayLabel": net_label_clk,
                                                                    "remoteUnc": net_unc_clk,
                                                                    "isNetworkDrive": true,
                                                                    "enabled": true,
                                                                    "monitorChanges": true,
                                                                    "rescanIntervalMinutes": 360
                                                                }));
                                                            }
                                                            let mut payload = json!({ "indexedFolders": next_folders });
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "indexedFolders", json!(next_folders));
                                                            if !enabled_raw_clk.is_empty() {
                                                                let mut next_drvs = set_clk.clone();
                                                                if next_enabled {
                                                                    if !next_drvs.iter().any(|x| x.eq_ignore_ascii_case(&letter_clk)) {
                                                                        next_drvs.push(letter_clk.clone());
                                                                    }
                                                                } else {
                                                                    next_drvs.retain(|x| !x.eq_ignore_ascii_case(&letter_clk));
                                                                }
                                                                let joined = next_drvs.join(",");
                                                                write_dotted_value(dom, "enabledDrives", json!(joined));
                                                                payload["enabledDrives"] = json!(joined);
                                                            }
                                                            let toast = if next_enabled {
                                                                fmt_bilingual(
                                                                    "已启用网络盘 {{letter}}: 用户会话索引与离线缓存",
                                                                    "Enabled network drive {{letter}}: user-session indexing & offline cache",
                                                                    &[("letter", &letter_clk)],
                                                                )
                                                            } else {
                                                                fmt_bilingual(
                                                                    "已暂停网络盘 {{letter}}: 索引（离线缓存已保留）",
                                                                    "Paused network drive {{letter}}: indexing (offline cache retained)",
                                                                    &[("letter", &letter_clk)],
                                                                )
                                                            };
                                                            this.invoke_host_action_and_refresh("search.saveSettings", payload, toast, "search", cx);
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
                                                        lucide_svg(
                                                            if is_network_drive {
                                                                "network"
                                                            } else if is_mount_point {
                                                                "folder-symlink"
                                                            } else {
                                                                "hard-drive"
                                                            },
                                                            15.0,
                                                        )
                                                            .flex_shrink_0()
                                                            .text_color(if is_index_excluded {
                                                                pal.warning
                                                            } else if is_network_drive && !net_online {
                                                                pal.warning
                                                            } else if checked {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            }),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(2.5))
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
                                                                    .when(!is_network_drive, |r| r.child(micro_tag(fs, fs.eq_ignore_ascii_case("NTFS"), pal)))
                                                                    .when(is_network_drive, |r| {
                                                                        r.child(micro_tag(
                                                                            i18n::t_or_str("", "网络盘", "Network Drive"),
                                                                            checked,
                                                                            pal,
                                                                        ))
                                                                        .child(calm_dot_badge(
                                                                            if net_online {
                                                                                i18n::t_or_str("", "在线", "Online")
                                                                            } else {
                                                                                i18n::t_or_str("", "离线", "Offline")
                                                                            },
                                                                            if net_online { pal.success } else { pal.warning },
                                                                            pal,
                                                                        ))
                                                                    })
                                                                    .when(is_mount_point, |r| r.child(micro_tag(i18n::tr_zh_str("目录挂载卷"), true, pal)))
                                                                    .when(is_index_excluded, |r| r.child(micro_tag(i18n::tr_zh_str("已排除索引"), false, pal)))
                                                                    .when_some(scan_status_text, |r, txt| {
                                                                        r.child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(pal.accent_text).child(txt))
                                                                    }),
                                                            )
                                                            .when(is_network_drive && !remote_unc.is_empty(), |col| {
                                                                col.child(
                                                                    div()
                                                                        .w_full()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_start_dir()
                                                                        .font_family(cached_mono_font_family())
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .child(ltr_isolate(&remote_unc)),
                                                                )
                                                            })
                                                            .when(!is_network_drive || total_b > 0, |col| {
                                                                col.child(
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
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .when(!is_network_drive || total_b > 0, |r| {
                                                        r.child(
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
                                                    })
                                                    .child(if is_network_drive {
                                                        if checked {
                                                            std_button(
                                                                SharedString::from(format!("srch-drv-net-sync-{di}")),
                                                                i18n::t_or_str("", "立即同步", "Sync Now"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("refresh-cw"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "search.syncIndexedFolder",
                                                                    json!({ "id": net_vk_btn }),
                                                                    fmt_bilingual(
                                                                        "已触发网络盘 {{letter}}: 立即同步校准",
                                                                        "Triggered immediate sync for network drive {{letter}}:",
                                                                        &[("letter", &letter_net_btn)],
                                                                    ),
                                                                    "search",
                                                                    cx,
                                                                );
                                                            }))
                                                            .into_any_element()
                                                        } else {
                                                            std_button(
                                                                SharedString::from(format!("srch-drv-net-en-{di}")),
                                                                i18n::t_or_str("", "纳入索引", "Enable Index"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("plus"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next_folders = folders_net_btn.clone();
                                                                let mut found = false;
                                                                for item in &mut next_folders {
                                                                    let matched = item.get("path")
                                                                        .and_then(Value::as_str)
                                                                        .and_then(normalize_indexed_folder_path)
                                                                        .is_some_and(|p| folder_volume_key(&p).eq_ignore_ascii_case(&net_vk_btn));
                                                                    if matched {
                                                                        if let Some(obj) = item.as_object_mut() {
                                                                            obj.insert("enabled".into(), json!(true));
                                                                            if !net_unc_btn.is_empty() {
                                                                                obj.insert("remoteUnc".into(), json!(net_unc_btn));
                                                                            }
                                                                        }
                                                                        found = true;
                                                                        break;
                                                                    }
                                                                }
                                                                if !found {
                                                                    next_folders.push(json!({
                                                                        "id": net_vk_btn,
                                                                        "path": net_root_btn,
                                                                        "displayLabel": net_label_btn,
                                                                        "remoteUnc": net_unc_btn,
                                                                        "isNetworkDrive": true,
                                                                        "enabled": true,
                                                                        "monitorChanges": true,
                                                                        "rescanIntervalMinutes": 360
                                                                    }));
                                                                }
                                                                let mut payload = json!({ "indexedFolders": next_folders });
                                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "indexedFolders", json!(next_folders));
                                                                if !enabled_raw_btn.is_empty() {
                                                                    let mut next_drvs = set_net_btn.clone();
                                                                    if !next_drvs.iter().any(|x| x.eq_ignore_ascii_case(&letter_net_btn)) {
                                                                        next_drvs.push(letter_net_btn.clone());
                                                                    }
                                                                    let joined = next_drvs.join(",");
                                                                    write_dotted_value(dom, "enabledDrives", json!(joined));
                                                                    payload["enabledDrives"] = json!(joined);
                                                                }
                                                                this.invoke_host_action_and_refresh(
                                                                    "search.saveSettings",
                                                                    payload,
                                                                    fmt_bilingual(
                                                                        "已启用网络盘 {{letter}}: 用户会话索引与离线缓存",
                                                                        "Enabled network drive {{letter}}: user-session indexing & offline cache",
                                                                        &[("letter", &letter_net_btn)],
                                                                    ),
                                                                    "search",
                                                                    cx,
                                                                );
                                                            }))
                                                            .into_any_element()
                                                        }
                                                    } else {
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
                                                        }))
                                                        .into_any_element()
                                                    }),
                                            )
                                    }))
                                    .into_any_element()
                            })
                    })
                    // 3.5 网络路径 (UNC / NAS) 与自定义目录索引卡片 (Issue #363)
                    .child(self.render_search_indexed_folders_card(
                        pal,
                        &srch_indexed_folder_inp,
                        &indexed_folders,
                        &indexed_folder_statuses,
                        cx,
                    ))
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
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(div().flex_1().min_w_0().child(t3k_input(self.lazy_input(super::LazyInputSlot::SearchExcl), BTN_H_STANDARD).cleanable(true)))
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
                                        std_button("srch-excl-add", i18n::t_or("", "添加排除", "Add Exclusion"), BTN_H_STANDARD)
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
                                                        fmt_bilingual(
                                                            "已添加 {{added}} 个排除索引目录",
                                                            "Added {{added}} excluded folder(s)",
                                                            &[("added", &format!("{}", added))],
                                                        )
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
                                            .child(div().flex_1().min_w_0().child(t3k_input(&srch_custom_ext_inp, BTN_H_STANDARD).cleanable(true)))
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
            "integration" => self.render_search_integration_tab(pal, is_narrow, window, cx),
            "syntax" => self.render_search_syntax_tab(pal, cx),
            _ => div().into_any_element(),
        }
    }

    /// 渲染 Issue #546 统一「呼出搜索默认范围」配置卡片（内置分类 + 已保存常用搜索，单一入口零重复）
    fn render_default_launch_scope_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        const DEFAULT_SCOPE_CATEGORIES: &[(&str, &str, &str, &str)] = &[
            ("all", "", "全部（默认）", "All (Default)"),
            ("app", "search.catApps", "应用", "Apps"),
            ("file", "", "文件", "Files"),
            ("folder", "search.catFolders", "文件夹", "Folders"),
            ("doc", "search.catDocs", "文档", "Documents"),
            ("image", "search.catImages", "图片", "Images"),
            ("code", "search.catCode", "代码", "Code"),
            ("video", "search.catVideos", "视频", "Videos"),
            ("audio", "search.catAudio", "音频", "Audio"),
            ("archive", "search.catArchives", "压缩包", "Archives"),
            ("bookmark", "search.catBookmarks", "书签", "Bookmarks"),
            ("system", "", "系统", "System"),
            ("shortcut", "", "快捷方式", "Shortcuts"),
        ];

        let search_dom = self.domains.get("search");
        let raw_cat = search_dom
            .and_then(|v| {
                v.get("defaultCategory")
                    .or_else(|| v.pointer("/uiPreferences/defaultCategory"))
            })
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("all")
            .to_ascii_lowercase();
        let fallback_cat = DEFAULT_SCOPE_CATEGORIES
            .iter()
            .find(|(id, _, _, _)| *id == raw_cat.as_str())
            .map(|(id, _, _, _)| *id)
            .unwrap_or("all");

        let raw_pinned_id = search_dom
            .and_then(|v| {
                v.get("defaultPinnedSearchId")
                    .or_else(|| v.pointer("/uiPreferences/defaultPinnedSearchId"))
            })
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let pinned_items: Vec<(String, String, String, String)> = search_dom
            .and_then(|v| {
                v.get("pinnedSearches")
                    .or_else(|| v.pointer("/uiPreferences/pinnedSearches"))
            })
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let id = item.get("id").and_then(Value::as_str)?.trim();
                        if id.is_empty() {
                            return None;
                        }
                        let query = item
                            .get("query")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let scope = item
                            .get("folderScope")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if query.is_empty() && scope.is_empty() {
                            return None;
                        }
                        let raw_name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        let name = if !raw_name.is_empty() {
                            raw_name.to_string()
                        } else if !query.is_empty() {
                            query.clone()
                        } else {
                            scope.clone()
                        };
                        Some((id.to_string(), name, query, scope))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let active_pinned = if raw_pinned_id.is_empty() {
            None
        } else {
            pinned_items
                .iter()
                .find(|(id, _, _, _)| id == &raw_pinned_id)
                .cloned()
        };
        let active_cat_id: Option<&'static str> = if active_pinned.is_some() {
            None
        } else {
            Some(fallback_cat)
        };
        let is_non_default = active_pinned.is_some() || active_cat_id != Some("all");

        let active_badge_text = if let Some((_, ref pname, _, _)) = active_pinned {
            i18n::tr_zh_fmt_str("常用搜索 · {{name}}", &[("name", pname.as_str())])
        } else {
            let cid = active_cat_id.unwrap_or("all");
            DEFAULT_SCOPE_CATEGORIES
                .iter()
                .find(|(id, _, _, _)| *id == cid)
                .map(|(_, lk, zh, en)| i18n::t_or_str(lk, zh, en))
                .unwrap_or_else(|| i18n::t_or_str("", "全部（默认）", "All (Default)"))
        };

        let pinned_count = pinned_items.len();

        elevated_card(pal)
            .p(px(15.0))
            .gap(px(11.0))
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
                            .gap(px(2.5))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        lucide_svg("layers", 15.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t_or(
                                                "",
                                                "呼出搜索默认范围",
                                                "Default Search Scope on Open",
                                            )),
                                    )
                                    .child(micro_tag(active_badge_text, is_non_default, pal)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "热键无参呼出且输入框为空时自动进入该分类或常用搜索；右键限定目录或留有未清空输入时不会覆盖",
                                        "Applied on bare hotkey launch when input is empty; explicit folder context or existing query is always preserved",
                                    )),
                            ),
                    )
                    .when(is_non_default, |r| {
                        r.child(
                            std_button(
                                "srch-def-scope-reset",
                                i18n::tr_zh_str("恢复默认"),
                                BTN_H_COMPACT,
                            )
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let dom = this
                                    .domains
                                    .entry("search".into())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "defaultCategory", json!("all"));
                                write_dotted_value(dom, "defaultPinnedSearchId", json!(""));
                                write_dotted_value(
                                    dom,
                                    "uiPreferences.defaultCategory",
                                    json!("all"),
                                );
                                write_dotted_value(
                                    dom,
                                    "uiPreferences.defaultPinnedSearchId",
                                    json!(""),
                                );
                                this.invoke_host_action_and_refresh(
                                    "search.saveSettings",
                                    json!({
                                        "defaultCategory": "all",
                                        "defaultPinnedSearchId": "",
                                        "uiPreferences": {
                                            "defaultCategory": "all",
                                            "defaultPinnedSearchId": "",
                                        }
                                    }),
                                    i18n::t_or_str(
                                        "",
                                        "已恢复呼出默认范围为「全部（默认）」",
                                        "Reset default search scope to All (Default)",
                                    ),
                                    "search",
                                    cx,
                                );
                            })),
                        )
                    }),
            )
            // 分组一：内置分类
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start_dir()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "内置分类", "Built-in Categories")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(DEFAULT_SCOPE_CATEGORIES.iter().map(|&(cid, lk, zh, en)| {
                                let selected = active_cat_id == Some(cid);
                                let lbl = i18n::t_or_str(lk, zh, en);
                                let lbl_toast = lbl.clone();
                                selectable_chip(
                                    SharedString::from(format!("srch-def-cat-chip-{cid}")),
                                    lbl,
                                    selected,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dom = this
                                        .domains
                                        .entry("search".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "defaultCategory", json!(cid));
                                    write_dotted_value(dom, "defaultPinnedSearchId", json!(""));
                                    write_dotted_value(
                                        dom,
                                        "uiPreferences.defaultCategory",
                                        json!(cid),
                                    );
                                    write_dotted_value(
                                        dom,
                                        "uiPreferences.defaultPinnedSearchId",
                                        json!(""),
                                    );
                                    let toast = i18n::tr_zh_fmt_str(
                                        "已将呼出默认范围设为「{{name}}」",
                                        &[("name", lbl_toast.as_str())],
                                    );
                                    this.invoke_host_action_and_refresh(
                                        "search.saveSettings",
                                        json!({
                                            "defaultCategory": cid,
                                            "defaultPinnedSearchId": "",
                                            "uiPreferences": {
                                                "defaultCategory": cid,
                                                "defaultPinnedSearchId": "",
                                            }
                                        }),
                                        toast,
                                        "search",
                                        cx,
                                    );
                                }))
                            })),
                    ),
            )
            .child(flat_divider(pal))
            // 分组二：已保存常用搜索
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start_dir()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                lucide_svg("star", 13.0)
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("常用搜索")),
                            )
                            .when(pinned_count > 0, |r| {
                                r.child(micro_tag(
                                    ltr_isolate(&pinned_count.to_string()).to_string(),
                                    active_pinned.is_some(),
                                    pal,
                                ))
                            }),
                    )
                    .child(if pinned_items.is_empty() {
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "尚未保存常用搜索：在搜索窗口点击顶栏星标收藏常用条件后，即可在此设为呼出默认范围",
                                "No pinned searches yet: star a saved search in the Search window to select it as your default scope here",
                            ))
                            .into_any_element()
                    } else {
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(pinned_items.into_iter().enumerate().map(
                                |(idx, (pid, pname, pquery, pscope))| {
                                    let selected = active_pinned
                                        .as_ref()
                                        .is_some_and(|(aid, _, _, _)| aid == &pid);
                                    let chip_lbl = i18n::tr_zh_fmt_str(
                                        "常用搜索 · {{name}}",
                                        &[("name", pname.as_str())],
                                    );
                                    let tip_text = {
                                        let mut parts = Vec::new();
                                        if !pscope.is_empty() {
                                            parts.push(pscope);
                                        }
                                        if !pquery.is_empty() {
                                            parts.push(pquery);
                                        }
                                        if parts.is_empty() {
                                            chip_lbl.clone()
                                        } else {
                                            format!("{pname} ({})", parts.join(" · "))
                                        }
                                    };
                                    let tip_ss = SharedString::from(tip_text);
                                    let pid_clk = pid.clone();
                                    let pname_clk = pname.clone();
                                    selectable_chip(
                                        SharedString::from(format!("srch-def-pin-chip-{idx}")),
                                        chip_lbl,
                                        selected,
                                        pal,
                                    )
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_ss.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("search".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            dom,
                                            "defaultPinnedSearchId",
                                            json!(&pid_clk),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "uiPreferences.defaultPinnedSearchId",
                                            json!(&pid_clk),
                                        );
                                        let toast = i18n::tr_zh_fmt_str(
                                            "已将呼出默认范围设为常用搜索「{{name}}」",
                                            &[("name", pname_clk.as_str())],
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "search.saveSettings",
                                            json!({
                                                "defaultPinnedSearchId": &pid_clk,
                                                "uiPreferences": {
                                                    "defaultPinnedSearchId": &pid_clk,
                                                }
                                            }),
                                            toast,
                                            "search",
                                            cx,
                                        );
                                    }))
                                },
                            ))
                            .into_any_element()
                    }),
            )
    }

}
