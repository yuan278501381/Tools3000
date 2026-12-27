// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback.rs — 极简高呼吸感问题反馈弹窗总控（表单 + 顶底栏）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 关闭反馈弹窗时立即释放大 Base64 媒体、解码缩略图与诊断预览缓存，杜绝隐式常驻内存滞留
    pub(in crate::views::settings_view) fn clear_feedback_heavy_cache(&mut self) {
        self.ui_strings.remove(FB_SCREENSHOTS_JSON_KEY);
        self.ui_strings.remove(FB_CLIP_JSON_KEY);
        self.ui_strings.remove("fb_screenshot_uri");
        self.ui_strings.remove("fb_screenshot_name");
        self.ui_strings.remove("fb_screenshot_size");
        self.ui_strings.remove(FB_LIGHTBOX_INDEX_KEY);
        self.ui_strings.remove("fb_error");
        self.ui_values.remove("fb_preview");
        self.ui_flags.remove("fb_preview_open");
        self.ui_flags.remove("fb_preview_loading");
        self.ui_flags.remove("fb_preview_full");
        self.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
        self.ui_flags.remove(FB_ISSUE_OPENED_KEY);
        self.ui_flags.remove(FB_EXTRAS_EXPANDED_KEY);
        self.domains.remove("__fb_clip_img");
        self.domains.remove("__fb_pick_imgs");
        self.domains.remove("__fb_preview_res");
        clear_feedback_thumb_cache();
    }

    // ═════════════════════════════════════════════════════════════════════════
    // FeedbackModal — 极简高呼吸感反馈窗（顶栏单排收口 + 紧凑双选 + 媒体托盘 + 渐进披露）
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_feedback_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();

        // 消费异步剪贴板 / 本地文件选择 / 脱敏预览回包
        self.consume_feedback_clipboard_result();
        self.consume_feedback_pick_result();

        if let Some(res) = self.domains.remove("__fb_preview_res") {
            self.ui_flags.insert("fb_preview_loading".into(), false);
            if res.get("ok").and_then(Value::as_bool).unwrap_or(true) {
                self.ui_values.insert("fb_preview".into(), res);
                self.ui_flags.insert("fb_preview_open".into(), true);
                self.ui_strings.remove("fb_error");
            } else {
                self.ui_flags.insert("fb_preview_open".into(), false);
                let fallback_err = i18n::t_or_str(
                    "",
                    "收集脱敏诊断预览失败",
                    "Failed to collect sanitized diagnostic preview",
                );
                let err = res
                    .get("errorMessage")
                    .or_else(|| res.get("error"))
                    .and_then(Value::as_str)
                    .map(friendly_backend_error)
                    .unwrap_or(fallback_err);
                self.ui_strings.insert("fb_error".into(), err.clone());
                self.toast_text = Some((err, true));
            }
        }

        // 严格修正枚举（兼容兜底：杜绝历史 "suggestion" 泄漏）
        if !matches!(self.modal_feedback.feedback_type, "bug" | "feature" | "performance" | "other") {
            self.modal_feedback.feedback_type = "feature";
        }
        let fb_types: &[(&str, &str, &str)] = &[
            ("bug", "功能缺陷", "Bug"),
            ("feature", "功能建议", "Feature"),
            ("performance", "性能与内存", "Performance"),
            ("other", "其他", "Other"),
        ];

        let desc_ph = i18n::t_or_str(
            "",
            "请描述遇到的问题现象、预期与实际表现，或您的改进构想...",
            "Describe the issue, expected vs. actual behavior, or your feature idea...",
        );
        let steps_ph = i18n::t_or_str(
            "",
            "1. 打开 ...\n2. 按下 ...\n3. 观察到 ...",
            "1. Open ...\n2. Press ...\n3. Observe ...",
        );
        let desc_area = self.get_or_create_textarea("fb-desc-area", &desc_ph, 3, 6, window, cx);
        let steps_area = self.get_or_create_textarea("fb-steps-area", &steps_ph, 2, 5, window, cx);

        let has_steps_filled = !steps_area.read(cx).value().trim().is_empty();
        let has_contact_filled = self
            .try_lazy_input(super::LazyInputSlot::FeedbackContact)
            .is_some_and(|inp| !inp.read(cx).value().trim().is_empty());
        let extras_has_content = has_steps_filled || has_contact_filled;
        let extras_expanded = self
            .ui_flags
            .get(FB_EXTRAS_EXPANDED_KEY)
            .copied()
            .unwrap_or(false)
            || extras_has_content;

        let fb_error = self.ui_strings.get("fb_error").cloned().unwrap_or_default();
        let screenshots = load_feedback_screenshots(&self.ui_strings);
        let clip = load_feedback_clip(&self.ui_strings);
        let screenshots_count = screenshots.len();
        let clip_count = usize::from(clip.is_some());
        let media_total_count = screenshots_count + clip_count;

        let preview_open = self.ui_flags.get("fb_preview_open").copied().unwrap_or(false);
        let preview_loading = self.ui_flags.get("fb_preview_loading").copied().unwrap_or(false);
        let preview_val = self.ui_values.get("fb_preview").cloned();
        let has_result = self.modal_feedback.feedback_result.is_some();

        // 专注「脱敏数据核验页」子视图
        if !has_result && preview_open {
            return self.render_feedback_preview_view(
                pal,
                screenshots_count,
                clip_count,
                preview_loading,
                preview_val.as_ref(),
                cx,
            );
        }

        let selected_channel = normalize_feedback_channel(
            self.ui_strings.get(FB_SUBMIT_CHANNEL_KEY).map(String::as_str),
        );
        let flow_plan = resolve_feedback_flow_plan(
            selected_channel,
            self.modal_feedback.feedback_include_logs,
            media_total_count,
        );
        let is_relay_channel = selected_channel == FeedbackSubmitChannel::Relay;
        let is_github_channel = !is_relay_channel;

        // 无日志无附件单步直达（mode == "github_direct"）时，自动触发一次浏览器打开预填 GitHub Issue
        let pending_direct_open_url: Option<String> = self.modal_feedback.feedback_result.as_ref().and_then(|res| {
            let mode = res.get("mode").and_then(Value::as_str).unwrap_or("");
            if mode != "github_direct" {
                return None;
            }
            if self
                .ui_flags
                .get(FB_AUTO_OPENED_URL_KEY)
                .copied()
                .unwrap_or(false)
            {
                return None;
            }
            let url = res
                .get("issueUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://github.com/yuan278501381/Tools3000/issues/new");
            Some(url.to_string())
        });
        if let Some(direct_url) = pending_direct_open_url {
            self.ui_flags.insert(FB_AUTO_OPENED_URL_KEY.into(), true);
            self.ui_flags.insert(FB_ISSUE_OPENED_KEY.into(), true);
            if is_ipc_connected() {
                self.invoke_host_action(
                    "feedback.openExternalUrl",
                    json!({ "url": direct_url, "bundlePath": "" }),
                    i18n::t_or_str(
                        "",
                        "已为您在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                        "Opened the prefilled GitHub Issue in your browser — just click Submit",
                    ),
                    cx,
                );
            }
        }

        let mono_font = resolved_mono_font_family(cx);
        let result_body =
            self.render_feedback_result_view(pal, &mono_font, selected_channel, media_total_count, cx);
        let media_tray_el =
            self.render_feedback_media_tray(pal, &mono_font, &screenshots, clip.as_ref(), cx);
        let lightbox_el = (!self.is_feedback_history_tab() && !has_result)
            .then(|| {
                self.render_feedback_lightbox_overlay(
                    pal,
                    &mono_font,
                    &screenshots,
                    clip.as_ref(),
                    window,
                    cx,
                )
            })
            .flatten();

        let desc_for_preview = desc_area.clone();
        let steps_for_preview = steps_area.clone();
        let desc_for_submit = desc_area.clone();
        let steps_for_submit = steps_area.clone();
        let is_history_tab = self.is_feedback_history_tab();
        let inline_tabs_el = self.render_feedback_tab_strip_inline(pal, cx);
        let history_body_el = is_history_tab.then(|| self.render_feedback_history_body(pal, cx));
        let history_footer_el =
            is_history_tab.then(|| self.render_feedback_history_footer(pal, cx));

        let privacy_tip = i18n::t_or(
            "",
            "10 规则本地隐私脱敏：提交或导出前自动在本地清除用户名、路径、API 密钥、邮箱与 IP，全程可控可预览",
            "10-Rule Local Privacy Redaction: strips usernames, paths, API keys, emails, and IPs locally before export or submission",
        );
        let is_beta_runtime = super::super::pages_system::is_current_runtime_prerelease(
            &self.stats_perf.update_state,
            &self.stats_perf.system_info,
        );
        let beta_feedback_tip = i18n::tr_zh(
            "当前处于测试版通道，提交反馈时将自动标记测试版标识，便于作者优先定位排查",
        );

        v_flex()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(16.0))
            .gap(px(10.0))
            // 表单态 Ctrl+V 全局快捷粘贴媒体（剪贴板含纯文本时完全放行给输入框；图片或复制的媒体文件直接贴入）
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.modal_feedback.feedback_result.is_some()
                    || this.is_feedback_history_tab()
                    || this.ui_flags.get("fb_preview_open").copied().unwrap_or(false)
                {
                    return;
                }
                let is_ctrl_v = ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt
                    && !ev.keystroke.modifiers.shift
                    && ev.keystroke.key.eq_ignore_ascii_case("v");
                if !is_ctrl_v {
                    return;
                }
                let has_clipboard_text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|t| !t.is_empty());
                if has_clipboard_text {
                    return;
                }
                if !is_ipc_connected() {
                    this.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "独立预览模式无法读取系统剪贴板媒体",
                            "Cannot read system clipboard media in standalone preview mode",
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                this.fetch_rpc_into("__fb_clip_img", "feedback.readClipboardImage", json!({}), cx);
            }))
            // ── 极简一排顶栏：标题 + 隐私脱敏小胶囊 | 右侧分段切换 + 展开 + 关闭（0 多层堆叠、0 重复步骤条） ──
            .child(
                attach_modal_header_double_click(
                    h_dir()
                        .flex_shrink_0()
                        .pb(px(8.0))
                        .border_b_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0)),
                    "modal_expanded",
                    cx,
                )
                .child(
                    h_dir()
                        .gap(px(8.0))
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or("", "问题反馈", "Feedback")),
                        )
                        .when(is_beta_runtime, |row| {
                            row.child(super::super::pages_system::beta_capsule_badge(
                                "fb-beta-pill",
                                pal,
                                Some(beta_feedback_tip.clone()),
                            ))
                        })
                        .child(
                            h_dir()
                                .id("fb-privacy-pill")
                                .px(px(7.5))
                                .py(px(2.0))
                                .rounded(px(99.0))
                                .bg(hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x12 }))
                                .border_1()
                                .border_color(hex_alpha(0x16A34A, if pal.dark { 0x52 } else { 0x35 }))
                                .gap(px(4.0))
                                .items_center()
                                .tooltip(move |w, cx| Tooltip::new(privacy_tip.clone()).build(w, cx))
                                .child(lucide_svg("shield", 11.5).text_color(pal.success))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.success)
                                        .child(i18n::t_or("", "本地脱敏", "Local Redaction")),
                                ),
                        ),
                )
                .child(
                    stop_modal_header_double_click(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap(),
                    )
                    .child(inline_tabs_el)
                    .child(self.render_modal_expand_button("fb-expand", "modal_expanded", cx))
                    .child(
                        icon_button(
                            "close-feedback",
                            "x",
                            i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                            BTN_H_COMPACT,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_feedback_heavy_cache();
                            this.modal_feedback.active_modal = None;
                            cx.notify();
                        })),
                    ),
                ),
            )
            // ── 单层可滚动主体（核心表单 0 滚动全可见） ──
            .child(
                div()
                    .id("fb-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(if let Some(hist_el) = history_body_el {
                        hist_el
                    } else if let Some(res_el) = result_body {
                        div()
                            .when(rtl, |d| d.pl(px(6.0)))
                            .when(!rtl, |d| d.pr(px(6.0)))
                            .child(res_el)
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .when(rtl, |d| d.pl(px(6.0)))
                            .when(!rtl, |d| d.pr(px(6.0)))
                            .gap(px(9.0))
                            .when(is_beta_runtime, |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .px(px(10.0))
                                        .py(px(6.5))
                                        .rounded(px(R_CONTROL))
                                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x16 } else { 0x0E }))
                                        .border_1()
                                        .border_color(hex_alpha(
                                            0xF59E0B,
                                            if pal.dark { 0x4C } else { 0x38 },
                                        ))
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(
                                            super::super::pages_system::lucide_flask_conical_icon(
                                                13.5,
                                                pal.warning,
                                            ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str(
                                                    "当前为测试版构建，提交的反馈已自动标记测试版通道，便于快速跟进。",
                                                )),
                                        ),
                                )
                            })
                            .when(!fb_error.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .px(px(10.5))
                                        .py(px(7.5))
                                        .rounded(px(R_CONTROL))
                                        .bg(hex_alpha(0xDC2626, if pal.dark { 0x24 } else { 0x12 }))
                                        .border_1()
                                        .border_color(hex_alpha(
                                            0xDC2626,
                                            if pal.dark { 0x58 } else { 0x38 },
                                        ))
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("circle-alert", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.danger),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.danger)
                                                .child(fb_error.clone()),
                                        ),
                                )
                            })
                            // ── 一行紧凑双选提交方式栏（~42px 高，免登录一键直提默认推荐优先） ──
                            .child({
                                let channel_pill = |id: &'static str,
                                                    icon: &'static str,
                                                    title: SharedString,
                                                    badge: Option<SharedString>,
                                                    sub: SharedString,
                                                    active: bool| {
                                    h_dir()
                                        .id(id)
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(10.5))
                                        .py(px(7.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .cursor_pointer()
                                        .when(!active, |d| {
                                            d.hover(move |s| {
                                                s.bg(pal.surface_bg)
                                                    .border_color(pal.border_subtle)
                                            })
                                        })
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(7.5))
                                                .child(
                                                    lucide_svg(icon, 14.5)
                                                        .flex_shrink_0()
                                                        .text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        }),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .items_start_dir()
                                                        .gap(px(1.0))
                                                        .child(
                                                            h_dir()
                                                                .w_full()
                                                                .min_w_0()
                                                                .items_center()
                                                                .gap(px(5.5))
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(crate::typography::fpx(
                                                                            crate::typography::TYPE_BODY,
                                                                        ))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(title),
                                                                )
                                                                .when_some(badge, |row, b| {
                                                                    row.child(
                                                                        div()
                                                                            .px(px(6.0))
                                                                            .py(px(0.5))
                                                                            .rounded(px(99.0))
                                                                            .flex_shrink_0()
                                                                            .bg(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark {
                                                                                    0x26
                                                                                } else {
                                                                                    0x14
                                                                                },
                                                                            ))
                                                                            .border_1()
                                                                            .border_color(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark {
                                                                                    0x54
                                                                                } else {
                                                                                    0x36
                                                                                },
                                                                            ))
                                                                            .text_size(
                                                                                crate::typography::fpx(
                                                                                    crate::typography::TYPE_CAPTION,
                                                                                ),
                                                                            )
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(pal.success)
                                                                            .child(b),
                                                                    )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                })
                                                                .child(sub),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .size(px(15.0))
                                                .rounded(px(99.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(if active {
                                                    pal.accent
                                                } else {
                                                    pal.surface_bg
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    pal.accent
                                                } else {
                                                    pal.border_subtle
                                                })
                                                .when(active, |d| {
                                                    d.child(
                                                        lucide_svg("check", 10.0)
                                                            .text_color(Hsla::from(rgb(0xFFFFFF))),
                                                    )
                                                }),
                                        )
                                };

                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_stretch()
                                    .child(
                                        channel_pill(
                                            "fb-channel-relay",
                                            "zap",
                                            i18n::t_or(
                                                "",
                                                "免登录一键直提",
                                                "No-Login Instant Submit",
                                            ),
                                            Some(i18n::t_or("", "推荐", "Recommended")),
                                            i18n::t_or(
                                                "",
                                                "免账号 · 自动追踪回复进度",
                                                "No account · Auto-tracks replies",
                                            ),
                                            is_relay_channel,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                FB_SUBMIT_CHANNEL_KEY.into(),
                                                FB_CHANNEL_RELAY.into(),
                                            );
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        channel_pill(
                                            "fb-channel-github",
                                            "message-square-text",
                                            i18n::t_or("", "GitHub Issue", "GitHub Issue"),
                                            None,
                                            i18n::t_or(
                                                "",
                                                "个人账号 · 打开网页手动粘贴",
                                                "Personal account · Paste in browser",
                                            ),
                                            is_github_channel,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_strings.insert(
                                                FB_SUBMIT_CHANNEL_KEY.into(),
                                                FB_CHANNEL_GITHUB.into(),
                                            );
                                            cx.notify();
                                        })),
                                    )
                            })
                            // ── 单行 4 枚简洁轻胶囊反馈类型 ──
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "反馈类型", "Type")),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .flex_1()
                                            .min_w_0()
                                            .flex_wrap()
                                            .children(fb_types.iter().map(
                                                |(tid, lbl_zh, lbl_en)| {
                                                    let active = self.modal_feedback.feedback_type == *tid;
                                                    let next_t = *tid;
                                                    segmented_item(
                                                        SharedString::from(format!(
                                                            "fb-type-{tid}"
                                                        )),
                                                        i18n::t_or("", lbl_zh, lbl_en),
                                                        active,
                                                        26.0,
                                                        pal,
                                                    )
                                                    .flex_1()
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.modal_feedback.feedback_type = next_t;
                                                            cx.notify();
                                                        },
                                                    ))
                                                },
                                            )),
                                    ),
                            )
                            // ── 问题标题（留空自动取详细说明首句） ──
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(4.5))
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
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "问题标题", "Title")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "feedback.titleOptionalHint",
                                                        "留空时自动取详细说明首句",
                                                        "Auto-fills from description if left blank",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        t3k_input(
                                            self.lazy_input(super::LazyInputSlot::FeedbackTitle),
                                            BTN_H_STANDARD,
                                        )
                                        .cleanable(true),
                                    ),
                            )
                            // ── 详细说明 ──
                            .child(
                                v_flex()
                                    .gap(px(4.5))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "详细说明", "Description")),
                                    )
                                    .child(t3k_textarea(&desc_area)),
                            )
                            // ── 统一多媒体附件托盘（截图 + 用户自录短片） ──
                            .child(media_tray_el)
                            // ── 次要字段渐进披露（默认一行折叠，点击或已填写时展开：复现步骤 + 联系方式） ──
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
                                            .id("fb-toggle-extras")
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(pal.wash))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = !extras_expanded;
                                                this.ui_flags
                                                    .insert(FB_EXTRAS_EXPANDED_KEY.into(), next);
                                                cx.notify();
                                            }))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg(
                                                            if extras_expanded {
                                                                "chevron-down"
                                                            } else {
                                                                icon_chevron_forward()
                                                            },
                                                            13.5,
                                                        )
                                                        .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "补充复现步骤与联系方式（选填）",
                                                                "Add Steps to Reproduce & Contact (Optional)",
                                                            )),
                                                    ),
                                            )
                                            .when(extras_has_content, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(7.0))
                                                        .py(px(1.0))
                                                        .rounded(px(99.0))
                                                        .bg(hex_alpha(
                                                            0x16A34A,
                                                            if pal.dark { 0x24 } else { 0x12 },
                                                        ))
                                                        .border_1()
                                                        .border_color(hex_alpha(
                                                            0x16A34A,
                                                            if pal.dark { 0x52 } else { 0x35 },
                                                        ))
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.success)
                                                        .child(i18n::t_or("", "已填写", "Filled")),
                                                )
                                            }),
                                    )
                                    .when(extras_expanded, |box_el| {
                                        box_el.child(
                                            v_flex()
                                                .w_full()
                                                .px(px(10.0))
                                                .pb(px(10.0))
                                                .pt(px(6.0))
                                                .border_t_1()
                                                .border_color(pal.divider)
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "复现步骤（建议按步骤编号）",
                                                                    "Steps to Reproduce (numbered recommended)",
                                                                )),
                                                        )
                                                        .child(t3k_textarea(&steps_area)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "联系方式（可选，便于作者跟进回复）",
                                                                    "Contact (optional, for author follow-up)",
                                                                )),
                                                        )
                                                        .child(
                                                            t3k_input(
                                                                self.lazy_input(
                                                                    super::LazyInputSlot::FeedbackContact,
                                                                ),
                                                                BTN_H_STANDARD,
                                                            )
                                                            .cleanable(true),
                                                        ),
                                                ),
                                        )
                                    }),
                            )
                            // ── 紧凑单行诊断日志开关 + 一键预览脱敏数据 ──
                            .child({
                                let log_tip = i18n::t_or(
                                    "",
                                    "附带脱敏环境快照与最近 1000 行日志，本地自动剔除个人路径、密钥、令牌、邮箱与 IP",
                                    "Includes sanitized environment snapshot & last 1,000 log lines; strips paths, keys, tokens, emails, and IPs locally",
                                );
                                h_dir()
                                    .w_full()
                                    .px(px(10.0))
                                    .py(px(7.0))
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
                                            .min_w(px(200.0))
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                Switch::new("fb-inc-logs")
                                                    .checked(self.modal_feedback.feedback_include_logs)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.modal_feedback.feedback_include_logs = *checked;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "自动附带本地脱敏诊断日志",
                                                        "Include local sanitized diagnostic logs",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("fb-logs-info-tip")
                                                    .flex()
                                                    .items_center()
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(log_tip.clone()).build(w, cx)
                                                    })
                                                    .child(
                                                        lucide_svg("info", 13.5)
                                                            .text_color(pal.text_muted),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "fb-toggle-preview",
                                            if preview_loading {
                                                i18n::t_or("", "正在脱敏采集...", "Collecting...")
                                            } else {
                                                i18n::t_or("", "预览脱敏数据", "Preview Redacted")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .loading(preview_loading)
                                        .disabled(preview_loading)
                                        .icon(t3k_btn_icon("eye"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "独立预览模式无法实时采集本地脱敏预览",
                                                        "Cannot collect live sanitized preview in standalone preview mode",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_flags
                                                .insert("fb_preview_loading".into(), true);
                                            this.ui_flags.insert("fb_preview_open".into(), true);
                                            let title = this
                                                .lazy_input(super::LazyInputSlot::FeedbackTitle)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let desc = desc_for_preview
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let steps = steps_for_preview
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let contact = this
                                                .lazy_input(super::LazyInputSlot::FeedbackContact)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let cur_shots =
                                                load_feedback_screenshots(&this.ui_strings);
                                            let cur_clip = load_feedback_clip(&this.ui_strings);
                                            let (media_arr, first_uri) =
                                                build_feedback_media_payload(
                                                    &cur_shots,
                                                    cur_clip.as_ref(),
                                                );
                                            this.fetch_rpc_into(
                                                "__fb_preview_res",
                                                "feedback.preview",
                                                json!({
                                                    "feedbackType": this.modal_feedback.feedback_type,
                                                    "title": title,
                                                    "description": desc,
                                                    "stepsToReproduce": steps,
                                                    "contact": contact,
                                                    "includeLogs": this.modal_feedback.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": media_arr,
                                                    "attachments": media_arr,
                                                }),
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                    )
                            })
                            .into_any_element()
                    }),
            )
            // ── 底部固定操作栏（我的反馈页签 / 表单态分别显示） ──
            .when_some(history_footer_el, |col, footer| col.child(footer))
            .when(!is_history_tab && !has_result, |col| {
                col.child(
                    h_dir()
                        .flex_shrink_0()
                        .pt(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            std_button(
                                "fb-gh-direct",
                                i18n::t_or("", "前往 GitHub Issues", "Open GitHub Issues"),
                                BTN_H_STANDARD,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openUrl",
                                    json!({ "url": GITHUB_ISSUES_URL }),
                                    i18n::t_or_str(
                                        "",
                                        "已打开 GitHub Issues 页面",
                                        "Opened GitHub Issues page",
                                    ),
                                    cx,
                                );
                            })),
                        )
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "fb-cancel-btn",
                                        i18n::t_or("common.cancel", "取消", "Cancel"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_feedback_heavy_cache();
                                        this.modal_feedback.active_modal = None;
                                        cx.notify();
                                    })),
                                )
                                .child({
                                    let (submit_icon, submit_label) = match flow_plan {
                                        FeedbackFlowPlan::RelaySingleStep => (
                                            "zap",
                                            if self.modal_feedback.feedback_submitting {
                                                i18n::t_or(
                                                    "",
                                                    "正在安全直提...",
                                                    "Submitting securely...",
                                                )
                                            } else {
                                                i18n::t_or("", "一键直提反馈", "Submit Instantly")
                                            },
                                        ),
                                        FeedbackFlowPlan::GithubTwoStep => (
                                            "file-archive",
                                            if self.modal_feedback.feedback_submitting {
                                                i18n::t_or(
                                                    "",
                                                    "正在脱敏打包...",
                                                    "Redacting & bundling...",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "生成脱敏包 · 下一步",
                                                    "Generate Bundle · Next",
                                                )
                                            },
                                        ),
                                        FeedbackFlowPlan::GithubSingleDirect => (
                                            "external-link",
                                            if self.modal_feedback.feedback_submitting {
                                                i18n::t_or(
                                                    "",
                                                    "正在准备预填链接...",
                                                    "Preparing prefilled link...",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "打开预填 GitHub Issue",
                                                    "Open Prefilled GitHub Issue",
                                                )
                                            },
                                        ),
                                    };
                                    let submit_channel = selected_channel.as_str();
                                    std_button("fb-submit-btn", submit_label, BTN_H_STANDARD)
                                        .primary()
                                        .loading(self.modal_feedback.feedback_submitting)
                                        .disabled(self.modal_feedback.feedback_submitting)
                                        .icon(t3k_btn_icon(submit_icon))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let title_input = this
                                                .lazy_input(super::LazyInputSlot::FeedbackTitle)
                                                .clone();
                                            let raw_title =
                                                title_input.read(cx).value().to_string();
                                            let desc = desc_for_submit
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let title = match resolve_feedback_submission_title(
                                                &raw_title, &desc,
                                            ) {
                                                Ok(t) => t,
                                                Err(err_key) => {
                                                    let msg = i18n::t_or_str(
                                                        err_key,
                                                        "请至少填写「问题标题」或「详细说明」其中一项",
                                                        "Please fill in at least the Title or Description",
                                                    );
                                                    this.ui_strings
                                                        .insert("fb_error".into(), msg.clone());
                                                    this.toast_text = Some((msg, true));
                                                    title_input.update(cx, |st, cx| {
                                                        st.focus(window, cx)
                                                    });
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "独立预览模式无法打包本地诊断日志",
                                                        "Cannot bundle local diagnostic logs in standalone preview mode",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_strings.remove("fb_error");
                                            this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                            this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                            let steps = steps_for_submit
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let contact = this
                                                .lazy_input(super::LazyInputSlot::FeedbackContact)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let cur_shots =
                                                load_feedback_screenshots(&this.ui_strings);
                                            let cur_clip = load_feedback_clip(&this.ui_strings);
                                            let (media_arr, first_uri) =
                                                build_feedback_media_payload(
                                                    &cur_shots,
                                                    cur_clip.as_ref(),
                                                );
                                            let fb_type = if matches!(
                                                this.modal_feedback.feedback_type,
                                                "bug" | "feature" | "performance" | "other"
                                            ) {
                                                this.modal_feedback.feedback_type
                                            } else {
                                                "feature"
                                            };
                                            this.modal_feedback.feedback_submitting = true;
                                            let q = this.pending_action_results.clone();
                                            let dirty = this.async_dirty.clone();
                                            call_rpc(
                                                "settings",
                                                "feedback.submit",
                                                json!({
                                                    "submitChannel": submit_channel,
                                                    "feedbackType": fb_type,
                                                    "title": title,
                                                    "description": desc,
                                                    "stepsToReproduce": steps,
                                                    "contact": contact,
                                                    "includeLogs": this.modal_feedback.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": media_arr,
                                                    "attachments": media_arr,
                                                }),
                                                move |val| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_feedback_submit".to_string(), val));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                },
                                            );
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
            })
            // ── 窗内半透明暗幕图片放大预览浮层（绝对定位覆盖反馈窗，Esc/点遮罩仅关闭预览） ──
            .when_some(lightbox_el, |col, lb| col.child(lb))
    }
}
