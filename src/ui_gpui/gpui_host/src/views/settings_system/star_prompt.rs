// ─────────────────────────────────────────────────────────────────────────────
// settings_system/star_prompt.rs — 开源社区 GitHub Star 三处协同克制引导组件
//
// 落点与单一状态机（共享 ui_values["_star_prompt_state"]）：
//   1. 「关于」页常驻零打扰 `Star on GitHub` 按钮（点亮后同步收敛全局横幅）；
//   2. 「设置」滚动主画布底部柔和非模态内嵌轻横幅（满足 14 天 + 活跃/效率里程碑 + 负面避让）；
//   3. 「What's New」更新日志弹窗底部顺手位紧凑轻条带；
//   全链路零账号、零追踪、零红点、零模态打断、零 Unicode Emoji。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(in crate::views::settings_view) const STAR_PROMPT_UI_KEY: &str = "_star_prompt_state";
pub(in crate::views::settings_view) const DEFAULT_GITHUB_STAR_REPO_URL: &str =
    "https://github.com/yuan278501381/Tools3000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::settings_view) struct StarPromptViewState {
    pub should_show_banner: bool,
    pub installed_days: u64,
    pub active_days: u64,
    pub core_action_count: u64,
    pub can_snooze_again: bool,
    pub repo_url: String,
}

pub(in crate::views::settings_view) fn parse_star_prompt_state(raw: &Value) -> StarPromptViewState {
    let should_show_banner = raw
        .get("shouldShowBanner")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let installed_days = raw
        .get("installedDays")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let active_days = raw
        .get("activeDays")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let core_action_count = raw
        .get("coreActionCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let can_snooze_again = raw
        .get("canSnoozeAgain")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let repo_url = raw
        .get("repoUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("https://github.com/"))
        .unwrap_or(DEFAULT_GITHUB_STAR_REPO_URL)
        .to_string();

    StarPromptViewState {
        should_show_banner,
        installed_days,
        active_days,
        core_action_count,
        can_snooze_again,
        repo_url,
    }
}

/// 生成温和开源感谢风正文（纯本地陪伴统计，绝不出现 0 次操作尴尬文案）
pub(in crate::views::settings_view) fn format_star_prompt_message(
    state: &StarPromptViewState,
) -> String {
    let days = state.installed_days.max(1).to_string();
    if state.core_action_count > 0 {
        let actions = state.core_action_count.to_string();
        i18n::tr_zh_fmt_str(
            "Tools3000 已免费开源陪伴你 {{days}} 天，累计助力 {{actions}} 次高效操作。零广告、零追踪，如果它帮到了你，欢迎在 GitHub 点亮一颗 Star 支持持续打磨。",
            &[("days", &days), ("actions", &actions)],
        )
    } else {
        i18n::tr_zh_fmt_str(
            "Tools3000 已免费开源陪伴你 {{days}} 天。零广告、零追踪，如果它帮到了你，欢迎在 GitHub 点亮一颗 Star 支持持续打磨。",
            &[("days", &days)],
        )
    }
}

/// 生成更新日志底部紧凑顺手文案
pub(in crate::views::settings_view) fn format_whats_new_star_message(
    state: &StarPromptViewState,
) -> String {
    let days = state.installed_days.max(1).to_string();
    if state.core_action_count > 0 {
        let actions = state.core_action_count.to_string();
        i18n::tr_zh_fmt_str(
            "Tools3000 已免费陪伴你 {{days}} 天、助力 {{actions}} 次效率操作，喜欢这次更新的话欢迎点亮 GitHub Star 支持开源维护。",
            &[("days", &days), ("actions", &actions)],
        )
    } else {
        i18n::tr_zh_fmt_str(
            "Tools3000 已免费开源陪伴你 {{days}} 天，喜欢这次更新的话欢迎点亮 GitHub Star 支持持续维护。",
            &[("days", &days)],
        )
    }
}

impl SettingsAppView {
    pub(in crate::views::settings_view) fn current_star_prompt_state(&self) -> StarPromptViewState {
        self.ui_values
            .get(STAR_PROMPT_UI_KEY)
            .map(parse_star_prompt_state)
            .unwrap_or_else(|| StarPromptViewState {
                should_show_banner: false,
                installed_days: 0,
                active_days: 0,
                core_action_count: 0,
                can_snooze_again: false,
                repo_url: DEFAULT_GITHUB_STAR_REPO_URL.to_string(),
            })
    }

    /// 统一触发 Star 引导交互：立即乐观隐藏横幅、持久化状态机并按需打开 GitHub 仓库页
    pub(in crate::views::settings_view) fn handle_star_prompt_action(
        &mut self,
        action: &'static str,
        open_repo: bool,
        cx: &mut Context<Self>,
    ) {
        let state = self.current_star_prompt_state();
        let next_state_str = match action {
            "star" => "completed",
            "snooze" => "snoozed",
            _ => "dismissed",
        };
        if let Some(obj) = self
            .ui_values
            .entry(STAR_PROMPT_UI_KEY.into())
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            obj.insert("shouldShowBanner".into(), json!(false));
            obj.insert("state".into(), json!(next_state_str));
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "app.respondStarPrompt",
                json!({ "action": action }),
            );
            if open_repo {
                call_rpc_fire_and_forget(
                    "settings",
                    "system.openUrl",
                    json!({ "url": state.repo_url }),
                );
            }
        }
        let toast_msg = match action {
            "star" => i18n::tr_zh_str("感谢支持开源，已在浏览器打开 Tools3000 GitHub 仓库"),
            "snooze" => i18n::tr_zh_str("已收起提醒，30 天后再温和提醒最后一次"),
            _ => i18n::tr_zh_str("已关闭 GitHub Star 提醒，后续不再打扰"),
        };
        self.toast_text = Some((toast_msg, false));
        cx.notify();
    }

    /// 落点 2：设置窗口主画布底部的柔和非模态内嵌轻横幅
    pub(in crate::views::settings_view) fn render_settings_star_prompt_banner(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let st = self.current_star_prompt_state();
        if !st.should_show_banner {
            return None;
        }
        let message = format_star_prompt_message(&st);
        let can_snooze = st.can_snooze_again;

        Some(
            elevated_card(pal)
                .overflow_hidden()
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(px(18.0))
                        .py(px(14.0))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x12 } else { 0x09 }))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w(px(260.0))
                                .gap(px(10.0))
                                .items_start()
                                .child(
                                    div()
                                        .size(px(30.0))
                                        .flex_shrink_0()
                                        .rounded(px(R_CONTROL))
                                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x24 } else { 0x1A }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_svg("star", 15.0).text_color(pal.warning)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .text_start_dir()
                                                .child(i18n::tr_zh_str("喜欢免费开源的 Tools3000 吗？")),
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
                                                .tabular_nums()
                                                .text_color(pal.text_secondary)
                                                .text_start_dir()
                                                .child(message),
                                        ),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "settings-star-prompt-go",
                                        i18n::tr_zh_str("前往 GitHub 点亮 Star"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("star"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handle_star_prompt_action("star", true, cx);
                                    })),
                                )
                                .when(can_snooze, |row| {
                                    row.child(
                                        std_button(
                                            "settings-star-prompt-snooze",
                                            i18n::tr_zh_str("稍后再说"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.handle_star_prompt_action("snooze", false, cx);
                                        })),
                                    )
                                })
                                .child(
                                    std_button(
                                        "settings-star-prompt-dismiss",
                                        i18n::tr_zh_str("不再提示"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handle_star_prompt_action("dismiss", false, cx);
                                    })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 落点 3：What's New 更新日志弹窗底部顺手位紧凑轻条带
    pub(in crate::views::settings_view) fn render_whats_new_star_prompt_strip(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let st = self.current_star_prompt_state();
        if !st.should_show_banner {
            return None;
        }
        let message = format_whats_new_star_message(&st);
        let can_snooze = st.can_snooze_again;

        Some(
            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(20.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(pal.divider)
                .bg(hex_alpha(0xF59E0B, if pal.dark { 0x14 } else { 0x0A }))
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w(px(240.0))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("star", 14.5).flex_shrink_0().text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .tabular_nums()
                                .text_color(pal.text_secondary)
                                .text_start_dir()
                                .child(message),
                        ),
                )
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .items_center()
                        .flex_wrap()
                        .child(
                            std_button(
                                "wn-star-prompt-go",
                                i18n::tr_zh_str("前往 GitHub 点亮 Star"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .icon(t3k_btn_icon("star"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handle_star_prompt_action("star", true, cx);
                            })),
                        )
                        .when(can_snooze, |row| {
                            row.child(
                                std_button(
                                    "wn-star-prompt-snooze",
                                    i18n::tr_zh_str("稍后再说"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.handle_star_prompt_action("snooze", false, cx);
                                })),
                            )
                        })
                        .child(
                            std_button(
                                "wn-star-prompt-dismiss",
                                i18n::tr_zh_str("不再提示"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handle_star_prompt_action("dismiss", false, cx);
                            })),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_star_prompt_state_sanitizes_repo_url_and_defaults() {
        let parsed = parse_star_prompt_state(&json!({
            "shouldShowBanner": true,
            "installedDays": 18,
            "activeDays": 7,
            "coreActionCount": 42,
            "canSnoozeAgain": true,
            "repoUrl": "https://evil.example/phish"
        }));
        assert!(parsed.should_show_banner);
        assert_eq!(parsed.installed_days, 18);
        assert_eq!(parsed.active_days, 7);
        assert_eq!(parsed.core_action_count, 42);
        assert!(parsed.can_snooze_again);
        assert_eq!(parsed.repo_url, DEFAULT_GITHUB_STAR_REPO_URL);
    }

    #[test]
    fn format_star_prompt_message_handles_zero_and_positive_core_actions() {
        let with_actions = StarPromptViewState {
            should_show_banner: true,
            installed_days: 14,
            active_days: 6,
            core_action_count: 68,
            can_snooze_again: true,
            repo_url: DEFAULT_GITHUB_STAR_REPO_URL.to_string(),
        };
        let msg_a = format_star_prompt_message(&with_actions);
        assert!(msg_a.contains("14"));
        assert!(msg_a.contains("68"));

        let without_actions = StarPromptViewState {
            core_action_count: 0,
            ..with_actions
        };
        let msg_b = format_star_prompt_message(&without_actions);
        assert!(msg_b.contains("14"));
        assert!(!msg_b.contains("0 次"));
    }
}
