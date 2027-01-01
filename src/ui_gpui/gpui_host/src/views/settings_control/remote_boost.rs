// ─────────────────────────────────────────────────────────────────────────────
// settings_control/remote_boost.rs — 远程控制增强（热键直通隧道 / 输入法净化）工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::collapsible_section_card;
use tools3000_settings_model::SettingsViewMode;

/// 远程控制默认 22 项常见客户端进程兜底名单（对齐 `t3k_hooks::remote_master::DEFAULT_REMOTE_TARGET_PROCESSES`）
pub(super) const DEFAULT_REMOTE_PROCESSES: &[&str] = &[
    "mstsc.exe",
    "msrdc.exe",
    "msrdcw.exe",
    "ToDesk.exe",
    "SunloginClient.exe",
    "AnyDesk.exe",
    "RustDesk.exe",
    "TeamViewer.exe",
    "tv_w32.exe",
    "vncviewer.exe",
    "parsec.exe",
    "parsecd.exe",
    "Splashtop.exe",
    "UltraViewer_Desktop.exe",
    "vmware.exe",
    "vmware-vmx.exe",
    "vmware-remotemks.exe",
    "VirtualBoxVM.exe",
    "vmconnect.exe",
    "uuremote.exe",
    "Moonlight.exe",
    "GameViewer.exe",
];

/// 远程控制默认 11 项受管窗口类名兜底名单（对齐 `t3k_hooks::remote_master::DEFAULT_REMOTE_TARGET_CLASSES`）
pub(super) const DEFAULT_REMOTE_CLASSES: &[&str] = &[
    "TSSHELLWND",
    "TscShellContainerClass",
    "IHWindowClass",
    "OPContainerClass",
    "SunloginMain",
    "SunloginRemote",
    "ToDesk_Main",
    "ToDesk_Remote",
    "anydesk",
    "RustDesk",
    "TeamViewer",
];

/// 远程控制 7 枚系统透传热键展示清单
pub(super) const REMOTE_TUNNEL_HOTKEYS: &[(&str, &str)] = &[
    ("Win", "开始菜单"),
    ("Win+R", "运行框"),
    ("Win+E", "资源管理器"),
    ("Win+D", "显示桌面"),
    ("Win+X", "高级菜单"),
    ("Alt+Tab", "切换窗口"),
    ("Ctrl+Shift+Esc", "任务管理器"),
];


/// 远控进程名标准化（自动补全 `.exe` 后缀，例如 `moonlight` -> `moonlight.exe`）
pub(super) fn normalize_remote_process_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    let clean = s.trim();
    if clean.is_empty() {
        return String::new();
    }
    if clean.contains('.') {
        clean.to_string()
    } else {
        format!("{clean}.exe")
    }
}


impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 10. 远程控制增强 (remote_boost) — 双采准星 / 内置 28 项折叠胶囊 / 3 处二次确认 / 克制中文态
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_remote_boost_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let cls_inp = self.get_or_create_input(
            "rem-cls-input",
            &i18n::tr_zh_str("输入受管远程窗口类名（如 TSSHELLWND / RustDesk / ToDesk_Remote）..."),
            window,
            cx,
        );
        let cls_inp_for_add = cls_inp.clone();

        let rdom = self.domains.get("remote");
        let is_remote_fg = self
            .remote_state
            .get("isRemoteForeground")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_proc = self
            .remote_state
            .get("activeProcess")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let ime_sanitized = self
            .remote_state
            .get("imeSanitized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tunnel_enabled = rdom
            .and_then(|v| v.get("hotkeyTunnelEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 读取 targetProcesses（若为空则兜底 18 项常见远控客户端）
        let raw_procs: Vec<String> = rdom
            .and_then(|v| v.get("targetProcesses"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let procs_using_default = raw_procs.is_empty();
        let target_procs: Vec<String> = if procs_using_default {
            DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
        } else {
            raw_procs
        };

        // 读取 targetClasses（若为空则兜底 10 项默认受管远程窗口类名）
        let raw_classes: Vec<String> = rdom
            .and_then(|v| v.get("targetClasses"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let classes_using_default = raw_classes.is_empty();
        let target_classes: Vec<String> = if classes_using_default {
            DEFAULT_REMOTE_CLASSES.iter().map(|s| (*s).to_string()).collect()
        } else {
            raw_classes
        };

        // 将受管名单拆分为「内置默认」与「用户自定义」：28 款内置项默认折叠，自定义项始终直显
        let mut builtin_procs: Vec<String> = Vec::new();
        let mut custom_procs: Vec<String> = Vec::new();
        for p in &target_procs {
            if DEFAULT_REMOTE_PROCESSES.iter().any(|d| d.eq_ignore_ascii_case(p)) {
                builtin_procs.push(p.clone());
            } else {
                custom_procs.push(p.clone());
            }
        }
        let mut builtin_classes: Vec<String> = Vec::new();
        let mut custom_classes: Vec<String> = Vec::new();
        for c in &target_classes {
            if DEFAULT_REMOTE_CLASSES.iter().any(|d| d.eq_ignore_ascii_case(c)) {
                builtin_classes.push(c.clone());
            } else {
                custom_classes.push(c.clone());
            }
        }
        let builtin_total = builtin_procs.len() + builtin_classes.len();
        let builtin_expanded = *self.ui_flags.get("rem_builtin_expanded").unwrap_or(&false);
        let custom_adapt_total = custom_procs.len() + custom_classes.len();
        let custom_adapt_expanded = self
            .ui_flags
            .get("rem_custom_adapt_exp")
            .copied()
            .unwrap_or(matches!(self.view_mode, SettingsViewMode::Advanced));

        let procs_for_add = target_procs.clone();
        let procs_for_del_builtin = target_procs.clone();
        let procs_for_del_custom = target_procs.clone();
        let classes_for_add = target_classes.clone();
        let classes_for_del_builtin = target_classes.clone();
        let classes_for_del_custom = target_classes.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 远控实时会话护航状态卡（克制清晰中文状态 + 7 透传系统热键徽标 + 一键卡键急救 + 二次确认恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("远程桌面会话实时护航状态")),
                                            )
                                            .child(if is_remote_fg {
                                                pulsing_status_pill(
                                                    "rem-fg-active",
                                                    pal.success,
                                                    if active_proc.is_empty() {
                                                        i18n::tr_zh_str("远控会话护航中")
                                                    } else {
                                                        i18n::tr_zh_fmt_str("远控会话护航中 · {{active_proc}}", &[("active_proc", &active_proc.to_string())])
                                                    },
                                                    pal,
                                                )
                                            } else {
                                                calm_dot_badge(
                                                    i18n::tr_zh_str("未检测到远控前台 · 静默待机"),
                                                    pal.text_muted,
                                                    pal,
                                                )
                                            })
                                            .when(ime_sanitized, |r| {
                                                r.child(calm_dot_badge(
                                                    i18n::tr_zh_str("本地输入法已切纯英文"),
                                                    pal.accent,
                                                    pal,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(if ime_sanitized {
                                                i18n::tr_zh_str("当前已自动切换本机为纯英文键盘布局，防止本机中文输入法抢夺远端快捷键与键位")
                                            } else {
                                                i18n::tr_zh_str("切入任意受管远控窗口后将自动激活热键直通隧道，并在切回本地时自动净化输入法状态")
                                            }),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("rem-emergency-flush", i18n::tr_zh_str("一键释放卡键急救"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("zap"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "remote.emergencyFlush",
                                                    json!({}),
                                                    i18n::tr_zh_str("已执行一键卡键冲刷，所有卡死修饰键与输入法状态已释放"),
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("rem-refresh-state", i18n::tr_zh_str("刷新状态"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_domain_for_page("remote_boost", cx);
                                                this.toast_text = Some((i18n::tr_zh_str("已刷新远程会话实时状态"), false));
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("rem-reset-defaults", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认恢复远程控制默认配置"),
                                                    i18n::tr_zh_str("将把远程控制增强的所有开关、热键以及客户端进程/窗口类名名单全部恢复为出厂默认值，自定义名单将被清空。确定继续？"),
                                                    i18n::tr_zh_str("确认恢复默认"),
                                                    true,
                                                    "remote.resetDefaults",
                                                    json!({}),
                                                    i18n::tr_zh_str("已恢复远程控制增强默认名单与参数"),
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 7 枚系统热键透传可视化徽标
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
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("远控直通透传系统热键清单 (7 项)")),
                                    )
                                    .child(micro_tag(
                                        if tunnel_enabled {
                                            i18n::tr_zh_str("隧道已启用 · 直达远端")
                                        } else {
                                            i18n::tr_zh_str("隧道已暂停")
                                        },
                                        tunnel_enabled,
                                        pal,
                                    )),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(REMOTE_TUNNEL_HOTKEYS.iter().map(|(hk, desc)| {
                                        h_dir()
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(if tunnel_enabled {
                                                pal.border_subtle
                                            } else {
                                                pal.border_hairline
                                            })
                                            .child(kbd_combo(hk, pal))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str(desc)),
                                            )
                                    })),
                            ),
                    ),
            )
            // 2. 屏幕准星双采远控窗口 + 内置 28 款支持清单可展开折叠胶囊
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("远控目标快速采集与内置支持清单")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "使用屏幕准星点击任意远控画布窗口，自动采集进程名与窗口类名写入白名单",
                                                "Click any remote desktop canvas with the crosshair to capture process & window class",
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("rem-dual-screen-pick", i18n::tr_zh_str("屏幕准星双采远控窗口"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_native_screen_window_pick("remote_dual", cx);
                                            })),
                                    )
                                    .child(
                                        std_button("rem-winpicker-proc", i18n::tr_zh_str("从运行窗口选择进程"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("app-window"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "remote_proc",
                                                    i18n::tr_zh_str("选择远控客户端进程"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 高雅可展开折叠胶囊：默认折叠 28 项内置进程与窗口类名，彻底消除芯片瀑布轰炸
                    .child(
                        h_dir()
                            .id("rem-builtin-toggle-capsule")
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if builtin_expanded {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                            .cursor_pointer()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_flags
                                    .insert("rem_builtin_expanded".into(), !builtin_expanded);
                                cx.notify();
                            }))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("shield", 14.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-builtin-capsule-lbl",
                                            if builtin_expanded {
                                                i18n::tr_zh_fmt_str(
                                                    "内置支持 {{count}} 款远控客户端与窗口类名 · 点击收起明细",
                                                    &[("count", &builtin_total.to_string())],
                                                )
                                            } else {
                                                i18n::tr_zh_fmt_str(
                                                    "内置支持 {{count}} 款远控客户端与窗口类名 · 点击查看明细",
                                                    &[("count", &builtin_total.to_string())],
                                                )
                                            },
                                            12.4,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str("{{count}} 进程 / {{count_2}} 类名", &[("count", &format!("{}", builtin_procs.len())), ("count_2", &format!("{}", builtin_classes.len()))]),
                                        false,
                                        pal,
                                    ))
                                    .child(
                                        lucide_svg(
                                            if builtin_expanded {
                                                "chevron-up"
                                            } else {
                                                "chevron-down"
                                            },
                                            14.0,
                                        )
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted),
                                    ),
                            ),
                    )
                    .when(builtin_expanded, |card| {
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_fmt_str("内置远控客户端进程 ({{count}})", &[("count", &format!("{}", builtin_procs.len()))])),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(builtin_procs.into_iter().enumerate().map(|(i, proc_name)| {
                                                    let p_rm = proc_name.clone();
                                                    let list_now = procs_for_del_builtin.clone();
                                                    h_dir()
                                                        .max_w(px(260.0))
                                                        .min_w_0()
                                                        .when(is_rtl(), |d| d.pl(px(4.0)).pr(px(9.0)))
                                                        .when(!is_rtl(), |d| d.pl(px(9.0)).pr(px(4.0)))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(app_icon_badge(
                                                            get_cached_process_icon(&proc_name),
                                                            "monitor",
                                                            16.0,
                                                            pal.text_muted,
                                                        ))
                                                        .child(truncated_text_with_tooltip(
                                                            SharedString::from(format!("rem-bproc-lbl-{i}")),
                                                            proc_name,
                                                            12.0,
                                                            FontWeight::MEDIUM,
                                                            pal.text_primary,
                                                        ))
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-bproc-del-{i}")),
                                                                "x",
                                                                i18n::tr_zh_str("移出受管进程名单"),
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetProcesses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetProcesses": next }),
                                                                    i18n::tr_zh_fmt_str("已移除远控进程：{{p_rm}}", &[("p_rm", &p_rm.to_string())]),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        ),
                                )
                                .child(flat_divider(pal))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_fmt_str("内置远控窗口类名 ({{count}})", &[("count", &format!("{}", builtin_classes.len()))])),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(builtin_classes.into_iter().enumerate().map(|(i, cls_name)| {
                                                    let c_rm = cls_name.clone();
                                                    let list_now = classes_for_del_builtin.clone();
                                                    h_dir()
                                                        .max_w(px(260.0))
                                                        .min_w_0()
                                                        .when(is_rtl(), |d| d.pl(px(4.0)).pr(px(6.0)))
                                                        .when(!is_rtl(), |d| d.pl(px(6.0)).pr(px(4.0)))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!("rem-bcls-lbl-{i}")),
                                                                cls_name,
                                                                11.8,
                                                                FontWeight::MEDIUM,
                                                                pal.text_primary,
                                                            )
                                                            .px(px(6.0))
                                                            .py(px(1.5))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .font_family(cached_mono_font_family()),
                                                        )
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-bcls-del-{i}")),
                                                                "x",
                                                                i18n::tr_zh_str("移除此窗口类名"),
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetClasses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetClasses": next }),
                                                                    i18n::tr_zh_fmt_str("已移除受管窗口类名：{{c_rm}}", &[("c_rm", &c_rm.to_string())]),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            // 3. 可折叠「自定义远控适配」（默认折叠，仅高级/手动展开可见，合并自定义进程与窗口类名）
            .child({
                let adapt_body: Option<AnyElement> = if custom_adapt_expanded {
                    Some(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(16.0))
                            .gap(px(14.0))
                            // 3.1 自定义远控客户端进程
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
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
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(i18n::tr_zh_fmt_str("自定义远控客户端进程 ({{count}})", &[("count", &format!("{}", custom_procs.len()))])),
                                                    )
                                                    .child(micro_tag(
                                                        i18n::tr_zh_fmt_str("总生效 {{count}} 项", &[("count", &format!("{}", target_procs.len()))]),
                                                        false,
                                                        pal,
                                                    )),
                                            )
                                            .child({
                                                let proc_cnt_s = DEFAULT_REMOTE_PROCESSES.len().to_string();
                                                let btn_lbl = fmt_bilingual(
                                                    "恢复 {{count}} 项默认进程",
                                                    "Restore {{count}} Default Processes",
                                                    &[("count", &proc_cnt_s)],
                                                );
                                                let confirm_desc = fmt_bilingual(
                                                    "将把受管远控客户端进程重置为内置 {{count}} 款默认名单，您手动添加的自定义进程将被移除。确定继续？",
                                                    "Reset managed remote processes to the {{count}} built-in defaults? Custom entries will be removed.",
                                                    &[("count", &proc_cnt_s)],
                                                );
                                                let done_toast = fmt_bilingual(
                                                    "已恢复 {{count}} 项默认远控客户端进程名单",
                                                    "Restored {{count}} default remote client processes",
                                                    &[("count", &proc_cnt_s)],
                                                );
                                                std_button("rem-reset-procs", btn_lbl, BTN_H_COMPACT)
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let defs: Vec<String> = DEFAULT_REMOTE_PROCESSES
                                                            .iter()
                                                            .map(|s| (*s).to_string())
                                                            .collect();
                                                        this.open_confirm_modal(
                                                            i18n::tr_zh_str("确认恢复默认远控进程名单"),
                                                            confirm_desc.clone(),
                                                            i18n::tr_zh_str("确认恢复"),
                                                            true,
                                                            "remote.updateSettings",
                                                            json!({ "targetProcesses": defs }),
                                                            done_toast.clone(),
                                                            "remote_boost",
                                                            cx,
                                                        );
                                                    }))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .when(is_narrow, |d| d.flex_col())
                                            .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::RemoteProc), BTN_H_STANDARD).cleanable(true)),
                                            )
                                            .child(
                                                std_button("rem-add-proc", i18n::tr_zh_str("添加远控进程"), BTN_H_STANDARD)
                                                    .flex_shrink_0()
                                                    .primary()
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let norm = normalize_remote_process_name(
                                                            &this.lazy_input(super::LazyInputSlot::RemoteProc).read(cx).value(),
                                                        );
                                                        if norm.is_empty() {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("请输入远控客户端进程名（如 moonlight 或 RustDesk.exe）"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let mut next = procs_for_add.clone();
                                                        if next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_fmt_str("进程 {{norm}} 已在受管名单中", &[("norm", &norm.to_string())]),
                                                                false,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        next.push(norm.clone());
                                                        this.lazy_input(super::LazyInputSlot::RemoteProc)
                                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                                        let dom = this
                                                            .domains
                                                            .entry("remote".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "targetProcesses", json!(next));
                                                        this.invoke_host_action_and_refresh(
                                                            "remote.updateSettings",
                                                            json!({ "targetProcesses": next }),
                                                            i18n::tr_zh_fmt_str("已添加远控进程：{{norm}}", &[("norm", &norm.to_string())]),
                                                            "remote_boost",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!custom_procs.is_empty(), |card| {
                                        card.child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(7.0))
                                                .flex_wrap()
                                                .children(custom_procs.into_iter().enumerate().map(|(i, proc_name)| {
                                                    let p_rm = proc_name.clone();
                                                    let list_now = procs_for_del_custom.clone();
                                                    h_dir()
                                                        .max_w(px(280.0))
                                                        .min_w_0()
                                                        .when(is_rtl(), |d| d.pl(px(4.0)).pr(px(9.0)))
                                                        .when(!is_rtl(), |d| d.pl(px(9.0)).pr(px(4.0)))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .child(app_icon_badge(
                                                            get_cached_process_icon(&proc_name),
                                                            "monitor",
                                                            16.0,
                                                            pal.accent_text,
                                                        ))
                                                        .child(truncated_text_with_tooltip(
                                                            SharedString::from(format!("rem-cproc-lbl-{i}")),
                                                            proc_name,
                                                            12.2,
                                                            FontWeight::SEMIBOLD,
                                                            pal.accent_text,
                                                        ))
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-proc-del-{i}")),
                                                                "x",
                                                                i18n::tr_zh_str("移除此自定义进程"),
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetProcesses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetProcesses": next }),
                                                                    i18n::tr_zh_fmt_str("已移除远控进程：{{p_rm}}", &[("p_rm", &p_rm.to_string())]),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        )
                                    }),
                            )
                            .child(flat_divider(pal))
                            // 3.2 自定义受管远程窗口类名
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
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
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(i18n::tr_zh_fmt_str("自定义远控窗口类名 ({{count}})", &[("count", &format!("{}", custom_classes.len()))])),
                                                    )
                                                    .child(micro_tag(
                                                        i18n::tr_zh_fmt_str("总生效 {{count}} 项", &[("count", &format!("{}", target_classes.len()))]),
                                                        false,
                                                        pal,
                                                    )),
                                            )
                                            .child({
                                                let cls_cnt_s = DEFAULT_REMOTE_CLASSES.len().to_string();
                                                let btn_lbl = fmt_bilingual(
                                                    "恢复 {{count}} 项默认类名",
                                                    "Restore {{count}} Default Classes",
                                                    &[("count", &cls_cnt_s)],
                                                );
                                                let confirm_desc = fmt_bilingual(
                                                    "将把受管远程窗口类名重置为内置 {{count}} 项默认列表，您手动添加的自定义类名将被移除。确定继续？",
                                                    "Reset managed remote window classes to the {{count}} built-in defaults? Custom entries will be removed.",
                                                    &[("count", &cls_cnt_s)],
                                                );
                                                let done_toast = fmt_bilingual(
                                                    "已恢复 {{count}} 项默认远程窗口类名",
                                                    "Restored {{count}} default remote window classes",
                                                    &[("count", &cls_cnt_s)],
                                                );
                                                std_button("rem-reset-classes", btn_lbl, BTN_H_COMPACT)
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let defs: Vec<String> = DEFAULT_REMOTE_CLASSES
                                                            .iter()
                                                            .map(|s| (*s).to_string())
                                                            .collect();
                                                        this.open_confirm_modal(
                                                            i18n::tr_zh_str("确认恢复默认远控窗口类名"),
                                                            confirm_desc.clone(),
                                                            i18n::tr_zh_str("确认恢复"),
                                                            true,
                                                            "remote.updateSettings",
                                                            json!({ "targetClasses": defs }),
                                                            done_toast.clone(),
                                                            "remote_boost",
                                                            cx,
                                                        );
                                                    }))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .when(is_narrow, |d| d.flex_col())
                                            .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(t3k_input(&cls_inp, BTN_H_STANDARD).cleanable(true)),
                                            )
                                            .child(
                                                std_button("rem-add-cls", i18n::tr_zh_str("添加窗口类名"), BTN_H_STANDARD)
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let raw_c = cls_inp_for_add.read(cx).value().trim().to_string();
                                                        if raw_c.is_empty() {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("请输入要添加的 Win32 窗口类名（如 TSSHELLWND）"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let mut next = classes_for_add.clone();
                                                        if next.iter().any(|x| x.eq_ignore_ascii_case(&raw_c)) {
                                                            this.toast_text =
                                                                Some((i18n::tr_zh_fmt_str("窗口类名 {{raw_c}} 已存在", &[("raw_c", &raw_c.to_string())]), false));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        next.push(raw_c.clone());
                                                        cls_inp_for_add
                                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                                        let dom = this
                                                            .domains
                                                            .entry("remote".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "targetClasses", json!(next));
                                                        this.invoke_host_action_and_refresh(
                                                            "remote.updateSettings",
                                                            json!({ "targetClasses": next }),
                                                            i18n::tr_zh_fmt_str("已添加受管窗口类名：{{raw_c}}", &[("raw_c", &raw_c.to_string())]),
                                                            "remote_boost",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!custom_classes.is_empty(), |card| {
                                        card.child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(7.0))
                                                .flex_wrap()
                                                .children(custom_classes.into_iter().enumerate().map(|(i, cls_name)| {
                                                    let c_rm = cls_name.clone();
                                                    let list_now = classes_for_del_custom.clone();
                                                    h_dir()
                                                        .max_w(px(280.0))
                                                        .min_w_0()
                                                        .when(is_rtl(), |d| d.pl(px(4.0)).pr(px(6.0)))
                                                        .when(!is_rtl(), |d| d.pl(px(6.0)).pr(px(4.0)))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!("rem-ccls-lbl-{i}")),
                                                                cls_name,
                                                                11.8,
                                                                FontWeight::SEMIBOLD,
                                                                pal.accent_text,
                                                            )
                                                            .px(px(6.0))
                                                            .py(px(1.5))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.surface_bg)
                                                            .font_family(cached_mono_font_family()),
                                                        )
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-cls-del-{i}")),
                                                                "x",
                                                                i18n::tr_zh_str("移除此自定义窗口类名"),
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetClasses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetClasses": next }),
                                                                    i18n::tr_zh_fmt_str("已移除受管窗口类名：{{c_rm}}", &[("c_rm", &c_rm.to_string())]),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    )
                } else {
                    None
                };

                collapsible_section_card(
                    "rem-custom-adapt-toggle",
                    "sliders-horizontal",
                    i18n::t_or("", "自定义远控适配", "Custom Remote App Overrides"),
                    Some(i18n::t_or(
                        "",
                        "追加非内置远控软件进程名或 Win32 窗口类名（内置 28 款已开箱支持）",
                        "Add extra remote desktop processes or Win32 window classes beyond the 28 built-in apps",
                    )),
                    Some(SharedString::from(fmt_bilingual(
                        "自定义 {{count}} 项",
                        "{{count}} custom",
                        &[("count", &custom_adapt_total.to_string())],
                    ))),
                    custom_adapt_expanded,
                    pal,
                    cx.listener(move |this, _, _, cx| {
                        this.ui_flags
                            .insert("rem_custom_adapt_exp".into(), !custom_adapt_expanded);
                        cx.notify();
                    }),
                    adapt_body,
                )
            })
    }
}

#[cfg(test)]
mod remote_boost_defaults_tests {
    use super::*;

    #[test]
    fn default_remote_lists_match_hooks_ssot_counts_and_entries() {
        assert_eq!(DEFAULT_REMOTE_PROCESSES.len(), 22);
        assert_eq!(DEFAULT_REMOTE_CLASSES.len(), 11);
        for required_proc in ["tv_w32.exe", "parsecd.exe", "vmware-remotemks.exe", "GameViewer.exe"] {
            assert!(
                DEFAULT_REMOTE_PROCESSES.contains(&required_proc),
                "missing default remote process: {required_proc}"
            );
        }
        assert!(DEFAULT_REMOTE_CLASSES.contains(&"TscShellContainerClass"));
    }
}
