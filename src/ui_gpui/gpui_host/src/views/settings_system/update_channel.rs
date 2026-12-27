// ─────────────────────────────────────────────────────────────────────────────
// settings_system/update_channel.rs — 更新通道管理、Beta 矢量徽章与安全退路共享模块 (SSOT)
//
// 职责：
//   1. 统一判定运行版本与新发现更新是否处于预发布通道（alpha / beta / rc）；
//   2. 纯 GPU 矢量绘制 Lucide `flask-conical` 图标与高质感 `BETA` 微晶胶囊（零 Emoji）；
//   3. 为「关于」页与「常规设置」页提供单一事实源的分段通道选择器、稳定->测试 3 点二次确认卡，
//      以及无竞态的配置写回 -> 自动刷新 / 立即检查更新动作管线；
//   4. 统一解析稳定版回退链接与按钮文案，供「关于」页安全退路条带与单元测试共用。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{
    canvas, point, Bounds, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, StrokeOptions,
};

use super::*;

pub(in crate::views::settings_view) const DEFAULT_STABLE_RELEASES_LATEST_URL: &str =
    "https://github.com/yuan278501381/Tools3000/releases/latest";

pub(crate) const FLAG_ABOUT_CONFIRM_BETA_OPT_IN: &str = "about_confirm_beta_opt_in";
pub(crate) const FLAG_GENERAL_CONFIRM_BETA_OPT_IN: &str = "general_confirm_beta_opt_in";

/// 更新通道切换意图（策略分发单一事实源：稳定版 -> 测试版强制二次确认，切回稳定版直切免打扰）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChannelSwitchIntent {
    NoOp,
    RequireBetaOptInConfirm,
    SwitchDirectlyToStable,
}

/// 判定「常规设置」页是否展示更新通道选择器（仅标准/高级模式可见，简洁模式保持极简不打扰）
pub(crate) fn should_show_update_channel_in_general(view_mode: SettingsViewMode) -> bool {
    !matches!(view_mode, SettingsViewMode::Simple)
}

/// 规划从当前通道切换至目标通道的交互路径
pub(crate) fn plan_update_channel_switch(
    current_beta: bool,
    target_beta: bool,
) -> ChannelSwitchIntent {
    if current_beta == target_beta {
        ChannelSwitchIntent::NoOp
    } else if target_beta {
        ChannelSwitchIntent::RequireBetaOptInConfirm
    } else {
        ChannelSwitchIntent::SwitchDirectlyToStable
    }
}

/// 判定 SemVer 版本字符串是否属于预发布构建（`-alpha.` / `-beta.` / `-rc.` 或无点号后缀）
pub(in crate::views::settings_view) fn is_prerelease_version_tag(version: &str) -> bool {
    let trimmed = version.trim();
    let Some((_, pre_with_meta)) = trimmed.split_once('-') else {
        return false;
    };
    let pre = pre_with_meta
        .split('+')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    for marker in ["alpha", "beta", "rc"] {
        if let Some(rest) = pre.strip_prefix(marker) {
            if rest.is_empty()
                || rest.starts_with('.')
                || rest.starts_with('-')
                || rest.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    false
}

/// 判定当前运行实例是否为预发布/测试版（优先后端 `update_state.currentIsPreRelease`，缺省按版本号兜底）
pub(in crate::views::settings_view) fn is_current_runtime_prerelease(
    update_state: &Value,
    system_info: &Value,
) -> bool {
    if let Some(flag) = update_state
        .get("currentIsPreRelease")
        .and_then(Value::as_bool)
    {
        return flag;
    }
    let candidate = update_state
        .get("currentVersion")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            system_info
                .get("appVersion")
                .or_else(|| system_info.get("version"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    is_prerelease_version_tag(candidate)
}

/// 判定新发现的待更新版本是否为预发布/测试版
pub(crate) fn is_latest_update_prerelease(update_state: &Value) -> bool {
    if let Some(flag) = update_state.get("isPreRelease").and_then(Value::as_bool) {
        return flag;
    }
    update_state
        .get("latestVersion")
        .and_then(Value::as_str)
        .is_some_and(is_prerelease_version_tag)
}

/// 综合 `domains["general"]` 与 `update_state` 读取当前是否订阅测试版更新通道（默认 `false`）
pub(crate) fn is_beta_channel_enabled(
    domains: &HashMap<String, Value>,
    update_state: &Value,
) -> bool {
    if let Some(flag) = domains
        .get("general")
        .and_then(|g| g.get("receiveBetaUpdates"))
        .and_then(Value::as_bool)
    {
        return flag;
    }
    if let Some(flag) = update_state
        .get("receiveBetaUpdates")
        .and_then(Value::as_bool)
    {
        return flag;
    }
    update_state
        .get("updateChannel")
        .and_then(Value::as_str)
        .is_some_and(|ch| ch.trim().eq_ignore_ascii_case("beta"))
}

/// 解析最近 100% 稳定版基线版本号（剥离前导 `v`/`V`）
pub(crate) fn resolve_stable_latest_version_clean(update_state: &Value) -> String {
    update_state
        .get("stableLatestVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_start_matches(['v', 'V']).to_string())
        .unwrap_or_default()
}

/// 解析最新稳定版 GitHub Release 下载链接（空值自动回退官方 `/releases/latest`）
pub(crate) fn resolve_stable_release_url(update_state: &Value) -> String {
    update_state
        .get("stableReleaseUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_STABLE_RELEASES_LATEST_URL)
        .to_string()
}

/// 构造「下载稳定版」按钮文案（存在稳定版号时附带 `vX.Y.Z`）
pub(crate) fn format_download_stable_button_label(stable_ver_clean: &str) -> String {
    let trimmed = stable_ver_clean.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        i18n::tr_zh_str("下载稳定版")
    } else {
        i18n::tr_zh_fmt_str("下载稳定版 v{{ver}}", &[("ver", trimmed)])
    }
}

/// 构造「发现新版本」内联更新条带文案（测试版与正式版分层清晰标注）
pub(crate) fn format_available_update_strip_message(
    latest_ver_clean: &str,
    is_prerelease: bool,
) -> String {
    if is_prerelease {
        i18n::tr_zh_fmt_str(
            "发现测试版更新 v{{latest_ver}}，升级前将自动冷备份配置、剪贴板与待办数据。",
            &[("latest_ver", latest_ver_clean)],
        )
    } else {
        i18n::tr_zh_fmt_str(
            "检测到官方新版本 v{{latest_ver}}，安装包支持自动校验与零数据丢失就地升级。",
            &[("latest_ver", latest_ver_clean)],
        )
    }
}

/// 构造「就绪待安装」内联更新条带文案
pub(crate) fn format_ready_update_strip_message(
    latest_ver_clean: &str,
    is_prerelease: bool,
) -> String {
    if is_prerelease {
        i18n::tr_zh_fmt_str(
            "测试版更新 v{{latest_ver}} 已下载并通过签名与 SHA-256 验真，点击「立即重启安装」立即体验（升级前将自动冷备关键数据）。",
            &[("latest_ver", latest_ver_clean)],
        )
    } else {
        i18n::tr_zh_fmt_str(
            "新版本 v{{latest_ver}} 已下载并通过签名与 SHA-256 验真，点击「立即重启安装」无缝就地升级。",
            &[("latest_ver", latest_ver_clean)],
        )
    }
}

/// 构造「已是最新」内联更新条带文案
pub(crate) fn format_up_to_date_strip_message(
    app_ver: &str,
    current_is_prerelease: bool,
    beta_enabled: bool,
) -> String {
    if current_is_prerelease || beta_enabled {
        i18n::tr_zh_fmt_str(
            "当前运行的 v{{app_ver}} 已是测试版通道最新版本。",
            &[("app_ver", app_ver)],
        )
    } else {
        i18n::tr_zh_fmt_str(
            "当前运行的 v{{app_ver}} 已是最新正式版本。",
            &[("app_ver", app_ver)],
        )
    }
}

/// 纯 GPU 矢量绘制 Lucide `flask-conical` 24x24 图标（圆帽圆角、任意 DPI 无损锐利、零位图与零 Emoji）
pub(in crate::views::settings_view) fn lucide_flask_conical_icon(
    size_px: f32,
    color: Hsla,
) -> Div {
    div()
        .size(crate::typography::spx(size_px))
        .flex_shrink_0()
        .child(
            canvas(
                |_bounds, _w, _cx| (),
                move |bounds: Bounds<Pixels>, _, window, _cx| {
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);
                    let sx = w / 24.0;
                    let sy = h / 24.0;
                    let stroke_w = (2.0 * sx.min(sy)).max(1.1);
                    let p = |vx: f32, vy: f32| point(px(x0 + vx * sx), px(y0 + vy * sy));

                    let make_stroke = || {
                        PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
                            line_width: stroke_w,
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            miter_limit: 4.0,
                        }))
                    };

                    // 1. 锥形瓶主体轮廓：精确对齐 Lucide flask-conical 24x24 几何路径
                    let mut body = make_stroke();
                    body.move_to(p(14.0, 2.0));
                    body.line_to(p(14.0, 8.0));
                    body.curve_to(p(14.245, 8.96), p(14.0, 8.5));
                    body.line_to(p(19.755, 19.04));
                    body.curve_to(p(18.0, 22.0), p(20.6, 20.9));
                    body.line_to(p(6.0, 22.0));
                    body.curve_to(p(4.245, 19.04), p(3.4, 20.9));
                    body.line_to(p(9.755, 8.96));
                    body.curve_to(p(10.0, 8.0), p(10.0, 8.5));
                    body.line_to(p(10.0, 2.0));
                    if let Ok(path) = body.build() {
                        window.paint_path(path, color);
                    }

                    // 2. 瓶内液面横线：M6.453 15h11.094
                    let mut liquid = make_stroke();
                    liquid.move_to(p(6.453, 15.0));
                    liquid.line_to(p(17.547, 15.0));
                    if let Ok(path) = liquid.build() {
                        window.paint_path(path, color);
                    }

                    // 3. 瓶口顶沿横线：M8.5 2h7
                    let mut rim = make_stroke();
                    rim.move_to(p(8.5, 2.0));
                    rim.line_to(p(15.5, 2.0));
                    if let Ok(path) = rim.build() {
                        window.paint_path(path, color);
                    }
                },
            )
            .size_full(),
        )
}

/// 高质感微晶玻璃 `BETA` 矢量胶囊徽章（Lucide `flask-conical` 12px + `BETA` 文字，适配深浅双色与 RTL）
pub(in crate::views::settings_view) fn beta_capsule_badge(
    id: impl Into<ElementId>,
    pal: GpuiPalette,
    tooltip: Option<SharedString>,
) -> Stateful<Div> {
    let pill_bg = hex_alpha(0xF59E0B, if pal.dark { 0x24 } else { 0x16 });
    let pill_border = hex_alpha(0xF59E0B, if pal.dark { 0x5C } else { 0x48 });
    let base = h_dir()
        .id(id)
        .px(px(7.5))
        .py(px(1.5))
        .rounded(px(99.0))
        .flex_shrink_0()
        .bg(pill_bg)
        .border_1()
        .border_color(pill_border)
        .gap(px(4.5))
        .items_center()
        .child(lucide_flask_conical_icon(12.0, pal.warning))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .text_color(pal.warning)
                .child(ltr_isolate("BETA")),
        );
    if let Some(tip) = tooltip {
        base.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
    } else {
        base
    }
}

impl SettingsAppView {
    /// 持久化切换更新通道并无竞态同步状态（切向测试版时写盘成功后立即触发 `app.checkForUpdates`）
    pub(super) fn apply_update_channel_change(
        &mut self,
        enable_beta: bool,
        trigger_check: bool,
        refresh_page: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.ui_flags.remove(FLAG_ABOUT_CONFIRM_BETA_OPT_IN);
        self.ui_flags.remove(FLAG_GENERAL_CONFIRM_BETA_OPT_IN);

        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                    "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
                ),
                true,
            ));
            cx.notify();
            return;
        }

        // 乐观同步本地状态，保障「关于」与「常规设置」双页 0ms 即时联动
        let gen_entry = self
            .domains
            .entry("general".to_string())
            .or_insert_with(|| json!({}));
        if let Some(obj) = gen_entry.as_object_mut() {
            obj.insert("receiveBetaUpdates".into(), json!(enable_beta));
        } else {
            *gen_entry = json!({ "receiveBetaUpdates": enable_beta });
        }
        let ch_name = if enable_beta { "beta" } else { "stable" };
        if let Some(obj) = self.stats_perf.update_state.as_object_mut() {
            obj.insert("receiveBetaUpdates".into(), json!(enable_beta));
            obj.insert("updateChannel".into(), json!(ch_name));
            if trigger_check {
                obj.insert("dismissed".into(), json!(false));
                obj.insert("status".into(), json!("checking"));
                obj.remove("error");
            }
        } else {
            self.stats_perf.update_state = if trigger_check {
                json!({
                    "receiveBetaUpdates": enable_beta,
                    "updateChannel": ch_name,
                    "status": "checking",
                    "dismissed": false,
                })
            } else {
                json!({
                    "receiveBetaUpdates": enable_beta,
                    "updateChannel": ch_name,
                })
            };
        }

        let success_msg = if enable_beta {
            i18n::tr_zh_str("已加入测试版 (Beta) 更新通道，正在检查最新测试版本...")
        } else {
            i18n::tr_zh_str(
                "已切回稳定版通道：将停止接收后续测试版，下个正式版发布时自动无缝升级",
            )
        };

        let q_toast = self.pending_toasts.clone();
        let q_act = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        let refresh_primary = refresh_page.to_string();

        call_rpc(
            "settings",
            "general.updateSettings",
            json!({ "receiveBetaUpdates": enable_beta }),
            move |val| {
                let ok = val
                    .get("success")
                    .or_else(|| val.get("ok"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let err_raw = val
                    .get("error")
                    .or_else(|| val.get("errorCode"))
                    .or_else(|| val.get("errorMessage"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !ok || !err_raw.is_empty() {
                    if let Ok(mut g) = q_toast.lock() {
                        g.push((crate::ipc_errors::friendly_backend_error(err_raw), true));
                    }
                    if let Ok(mut g) = q_act.lock() {
                        g.push((format!("_refresh_page:{refresh_primary}"), val));
                    }
                    dirty.store(true, Ordering::Release);
                    return;
                }

                if let Ok(mut g) = q_toast.lock() {
                    g.push((success_msg, false));
                }

                // 切向测试版时，在配置落盘成功后链式触发更新检查，彻底消灭读写竞态
                if trigger_check {
                    let q_act_check = q_act.clone();
                    let dirty_check = dirty.clone();
                    call_rpc(
                        "settings",
                        "app.checkForUpdates",
                        json!({}),
                        move |check_val| {
                            if let Ok(mut g) = q_act_check.lock() {
                                g.push(("_refresh_page:about".to_string(), check_val.clone()));
                                g.push(("_refresh_page:general".to_string(), check_val));
                            }
                            dirty_check.store(true, Ordering::Release);
                        },
                    );
                } else {
                    if let Ok(mut g) = q_act.lock() {
                        g.push(("_refresh_page:about".to_string(), val.clone()));
                        g.push(("_refresh_page:general".to_string(), val));
                    }
                    dirty.store(true, Ordering::Release);
                }
            },
        );
        cx.notify();
    }

    /// 渲染可复用的「更新通道」分段选择器与稳定版 -> 测试版 3 点二次确认卡（供关于页与常规设置共享）
    pub(super) fn render_update_channel_selector_block(
        &self,
        id_prefix: &'static str,
        confirm_flag_key: &'static str,
        refresh_page: &'static str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let beta_enabled = is_beta_channel_enabled(&self.domains, &self.stats_perf.update_state);
        let confirm_open = !beta_enabled
            && self
                .ui_flags
                .get(confirm_flag_key)
                .copied()
                .unwrap_or(false);
        let current_is_prerelease =
            is_current_runtime_prerelease(&self.stats_perf.update_state, &self.stats_perf.system_info);

        let desc_text = if beta_enabled {
            i18n::tr_zh_str(
                "当前订阅测试版通道，将接收含大改动与新特性的预发布版本，升级前自动冷备关键数据",
            )
        } else if current_is_prerelease {
            i18n::tr_zh_str(
                "已切换回稳定版通道：将停止接收后续测试版，下个正式版发布时自动无缝接轨",
            )
        } else {
            i18n::tr_zh_str(
                "默认仅接收经充分验证的稳定正式版，如需抢先体验大改动可按需切换至测试版通道",
            )
        };

        let confirm_points = [
            i18n::tr_zh_str("测试版用于抢先体验大改动与新功能，可能包含未知问题。"),
            i18n::tr_zh_str("升级至测试版前，系统会自动冷备份配置、剪贴板与待办数据。"),
            i18n::tr_zh_str(
                "随时可切回稳定版，停止接收后续测试版并在下个正式版发布时自然接轨。",
            ),
        ];

        let confirm_bg = hex_alpha(0xF59E0B, if pal.dark { 0x16 } else { 0x0E });
        let confirm_border = hex_alpha(0xF59E0B, if pal.dark { 0x52 } else { 0x3E });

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
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(220.0))
                            .items_start_dir()
                            .gap(px(2.5))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(i18n::tr_zh_str("更新通道")),
                                    )
                                    .when(beta_enabled, |r| {
                                        r.child(beta_capsule_badge(
                                            SharedString::from(format!("{id_prefix}-beta-pill")),
                                            pal,
                                            None,
                                        ))
                                    }),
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
                                    .child(desc_text),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_shrink_0()
                            .child(
                                segmented_item(
                                    SharedString::from(format!("{id_prefix}-stable")),
                                    i18n::tr_zh_str("稳定版 (Stable)"),
                                    !beta_enabled && !confirm_open,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let cur_beta = is_beta_channel_enabled(
                                        &this.domains,
                                        &this.stats_perf.update_state,
                                    );
                                    match plan_update_channel_switch(cur_beta, false) {
                                        ChannelSwitchIntent::SwitchDirectlyToStable => {
                                            this.apply_update_channel_change(
                                                false,
                                                false,
                                                refresh_page,
                                                cx,
                                            );
                                        }
                                        ChannelSwitchIntent::NoOp => {
                                            if this
                                                .ui_flags
                                                .remove(confirm_flag_key)
                                                .unwrap_or(false)
                                            {
                                                cx.notify();
                                            }
                                        }
                                        ChannelSwitchIntent::RequireBetaOptInConfirm => {}
                                    }
                                })),
                            )
                            .child(
                                segmented_item(
                                    SharedString::from(format!("{id_prefix}-beta")),
                                    i18n::tr_zh_str("测试版 (Beta)"),
                                    beta_enabled || confirm_open,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let cur_beta = is_beta_channel_enabled(
                                        &this.domains,
                                        &this.stats_perf.update_state,
                                    );
                                    if matches!(
                                        plan_update_channel_switch(cur_beta, true),
                                        ChannelSwitchIntent::RequireBetaOptInConfirm
                                    ) {
                                        this.ui_flags.insert(confirm_flag_key.into(), true);
                                        cx.notify();
                                    }
                                })),
                            ),
                    ),
            )
            .when(confirm_open, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(12.0))
                        .rounded(px(R_CONTROL))
                        .bg(confirm_bg)
                        .border_1()
                        .border_color(confirm_border)
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_flask_conical_icon(14.0, pal.warning))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .child(i18n::tr_zh_str("确认加入测试版 (Beta) 通道？")),
                                ),
                        )
                        .child(v_flex().w_full().min_w_0().gap(px(4.0)).children(
                            confirm_points.into_iter().enumerate().map(|(idx, line)| {
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.5))
                                    .items_start()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .line_height(crate::typography::lh_caption_px())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(pal.warning)
                                            .child(format!("{}.", idx + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .line_height(crate::typography::lh_caption_px())
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .text_start_dir()
                                            .child(line),
                                    )
                            }),
                        ))
                        .child(
                            h_dir()
                                .w_full()
                                .pt(px(2.0))
                                .justify_end()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    std_button(
                                        SharedString::from(format!("{id_prefix}-cancel-beta")),
                                        i18n::tr_zh_str("取消"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.remove(confirm_flag_key);
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("{id_prefix}-confirm-beta")),
                                        i18n::tr_zh_str("确认加入测试版"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_update_channel_change(
                                            true,
                                            true,
                                            refresh_page,
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prerelease_version_tag_detection_handles_all_channels_and_edge_cases() {
        for pre in [
            "1.8.0-beta.1",
            "v1.8.0-beta.2",
            "V2.0.0-ALPHA.1",
            "1.8.0-rc.3",
            "1.8.0-rc1",
            "1.8.0-beta+build.42",
            " 1.8.0-alpha ",
        ] {
            assert!(
                is_prerelease_version_tag(pre),
                "expected prerelease for {pre:?}"
            );
        }

        for stable in [
            "",
            "1.7.21",
            "v1.7.21",
            "2.0.0+build.1",
            "1.7.21-hotfix.1",
            "1.7.21-x64",
            "beta",
        ] {
            assert!(
                !is_prerelease_version_tag(stable),
                "expected stable/non-prerelease for {stable:?}"
            );
        }
    }

    #[test]
    fn runtime_and_latest_prerelease_helpers_respect_flags_and_fallback() {
        assert!(is_current_runtime_prerelease(
            &json!({ "currentIsPreRelease": true, "currentVersion": "1.7.21" }),
            &json!({ "appVersion": "1.7.21" }),
        ));
        assert!(!is_current_runtime_prerelease(
            &json!({ "currentIsPreRelease": false, "currentVersion": "1.8.0-beta.1" }),
            &json!({ "appVersion": "1.8.0-beta.1" }),
        ));
        assert!(is_current_runtime_prerelease(
            &json!({}),
            &json!({ "appVersion": "1.8.0-rc.1" }),
        ));
        assert!(!is_current_runtime_prerelease(
            &json!({}),
            &json!({ "appVersion": "1.7.21" }),
        ));

        assert!(is_latest_update_prerelease(&json!({ "isPreRelease": true })));
        assert!(!is_latest_update_prerelease(
            &json!({ "isPreRelease": false, "latestVersion": "1.8.0-beta.1" })
        ));
        assert!(is_latest_update_prerelease(
            &json!({ "latestVersion": "v1.8.0-beta.2" })
        ));
        assert!(!is_latest_update_prerelease(
            &json!({ "latestVersion": "v1.7.22" })
        ));
    }

    #[test]
    fn beta_channel_resolution_and_switch_intent_enforce_opt_in_guard() {
        let mut domains = HashMap::new();
        assert!(!is_beta_channel_enabled(&domains, &json!({})));
        assert!(is_beta_channel_enabled(
            &domains,
            &json!({ "updateChannel": "beta" })
        ));
        assert!(is_beta_channel_enabled(
            &domains,
            &json!({ "receiveBetaUpdates": true })
        ));
        // domains["general"] 优先于 update_state 过时缓存
        domains.insert("general".into(), json!({ "receiveBetaUpdates": false }));
        assert!(!is_beta_channel_enabled(
            &domains,
            &json!({ "receiveBetaUpdates": true, "updateChannel": "beta" })
        ));
        domains.insert("general".into(), json!({ "receiveBetaUpdates": true }));
        assert!(is_beta_channel_enabled(
            &domains,
            &json!({ "receiveBetaUpdates": false, "updateChannel": "stable" })
        ));

        // 稳定 -> 测试必须经过二次确认；测试 -> 稳定直接切回；同态无操作
        assert_eq!(
            plan_update_channel_switch(false, true),
            ChannelSwitchIntent::RequireBetaOptInConfirm
        );
        assert_eq!(
            plan_update_channel_switch(true, false),
            ChannelSwitchIntent::SwitchDirectlyToStable
        );
        assert_eq!(
            plan_update_channel_switch(false, false),
            ChannelSwitchIntent::NoOp
        );
        assert_eq!(
            plan_update_channel_switch(true, true),
            ChannelSwitchIntent::NoOp
        );

        // 常规设置页可见性边界（决策 1A：简洁模式隐藏，标准/高级模式可见）
        assert!(!should_show_update_channel_in_general(
            SettingsViewMode::Simple
        ));
        assert!(should_show_update_channel_in_general(
            SettingsViewMode::Standard
        ));
        assert!(should_show_update_channel_in_general(
            SettingsViewMode::Advanced
        ));
    }

    #[test]
    fn stable_fallback_urls_and_channel_strip_messages_format_accurately() {
        assert_eq!(
            resolve_stable_release_url(&json!({})),
            DEFAULT_STABLE_RELEASES_LATEST_URL
        );
        assert_eq!(
            resolve_stable_release_url(&json!({ "stableReleaseUrl": "   " })),
            DEFAULT_STABLE_RELEASES_LATEST_URL
        );
        assert_eq!(
            resolve_stable_release_url(
                &json!({ "stableReleaseUrl": "https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.21" })
            ),
            "https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.21"
        );

        assert_eq!(
            resolve_stable_latest_version_clean(&json!({ "stableLatestVersion": "v1.7.21" })),
            "1.7.21"
        );
        assert_eq!(
            format_download_stable_button_label("1.7.21"),
            "下载稳定版 v1.7.21"
        );
        assert_eq!(format_download_stable_button_label(""), "下载稳定版");

        let beta_avail = format_available_update_strip_message("1.8.0-beta.1", true);
        assert!(beta_avail.contains("发现测试版更新"));
        assert!(beta_avail.contains("v1.8.0-beta.1"));

        let stable_avail = format_available_update_strip_message("1.7.22", false);
        assert!(stable_avail.contains("v1.7.22"));
        assert!(!stable_avail.contains("发现测试版更新"));

        let beta_ready = format_ready_update_strip_message("1.8.0-beta.1", true);
        assert!(beta_ready.contains("测试版更新"));
        assert!(beta_ready.contains("v1.8.0-beta.1"));

        let beta_up_to_date = format_up_to_date_strip_message("1.8.0-beta.1", true, true);
        assert!(beta_up_to_date.contains("测试版通道"));
        let stable_up_to_date = format_up_to_date_strip_message("1.7.21", false, false);
        assert!(stable_up_to_date.contains("最新正式版本"));
    }
}
