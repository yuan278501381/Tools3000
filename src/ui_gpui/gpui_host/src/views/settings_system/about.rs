// ─────────────────────────────────────────────────────────────────────────────
// settings_system/about.rs — 关于与开源信息工作台 (about)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(crate) fn format_update_error_message_with_detail(
    upd_error_raw: &str,
    detail_raw: &str,
) -> String {
    let err = upd_error_raw.trim();
    let detail = detail_raw.trim();
    if err == "signatureInvalid" {
        return match detail {
            "target_no_signature" => i18n::tr_zh_str("新版本安装包暂未携带可校验签名（已自动停止重复下载），请点击「前往发布页手动下载」覆盖安装一次，个人配置将完整保留。"),
            "host_trusted_downgrade_blocked" => i18n::tr_zh_str("安全策略已拦截：当前版本受公信证书保护，禁止自动降级安装未签名包（已停止重复下载）。"),
            "ed25519_invalid" | "ed25519_key_unknown" => i18n::tr_zh_str("官方发布签名校验未通过（已自动停止重复下载），请前往 GitHub 官方发布页核实后手动下载。"),
            _ => i18n::tr_zh_str("安装包数字签名校验未通过（常见于旧版跨证书升级），请点击右侧「打开发布页」手动下载覆盖安装一次，所有个人配置将完整保留。"),
        };
    }
    match err {
        "signatureFetchFailed" => i18n::tr_zh_str("安装包已完整下载并保留，拉取官方签名文件时网络超时，请点击「重试下载」秒速补验（无需重新下载）。"),
        "checksumMismatch" => i18n::tr_zh_str("安装包 SHA-256 完整性校验未通过，出于安全已自动丢弃临时文件，请点击重试下载或前往 GitHub 手动获取。"),
        "downloadFailed" => i18n::tr_zh_str("安装包下载中断或网络超时，请检查网络连接后点击「重试下载」。"),
        "rateLimited" => i18n::tr_zh_str("GitHub 发布接口短时间请求频率受限，请稍候片刻再检查更新。"),
        other if !other.is_empty() => i18n::tr_zh_fmt_str("更新过程发生异常：{{other}}", &[("other", other)]),
        _ => String::new(),
    }
}

#[cfg(test)]
pub(crate) fn format_update_error_message(upd_error_raw: &str) -> String {
    format_update_error_message_with_detail(upd_error_raw, "")
}

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 关于与开源信息工作台 (about) — 一体化极简品牌更新主卡 + Inset Grouped 清单 + 折叠技术栈
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_about_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let app_ver = self
            .system_info
            .get("appVersion")
            .or_else(|| self.system_info.get("version"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"))
            .to_string();
        let build_date = self
            .system_info
            .get("buildDate")
            .and_then(Value::as_str)
            .unwrap_or("2026")
            .to_string();
        let runtime_arch = self
            .system_info
            .get("cpuArch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|arch| {
                arch.eq_ignore_ascii_case("x64")
                    || arch.eq_ignore_ascii_case("ARM64")
                    || arch.eq_ignore_ascii_case("x86")
            })
            .map(|arch| {
                if arch.eq_ignore_ascii_case("ARM64") {
                    "ARM64"
                } else if arch.eq_ignore_ascii_case("x86") {
                    "x86"
                } else {
                    "x64"
                }
            })
            .unwrap_or("unknown");
        let runtime_arch_badge = if runtime_arch == "unknown" {
            i18n::tr_zh_str("Windows 架构检测中")
        } else {
            format!("Windows {runtime_arch}")
        };
        let is_portable = self
            .update_state
            .get("isPortable")
            .and_then(Value::as_bool)
            .or_else(|| self.system_info.get("isPortable").and_then(Value::as_bool))
            .unwrap_or(false);

        // 严格对齐 UpdateChecker.cpp 更新通道状态机，100% 消灭裸英文枚举
        let upd_status_raw = self
            .update_state
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("idle");
        let has_update = self
            .update_state
            .get("hasUpdate")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ready_flag = self
            .update_state
            .get("readyToInstall")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let latest_ver = self
            .update_state
            .get("latestVersion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let latest_ver_clean = latest_ver.trim_start_matches(['v', 'V']).to_string();
        let release_url = self
            .update_state
            .get("releaseUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("https://github.com/yuan278501381/tools3000/releases")
            .to_string();
        let asset_size = self.update_state.get("assetSize").and_then(Value::as_u64).unwrap_or(0);
        let downloaded_bytes = self
            .update_state
            .get("downloadedBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let progress_pct = self
            .update_state
            .get("progress")
            .and_then(Value::as_f64)
            .map(|p| if p <= 1.0 && p > 0.0 { p * 100.0 } else { p })
            .or_else(|| {
                if asset_size > 0 {
                    Some((downloaded_bytes as f64 / asset_size as f64) * 100.0)
                } else {
                    None
                }
            })
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let upd_error_raw = self
            .update_state
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let upd_verify_detail = self
            .update_state
            .get("verificationDetail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let manual_upgrade_recommended = self
            .update_state
            .get("manualUpgradeRecommended")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || upd_error_raw == "signatureInvalid";
        let blocked_latest_ver = self
            .update_state
            .get("blockedLatestVersion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_string();
        let blocked_latest_url = self
            .update_state
            .get("blockedLatestReleaseUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&release_url)
            .to_string();

        let dismissed_flag = self
            .update_state
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dismissed_ver = self
            .update_state
            .get("dismissedVersion")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches(['v', 'V']).to_string())
            .unwrap_or_else(|| latest_ver_clean.clone());

        let is_ready = upd_status_raw.eq_ignore_ascii_case("readyToInstall") || ready_flag;
        let is_downloading = upd_status_raw.eq_ignore_ascii_case("downloading");
        let is_checking = upd_status_raw.eq_ignore_ascii_case("checking");
        let is_error = upd_status_raw.eq_ignore_ascii_case("error") || !upd_error_raw.is_empty();
        let is_dismissed = (upd_status_raw.eq_ignore_ascii_case("dismissed") || dismissed_flag)
            && !is_ready
            && !is_downloading
            && !is_checking;
        let is_available = (upd_status_raw.eq_ignore_ascii_case("available") || has_update)
            && !is_ready
            && !is_downloading
            && !is_dismissed;
        let is_up_to_date = upd_status_raw.eq_ignore_ascii_case("upToDate") && !is_dismissed;
        let is_unavailable = upd_status_raw.eq_ignore_ascii_case("unavailable");

        let current_is_prerelease =
            update_channel::is_current_runtime_prerelease(&self.update_state, &self.system_info);
        let latest_is_prerelease = update_channel::is_latest_update_prerelease(&self.update_state);
        let beta_enabled = update_channel::is_beta_channel_enabled(&self.domains, &self.update_state);
        let stable_ver_clean = update_channel::resolve_stable_latest_version_clean(&self.update_state);
        let stable_release_url = update_channel::resolve_stable_release_url(&self.update_state);
        let pre_upgrade_backup_dir = self
            .update_state
            .get("preUpgradeBackupDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let upd_error_zh = format_update_error_message_with_detail(upd_error_raw, upd_verify_detail);

        let show_upd_strip = is_ready
            || is_downloading
            || is_checking
            || is_error
            || is_dismissed
            || is_available
            || is_up_to_date
            || is_unavailable;

        let edition_label = if is_portable {
            i18n::tr_zh_str("便携版")
        } else {
            i18n::tr_zh_str("标准安装版")
        };
        let meta_subtitle = fmt_bilingual(
            "v{{ver}} · {{edition}} · 构建 {{date}}",
            "v{{ver}} · {{edition}} · Build {{date}}",
            &[
                ("ver", &app_ver),
                ("edition", &edition_label),
                ("date", &build_date),
            ],
        );

        let stack_open = self.ui_flags.get("about_stack_open").copied().unwrap_or(false);
        let rel_url_top = release_url.clone();
        let rel_url_manual = release_url.clone();
        let rel_url_strip = release_url.clone();
        let rel_url_blocked = blocked_latest_url.clone();

        // 主卡右侧垂直居中智能主动作按钮（完整承接更新状态机）
        let primary_update_cta = if is_ready {
            std_button(
                "about-install-upd",
                i18n::t_or("", "立即重启安装", "Restart & Install"),
                BTN_H_STANDARD,
            )
            .primary()
            .icon(t3k_btn_icon("power"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke_host_action(
                    "app.installUpdate",
                    json!({}),
                    i18n::tr_zh_str("正在启动已校验的安装包并重启 Tools3000..."),
                    cx,
                );
            }))
        } else if is_downloading {
            std_button(
                "about-dl-progress",
                fmt_bilingual(
                    "正在下载 {{pct}}%",
                    "Downloading {{pct}}%",
                    &[("pct", &format!("{progress_pct:.0}"))],
                ),
                BTN_H_STANDARD,
            )
            .primary()
            .disabled(true)
            .loading(true)
            .loading_icon(t3k_btn_icon("loader-circle"))
        } else if is_checking {
            std_button("about-check-upd", i18n::tr_zh_str("正在检查..."), BTN_H_STANDARD)
                .outline()
                .disabled(true)
                .loading(true)
                .loading_icon(t3k_btn_icon("loader-circle"))
        } else if is_error && manual_upgrade_recommended {
            std_button(
                "about-open-rel-manual",
                i18n::tr_zh_str("前往发布页手动下载"),
                BTN_H_STANDARD,
            )
            .primary()
            .icon(t3k_btn_icon("external-link"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke_host_action(
                    "system.openUrl",
                    json!({ "url": rel_url_manual }),
                    i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                    cx,
                );
            }))
        } else if is_available && !is_error {
            std_button(
                "about-dl-upd",
                if is_portable {
                    i18n::tr_zh_str("下载便携包")
                } else {
                    i18n::t_or_str("", "立即更新", "Update Now")
                },
                BTN_H_STANDARD,
            )
            .primary()
            .icon(t3k_btn_icon("download"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke_host_action_and_refresh(
                    "app.downloadUpdate",
                    json!({}),
                    i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                    "about",
                    cx,
                );
            }))
        } else if is_error && (has_update || !latest_ver_clean.is_empty()) {
            std_button("about-dl-upd", i18n::tr_zh_str("重试下载"), BTN_H_STANDARD)
                .primary()
                .icon(t3k_btn_icon("download"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.invoke_host_action_and_refresh(
                        "app.downloadUpdate",
                        json!({}),
                        i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                        "about",
                        cx,
                    );
                }))
        } else if is_unavailable {
            std_button(
                "about-open-rel-top",
                i18n::t_or("", "打开下载页", "Open Downloads"),
                BTN_H_STANDARD,
            )
            .outline()
            .icon(t3k_btn_icon("external-link"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke_host_action(
                    "system.openUrl",
                    json!({ "url": rel_url_top }),
                    i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                    cx,
                );
            }))
        } else {
            std_button("about-check-upd", i18n::tr_zh_str("检查更新"), BTN_H_STANDARD)
                .outline()
                .icon(t3k_btn_icon("refresh-cw"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(obj) = this.update_state.as_object_mut() {
                        obj.insert("dismissed".into(), json!(false));
                        obj.insert("status".into(), json!("checking"));
                        obj.remove("error");
                    } else {
                        this.update_state = json!({ "status": "checking", "dismissed": false });
                    }
                    this.invoke_host_action_and_refresh(
                        "app.checkForUpdates",
                        json!({ "force": true }),
                        i18n::tr_zh_str("已向发布通道发起最新版本检查"),
                        "about",
                        cx,
                    );
                    cx.notify();
                }))
        };

        v_flex()
            .gap(px(14.0))
            // ── 1. 一体化极简品牌与更新主卡 ──
            .child(
                elevated_card(pal)
                    // 上半区：48×48 官方图标 + 品牌标题与精炼副标 + 右侧垂直居中主动作按钮
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(18.0))
                            .py(px(16.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(14.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(tools3000_brand_logo_framed(pal, 48.0, 32.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .child("Tools3000"),
                                            )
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
                                                            .tabular_nums()
                                                            .text_color(pal.text_secondary)
                                                            .text_start_dir()
                                                            .child(meta_subtitle),
                                                    )
                                                    .when(current_is_prerelease, |row| {
                                                        row.child(beta_capsule_badge(
                                                            "about-current-beta-badge",
                                                            pal,
                                                            Some(i18n::tr_zh("当前正在运行测试版构建")),
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(i18n::t_or(
                                                        "",
                                                        "面向 Windows 效率用户的零侵入原生桌面效率套件",
                                                        "Zero-intrusion native desktop productivity suite for Windows",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(h_dir().flex_shrink_0().items_center().child(primary_update_cta)),
                    )
                    // 中段：内联更新状态微条（仅在非空闲态呈现，完整承载下载进度、发现新版、失败重试、忽略恢复与已是最新）
                    .when(show_upd_strip, |card| {
                        let strip_bg = if is_error {
                            hex_alpha(0xEF4444, if pal.dark { 0x1A } else { 0x0C })
                        } else {
                            pal.surface_elevated
                        };
                        let open_rel_url = rel_url_strip.clone();
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(18.0))
                                .py(px(10.0))
                                .bg(strip_bg)
                                .border_t_1()
                                .border_color(pal.divider)
                                .gap(px(7.0))
                                .when(is_downloading, |col| {
                                    let dl_mb = downloaded_bytes as f64 / (1024.0 * 1024.0);
                                    let tot_mb = asset_size as f64 / (1024.0 * 1024.0);
                                    let ratio = (progress_pct / 100.0).clamp(0.02, 1.0) as f32;
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.0))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .child(lucide_svg("download", 14.0).text_color(pal.accent_text))
                                                    .when(latest_is_prerelease, |row| {
                                                        row.child(beta_capsule_badge("about-dl-beta-badge", pal, None))
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .tabular_nums()
                                                            .text_color(pal.text_secondary)
                                                            .text_start_dir()
                                                            .child(if asset_size > 0 {
                                                                i18n::tr_zh_fmt_str("正在后台下载并校验 SHA-256：{{dl_mb}} MB / {{tot_mb}} MB", &[("dl_mb", &format!("{:.1}", dl_mb)), ("tot_mb", &format!("{:.1}", tot_mb))])
                                                            } else {
                                                                i18n::tr_zh_str("正在从发布节点拉取新版本安装包...")
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .tabular_nums()
                                                    .text_color(pal.accent_text)
                                                    .child(format!("{progress_pct:.0}%")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(5.0))
                                            .rounded(px(99.0))
                                            .bg(pal.control_track)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .w(gpui_kit::relative(ratio))
                                                    .h_full()
                                                    .rounded(px(99.0))
                                                    .bg(pal.accent),
                                            ),
                                    )
                                })
                                .when(!is_downloading, |col| {
                                    let (ic_name, ic_col, msg_col, msg_text) = if is_error {
                                        let err = if upd_error_zh.is_empty() {
                                            i18n::t_or_str(
                                                "",
                                                "更新检查或下载失败，请检查网络连接后重试。",
                                                "Update check or download failed. Check network and retry.",
                                            )
                                        } else {
                                            upd_error_zh.clone()
                                        };
                                        ("circle-alert", pal.danger, pal.danger, err)
                                    } else if is_ready && !blocked_latest_ver.is_empty() {
                                        (
                                            "triangle-alert",
                                            pal.warning,
                                            pal.text_secondary,
                                            i18n::tr_zh_fmt_str(
                                                "当前已就绪可安装 v{{staged}}；检测到更新的 v{{latest}} 因签名策略变更已停止自动下载，建议直接手动覆盖安装 v{{latest}}。",
                                                &[("staged", &latest_ver_clean), ("latest", &blocked_latest_ver)],
                                            ),
                                        )
                                    } else if is_ready {
                                        (
                                            "check-circle-2",
                                            pal.success,
                                            pal.text_secondary,
                                            update_channel::format_ready_update_strip_message(
                                                &latest_ver_clean,
                                                latest_is_prerelease,
                                            ),
                                        )
                                    } else if is_dismissed {
                                        let txt = if dismissed_ver.is_empty() {
                                            i18n::tr_zh_str("已忽略当前新版本更新提醒")
                                        } else {
                                            i18n::tr_zh_fmt_str("已忽略版本 v{{dismissed_ver}} 更新提醒", &[("dismissed_ver", &dismissed_ver)])
                                        };
                                        ("bell", pal.warning, pal.text_secondary, txt)
                                    } else if is_available {
                                        (
                                            "sparkles",
                                            pal.accent_text,
                                            pal.text_secondary,
                                            update_channel::format_available_update_strip_message(
                                                &latest_ver_clean,
                                                latest_is_prerelease,
                                            ),
                                        )
                                    } else if is_checking {
                                        (
                                            "loader-circle",
                                            pal.accent_text,
                                            pal.text_muted,
                                            i18n::tr_zh_str("正在连接 GitHub Releases 核对最新发行版本..."),
                                        )
                                    } else if is_up_to_date {
                                        (
                                            "check-circle-2",
                                            pal.success,
                                            pal.text_secondary,
                                            update_channel::format_up_to_date_strip_message(
                                                &app_ver,
                                                current_is_prerelease,
                                                beta_enabled,
                                            ),
                                        )
                                    } else {
                                        (
                                            "info",
                                            pal.text_muted,
                                            pal.text_muted,
                                            i18n::tr_zh_str("当前构建或离线环境未启用自动更新，可随时前往 GitHub Releases 获取最新版。"),
                                        )
                                    };
                                    let show_update_beta_badge =
                                        latest_is_prerelease && (is_available || is_ready);

                                    col.child(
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
                                                    .min_w(px(200.0))
                                                    .gap(px(7.5))
                                                    .items_center()
                                                    .child(if show_update_beta_badge {
                                                        lucide_flask_conical_icon(14.0, pal.warning)
                                                            .into_any_element()
                                                    } else {
                                                        lucide_svg(ic_name, 14.0)
                                                            .text_color(ic_col)
                                                            .into_any_element()
                                                    })
                                                    .when(show_update_beta_badge, |row| {
                                                        row.child(beta_capsule_badge(
                                                            "about-update-beta-badge",
                                                            pal,
                                                            None,
                                                        ))
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .tabular_nums()
                                                            .text_color(msg_col)
                                                            .text_start_dir()
                                                            .child(msg_text),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .when(is_dismissed, |r| {
                                                        r.child(
                                                            std_button(
                                                                "about-restore-upd",
                                                                i18n::t_or("", "恢复提醒", "Restore Reminder"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("refresh-cw"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(obj) = this.update_state.as_object_mut() {
                                                                    obj.insert("dismissed".into(), json!(false));
                                                                    obj.insert("status".into(), json!("checking"));
                                                                    obj.remove("error");
                                                                } else {
                                                                    this.update_state = json!({
                                                                        "status": "checking",
                                                                        "dismissed": false
                                                                    });
                                                                }
                                                                this.invoke_host_action_and_refresh(
                                                                    "app.checkForUpdates",
                                                                    json!({ "force": true }),
                                                                    i18n::tr_zh_str("已恢复更新提醒并正在重新检查最新版本"),
                                                                    "about",
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            })),
                                                        )
                                                        .when(has_update, |r2| {
                                                            r2.child(
                                                                std_button(
                                                                    "about-dl-dismissed",
                                                                    if is_portable { i18n::tr_zh_str("下载便携包") } else { i18n::tr_zh_str("直接下载") },
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .ghost()
                                                                .icon(t3k_btn_icon("download"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.downloadUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已恢复并开始后台下载新版本安装包"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                        })
                                                    })
                                                    .when(is_ready && !blocked_latest_ver.is_empty(), |r| {
                                                        let url_b = rel_url_blocked.clone();
                                                        r.child(
                                                            std_button(
                                                                "about-open-blocked-latest",
                                                                i18n::tr_zh_fmt_str("手动下载 v{{latest}}", &[("latest", &blocked_latest_ver)]),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("external-link"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.invoke_host_action(
                                                                    "system.openUrl",
                                                                    json!({ "url": url_b }),
                                                                    i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(is_available && !is_error, |r| {
                                                        r.child(
                                                            std_button("about-dismiss-upd", i18n::tr_zh_str("忽略此版本"), BTN_H_COMPACT)
                                                                .ghost()
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.dismissUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已暂时忽略此版本更新提醒"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    })
                                                    .when(is_error && !has_update && latest_ver_clean.is_empty(), |r| {
                                                        r.child(
                                                            std_button("about-retry-dl-err", i18n::tr_zh_str("重试下载"), BTN_H_COMPACT)
                                                                .outline()
                                                                .icon(t3k_btn_icon("download"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.downloadUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    })
                                                    .when(is_ready || is_available || is_dismissed || is_error || is_unavailable, |r| {
                                                        let u = open_rel_url.clone();
                                                        r.child(
                                                            std_button("about-open-rel", i18n::tr_zh_str("打开发布页"), BTN_H_COMPACT)
                                                                .ghost()
                                                                .icon(t3k_btn_icon("external-link"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.invoke_host_action(
                                                                        "system.openUrl",
                                                                        json!({ "url": u }),
                                                                        i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    }),
                                            ),
                                    )
                                }),
                        )
                    })
                    // Beta 运行中安全退路条带（决策 4A：仅当前运行预发布/测试版时展示）
                    .when(current_is_prerelease, |card| {
                        let stable_url_btn = stable_release_url.clone();
                        let dl_stable_lbl =
                            update_channel::format_download_stable_button_label(&stable_ver_clean);
                        let backup_tip = if pre_upgrade_backup_dir.is_empty() {
                            None
                        } else {
                            Some(SharedString::from(pre_upgrade_backup_dir.clone()))
                        };
                        let open_backup_btn = std_button(
                            "about-open-pre-upgrade-backup",
                            i18n::tr_zh_str("打开自动备份目录"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .icon(t3k_btn_icon("folder-open"))
                        .when_some(backup_tip, |btn, tip| btn.tooltip(tip))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "app.openPreUpgradeBackupDir",
                                json!({}),
                                i18n::tr_zh_str("已打开升级前自动备份目录"),
                                cx,
                            );
                        }));
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(18.0))
                                .py(px(11.0))
                                .bg(hex_alpha(0xF59E0B, if pal.dark { 0x14 } else { 0x0B }))
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w(px(220.0))
                                        .gap(px(8.5))
                                        .items_center()
                                        .child(lucide_flask_conical_icon(15.0, pal.warning))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_start_dir()
                                                .gap(px(1.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh_str(
                                                            "当前正在运行测试版，遇到严重问题可随时退回稳定版",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh_str(
                                                            "升级前的配置、剪贴板与待办数据已自动冷备，可随时定位备份目录或下载最新稳定版回退。",
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(open_backup_btn)
                                        .child(
                                            std_button(
                                                "about-download-stable",
                                                dl_stable_lbl,
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": stable_url_btn }),
                                                    i18n::tr_zh_str("已在浏览器打开最新稳定版下载页"),
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // 更新通道选择器（稳定版 / 测试版分段切换 + 3 点二次确认卡）
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(18.0))
                            .py(px(12.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .child(self.render_update_channel_selector_block(
                                "about-upd-ch",
                                update_channel::FLAG_ABOUT_CONFIRM_BETA_OPT_IN,
                                "about",
                                pal,
                                cx,
                            )),
                    )
                    // 底栏轻操作条：4 枚清爽幽灵按钮 + 右侧当前运行架构胶囊
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(14.0))
                            .py(px(9.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("about-whats-new", i18n::tr_zh_str("查看更新日志"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::WhatsNew);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("about-feedback", i18n::tr_zh_str("提交问题反馈"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("message-square-plus"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::Feedback);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "about-lnk-star",
                                            i18n::tr_zh_str("在 GitHub 点亮 Star"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("star"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.handle_star_prompt_action("star", true, cx);
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "about-lnk-repo",
                                            i18n::t_or("", "GitHub 仓库", "GitHub Repo"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("globe"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openUrl",
                                                json!({ "url": "https://github.com/yuan278501381/tools3000" }),
                                                i18n::tr_zh_fmt_str("已在浏览器打开：{{lbl}}", &[("lbl", &i18n::tr_zh_str("GitHub 开源仓库"))]),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "about-lnk-license",
                                            i18n::t_or("", "GPL-3.0 协议", "GPL-3.0 License"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("shield"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openUrl",
                                                json!({ "url": "https://github.com/yuan278501381/tools3000/blob/main/LICENSE" }),
                                                i18n::tr_zh_str("已在浏览器打开 GPL-3.0 开源协议"),
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(9.5))
                                    .py(px(2.5))
                                    .flex_shrink_0()
                                    .rounded(px(999.0))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&runtime_arch_badge)),
                            ),
                    ),
            )
            // ── 2. 极简 Apple Settings 风格 Inset Grouped 导航清单卡 + 原位折叠技术栈网格 ──
            .child(
                elevated_card(pal)
                    .child(
                        inset_nav_row(
                            "about-nav-compare",
                            "gauge",
                            i18n::tr_zh_str("功能边界与实机内存对比"),
                            i18n::t_or(
                                "",
                                "客观对比同类工具定位与真实实机内存基准",
                                "Objective positioning & real-machine memory benchmarks",
                            ),
                            None,
                            false,
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "system.openUrl",
                                json!({ "url": "https://tools3000.org/compare.html" }),
                                i18n::tr_zh_str("已在浏览器打开功能边界与实机对比页"),
                                cx,
                            );
                        })),
                    )
                    .child(
                        inset_nav_row(
                            "about-nav-stats",
                            "chart-column",
                            i18n::tr_zh_str("公开实时统计与零隐私声明"),
                            i18n::t_or(
                                "",
                                "所有匿名聚合分布完全公开，零设备 ID 可审计",
                                "Public aggregate stats with zero device IDs, fully auditable",
                            ),
                            None,
                            true,
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "system.openUrl",
                                json!({ "url": "https://tools3000.org/stats.html" }),
                                i18n::tr_zh_str("已在浏览器打开公开实时统计与零隐私声明页"),
                                cx,
                            );
                        })),
                    )
                    .when(matches!(self.view_mode, SettingsViewMode::Advanced), |card| {
                        card.child(
                            inset_nav_row(
                                "about-nav-perf",
                                "memory-stick",
                                i18n::t_or("", "内存治理与性能策略", "Memory Governance & Performance"),
                                i18n::t_or(
                                    "",
                                    "查看实时工作集占用与跨硬件自动回收阈值",
                                    "Inspect live working set & hardware-adaptive reclaim thresholds",
                                ),
                                None,
                                true,
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate("performance", None, cx);
                            })),
                        )
                    })
                    .child(
                        collapsible_section_header(
                            "about-toggle-stack",
                            "layers",
                            i18n::t_or("", "技术栈与开源组件", "Tech Stack & Open Source"),
                            Some(i18n::t_or(
                                "",
                                "C++20 · Rust · GPUI 0.3 · ONNX Runtime 等核心架构",
                                "C++20 · Rust · GPUI 0.3 · ONNX Runtime & core architecture",
                            )),
                            Some(i18n::t_or("", "16 项", "16 items")),
                            stack_open,
                            pal,
                        )
                        .border_t_1()
                        .border_color(pal.divider)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cur = this.ui_flags.get("about_stack_open").copied().unwrap_or(false);
                            this.ui_flags.insert("about_stack_open".into(), !cur);
                            cx.notify();
                        })),
                    )
                    // 3. 技术栈与开源组件矩阵（默认折叠，展开为 4 梯队 2 列工整结构化网格）
                    .when(stack_open, |card| {
                        let tiers: Vec<(String, Vec<(String, String)>)> = vec![
                            (
                                i18n::tr_zh_str("一、原生系统与图形底座"),
                                vec![
                                    ("C++20".to_string(), i18n::tr_zh_str("核心微内核与零开销钩子")),
                                    ("Win32 / DWM".to_string(), i18n::tr_zh_str("无边框原生窗口与硬件圆角")),
                                    ("Direct2D / DirectWrite".to_string(), i18n::tr_zh_str("高分屏矢量画布与贴图渲染")),
                                    ("Windows Graphics Capture".to_string(), i18n::tr_zh_str("低延迟演播室录屏采集")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("二、现代原生界面与存储"),
                                vec![
                                    ("Rust".to_string(), i18n::tr_zh_str("内存安全原生宿主与扩展工具")),
                                    ("GPUI 0.3.0".to_string(), i18n::tr_zh_str("GPU 加速原生设置中心、极速搜索与悬浮层")),
                                    (i18n::tr_zh_str("GPUI 0.3 + 纯 Rust 原生待办引擎"), i18n::tr_zh_str("独立任务栏固定 To Do 与本地持久化待办引擎")),
                                    ("SQLite WAL".to_string(), i18n::tr_zh_str("高并发剪贴板与截图历史存储")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("三、离线 AI 与视觉引擎"),
                                vec![
                                    ("PP-OCRv6".to_string(), i18n::tr_zh_str("高精度离线多语种文字识别")),
                                    ("ONNX Runtime".to_string(), i18n::tr_zh_str("跨硬件本地模型推理引擎")),
                                    ("DirectML".to_string(), i18n::tr_zh_str("Windows 通用 GPU 硬件推理加速")),
                                    ("MI-GAN".to_string(), i18n::tr_zh_str("离线高质量图像智能消除修复")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("四、构建分发与安全签名"),
                                vec![
                                    ("CMake / Cargo".to_string(), i18n::tr_zh_str("x64 与 ARM64 双架构统一构建")),
                                    ("Inno Setup".to_string(), i18n::tr_zh_str("零系统污染轻量安装包引擎")),
                                    ("Lucide Icons".to_string(), i18n::tr_zh_str("100% 矢量化 24px 视觉体系")),
                                    ("SignPath Foundation".to_string(), i18n::tr_zh_str("开源项目免费可信代码签名")),
                                ],
                            ),
                        ];
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(16.0))
                                .py(px(14.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .gap(px(12.0))
                                .children(tiers.into_iter().map(|(tier_name, items)| {
                                    let rows: Vec<Vec<(String, String)>> =
                                        items.chunks(2).map(|c| c.to_vec()).collect();
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_start_dir()
                                        .child(
                                            div()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(tier_name),
                                        )
                                        .children(rows.into_iter().map(|pair| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(8.0))
                                                .children(pair.into_iter().map(|(name, role)| {
                                                    let is_ascii = name.is_ascii();
                                                    let title_el = if is_ascii {
                                                        ltr_isolate(&name)
                                                    } else {
                                                        SharedString::from(name)
                                                    };
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(12.0))
                                                        .py(px(9.0))
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .items_start_dir()
                                                        .gap(px(2.5))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .text_start_dir()
                                                                .when(is_ascii, |d| {
                                                                    d.font_family(cached_mono_font_family())
                                                                })
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(title_el),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(role),
                                                        )
                                                }))
                                        }))
                                })),
                        )
                    }),
            )
            // ── 4. 底部终章微光落款「世事纷繁，托盘清净。」与居中本地化版权/签名致谢页脚 ──
            .child(
                v_flex()
                    .w_full()
                    .mt(px(16.0))
                    .pb(px(10.0))
                    .gap(px(14.0))
                    .items_center()
                    .child(closing_motto_banner(i18n::tr_zh_str("世事纷繁，托盘清净。"), pal))
                    .child(
                        v_flex()
                            .w_full()
                            .pt(px(14.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(ltr_isolate("Copyright © 2026"))
                                    .child(
                                        div()
                                            .id("about-footer-author")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://github.com/yuan278501381" }),
                                                    i18n::tr_zh_str("已在浏览器打开作者 GitHub 主页"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("Yy1")),
                                    )
                                    .child(i18n::t_or(
                                        "",
                                        "及开源贡献者",
                                        "& Contributors",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "基于", "Licensed under the"))
                                    .child(
                                        div()
                                            .id("about-footer-license")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://github.com/yuan278501381/Tools3000/blob/main/LICENSE" }),
                                                    i18n::tr_zh_str("已在浏览器打开 GPL-3.0 开源协议"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("GPL-3.0")),
                                    )
                                    .child(i18n::t_or(
                                        "",
                                        "开源协议发布",
                                        "License.",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "免费代码签名由", "Free code signing provided by"))
                                    .child(
                                        div()
                                            .id("about-signpath-io")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.io/" }),
                                                    i18n::tr_zh_str("已在浏览器打开 SignPath.io"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("SignPath.io")),
                                    )
                                    .child(i18n::t_or("", "提供，证书由", ", certificate by"))
                                    .child(
                                        div()
                                            .id("about-signpath-org")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.org/" }),
                                                    i18n::tr_zh_str("已在浏览器打开 SignPath Foundation"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("SignPath Foundation")),
                                    )
                                    .child(i18n::t_or("", "签发。", ".")),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{format_update_error_message, format_update_error_message_with_detail};

    #[test]
    fn format_update_error_message_maps_signature_invalid_without_raw_code() {
        let msg = format_update_error_message("signatureInvalid");
        assert!(!msg.is_empty());
        assert!(!msg.contains("signatureInvalid"));
        assert!(msg.contains("打开发布页"));

        assert!(format_update_error_message("").is_empty());
        assert!(format_update_error_message("customError42").contains("customError42"));
    }

    #[test]
    fn format_update_error_message_with_detail_surfaces_specific_verification_guidance() {
        let ca_block = format_update_error_message_with_detail(
            "signatureInvalid",
            "host_trusted_downgrade_blocked",
        );
        assert!(ca_block.contains("公信证书"));
        assert!(!ca_block.contains("host_trusted_downgrade_blocked"));

        let ed_bad = format_update_error_message_with_detail("signatureInvalid", "ed25519_invalid");
        assert!(ed_bad.contains("官方发布签名"));

        let no_sig =
            format_update_error_message_with_detail("signatureInvalid", "target_no_signature");
        assert!(no_sig.contains("前往发布页手动下载"));

        let chk_bad = format_update_error_message_with_detail("checksumMismatch", "");
        assert!(chk_bad.contains("SHA-256"));

        let sig_fetch = format_update_error_message_with_detail(
            "signatureFetchFailed",
            "ed25519_sig_fetch_transient",
        );
        assert!(sig_fetch.contains("重试下载"));
        assert!(!sig_fetch.contains("signatureFetchFailed"));
    }
}
