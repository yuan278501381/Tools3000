// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_result.rs — 脱敏核验子视图与双轨提交结果视图
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 渲染「脱敏数据核验页」专注子视图
    pub(super) fn render_feedback_preview_view(
        &self,
        pal: GpuiPalette,
        screenshots_count: usize,
        clip_count: usize,
        preview_loading: bool,
        preview_val: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Div {
        let rtl = is_rtl();
        let redactions = preview_val
            .and_then(|v| v.get("totalRedactions"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let report_txt = preview_val
            .and_then(|v| v.get("markdownReport"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let total_lines = report_txt.lines().count();
        let report_for_copy = report_txt.clone();
        let mono_font = resolved_mono_font_family(cx);

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(16.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .flex_shrink_0()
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
                                std_button(
                                    "fb-preview-back-top",
                                    i18n::t_or("", "返回反馈表单", "Back to Form"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(icon_arrow_back()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_flags.insert("fb_preview_open".into(), false);
                                    cx.notify();
                                })),
                            )
                            .child(
                                h_dir()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(0x16A34A, if pal.dark { 0x24 } else { 0x14 }))
                                    .border_1()
                                    .border_color(hex_alpha(
                                        0x16A34A,
                                        if pal.dark { 0x56 } else { 0x3A },
                                    ))
                                    .gap(px(5.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 12.5).text_color(pal.success))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.success)
                                            .child(if preview_loading {
                                                i18n::t_or_str(
                                                    "",
                                                    "正在本地扫描并脱敏...",
                                                    "Scanning & redacting locally...",
                                                )
                                            } else {
                                                fmt_bilingual(
                                                    "已在本地脱敏 {{count}} 处隐私字段",
                                                    "Redacted {{count}} private fields locally",
                                                    &[("count", &redactions.to_string())],
                                                )
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                std_button(
                                    "fb-preview-copy",
                                    i18n::t_or("", "复制脱敏报文", "Copy Sanitized Report"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .disabled(preview_loading || report_txt.is_empty())
                                .icon(t3k_btn_icon("copy"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        report_for_copy.clone(),
                                    ));
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "已复制完整脱敏诊断报文到剪贴板",
                                            "Full sanitized diagnostic report copied to clipboard",
                                        ),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            )
                            .child(
                                icon_button(
                                    "close-feedback-preview",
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
            .child(
                h_dir()
                    .flex_shrink_0()
                    .px(px(10.0))
                    .py(px(6.5))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "以下为即将提交/打包的完整本地脱敏报文，返回后您填写的内容与媒体附件完整保留",
                                "Complete locally redacted report ready to submit or export; your inputs and media stay intact when you return",
                            )),
                    )
                    .when(!preview_loading, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(fmt_bilingual(
                                    "共 {{lines}} 行 · 截图 {{shots}} · 短片 {{clips}}",
                                    "{{lines}} lines · {{shots}} img · {{clips}} clip",
                                    &[
                                        ("lines", &total_lines.to_string()),
                                        ("shots", &screenshots_count.to_string()),
                                        ("clips", &clip_count.to_string()),
                                    ],
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .id("fb-preview-full-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.paper_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .overflow_y_scrollbar()
                    .child(if preview_loading {
                        v_flex()
                            .w_full()
                            .py(px(64.0))
                            .px(px(20.0))
                            .items_center()
                            .justify_center()
                            .gap(px(10.0))
                            .child(lucide_svg("loader-circle", 24.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_center()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "",
                                        "正在本地收集并执行 10 规则隐私脱敏...",
                                        "Collecting diagnostics and running 10-rule local privacy redaction...",
                                    )),
                            )
                            .into_any_element()
                    } else if report_txt.is_empty() {
                        v_flex()
                            .w_full()
                            .py(px(56.0))
                            .items_center()
                            .gap(px(8.0))
                            .child(lucide_svg("info", 20.0).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "暂无可预览的脱敏报文内容",
                                        "No sanitized report content available to preview",
                                    )),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .p(px(12.0))
                            .when(rtl, |d| d.pl(px(16.0)))
                            .when(!rtl, |d| d.pr(px(16.0)))
                            .font_family(mono_font)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(crate::typography::spx(18.5))
                            .text_color(pal.text_primary)
                            .whitespace_normal()
                            .child(report_txt)
                            .into_any_element()
                    }),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("shield", 13.0).text_color(pal.success))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "已自动清除用户名、路径、API 密钥、邮箱与 IP",
                                        "Usernames, paths, API keys, emails, and IPs are automatically redacted",
                                    )),
                            ),
                    )
                    .child(
                        std_button(
                            "fb-preview-back-bottom",
                            i18n::t_or("", "返回反馈表单", "Back to Form"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon(icon_arrow_back()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_flags.insert("fb_preview_open".into(), false);
                            cx.notify();
                        })),
                    ),
            )
    }

    /// 渲染双通道提交结果页（免登录 1 步闭环成功页 / GitHub 第 2 步极简行动指引页）
    pub(super) fn render_feedback_result_view(
        &self,
        pal: GpuiPalette,
        mono_font: &SharedString,
        selected_channel: FeedbackSubmitChannel,
        media_total_count: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let res = self.modal_feedback.feedback_result.as_ref()?;
        let issue_opened = self
            .ui_flags
            .get(FB_ISSUE_OPENED_KEY)
            .copied()
            .unwrap_or(false);
        let include_logs_now = self.modal_feedback.feedback_include_logs;

        let mode = res
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("fallback_local");
        let is_relay_submitted = mode == "relay_submitted";
        let is_github_direct = mode == "github_direct";
        let requested_channel = res
            .get("requestedChannel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(selected_channel.as_str());
        let is_relay_fallback =
            requested_channel.eq_ignore_ascii_case(FB_CHANNEL_RELAY) && !is_relay_submitted;
        let relay_fallback_reason = res
            .get("relayFallbackReason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let tracking_id = res
            .get("trackingId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let redactions = res
            .get("totalRedactions")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let bundle_path = res
            .get("exportedBundlePath")
            .or_else(|| res.get("bundlePath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let bundle_required = res
            .get("bundleRequired")
            .and_then(Value::as_bool)
            .unwrap_or(!bundle_path.is_empty());
        let copied_to_clipboard = res
            .get("copiedToClipboard")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let screenshot_path = res
            .get("exportedScreenshotPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let exported_media_count = res
            .get("exportedScreenshotPaths")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| if screenshot_path.is_empty() { 0 } else { 1 });
        let packed_media_count = if is_relay_submitted {
            exported_media_count.max(media_total_count)
        } else {
            exported_media_count
        };
        let issue_url = res
            .get("issueUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://github.com/yuan278501381/Tools3000/issues/new")
            .to_string();
        let md_report = res
            .get("markdownReport")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if is_relay_submitted {
            let url_open = issue_url.clone();
            let url_copy = issue_url.clone();
            let url_tip = issue_url.clone();
            let summary_desc = match (include_logs_now, packed_media_count > 0) {
                (true, true) => fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带诊断日志与 {{media}} 份媒体附件",
                    "Redacted {{redactions}} private fields locally and automatically attached diagnostic logs and {{media}} media attachment(s)",
                    &[
                        ("redactions", &redactions.to_string()),
                        ("media", &packed_media_count.to_string()),
                    ],
                ),
                (true, false) => fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带脱敏诊断日志",
                    "Redacted {{redactions}} private fields locally and automatically attached sanitized diagnostic logs",
                    &[("redactions", &redactions.to_string())],
                ),
                (false, true) => fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带 {{media}} 份媒体附件",
                    "Redacted {{redactions}} private fields locally and automatically attached {{media}} media attachment(s)",
                    &[
                        ("redactions", &redactions.to_string()),
                        ("media", &packed_media_count.to_string()),
                    ],
                ),
                (false, false) => fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息，已通过官方加密网关直达公开 Issue",
                    "Redacted {{redactions}} private fields locally and published directly via the official encrypted relay",
                    &[("redactions", &redactions.to_string())],
                ),
            };

            return Some(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(16.0))
                            .rounded(px(R_CARD))
                            .bg(hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x10 }))
                            .border_1()
                            .border_color(hex_alpha(0x16A34A, if pal.dark { 0x58 } else { 0x3A }))
                            .gap(px(11.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(11.0))
                                    .items_start()
                                    .child(
                                        div()
                                            .size(px(34.0))
                                            .rounded(px(99.0))
                                            .flex_shrink_0()
                                            .bg(pal.success)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("check", 19.0)
                                                    .text_color(Hsla::from(rgb(0xFFFFFF))),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.5))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_TITLE,
                                                            ))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "反馈已免登录一键直提成功",
                                                                "Feedback Submitted Instantly Without Login",
                                                            )),
                                                    )
                                                    .when(!tracking_id.is_empty(), |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(9.0))
                                                                .py(px(2.0))
                                                                .rounded(px(99.0))
                                                                .flex_shrink_0()
                                                                .bg(pal.surface_bg)
                                                                .border_1()
                                                                .border_color(hex_alpha(
                                                                    0x16A34A,
                                                                    if pal.dark {
                                                                        0x66
                                                                    } else {
                                                                        0x45
                                                                    },
                                                                ))
                                                                .font_family(mono_font.clone())
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.success)
                                                                .child(ltr_isolate(&tracking_id)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .line_height(crate::typography::spx(19.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(summary_desc),
                                            ),
                                    ),
                            )
                            .when(!issue_url.is_empty(), |card| {
                                card.child(
                                    h_dir()
                                        .id("fb-relay-issue-url-chip")
                                        .w_full()
                                        .min_w_0()
                                        .px(px(9.0))
                                        .py(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .items_center()
                                        .gap(px(6.5))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(url_tip.clone()).build(w, cx)
                                        })
                                        .child(
                                            lucide_svg("link-2", 13.0)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_font.clone())
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&issue_url)),
                                        ),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .pt(px(2.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button(
                                            "fb-relay-open-issue",
                                            i18n::t_or(
                                                "",
                                                "在浏览器中查看 Issue 进度",
                                                "View Issue Progress in Browser",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "feedback.openExternalUrl",
                                                json!({ "url": url_open, "bundlePath": "" }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已在浏览器中打开 GitHub Issue 页面",
                                                    "Opened GitHub Issue page in browser",
                                                ),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "fb-relay-track-in-app",
                                            i18n::t_or(
                                                "",
                                                "在「我的反馈」中追踪",
                                                "Track in My Feedback",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("message-square-text"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modal_feedback.feedback_result = None;
                                            this.switch_to_feedback_history_tab(cx);
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "fb-relay-copy-url",
                                            i18n::t_or("", "复制 Issue 链接", "Copy Issue Link"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("copy"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                url_copy.clone(),
                                            ));
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "已复制公开 Issue 链接到剪贴板",
                                                    "Public Issue link copied to clipboard",
                                                ),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "fb-relay-done-close",
                                            i18n::t_or("", "完成并关闭", "Done & Close"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_feedback_heavy_cache();
                                            this.modal_feedback.feedback_result = None;
                                            this.modal_feedback.active_modal = None;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "fb-relay-new-one",
                                    i18n::t_or("", "再提一条反馈", "Submit Another"),
                                    BTN_H_STANDARD,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_feedback_heavy_cache();
                                    this.modal_feedback.feedback_result = None;
                                    if let Some(inp) = this
                                        .try_lazy_input(super::LazyInputSlot::FeedbackTitle)
                                        .cloned()
                                    {
                                        inp.update(cx, |s, cx| {
                                            s.set_value(String::new(), window, cx)
                                        });
                                    }
                                    if let Some(inp) = this
                                        .try_lazy_input(super::LazyInputSlot::FeedbackContact)
                                        .cloned()
                                    {
                                        inp.update(cx, |s, cx| {
                                            s.set_value(String::new(), window, cx)
                                        });
                                    }
                                    this.inputs.textarea_inputs.remove("fb-desc-area");
                                    this.inputs.textarea_inputs.remove("fb-steps-area");
                                    cx.notify();
                                })),
                            ),
                    )
                    .into_any_element(),
            );
        }

        // ── GitHub 第 2 步结果页（含无附件单步直达 & Relay 离线降级无缝承接） ──
        let bp_copy = bundle_path.clone();
        let bp_reveal = bundle_path.clone();
        let bp_open_issue = bundle_path.clone();
        let bp_tip = bundle_path.clone();
        let url_open = issue_url.clone();
        let needs_paste_bundle =
            !is_github_direct && (bundle_required || !bundle_path.is_empty());

        let step1_title = if is_github_direct {
            i18n::t_or(
                "",
                "已为您在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                "Opened the prefilled GitHub Issue in your browser — just click Submit",
            )
        } else if !bundle_path.is_empty() && copied_to_clipboard {
            i18n::t_or(
                "",
                "本地脱敏诊断包已生成，并已自动写入系统剪贴板",
                "Sanitized diagnostic bundle is ready and copied to your clipboard",
            )
        } else if !bundle_path.is_empty() {
            i18n::t_or(
                "",
                "本地脱敏诊断包已生成，请点击下方「重新复制诊断包」后粘贴",
                "Sanitized diagnostic bundle is ready; click 'Copy Bundle Again' below before pasting",
            )
        } else {
            i18n::t_or(
                "",
                "本地脱敏反馈报告已生成就绪",
                "Sanitized local feedback report is ready",
            )
        };

        let step1_metrics = if packed_media_count > 0 {
            fmt_bilingual(
                "已在本地脱敏 {{redactions}} 处隐私信息 · 已打包 {{media}} 份媒体附件",
                "Redacted {{redactions}} private fields locally · Bundled {{media}} media attachment(s)",
                &[
                    ("redactions", &redactions.to_string()),
                    ("media", &packed_media_count.to_string()),
                ],
            )
        } else {
            fmt_bilingual(
                "已在本地脱敏 {{redactions}} 处隐私信息",
                "Redacted {{redactions}} private fields locally",
                &[("redactions", &redactions.to_string())],
            )
        };

        let fallback_reason_clean = if relay_fallback_reason.is_empty() {
            String::new()
        } else {
            friendly_backend_error(&relay_fallback_reason)
        };

        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(11.0))
                .when(is_relay_fallback, |col| {
                    col.child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.5))
                            .rounded(px(R_CONTROL))
                            .bg(hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x14 }))
                            .border_1()
                            .border_color(hex_alpha(0xD97706, if pal.dark { 0x58 } else { 0x3C }))
                            .gap(px(8.5))
                            .items_start()
                            .child(
                                lucide_svg("circle-alert", 15.0)
                                    .flex_shrink_0()
                                    .mt(px(1.5))
                                    .text_color(pal.warning),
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
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(crate::typography::spx(17.5))
                                            .text_color(pal.text_primary)
                                            .child(if !bundle_path.is_empty() {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝生成本地脱敏包，可一键改用 GitHub 发布",
                                                    "No-login instant submit is currently unavailable. A sanitized local bundle has been prepared for GitHub publishing.",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝切换至 GitHub 发布",
                                                    "No-login instant submit is currently unavailable. Switched seamlessly to GitHub publishing.",
                                                )
                                            }),
                                    )
                                    .when(!fallback_reason_clean.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(fmt_bilingual(
                                                    "详情：{{reason}}",
                                                    "Details: {{reason}}",
                                                    &[("reason", &fallback_reason_clean)],
                                                )),
                                        )
                                    }),
                            ),
                    )
                })
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(13.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0x16A34A, if pal.dark { 0x20 } else { 0x10 }))
                        .border_1()
                        .border_color(hex_alpha(0x16A34A, if pal.dark { 0x52 } else { 0x36 }))
                        .gap(px(8.5))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(9.5))
                                .items_start()
                                .child(
                                    lucide_svg("check-circle-2", 18.0)
                                        .flex_shrink_0()
                                        .mt(px(1.0))
                                        .text_color(pal.success),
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
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_SUBHEAD,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .line_height(crate::typography::spx(20.0))
                                                .text_color(pal.text_primary)
                                                .child(step1_title),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(step1_metrics),
                                        ),
                                ),
                        )
                        .when(!bundle_path.is_empty(), |card| {
                            card.child(
                                h_dir()
                                    .id("fb-bundle-path-pill")
                                    .w_full()
                                    .min_w_0()
                                    .px(px(9.0))
                                    .py(px(5.5))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .gap(px(6.5))
                                    .tooltip(move |w, cx| Tooltip::new(bp_tip.clone()).build(w, cx))
                                    .child(
                                        lucide_svg("file-archive", 13.0)
                                            .flex_shrink_0()
                                            .text_color(pal.success),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font.clone())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&bundle_path)),
                                    ),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(14.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.accent_border)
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
                                    h_dir()
                                        .px(px(8.5))
                                        .py(px(2.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(
                                            lucide_svg("external-link", 12.0)
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(if is_github_direct {
                                                    i18n::t_or(
                                                        "",
                                                        "在浏览器确认并提交",
                                                        "Confirm & Submit in Browser",
                                                    )
                                                } else {
                                                    i18n::t_or(
                                                        "",
                                                        "第 2 步 · 在浏览器发布",
                                                        "Step 2 · Publish in Browser",
                                                    )
                                                }),
                                        ),
                                )
                                .when(issue_opened, |row| {
                                    row.child(
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(
                                                0x16A34A,
                                                if pal.dark { 0x24 } else { 0x14 },
                                            ))
                                            .border_1()
                                            .border_color(hex_alpha(
                                                0x16A34A,
                                                if pal.dark { 0x55 } else { 0x3A },
                                            ))
                                            .items_center()
                                            .gap(px(4.5))
                                            .child(lucide_svg("check", 11.5).text_color(pal.success))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.success)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "已打开浏览器页面",
                                                        "Opened in browser",
                                                    )),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            h_dir().w_full().items_center().child(
                                std_button(
                                    "fb-open-issue-url",
                                    if is_github_direct && issue_opened {
                                        i18n::t_or(
                                            "",
                                            "重新打开预填的 GitHub Issue",
                                            "Reopen Prefilled GitHub Issue",
                                        )
                                    } else {
                                        i18n::t_or(
                                            "",
                                            "打开已预填的 GitHub Issue",
                                            "Open Prefilled GitHub Issue",
                                        )
                                    },
                                    36.0,
                                )
                                .px(px(16.0))
                                .primary()
                                .icon(t3k_btn_icon("external-link"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.insert(FB_ISSUE_OPENED_KEY.into(), true);
                                    this.invoke_host_action(
                                        "feedback.openExternalUrl",
                                        json!({
                                            "url": url_open,
                                            "bundlePath": bp_open_issue,
                                        }),
                                        i18n::t_or_str(
                                            "",
                                            "已在浏览器中打开预填的 GitHub Issue 页面",
                                            "Opened prefilled GitHub Issue page in browser",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                })),
                            ),
                        )
                        .child(if needs_paste_bundle {
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .flex_wrap()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "feedback.step2.pasteGuidePrefix",
                                            "网页打开后，先点击正文输入框 (Add a description) 内部，再按",
                                            "Once opened, click inside the description box first, then press",
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(pbt_keycap("Ctrl", pal))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("+"),
                                        )
                                        .child(pbt_keycap("V", pal)),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "feedback.step2.pasteGuideSuffix",
                                            "粘贴完整日志与媒体附件，点击 Submit 即可",
                                            "to paste logs & media attachments and click Submit",
                                        )),
                                )
                                .into_any_element()
                        } else {
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .gap(px(7.0))
                                .child(
                                    lucide_svg("check", 13.5)
                                        .flex_shrink_0()
                                        .text_color(pal.success),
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
                                        .child(i18n::t_or(
                                            "",
                                            "正文已自动预填完成，无需粘贴任何附件，点击 Submit 即可",
                                            "The issue body is already prefilled — no attachments to paste, just click Submit",
                                        )),
                                )
                                .into_any_element()
                        }),
                )
                .child(
                    h_dir()
                        .w_full()
                        .pt(px(2.0))
                        .gap(px(6.5))
                        .flex_wrap()
                        .items_center()
                        .when(!bundle_path.is_empty(), |row| {
                            row.child(
                                std_button(
                                    "fb-copy-bundle",
                                    i18n::t_or("", "重新复制诊断包", "Copy Bundle Again"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("copy"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "feedback.copyBundleFiles",
                                        json!({ "bundlePath": bp_copy, "screenshotPath": "" }),
                                        i18n::t_or_str(
                                            "",
                                            "已将脱敏诊断 .zip 包复制到剪贴板，在 GitHub 按 Ctrl+V 即可上传",
                                            "Diagnostic .zip bundle copied to clipboard; press Ctrl+V on GitHub to upload",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "fb-reveal-bundle",
                                    i18n::t_or("", "打开诊断包目录", "Open Bundle Folder"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "feedback.revealBundle",
                                        json!({ "path": bp_reveal }),
                                        i18n::t_or_str(
                                            "",
                                            "已在资源管理器中定位脱敏诊断包",
                                            "Located sanitized diagnostic bundle in Explorer",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                        })
                        .when(!md_report.is_empty(), |row| {
                            row.child(
                                std_button(
                                    "fb-copy-md",
                                    i18n::t_or("", "复制 Markdown 报告", "Copy Markdown Report"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("file-text"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        md_report.clone(),
                                    ));
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "已复制脱敏 Markdown 诊断报告到剪贴板",
                                            "Sanitized Markdown report copied to clipboard",
                                        ),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            )
                        })
                        .child(
                            std_button(
                                "fb-back-edit",
                                i18n::t_or("", "返回上一步修改", "Back to Edit"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal_feedback.feedback_result = None;
                                this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                cx.notify();
                            })),
                        ),
                )
                .into_any_element(),
        )
    }
}
