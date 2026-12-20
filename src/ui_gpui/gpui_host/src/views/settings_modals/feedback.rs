// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback.rs — 4 态问题反馈、多图画廊与双轨提交弹窗 (FeedbackModal)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 关闭反馈弹窗时立即释放大 Base64 截图、解码缩略图与诊断预览缓存，杜绝隐式常驻内存滞留
    pub(in crate::views::settings_view) fn clear_feedback_heavy_cache(&mut self) {
        self.ui_strings.remove(FB_SCREENSHOTS_JSON_KEY);
        self.ui_strings.remove("fb_screenshot_uri");
        self.ui_strings.remove("fb_screenshot_name");
        self.ui_strings.remove("fb_screenshot_size");
        self.ui_strings.remove("fb_error");
        self.ui_values.remove("fb_preview");
        self.ui_flags.remove("fb_preview_open");
        self.ui_flags.remove("fb_preview_loading");
        self.ui_flags.remove("fb_preview_full");
        self.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
        self.ui_flags.remove(FB_ISSUE_OPENED_KEY);
        self.domains.remove("__fb_clip_img");
        self.domains.remove("__fb_pick_imgs");
        self.domains.remove("__fb_preview_res");
        clear_feedback_thumb_cache();
    }


    // ═════════════════════════════════════════════════════════════════════════
    // 2. FeedbackModal — 4 态反馈、多图附件画廊、专注脱敏核验页与双轨结果页
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_feedback_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        // 消费异步剪贴板读图回包（追加模式，绝不静默覆盖已有截图）
        if let Some(res) = self.domains.remove("__fb_clip_img") {
            let too_large = res.get("tooLarge").and_then(Value::as_bool).unwrap_or(false);
            let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if too_large {
                let msg = i18n::t_or_str(
                    "",
                    "剪贴板图片超过 6 MB 上限，请先压缩或裁剪后再附加",
                    "Clipboard image exceeds the 6 MB limit; please compress or crop it first",
                );
                self.ui_strings.insert("fb_error".into(), msg.clone());
                self.toast_text = Some((msg, true));
            } else if ok {
                if let Some(uri) = res
                    .get("dataUri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let fname = res
                        .get("fileName")
                        .or_else(|| res.get("name"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("clipboard-screenshot.png");
                    let sz = res
                        .get("byteSize")
                        .or_else(|| res.get("size"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let mut items = load_feedback_screenshots(&self.ui_strings);
                    match append_feedback_screenshot(&mut items, fname, sz, uri.to_string()) {
                        Ok((idx_1based, final_name)) => {
                            save_feedback_screenshots(&mut self.ui_strings, &items);
                            self.ui_strings.remove("fb_error");
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "已添加第 {{index}} 张截图 ({{name}})",
                                    "Added screenshot #{{index}} ({{name}})",
                                    &[
                                        ("index", &idx_1based.to_string()),
                                        ("name", &final_name),
                                    ],
                                ),
                                false,
                            ));
                        }
                        Err("limit_reached") => {
                            let msg = i18n::t_or_str(
                                "",
                                "已附满 5 张截图，请先移除不需要的图片后再添加",
                                "Maximum of 5 screenshots reached; remove one before adding another",
                            );
                            self.toast_text = Some((msg, true));
                        }
                        Err(_) => {
                            self.toast_text = Some((
                                i18n::t_or_str(
                                    "",
                                    "当前剪贴板中没有可用图片",
                                    "No image available in clipboard",
                                ),
                                true,
                            ));
                        }
                    }
                } else {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "当前剪贴板中没有可用图片",
                            "No image available in clipboard",
                        ),
                        true,
                    ));
                }
            } else {
                self.toast_text = Some((
                    i18n::t_or_str(
                        "",
                        "剪贴板中未检测到截图图像，请先截图或复制图片",
                        "No screenshot image detected in clipboard; please capture or copy an image first",
                    ),
                    true,
                ));
            }
        }

        // 消费异步本地多图选择回包（feedback.pickImageFiles，兼容 images/screenshots/files/paths 多契约）
        if let Some(res) = self.domains.remove("__fb_pick_imgs") {
            let cancelled = res.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
            if !cancelled {
                struct PickBatchAcc {
                    items: Vec<FeedbackScreenshotItem>,
                    added_count: usize,
                    last_added_idx: usize,
                    last_added_name: String,
                    skipped_limit: usize,
                    skipped_too_large: usize,
                    last_err: Option<String>,
                }
                impl PickBatchAcc {
                    fn push_uri(&mut self, raw_name: &str, sz: u64, uri: String) {
                        if self.items.len() >= FEEDBACK_MAX_IMAGES {
                            self.skipped_limit += 1;
                            return;
                        }
                        if sz as usize > FEEDBACK_MAX_IMAGE_BYTES {
                            self.skipped_too_large += 1;
                            return;
                        }
                        if let Ok((idx, final_name)) =
                            append_feedback_screenshot(&mut self.items, raw_name, sz, uri)
                        {
                            self.added_count += 1;
                            self.last_added_idx = idx;
                            self.last_added_name = final_name;
                        }
                    }

                    fn push_path(&mut self, path_str: &str) {
                        if self.items.len() >= FEEDBACK_MAX_IMAGES {
                            self.skipped_limit += 1;
                            return;
                        }
                        match load_local_image_as_data_uri(Path::new(path_str)) {
                            Ok((uri, name, sz)) => {
                                if let Ok((idx, final_name)) =
                                    append_feedback_screenshot(&mut self.items, &name, sz, uri)
                                {
                                    self.added_count += 1;
                                    self.last_added_idx = idx;
                                    self.last_added_name = final_name;
                                }
                            }
                            Err(err) => {
                                self.last_err = Some(err);
                            }
                        }
                    }
                }

                let init_items = load_feedback_screenshots(&self.ui_strings);
                let init_len = init_items.len();
                let mut acc = PickBatchAcc {
                    items: init_items,
                    added_count: 0,
                    last_added_idx: init_len,
                    last_added_name: String::new(),
                    skipped_limit: 0,
                    skipped_too_large: res
                        .get("skippedOversized")
                        .or_else(|| res.get("skippedTooLarge"))
                        .or_else(|| res.get("tooLargeCount"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    last_err: (res
                        .get("skippedUnsupported")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        > 0)
                        .then(|| {
                            i18n::t_or_str(
                                "",
                                "仅支持 PNG / JPG / WebP / BMP / GIF 格式的图片文件",
                                "Only PNG, JPG, WebP, BMP, and GIF image files are supported",
                            )
                        }),
                };

                if let Some(arr) = res
                    .get("images")
                    .or_else(|| res.get("screenshots"))
                    .or_else(|| res.get("files"))
                    .and_then(Value::as_array)
                {
                    for entry in arr {
                        if let Some(p) = entry.as_str() {
                            acc.push_path(p);
                            continue;
                        }
                        if entry.get("tooLarge").and_then(Value::as_bool).unwrap_or(false) {
                            acc.skipped_too_large += 1;
                            continue;
                        }
                        if let Some(uri) = entry
                            .get("dataUri")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let fname = entry
                                .get("name")
                                .or_else(|| entry.get("fileName"))
                                .and_then(Value::as_str)
                                .unwrap_or("attachment.png");
                            let sz = entry
                                .get("size")
                                .or_else(|| entry.get("byteSize"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            acc.push_uri(fname, sz, uri.to_string());
                        } else if let Some(p) = entry
                            .get("path")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            acc.push_path(p);
                        }
                    }
                } else if let Some(paths) = res.get("paths").and_then(Value::as_array) {
                    for p in paths.iter().filter_map(Value::as_str) {
                        acc.push_path(p);
                    }
                } else if let Some(uri) = res
                    .get("dataUri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let fname = res
                        .get("name")
                        .or_else(|| res.get("fileName"))
                        .and_then(Value::as_str)
                        .unwrap_or("attachment.png");
                    let sz = res
                        .get("size")
                        .or_else(|| res.get("byteSize"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    acc.push_uri(fname, sz, uri.to_string());
                } else if let Some(p) = res
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    acc.push_path(p);
                }

                let PickBatchAcc {
                    items,
                    added_count,
                    last_added_idx,
                    last_added_name,
                    skipped_limit,
                    skipped_too_large,
                    last_err,
                } = acc;

                if added_count > 0 {
                    save_feedback_screenshots(&mut self.ui_strings, &items);
                    self.ui_strings.remove("fb_error");
                    let toast_msg = if added_count == 1 && skipped_limit == 0 && skipped_too_large == 0 {
                        fmt_bilingual(
                            "已添加第 {{index}} 张截图 ({{name}})",
                            "Added screenshot #{{index}} ({{name}})",
                            &[
                                ("index", &last_added_idx.to_string()),
                                ("name", &last_added_name),
                            ],
                        )
                    } else if skipped_limit > 0 || skipped_too_large > 0 {
                        fmt_bilingual(
                            "已添加 {{added}} 张截图（当前 {{total}} / 5 张，部分图片因超 6 MB 或达 5 张上限已略过）",
                            "Added {{added}} screenshots ({{total}} / 5 total; some exceeded 6 MB or the 5-image limit)",
                            &[
                                ("added", &added_count.to_string()),
                                ("total", &items.len().to_string()),
                            ],
                        )
                    } else {
                        fmt_bilingual(
                            "已添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                            "Added {{added}} screenshots ({{total}} / 5 total; latest: {{name}})",
                            &[
                                ("added", &added_count.to_string()),
                                ("total", &items.len().to_string()),
                                ("name", &last_added_name),
                            ],
                        )
                    };
                    self.toast_text = Some((toast_msg, false));
                } else if skipped_too_large > 0 {
                    let msg = i18n::t_or_str(
                        "",
                        "所选图片超过 6 MB 上限，请压缩或裁剪后再附加",
                        "Selected image exceeds the 6 MB limit; please compress or crop it first",
                    );
                    self.ui_strings.insert("fb_error".into(), msg.clone());
                    self.toast_text = Some((msg, true));
                } else if skipped_limit > 0 {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "已附满 5 张截图，请先移除不需要的图片后再添加",
                            "Maximum of 5 screenshots reached; remove one before adding another",
                        ),
                        true,
                    ));
                } else if let Some(err) = last_err {
                    self.ui_strings.insert("fb_error".into(), err.clone());
                    self.toast_text = Some((err, true));
                } else if let Some(raw_err) = res
                    .get("errorMessage")
                    .or_else(|| res.get("error"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let msg = friendly_backend_error(raw_err);
                    self.ui_strings.insert("fb_error".into(), msg.clone());
                    self.toast_text = Some((msg, true));
                }
            }
        }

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

        // 严格修正 P0 枚举（兼容兜底：杜绝历史 "suggestion" 泄漏）
        if !matches!(self.feedback_type, "bug" | "feature" | "performance" | "other") {
            self.feedback_type = "feature";
        }
        let fb_types: &[(&str, &str, &str)] = &[
            ("bug", "功能缺陷", "Bug Report"),
            ("feature", "功能建议", "Feature Request"),
            ("performance", "性能与内存", "Performance & Memory"),
            ("other", "其他反馈", "Other"),
        ];

        let desc_ph = i18n::t_or_str(
            "",
            "请详细描述遇到的问题现象、预期行为与实际表现，或您的功能改进构想...",
            "Describe the issue, expected vs. actual behavior, or your feature idea...",
        );
        let steps_ph = i18n::t_or_str(
            "",
            "1. 打开 ...\n2. 按下 ...\n3. 观察到 ...",
            "1. Open ...\n2. Press ...\n3. Observe ...",
        );
        let desc_area = self.get_or_create_textarea(
            "fb-desc-area",
            &desc_ph,
            2,
            6,
            window,
            cx,
        );
        let steps_area = self.get_or_create_textarea(
            "fb-steps-area",
            &steps_ph,
            3,
            6,
            window,
            cx,
        );

        let fb_error = self.ui_strings.get("fb_error").cloned().unwrap_or_default();
        let screenshots = load_feedback_screenshots(&self.ui_strings);
        let screenshots_count = screenshots.len();
        let preview_open = self.ui_flags.get("fb_preview_open").copied().unwrap_or(false);
        let preview_loading = self.ui_flags.get("fb_preview_loading").copied().unwrap_or(false);
        let preview_val = self.ui_values.get("fb_preview").cloned();
        let has_result = self.feedback_result.is_some();

        // ── 方案 A：专注「脱敏数据核验页」子视图（点击「预览脱敏数据」立即切入，0 滚动寻址） ──
        if !has_result && preview_open {
            let redactions = preview_val
                .as_ref()
                .and_then(|v| v.get("totalRedactions"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let report_txt = preview_val
                .as_ref()
                .and_then(|v| v.get("markdownReport"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let total_lines = report_txt.lines().count();
            let report_for_copy = report_txt.clone();
            let mono_font = resolved_mono_font_family(cx);

            return v_flex()
                .w_full()
                .flex_1()
                .min_h_0()
                .p(px(16.0))
                .gap(px(10.0))
                // 顶部固定头栏：← 返回反馈表单 + 绿色脱敏统计徽章 + 复制脱敏报文 + 关闭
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
                                        .border_color(hex_alpha(0x16A34A, if pal.dark { 0x56 } else { 0x3A }))
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.5).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                                ),
                        ),
                )
                // 核验页说明与元信息条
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
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or(
                                    "",
                                    "以下为即将打包/提交的完整本地脱敏报文，返回后您填写的表单内容与截图附件均完整保留",
                                    "Complete locally redacted report ready for export/submission; your form inputs and screenshots stay intact when you return",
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
                                        "共 {{lines}} 行 · 附件 {{shots}} 张",
                                        "{{lines}} lines · {{shots}} screenshots",
                                        &[
                                            ("lines", &total_lines.to_string()),
                                            ("shots", &screenshots_count.to_string()),
                                        ],
                                    )),
                            )
                        }),
                )
                // 100% 全高单轴可流畅滚动完整等宽脱敏报文主体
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
                                .child(
                                    lucide_svg("loader-circle", 24.0)
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or(
                                            "",
                                            "正在本地收集并执行 10 规则隐私脱敏...",
                                            "Collecting diagnostics and running 10-rule local privacy redaction...",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "全程仅在本地处理，不会向任何外部服务器上传未确认数据",
                                            "Processed strictly locally; nothing is sent externally before your confirmation",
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                                .line_height(crate::typography::spx(18.5))
                                .text_color(pal.text_primary)
                                .whitespace_normal()
                                .child(report_txt)
                                .into_any_element()
                        }),
                )
                // 核验页底部便捷返回条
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                );
        }

        let selected_channel = normalize_feedback_channel(
            self.ui_strings.get(FB_SUBMIT_CHANNEL_KEY).map(String::as_str),
        );
        let flow_plan = resolve_feedback_flow_plan(
            selected_channel,
            self.feedback_include_logs,
            screenshots_count,
        );
        let is_relay_channel = selected_channel == FeedbackSubmitChannel::Relay;
        let is_github_channel = !is_relay_channel;

        // 无日志无截图单步直达（mode == "github_direct"）时，自动触发一次浏览器打开预填 GitHub Issue
        let pending_direct_open_url: Option<String> = self.feedback_result.as_ref().and_then(|res| {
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

        let stepper_mode = resolve_feedback_stepper_mode(flow_plan, self.feedback_result.as_ref());
        let mono_font = resolved_mono_font_family(cx);
        let issue_opened = self
            .ui_flags
            .get(FB_ISSUE_OPENED_KEY)
            .copied()
            .unwrap_or(false);
        let include_logs_now = self.feedback_include_logs;

        // 构造双通道提交结果视图（免登录 1 步闭环成功页 / GitHub 第 2 步极简行动指引页）
        let result_body: Option<AnyElement> = self.feedback_result.as_ref().map(|res| {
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
            let exported_shots_from_res = res
                .get("exportedScreenshotPaths")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .filter(|&n| n > 0)
                .unwrap_or_else(|| if screenshot_path.is_empty() { 0 } else { 1 });
            let packed_shots_count = if is_relay_submitted {
                exported_shots_from_res.max(screenshots_count)
            } else {
                exported_shots_from_res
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
                let summary_desc = match (include_logs_now, packed_shots_count > 0) {
                    (true, true) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带诊断日志与 {{shots}} 张截图",
                        "Redacted {{redactions}} private fields locally and automatically attached diagnostic logs and {{shots}} screenshots",
                        &[
                            ("redactions", &redactions.to_string()),
                            ("shots", &packed_shots_count.to_string()),
                        ],
                    ),
                    (true, false) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带脱敏诊断日志",
                        "Redacted {{redactions}} private fields locally and automatically attached sanitized diagnostic logs",
                        &[("redactions", &redactions.to_string())],
                    ),
                    (false, true) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带 {{shots}} 张截图",
                        "Redacted {{redactions}} private fields locally and automatically attached {{shots}} screenshots",
                        &[
                            ("redactions", &redactions.to_string()),
                            ("shots", &packed_shots_count.to_string()),
                        ],
                    ),
                    (false, false) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，已通过官方加密网关直达公开 Issue",
                        "Redacted {{redactions}} private fields locally and published directly via the official encrypted relay",
                        &[("redactions", &redactions.to_string())],
                    ),
                };

                return v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    // 绿色大确认卡（真 · 1 步闭环）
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
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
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
                                                                    if pal.dark { 0x66 } else { 0x45 },
                                                                ))
                                                                .font_family(mono_font.clone())
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&issue_url)),
                                        ),
                                )
                            }),
                    )
                    // 主操作条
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
                                            i18n::t_or("", "在「我的反馈」中追踪", "Track in My Feedback"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("message-square-text"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.feedback_result = None;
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
                                            this.feedback_result = None;
                                            this.active_modal = None;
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
                                    this.feedback_result = None;
                                    if let Some(inp) =
                                        this.try_lazy_input(super::LazyInputSlot::FeedbackTitle).cloned()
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
                                    this.textarea_inputs.remove("fb-desc-area");
                                    this.textarea_inputs.remove("fb-steps-area");
                                    cx.notify();
                                })),
                            ),
                    )
                    .into_any_element();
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

            let step1_metrics = if packed_shots_count > 0 {
                fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息 · 已打包 {{shots}} 张截图",
                    "Redacted {{redactions}} private fields locally · Bundled {{shots}} screenshots",
                    &[
                        ("redactions", &redactions.to_string()),
                        ("shots", &packed_shots_count.to_string()),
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

            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(11.0))
                // 可选：Relay 通道离线/网关未就绪降级琥珀提示条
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
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(crate::typography::spx(17.5))
                                            .text_color(pal.text_primary)
                                            .child(if !bundle_path.is_empty() {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝生成本地脱敏包，可一键改用 GitHub 发布，填写内容完整保留",
                                                    "No-login instant submit is currently unavailable (offline or relay not ready). A sanitized local bundle has been prepared so you can publish via GitHub with all inputs preserved.",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝切换至 GitHub 发布，填写内容完整保留",
                                                    "No-login instant submit is currently unavailable (offline or relay not ready). Switched seamlessly to GitHub publishing with all inputs preserved.",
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                // 步骤 1 已完成状态卡（绿色柔和底）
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&bundle_path)),
                                    ),
                            )
                        }),
                )
                // 步骤 2 核心行动卡（视觉唯一焦点，消除冗余点击与按钮堆砌）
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                        // 唯一蓝色大主按钮
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .child(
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
                        // 紧贴主按钮下方的实体键帽引导行 / 无附件直发说明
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("+"),
                                        )
                                        .child(pbt_keycap("V", pal)),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "feedback.step2.pasteGuideSuffix",
                                            "粘贴完整日志与截图，点击 Submit 即可",
                                            "to paste logs & screenshots and click Submit",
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                // 次级辅助工具条（轻量紧凑，不抢主视觉）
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
                                this.feedback_result = None;
                                this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                cx.notify();
                            })),
                        ),
                )
                .into_any_element()
        });

        // 构造表单提交与预览回调所共享的克隆句柄
        let desc_for_preview = desc_area.clone();
        let steps_for_preview = steps_area.clone();
        let desc_for_submit = desc_area.clone();
        let steps_for_submit = steps_area.clone();
        let is_history_tab = self.is_feedback_history_tab();
        let tab_strip_el = self.render_feedback_tab_strip(pal, cx);
        let history_body_el = is_history_tab.then(|| self.render_feedback_history_body(pal, cx));
        let history_footer_el =
            is_history_tab.then(|| self.render_feedback_history_footer(pal, cx));

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(16.0))
            .gap(px(10.0))
            // 表单态 Ctrl+V 全局快捷贴图（剪贴板有纯文本时完全放行给输入框，纯图片时直接追加截图）
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.feedback_result.is_some()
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
                let cur_items = load_feedback_screenshots(&this.ui_strings);
                if cur_items.len() >= FEEDBACK_MAX_IMAGES {
                    this.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "已附满 5 张截图，请先移除不需要的图片后再添加",
                            "Maximum of 5 screenshots reached; remove one before adding another",
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                if !is_ipc_connected() {
                    this.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "独立预览模式无法读取系统剪贴板图片",
                            "Cannot read system clipboard image in standalone preview mode",
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                this.fetch_rpc_into("__fb_clip_img", "feedback.readClipboardImage", json!({}), cx);
            }))
            // ── 顶部标题栏 + 10 规则本地隐私脱敏徽标（双击空白/标题区放大或还原） ──
            .child(
                attach_modal_header_double_click(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0)),
                    "modal_expanded",
                    cx,
                )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(3.0))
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
                                            .child(i18n::t_or("", "问题反馈与诊断打包", "Feedback & Diagnostic Bundle")),
                                    )
                                    .child(
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x14 }))
                                            .border_1()
                                            .border_color(hex_alpha(0x16A34A, if pal.dark { 0x52 } else { 0x35 }))
                                            .gap(px(4.5))
                                            .items_center()
                                            .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.success)
                                                    .child(i18n::t_or("", "10 规则本地隐私脱敏", "10-Rule Local Privacy Redaction")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "提交或导出前自动在本地清除用户名、路径、API 密钥、邮箱与 IP，全程可控可预览",
                                        "Automatically strips usernames, paths, API keys, emails, and IPs locally before export or submission — fully previewable",
                                    )),
                            ),
                    )
                    .child(
                        stop_modal_header_double_click(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .items_center(),
                        )
                        .child(self.render_modal_expand_button("fb-expand", "modal_expanded", cx))
                        .child(
                            icon_button("close-feedback", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_feedback_heavy_cache();
                                    this.active_modal = None;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            // ── 顶部双页签切换条（提交新反馈 / 我的反馈） ──
            .child(tab_strip_el)
            // ── 顶部动态进度条（Stepper — 提交新反馈页签显示） ──
            .when(!is_history_tab, |col| col.child(render_feedback_stepper(stepper_mode, pal)))
            // ── 单层可滚动主体（严禁嵌套子滚动劫持滚轮，自适应视口高度零裁切） ──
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
                            .gap(px(9.5))
                            .when(!fb_error.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .px(px(11.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(hex_alpha(0xDC2626, if pal.dark { 0x24 } else { 0x12 }))
                                        .border_1()
                                        .border_color(hex_alpha(0xDC2626, if pal.dark { 0x58 } else { 0x38 }))
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("circle-alert", 14.5).flex_shrink_0().text_color(pal.danger))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.danger)
                                                .child(fb_error.clone()),
                                        ),
                                )
                            })
                            // 精炼双通道单选卡片（默认选中 GitHub Issue，一眼看清核心区别与步骤数）
                            .child({
                                let gh_flow_hint = if self.feedback_include_logs || screenshots_count > 0 {
                                    i18n::t_or(
                                        "",
                                        "2 步：自动打包复制 → 打开页粘贴提交",
                                        "2 steps: auto-bundle & copy -> open page & paste",
                                    )
                                } else {
                                    i18n::t_or(
                                        "",
                                        "1 步：自动预填正文，打开即发",
                                        "1 step: prefilled body, open & submit",
                                    )
                                };
                                let gh_card_bg = if is_github_channel {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                };
                                let gh_card_border = if is_github_channel {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                };
                                let relay_card_bg = if is_relay_channel {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                };
                                let relay_card_border = if is_relay_channel {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                };
                                let radio_dot = |selected: bool| {
                                    div()
                                        .size(px(16.0))
                                        .rounded(px(99.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if selected { pal.accent } else { pal.surface_bg })
                                        .border_1()
                                        .border_color(if selected {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .when(selected, |d| {
                                            d.child(
                                                lucide_svg("check", 10.5)
                                                    .text_color(Hsla::from(rgb(0xFFFFFF))),
                                            )
                                        })
                                };

                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "提交方式", "Submission Channel")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(9.0))
                                            .items_stretch()
                                            // 左卡：GitHub Issue（默认 · 双向沟通）
                                            .child(
                                                v_flex()
                                                    .id("fb-channel-github")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(10.5))
                                                    .rounded(px(R_CARD))
                                                    .bg(gh_card_bg)
                                                    .border_1()
                                                    .border_color(gh_card_border)
                                                    .gap(px(5.5))
                                                    .cursor_pointer()
                                                    .when(!is_github_channel, |d| {
                                                        d.hover(move |s| {
                                                            s.bg(pal.surface_bg)
                                                                .border_color(pal.border_subtle)
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_strings.insert(
                                                            FB_SUBMIT_CHANNEL_KEY.into(),
                                                            FB_CHANNEL_GITHUB.into(),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.0))
                                                            .child(
                                                                h_dir()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .flex_wrap()
                                                                    .gap(px(5.5))
                                                                    .child(
                                                                        lucide_svg("message-square-text", 14.5)
                                                                            .flex_shrink_0()
                                                                            .text_color(if is_github_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.text_primary)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "GitHub Issue",
                                                                                "GitHub Issue",
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(6.5))
                                                                            .py(px(1.5))
                                                                            .rounded(px(99.0))
                                                                            .flex_shrink_0()
                                                                            .bg(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark { 0x24 } else { 0x14 },
                                                                            ))
                                                                            .border_1()
                                                                            .border_color(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark { 0x52 } else { 0x35 },
                                                                            ))
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "推荐 · 可沟通",
                                                                                "Recommended · Two-way",
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(radio_dot(is_github_channel)),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .line_height(crate::typography::spx(17.0))
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "使用个人 GitHub 账号发布，可追踪修复进度并收到作者回复",
                                                                "Publish with your GitHub account to track fixes and receive author replies",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .pt(px(3.0))
                                                            .border_t_1()
                                                            .border_color(if is_github_channel {
                                                                pal.accent_border
                                                            } else {
                                                                pal.divider
                                                            })
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if is_github_channel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(gh_flow_hint),
                                                    ),
                                            )
                                            // 右卡：免登录一键直提（1 步 · 免账号）
                                            .child(
                                                v_flex()
                                                    .id("fb-channel-relay")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(10.5))
                                                    .rounded(px(R_CARD))
                                                    .bg(relay_card_bg)
                                                    .border_1()
                                                    .border_color(relay_card_border)
                                                    .gap(px(5.5))
                                                    .cursor_pointer()
                                                    .when(!is_relay_channel, |d| {
                                                        d.hover(move |s| {
                                                            s.bg(pal.surface_bg)
                                                                .border_color(pal.border_subtle)
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_strings.insert(
                                                            FB_SUBMIT_CHANNEL_KEY.into(),
                                                            FB_CHANNEL_RELAY.into(),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.0))
                                                            .child(
                                                                h_dir()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .flex_wrap()
                                                                    .gap(px(5.5))
                                                                    .child(
                                                                        lucide_svg("zap", 14.5)
                                                                            .flex_shrink_0()
                                                                            .text_color(if is_relay_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.text_primary)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "免登录一键直提",
                                                                                "No-Login Instant Submit",
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(6.5))
                                                                            .py(px(1.5))
                                                                            .rounded(px(99.0))
                                                                            .flex_shrink_0()
                                                                            .bg(if is_relay_channel {
                                                                                pal.surface_bg
                                                                            } else {
                                                                                pal.control_track
                                                                            })
                                                                            .border_1()
                                                                            .border_color(if is_relay_channel {
                                                                                pal.accent_border
                                                                            } else {
                                                                                pal.border_hairline
                                                                            })
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(if is_relay_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            })
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "1 步 · 免账号",
                                                                                "1 Step · No Account",
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(radio_dot(is_relay_channel)),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .line_height(crate::typography::spx(17.0))
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "无需 GitHub 账号与手动粘贴，经官方加密网关自动代建公开单",
                                                                "No GitHub account or manual paste — auto-creates a public issue via official encrypted relay",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .pt(px(3.0))
                                                            .border_t_1()
                                                            .border_color(if is_relay_channel {
                                                                pal.accent_border
                                                            } else {
                                                                pal.divider
                                                            })
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if is_relay_channel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(i18n::t_or(
                                                                "",
                                                                "自动追踪处理进度，可在「我的反馈」查看作者回复与修复状态",
                                                                "Tracks issue progress automatically — view author replies and fix status in My Feedback",
                                                            )),
                                                    ),
                                            ),
                                    )
                            })
                            // 4 态反馈类型
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "反馈类型", "Feedback Type")),
                                    )
                                    .child(
                                        segmented_track(pal).w_full().flex_wrap().children(fb_types.iter().map(|(tid, lbl_zh, lbl_en)| {
                                            let active = self.feedback_type == *tid;
                                            let next_t = *tid;
                                            segmented_item(
                                                SharedString::from(format!("fb-type-{tid}")),
                                                i18n::t_or("", lbl_zh, lbl_en),
                                                active,
                                                26.0,
                                                pal,
                                            )
                                            .flex_1()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.feedback_type = next_t;
                                                cx.notify();
                                            }))
                                        })),
                                    ),
                            )
                            // 问题标题（与详细说明二选一，留空自动取详细说明首句）
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(5.0))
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
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "问题标题", "Title")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        Input::new(
                                            self.lazy_input(super::LazyInputSlot::FeedbackTitle),
                                        )
                                        .cleanable(true),
                                    ),
                            )
                            // 详细说明（Textarea 多行文本域）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "详细说明", "Description")),
                                    )
                                    .child(Textarea::new(&desc_area)),
                            )
                            // 独立复现步骤（Textarea 多行文本域）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "复现步骤（选填，建议按步骤编号）", "Steps to Reproduce (optional, numbered recommended)")),
                                    )
                                    .child(Textarea::new(&steps_area)),
                            )
                            // 联系方式（选免登录直提时智能强化引导）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_relay_channel {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(if is_relay_channel {
                                                i18n::t_or(
                                                    "",
                                                    "联系方式（免登录推荐选填，便于跟进回复）",
                                                    "Contact (recommended for no-login follow-up)",
                                                )
                                            } else {
                                                i18n::t_or("", "联系方式（可选）", "Contact (optional)")
                                            }),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::FeedbackContact)).cleanable(true)),
                            )
                            // 多图附件画廊（最多 5 张，每张 <= 6 MB：本地多选 + 剪贴板追加 + Ctrl+V + 多图拖放 + 缩略图网格）
                            .child({
                                let at_limit = screenshots_count >= FEEDBACK_MAX_IMAGES;
                                let count_badge_label = fmt_bilingual(
                                    "已附 {{count}} / 5 张",
                                    "Attached {{count}} / 5",
                                    &[("count", &screenshots_count.to_string())],
                                );
                                let gallery_el: AnyElement = if screenshots.is_empty() {
                                    h_dir()
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .items_center()
                                        .justify_center()
                                        .gap(px(7.0))
                                        .child(lucide_svg("image", 14.5).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "可将多张 PNG / JPG / WebP 截图直接拖放至此，或按 Ctrl+V 粘贴（最多 5 张，单张 <= 6 MB）",
                                                    "Drag & drop PNG / JPG / WebP images here, or press Ctrl+V to paste (up to 5 images, <= 6 MB each)",
                                                )),
                                        )
                                        .into_any_element()
                                } else {
                                    let mut grid = v_flex().w_full().gap(px(8.0));
                                    for (row_idx, row_slice) in screenshots.chunks(3).enumerate() {
                                        let mut row = h_dir().w_full().gap(px(8.0));
                                        for (col_idx, item) in row_slice.iter().enumerate() {
                                            let abs_idx = row_idx * 3 + col_idx;
                                            let thumb_img = decode_feedback_data_uri_image_cached(&item.data_uri);
                                            let rm_tip = i18n::t_or("", "移除此截图", "Remove screenshot");
                                            let size_label = if item.size > 0 {
                                                format_bytes_human(item.size)
                                            } else {
                                                i18n::t_or_str("", "已就绪", "Ready")
                                            };
                                            let name_for_tip = item.name.clone();
                                            let card = v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(72.0))
                                                        .bg(pal.control_track)
                                                        .overflow_hidden()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(if let Some(t_img) = thumb_img {
                                                            img(ImageSource::Image(t_img))
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover)
                                                                .into_any_element()
                                                        } else {
                                                            lucide_svg("image", 18.0)
                                                                .text_color(pal.text_muted)
                                                                .into_any_element()
                                                        })
                                                        // 左上角序号微标 (#1..#5)
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .top(px(4.0))
                                                                .left(px(4.0))
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(4.0))
                                                                .bg(hex_alpha(0x090C14, 0xB8))
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Hsla::from(rgb(0xFFFFFF)))
                                                                .child(format!("#{}", abs_idx + 1)),
                                                        )
                                                        // 右上角独立移除按钮 ×
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("fb-rm-ss-{abs_idx}")))
                                                                .absolute()
                                                                .top(px(4.0))
                                                                .right(px(4.0))
                                                                .size(px(20.0))
                                                                .rounded(px(99.0))
                                                                .bg(hex_alpha(0x090C14, 0xC4))
                                                                .border_1()
                                                                .border_color(hsla(0.0, 0.0, 1.0, 0.22))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(move |s| s.bg(pal.danger))
                                                                .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let mut next = load_feedback_screenshots(&this.ui_strings);
                                                                    if abs_idx < next.len() {
                                                                        let removed = next.remove(abs_idx);
                                                                        save_feedback_screenshots(&mut this.ui_strings, &next);
                                                                        this.toast_text = Some((
                                                                            fmt_bilingual(
                                                                                "已移除截图：{{name}}",
                                                                                "Removed screenshot: {{name}}",
                                                                                &[("name", &removed.name)],
                                                                            ),
                                                                            false,
                                                                        ));
                                                                        cx.notify();
                                                                    }
                                                                }))
                                                                .child(
                                                                    lucide_svg("x", 11.0)
                                                                        .text_color(Hsla::from(rgb(0xFFFFFF))),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .px(px(7.0))
                                                        .py(px(5.0))
                                                        .gap(px(1.0))
                                                        .items_start_dir()
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("fb-ss-name-{abs_idx}")))
                                                                .w_full()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .tooltip(move |w, cx| Tooltip::new(name_for_tip.clone()).build(w, cx))
                                                                .child(ltr_isolate(&item.name)),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(size_label),
                                                        ),
                                                );
                                            row = row.child(card);
                                        }
                                        for _ in row_slice.len()..3 {
                                            row = row.child(div().flex_1().min_w_0());
                                        }
                                        grid = grid.child(row);
                                    }
                                    grid.into_any_element()
                                };

                                v_flex()
                                    .id("fb-screenshot-dropzone")
                                    .p(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(8.0))
                                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                                        if paths.paths().is_empty() {
                                            return;
                                        }
                                        let mut items = load_feedback_screenshots(&this.ui_strings);
                                        let mut added_count = 0usize;
                                        let mut last_idx = items.len();
                                        let mut last_name = String::new();
                                        let mut skipped_limit = 0usize;
                                        let mut last_err: Option<String> = None;

                                        for path in paths.paths() {
                                            if items.len() >= FEEDBACK_MAX_IMAGES {
                                                skipped_limit += 1;
                                                continue;
                                            }
                                            match load_local_image_as_data_uri(path) {
                                                Ok((uri, name, sz)) => {
                                                    if let Ok((idx, final_name)) =
                                                        append_feedback_screenshot(&mut items, &name, sz, uri)
                                                    {
                                                        added_count += 1;
                                                        last_idx = idx;
                                                        last_name = final_name;
                                                    }
                                                }
                                                Err(err_msg) => {
                                                    last_err = Some(err_msg);
                                                }
                                            }
                                        }

                                        if added_count > 0 {
                                            save_feedback_screenshots(&mut this.ui_strings, &items);
                                            this.ui_strings.remove("fb_error");
                                            let msg = if added_count == 1 && skipped_limit == 0 && last_err.is_none() {
                                                fmt_bilingual(
                                                    "已添加第 {{index}} 张截图 ({{name}})",
                                                    "Added screenshot #{{index}} ({{name}})",
                                                    &[
                                                        ("index", &last_idx.to_string()),
                                                        ("name", &last_name),
                                                    ],
                                                )
                                            } else if skipped_limit > 0 || last_err.is_some() {
                                                fmt_bilingual(
                                                    "已拖放添加 {{added}} 张截图（当前 {{total}} / 5 张，部分文件因超限或格式不支持已略过）",
                                                    "Dropped {{added}} screenshots ({{total}} / 5 total; some files were skipped due to limits or unsupported format)",
                                                    &[
                                                        ("added", &added_count.to_string()),
                                                        ("total", &items.len().to_string()),
                                                    ],
                                                )
                                            } else {
                                                fmt_bilingual(
                                                    "已拖放添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                                                    "Dropped {{added}} screenshots ({{total}} / 5 total; latest: {{name}})",
                                                    &[
                                                        ("added", &added_count.to_string()),
                                                        ("total", &items.len().to_string()),
                                                        ("name", &last_name),
                                                    ],
                                                )
                                            };
                                            this.toast_text = Some((msg, false));
                                        } else if skipped_limit > 0 {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                    "Maximum of 5 screenshots reached; remove one before adding another",
                                                ),
                                                true,
                                            ));
                                        } else if let Some(err_msg) = last_err {
                                            this.ui_strings.insert("fb_error".into(), err_msg.clone());
                                            this.toast_text = Some((err_msg, true));
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        std_button(
                                                            "fb-pick-local-imgs",
                                                            i18n::t_or("", "选择本地图片", "Choose Local Images"),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .icon(t3k_btn_icon("folder-open"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let cur = load_feedback_screenshots(&this.ui_strings);
                                                            if cur.len() >= FEEDBACK_MAX_IMAGES {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                                        "Maximum of 5 screenshots reached; remove one before adding another",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            if !is_ipc_connected() {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "独立预览模式无法打开本地文件选择器，可直接拖放图片至此区域",
                                                                        "Cannot open native file picker in standalone preview; drag and drop images directly here instead",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let remaining = FEEDBACK_MAX_IMAGES - cur.len();
                                                            this.fetch_rpc_into(
                                                                "__fb_pick_imgs",
                                                                "feedback.pickImageFiles",
                                                                json!({
                                                                    "maxCount": remaining,
                                                                    "maxBytes": FEEDBACK_MAX_IMAGE_BYTES,
                                                                }),
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .child(
                                                        std_button(
                                                            "fb-paste-clip-img",
                                                            i18n::t_or("", "从剪贴板粘贴 (Ctrl+V)", "Paste from Clipboard (Ctrl+V)"),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .icon(t3k_btn_icon("clipboard-list"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let cur = load_feedback_screenshots(&this.ui_strings);
                                                            if cur.len() >= FEEDBACK_MAX_IMAGES {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                                        "Maximum of 5 screenshots reached; remove one before adding another",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            if !is_ipc_connected() {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "独立预览模式无法读取系统剪贴板图片",
                                                                        "Cannot read system clipboard image in standalone preview mode",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            this.fetch_rpc_into(
                                                                "__fb_clip_img",
                                                                "feedback.readClipboardImage",
                                                                json!({}),
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .flex_shrink_0()
                                                            .bg(if at_limit {
                                                                hex_alpha(0xD97706, if pal.dark { 0x2A } else { 0x18 })
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.control_track
                                                            })
                                                            .border_1()
                                                            .border_color(if at_limit {
                                                                hex_alpha(0xD97706, if pal.dark { 0x58 } else { 0x3D })
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_hairline
                                                            })
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if at_limit {
                                                                pal.warning
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(count_badge_label),
                                                    )
                                                    .when(screenshots_count > 0, |row| {
                                                        row.child(
                                                            flat_trash_button(
                                                                "fb-clear-all-ss",
                                                                i18n::t_or("", "清空全部截图附件", "Clear all screenshot attachments"),
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                save_feedback_screenshots(&mut this.ui_strings, &[]);
                                                                clear_feedback_thumb_cache();
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str("", "已清空全部截图附件", "Cleared all screenshot attachments"),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(!screenshots.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "也可直接按 Ctrl+V 粘贴截图或拖放更多图片（最多 5 张，每张 <= 6 MB）",
                                                    "You can also press Ctrl+V to paste or drag & drop more images (up to 5 images, <= 6 MB each)",
                                                )),
                                        )
                                    })
                                    .child(gallery_el)
                            })
                            // 脱敏日志开关 + 一键切入专注脱敏数据核验页按钮
                            .child(
                                h_dir()
                                    .pt(px(8.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                Switch::new("fb-inc-logs")
                                                    .checked(self.feedback_include_logs)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.feedback_include_logs = *checked;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_start_dir()
                                                    .gap(px(1.0))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(i18n::t_or("", "附带脱敏环境与最近 1000 行日志", "Include sanitized environment & last 1,000 log lines")),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or("", "本地自动剔除个人目录、令牌与凭据，协助快速定位根因", "Automatically removes personal paths, tokens, and credentials locally to speed up root-cause analysis")),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "fb-toggle-preview",
                                            if preview_loading {
                                                i18n::t_or("", "正在脱敏采集...", "Collecting & redacting...")
                                            } else {
                                                i18n::t_or("", "预览脱敏数据", "Preview Sanitized Data")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(preview_loading)
                                        .icon(t3k_btn_icon("eye"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str("", "独立预览模式无法实时采集本地脱敏预览", "Cannot collect live sanitized preview in standalone preview mode"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_flags.insert("fb_preview_loading".into(), true);
                                            this.ui_flags.insert("fb_preview_open".into(), true);
                                            let title = this.lazy_input(super::LazyInputSlot::FeedbackTitle).read(cx).value().trim().to_string();
                                            let desc = desc_for_preview.read(cx).value().trim().to_string();
                                            let steps = steps_for_preview.read(cx).value().trim().to_string();
                                            let contact = this.lazy_input(super::LazyInputSlot::FeedbackContact).read(cx).value().trim().to_string();
                                            let cur_shots = load_feedback_screenshots(&this.ui_strings);
                                            let (shots_arr, first_uri) = build_feedback_screenshots_payload(&cur_shots);
                                            this.fetch_rpc_into(
                                                "__fb_preview_res",
                                                "feedback.preview",
                                                json!({
                                                    "feedbackType": this.feedback_type,
                                                    "title": title,
                                                    "description": desc,
                                                    "stepsToReproduce": steps,
                                                    "contact": contact,
                                                    "includeLogs": this.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": shots_arr,
                                                }),
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                    ),
                            )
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
                            std_button("fb-gh-direct", i18n::t_or("", "前往 GitHub Issues", "Open GitHub Issues"), BTN_H_STANDARD)
                                .ghost()
                                .icon(t3k_btn_icon("external-link"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "system.openUrl",
                                        json!({ "url": GITHUB_ISSUES_URL }),
                                        i18n::t_or_str("", "已打开 GitHub Issues 页面", "Opened GitHub Issues page"),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .flex_wrap()
                                .child(
                                    std_button("fb-cancel-btn", i18n::t_or("common.cancel", "取消", "Cancel"), BTN_H_STANDARD)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_feedback_heavy_cache();
                                            this.active_modal = None;
                                            cx.notify();
                                        })),
                                )
                                .child({
                                    let (submit_icon, submit_label) = match flow_plan {
                                        FeedbackFlowPlan::RelaySingleStep => (
                                            "zap",
                                            if self.feedback_submitting {
                                                i18n::t_or("", "正在安全直提...", "Submitting securely...")
                                            } else {
                                                i18n::t_or("", "一键直提反馈", "Submit Instantly")
                                            },
                                        ),
                                        FeedbackFlowPlan::GithubTwoStep => (
                                            "file-archive",
                                            if self.feedback_submitting {
                                                i18n::t_or("", "正在脱敏打包...", "Redacting & bundling...")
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
                                            if self.feedback_submitting {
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
                                        .disabled(self.feedback_submitting)
                                        .icon(t3k_btn_icon(submit_icon))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let title_input = this
                                                .lazy_input(super::LazyInputSlot::FeedbackTitle)
                                                .clone();
                                            let raw_title = title_input.read(cx).value().to_string();
                                            let desc = desc_for_submit.read(cx).value().trim().to_string();
                                            let title = match resolve_feedback_submission_title(&raw_title, &desc) {
                                                Ok(t) => t,
                                                Err(err_key) => {
                                                    let msg = i18n::t_or_str(
                                                        err_key,
                                                        "请至少填写「问题标题」或「详细说明」其中一项",
                                                        "Please fill in at least the Title or Description",
                                                    );
                                                    this.ui_strings.insert("fb_error".into(), msg.clone());
                                                    this.toast_text = Some((msg, true));
                                                    title_input.update(cx, |st, cx| st.focus(window, cx));
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str("", "独立预览模式无法打包本地诊断日志", "Cannot bundle local diagnostic logs in standalone preview mode"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_strings.remove("fb_error");
                                            this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                            this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                            let steps = steps_for_submit.read(cx).value().trim().to_string();
                                            let contact = this.lazy_input(super::LazyInputSlot::FeedbackContact).read(cx).value().trim().to_string();
                                            let cur_shots = load_feedback_screenshots(&this.ui_strings);
                                            let (shots_arr, first_uri) = build_feedback_screenshots_payload(&cur_shots);
                                            let fb_type = if matches!(this.feedback_type, "bug" | "feature" | "performance" | "other") {
                                                this.feedback_type
                                            } else {
                                                "feature"
                                            };
                                            this.feedback_submitting = true;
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
                                                    "includeLogs": this.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": shots_arr,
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
    }

}
