// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/whats_new.rs — 双语结构化更新日志弹窗 (WhatsNewModal)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 标准化单条更新日志 Section 的分类键
fn normalize_changelog_cat(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "feature" | "feat" | "added" => "feature",
        "fix" | "bugfix" | "fixed" => "fix",
        _ => "improvement",
    }
}

/// 判定某更新 Section 是否命中关键词
fn changelog_section_matches(sec: &ReleaseSection, q_lower: &str) -> bool {
    if q_lower.is_empty() {
        return true;
    }
    if strip_markdown_inline(&sec.title).to_ascii_lowercase().contains(q_lower) {
        return true;
    }
    if let Some(attr) = &sec.attribution {
        if attr.label.to_ascii_lowercase().contains(q_lower) {
            return true;
        }
        if let Some(num) = attr.issue_number {
            if format!("#{num}").contains(q_lower) || num.to_string().contains(q_lower) {
                return true;
            }
        }
    }
    sec.items
        .iter()
        .any(|it| strip_markdown_inline(it).to_ascii_lowercase().contains(q_lower))
}

/// 分类语义色彩令牌（低饱和精准配色，兼容浅深双主题）
fn changelog_cat_visual(cat: &str, pal: GpuiPalette) -> (&'static str, &'static str, &'static str, Hsla, Hsla) {
    match cat {
        "feature" => {
            let hex = if pal.dark { 0x60A5FA } else { 0x2563EB };
            ("新功能", "New", "sparkles", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
        "fix" => {
            let hex = if pal.dark { 0xFBBF24 } else { 0xD97706 };
            ("问题修复", "Fix", "wrench", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
        _ => {
            let hex = if pal.dark { 0x34D399 } else { 0x15803D };
            ("优化改进", "Improved", "sliders-horizontal", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
    }
}

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 1. WhatsNewModal — 全量双语结构化更新日志（0 截断、真富文本 AST、社区致谢）
    // ═════════════════════════════════════════════════════════════════════════
    fn render_inline_markdown_flow(
        &self,
        raw: &str,
        base_color: Hsla,
        text_size_px: f32,
        id_prefix: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spans = parse_inline_markdown(raw);
        let mut full_text = String::with_capacity(raw.len());
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        let mut links: Vec<(String, String)> = Vec::new();

        for span in spans {
            match span {
                InlineSpan::Text(t) => {
                    full_text.push_str(&t);
                }
                InlineSpan::Bold(b) => {
                    let start = full_text.len();
                    full_text.push_str(&b);
                    let end = full_text.len();
                    if end > start {
                        highlights.push((
                            start..end,
                            HighlightStyle {
                                color: Some(pal.text_primary),
                                font_weight: Some(FontWeight::SEMIBOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
                InlineSpan::Code(c) => {
                    let start = full_text.len();
                    full_text.push(' ');
                    full_text.push_str(&c);
                    full_text.push(' ');
                    let end = full_text.len();
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(pal.accent_text),
                            background_color: Some(pal.kbd_bg),
                            font_weight: Some(FontWeight::MEDIUM),
                            ..Default::default()
                        },
                    ));
                }
                InlineSpan::Link { label, url } => {
                    let start = full_text.len();
                    full_text.push_str(&label);
                    let end = full_text.len();
                    if end > start {
                        highlights.push((
                            start..end,
                            HighlightStyle {
                                color: Some(pal.accent_text),
                                font_weight: Some(FontWeight::MEDIUM),
                                ..Default::default()
                            },
                        ));
                    }
                    links.push((label, url));
                }
            }
        }

        let styled = if highlights.is_empty() {
            StyledText::new(full_text)
        } else {
            StyledText::new(full_text).with_highlights(highlights)
        };

        let text_block = div()
            .w_full()
            .min_w_0()
            .text_start_dir()
            .text_size(crate::typography::fpx(text_size_px))
            .line_height(px((text_size_px * 1.50).max(18.5)))
            .text_color(base_color)
            .child(styled);

        if links.is_empty() {
            return text_block.into_any_element();
        }

        let mut link_row = h_dir().flex_wrap().gap(px(6.0)).items_center();
        for (idx, (label, url)) in links.into_iter().enumerate() {
            let open_url = url.clone();
            let link_id = SharedString::from(format!("{id_prefix}-lnk-{idx}"));
            link_row = link_row.child(
                h_dir()
                    .id(link_id)
                    .px(px(8.5))
                    .py(px(1.5))
                    .rounded(px(999.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(4.0))
                    .items_center()
                    .cursor_pointer()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(pal.accent_text)
                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                    .tooltip(move |w, cx| Tooltip::new(url.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke_host_action(
                            "system.openUrl",
                            json!({ "url": open_url }),
                            i18n::t_or_str("", "已在默认浏览器中打开链接", "Link opened in default browser"),
                            cx,
                        );
                    }))
                    .child(label)
                    .child(lucide_svg("external-link", 11.0).text_color(pal.accent_text)),
            );
        }

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(4.0))
            .child(text_block)
            .child(link_row)
            .into_any_element()
    }

    pub(super) fn render_whats_new_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let log = structured_changelog();
        let all_releases = &log.releases;

        // 更新日志正文语言偏好：支持右上角手动切 中文/EN，默认按当前规范语种（仅 zh/zh-TW 默认中文，其余 14 语种默认英文）
        let is_zh = match self.ui_strings.get("wn_lang").map(String::as_str) {
            Some("zh") => true,
            Some("en") => false,
            _ => {
                let loc = i18n::locale_code();
                loc == "zh" || loc == "zh-TW"
            }
        };
        let rtl = is_rtl();
        let cat_filter = self
            .ui_strings
            .get("wn_cat")
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let compact_mode = self
            .ui_strings
            .get("wn_density")
            .map(|s| s == "compact")
            .unwrap_or(false);
        let expand_all_override = self.ui_strings.get("wn_expand_all").cloned().unwrap_or_default();
        let visible_limit = self
            .ui_strings
            .get("wn_limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(10)
            .max(10);
        let focused_ver = self.ui_strings.get("wn_focus_ver").cloned().unwrap_or_default();

        // 搜索输入
        let wn_search_ph = i18n::t_or_str(
            "",
            "搜索版本号、功能名称、快捷键或修复关键词...",
            "Search version, feature, shortcut or fix...",
        );
        let search_inp = self.get_or_create_input(
            "wn-search-input",
            &wn_search_ph,
            window,
            cx,
        );
        let raw_query = search_inp.read(cx).value().to_string();
        let q_lower = raw_query.trim().to_ascii_lowercase();
        let has_query = !q_lower.is_empty();

        // 升级迁移横幅数据（兼容多种字段名）
        let prev_tag = self
            .changelog_state
            .get("prevTag")
            .or_else(|| self.changelog_state.get("previousTag"))
            .or_else(|| self.changelog_state.get("previousVersion"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let latest_tag = self
            .changelog_state
            .get("latestTag")
            .or_else(|| self.changelog_state.get("currentVersion"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| all_releases.first().map(|r| r.tag.clone()).unwrap_or_default());
        let missed_count = self
            .changelog_state
            .get("missedCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let show_upgrade_banner = !prev_tag.is_empty() && !latest_tag.is_empty() && (missed_count > 0 || prev_tag != latest_tag);

        // 全局实时分面计数（响应关键词动态更新）
        let mut cnt_feat = 0usize;
        let mut cnt_impr = 0usize;
        let mut cnt_fix = 0usize;
        for rel in all_releases {
            let blk = rel.locale_block(is_zh);
            let ver_hit = !has_query
                || rel.tag.to_ascii_lowercase().contains(&q_lower)
                || rel.version.to_ascii_lowercase().contains(&q_lower)
                || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower);
            for sec in &blk.sections {
                if !has_query || ver_hit || changelog_section_matches(sec, &q_lower) {
                    match normalize_changelog_cat(&sec.category) {
                        "feature" => cnt_feat += 1,
                        "fix" => cnt_fix += 1,
                        _ => cnt_impr += 1,
                    }
                }
            }
        }
        let cnt_total = cnt_feat + cnt_impr + cnt_fix;

        // 筛选匹配版本
        let filtered: Vec<&StructuredRelease> = all_releases
            .iter()
            .filter(|rel| {
                let blk = rel.locale_block(is_zh);
                let ver_hit = has_query
                    && (rel.tag.to_ascii_lowercase().contains(&q_lower)
                        || rel.version.to_ascii_lowercase().contains(&q_lower)
                        || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower));
                let any_sec = blk.sections.iter().any(|sec| {
                    let cat_ok = cat_filter == "all" || normalize_changelog_cat(&sec.category) == cat_filter;
                    if !cat_ok {
                        return false;
                    }
                    !has_query || ver_hit || changelog_section_matches(sec, &q_lower)
                });
                any_sec || (cat_filter == "all" && ver_hit)
            })
            .collect();

        let displayed_count = if has_query {
            filtered.len()
        } else {
            filtered.len().min(visible_limit)
        };
        let remaining_count = filtered.len().saturating_sub(displayed_count);
        let displayed: Vec<&StructuredRelease> = filtered.iter().copied().take(displayed_count).collect();

        let is_rel_expanded = |rel: &StructuredRelease, idx: usize| -> bool {
            if has_query {
                return true;
            }
            if !focused_ver.is_empty() && focused_ver == rel.version {
                return true;
            }
            if let Some(&over) = self.ui_flags.get(&format!("wn_rel:{}", rel.version)) {
                return over;
            }
            match expand_all_override.as_str() {
                "expanded" => true,
                "collapsed" => false,
                _ => idx == 0,
            }
        };

        let all_expanded = !displayed.is_empty()
            && displayed
                .iter()
                .enumerate()
                .all(|(i, r)| is_rel_expanded(r, i));

        let show_on_update = self
            .domains
            .get("general")
            .and_then(|g| g.get("showChangelogOnUpdate"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 预先构建版本卡片元素（渲染富文本需要 &Context）
        let mut release_cards: Vec<AnyElement> = Vec::with_capacity(displayed.len());
        for (idx, rel) in displayed.iter().enumerate() {
            // 若用户点击时间轴聚焦某版，且该版就在显示列表中，则标出高亮边框
            let is_focused = !focused_ver.is_empty() && focused_ver == rel.version;
            let expanded = is_rel_expanded(rel, idx);
            let blk = rel.locale_block(is_zh);
            let is_latest = all_releases.first().map(|r| r.version == rel.version).unwrap_or(idx == 0);
            let ver_key = rel.version.clone();
            let ver_key_copy = rel.version.clone();
            let tag_open = rel.tag.clone();
            let plain_export = rel.to_plain_text(is_zh);

            // 筛选当前版本可见 sections
            let ver_hit = has_query
                && (rel.tag.to_ascii_lowercase().contains(&q_lower)
                    || rel.version.to_ascii_lowercase().contains(&q_lower)
                    || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower));
            let visible_sections: Vec<&ReleaseSection> = blk
                .sections
                .iter()
                .filter(|sec| {
                    let cat_ok = cat_filter == "all" || normalize_changelog_cat(&sec.category) == cat_filter;
                    cat_ok && (!has_query || ver_hit || changelog_section_matches(sec, &q_lower))
                })
                .collect();

            // 计算该版 3 类数量
            let (mut rc_f, mut rc_i, mut rc_x) = (blk.counts.feature, blk.counts.improvement, blk.counts.fix);
            if rc_f + rc_i + rc_x == 0 {
                for s in &blk.sections {
                    match normalize_changelog_cat(&s.category) {
                        "feature" => rc_f += 1,
                        "fix" => rc_x += 1,
                        _ => rc_i += 1,
                    }
                }
            }

            let kind_badge: Option<(SharedString, Hsla, Hsla)> = match rel.kind.as_str() {
                "major" => Some((
                    i18n::t_or("", "重大版本 Major", "Major"),
                    pal.accent_text,
                    pal.accent_soft,
                )),
                "minor" => Some((
                    i18n::t_or("", "功能版本 Minor", "Minor"),
                    Hsla::from(rgb(if pal.dark { 0x34D399 } else { 0x15803D })),
                    hex_alpha(0x16A34A, if pal.dark { 0x24 } else { 0x14 }),
                )),
                _ => None,
            };

            let mut sec_els: Vec<AnyElement> = Vec::new();
            if expanded {
                if !blk.summary.trim().is_empty() {
                    let sum_el = self.render_inline_markdown_flow(
                        blk.summary.trim(),
                        pal.text_secondary,
                        12.5,
                        &format!("wn-sum-{idx}"),
                        pal,
                        cx,
                    );
                    sec_els.push(
                        div()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(sum_el)
                            .into_any_element(),
                    );
                }

                for (s_idx, sec) in visible_sections.iter().enumerate() {
                    let cat_key = normalize_changelog_cat(&sec.category);
                    let (cat_zh, cat_en, cat_icon, cat_fg, cat_bg) = changelog_cat_visual(cat_key, pal);
                    let title_el = self.render_inline_markdown_flow(
                        &sec.title,
                        pal.text_primary,
                        13.0,
                        &format!("wn-st-{idx}-{s_idx}"),
                        pal,
                        cx,
                    );

                    let mut bullet_els: Vec<AnyElement> = Vec::new();
                    if !compact_mode {
                        for (b_idx, item) in sec.items.iter().enumerate() {
                            let item_el = self.render_inline_markdown_flow(
                                item,
                                pal.text_secondary,
                                12.3,
                                &format!("wn-it-{idx}-{s_idx}-{b_idx}"),
                                pal,
                                cx,
                            );
                            bullet_els.push(
                                h_dir()
                                    .items_start()
                                    .gap(px(8.0))
                                    .when(rtl, |el| el.pr(px(4.0)))
                                    .when(!rtl, |el| el.pl(px(4.0)))
                                    .child(
                                        div()
                                            .mt(px(7.0))
                                            .size(px(4.5))
                                            .rounded(px(99.0))
                                            .flex_shrink_0()
                                            .bg(cat_fg),
                                    )
                                    .child(div().flex_1().min_w_0().child(item_el))
                                    .into_any_element(),
                            );
                        }
                    }

                    let attr_el = sec.attribution.as_ref().and_then(|attr| {
                        if attr.label.trim().is_empty() {
                            return None;
                        }
                        let issue_num = attr.issue_number;
                        let lbl = attr.label.clone();
                        let chip_id = SharedString::from(format!("wn-attr-{idx}-{s_idx}"));
                        let el = h_dir()
                            .id(chip_id)
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(99.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(px(4.0))
                            .items_center()
                            .when(issue_num.is_some(), |c| {
                                let num = issue_num.unwrap();
                                let url = format!("{GITHUB_ISSUES_URL}/{num}");
                                let num_s = num.to_string();
                                let tip_s = fmt_bilingual(
                                    "打开 GitHub Issue #{{num}}",
                                    "Open GitHub Issue #{{num}}",
                                    &[("num", &num_s)],
                                );
                                let opened_s = fmt_bilingual(
                                    "已在浏览器打开 GitHub Issue #{{num}}",
                                    "Opened GitHub Issue #{{num}} in browser",
                                    &[("num", &num_s)],
                                );
                                c.cursor_pointer()
                                    .hover(move |s| s.opacity(0.84))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_s.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": url }),
                                            opened_s.clone(),
                                            cx,
                                        );
                                    }))
                            })
                            .child(lucide_svg("star", 11.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .child(lbl),
                            )
                            .when(issue_num.is_some(), |c| {
                                c.child(lucide_svg("external-link", 10.5).text_color(pal.accent_text))
                            });
                        Some(el.into_any_element())
                    });

                    sec_els.push(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(11.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.paper_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(7.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_start()
                                            .gap(px(7.0))
                                            .child(
                                                h_dir()
                                                    .mt(px(1.5))
                                                    .px(px(8.5))
                                                    .py(px(1.5))
                                                    .rounded(px(999.0))
                                                    .bg(cat_bg)
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg(cat_icon, 11.5).text_color(cat_fg))
                                                    .child(
                                                        div()
                                                            .whitespace_nowrap()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(cat_fg)
                                                            .child(i18n::t_or("", cat_zh, cat_en)),
                                                    ),
                                            )
                                            .child(div().flex_1().min_w_0().child(title_el)),
                                    )
                                    .when_some(attr_el, |col, chip| {
                                        col.child(h_dir().w_full().items_center().child(chip))
                                    }),
                            )
                            .when(!bullet_els.is_empty(), |col| {
                                col.child(v_flex().w_full().min_w_0().gap(px(4.5)).children(bullet_els))
                            })
                            .into_any_element(),
                    );
                }
            }

            let card = v_flex()
                .w_full()
                .min_w_0()
                .rounded(px(R_CARD))
                .bg(pal.surface_bg)
                .when(is_focused, |c| c.border(px(1.5)).border_color(pal.accent))
                .when(!is_focused, |c| c.border_1().border_color(pal.border_subtle))
                .overflow_hidden()
                .child(
                    h_dir()
                        .px(px(12.0))
                        .py(px(10.0))
                        .bg(if is_latest { pal.surface_elevated } else { pal.surface_bg })
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .id(SharedString::from(format!("wn-toggle-rel-{idx}")))
                                .flex_1()
                                .min_w(px(220.0))
                                .gap(px(7.0))
                                .items_center()
                                .flex_wrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let k = format!("wn_rel:{ver_key}");
                                    this.ui_flags.insert(k, !expanded);
                                    this.ui_strings.remove("wn_focus_ver");
                                    cx.notify();
                                }))
                                .child(
                                    lucide_svg(
                                        if expanded { "chevron-down" } else { icon_chevron_forward() },
                                        14.0,
                                    )
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .px(px(9.0))
                                        .py(px(1.5))
                                        .rounded(px(999.0))
                                        .bg(if is_latest { pal.surface_bg } else { pal.control_track })
                                        .border_1()
                                        .border_color(if is_latest {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .text_color(if is_latest {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(ltr_isolate(&rel.tag)),
                                )
                                .when(is_latest, |r| {
                                    r.child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(pal.accent)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_nowrap()
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "最新", "Latest")),
                                    )
                                })
                                .when_some(kind_badge, |r, (klbl, kfg, kbg)| {
                                    r.child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(kbg)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(kfg)
                                            .child(klbl),
                                    )
                                })
                                .when(!rel.date_day().is_empty(), |r| {
                                    r.child(
                                        h_dir()
                                            .gap(px(4.0))
                                            .items_center()
                                            .child(lucide_svg("calendar", 12.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(rel.date_day())),
                                            ),
                                    )
                                })
                                .when(rc_f > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("feature", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "+{{count}} 新",
                                                "+{{count}} New",
                                                &[("count", &rc_f.to_string())],
                                            )),
                                    )
                                })
                                .when(rc_i > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("improvement", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "{{count}} 优",
                                                "{{count}} Imp",
                                                &[("count", &rc_i.to_string())],
                                            )),
                                    )
                                })
                                .when(rc_x > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("fix", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "{{count}} 修",
                                                "{{count}} Fix",
                                                &[("count", &rc_x.to_string())],
                                            )),
                                    )
                                }),
                        )
                        .child(
                            h_dir()
                                .gap(px(4.0))
                                .items_center()
                                .child(
                                    icon_button(
                                        SharedString::from(format!("wn-copy-{idx}")),
                                        "copy",
                                        i18n::t_or("", "复制本版纯文本日志", "Copy plain text release notes"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(plain_export.clone()));
                                        this.toast_text = Some((
                                            fmt_bilingual(
                                                "已复制 v{{ver}} 纯文本更新日志",
                                                "Copied plain text release notes for v{{ver}}",
                                                &[("ver", &ver_key_copy)],
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    icon_button(
                                        SharedString::from(format!("wn-gh-{idx}")),
                                        "external-link",
                                        i18n::t_or("", "在 GitHub 查看此版本", "View this release on GitHub"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let url = format!("{GITHUB_RELEASES_URL}/tag/{tag_open}");
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": url }),
                                            fmt_bilingual(
                                                "已打开 {{tag}} GitHub 发布页",
                                                "Opened GitHub release page for {{tag}}",
                                                &[("tag", &tag_open)],
                                            ),
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
                .when(expanded && !sec_els.is_empty(), |card| {
                    card.child(
                        v_flex()
                            .p(px(12.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .gap(px(8.0))
                            .children(sec_els),
                    )
                })
                .into_any_element();

            release_cards.push(card);
        }

        // 左侧紧凑版本时间轴项
        let timeline_items: Vec<AnyElement> = displayed
            .iter()
            .enumerate()
            .map(|(idx, rel)| {
                let active = (!focused_ver.is_empty() && focused_ver == rel.version)
                    || (focused_ver.is_empty() && idx == 0);
                let v_click = rel.version.clone();
                let total_c = rel.locale_block(is_zh).sections.len();
                h_dir()
                    .id(SharedString::from(format!("wn-tl-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(R_CONTROL))
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
                    .when(active, |el| el.border_1().border_color(pal.accent_border))
                    .when(!active, |el| el.hover(move |s| s.bg(pal.wash)))
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_strings.insert("wn_focus_ver".into(), v_click.clone());
                        this.ui_flags.insert(format!("wn_rel:{v_click}"), true);
                        this.whats_new_scroll.scroll_to_item(idx);
                        cx.notify();
                    }))
                    .child(
                        v_flex()
                            .items_start_dir()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if active { pal.accent_text } else { pal.text_primary })
                                    .child(ltr_isolate(&rel.tag)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(rel.date_day())),
                            ),
                    )
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(pal.control_track)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(&format!("{total_c}"))),
                    )
                    .into_any_element()
            })
            .collect();

        let prev_tag_disp = if prev_tag.starts_with('v') { prev_tag.clone() } else { format!("v{prev_tag}") };
        let latest_tag_disp = if latest_tag.starts_with('v') { latest_tag.clone() } else { format!("v{latest_tag}") };

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(18.0))
            .gap(px(12.0))
            // ── 头部：标题 + 中文/EN 切换 + 关闭（双击空白/标题区放大或还原） ──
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
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 16.0).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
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
                                                    .child(i18n::t_or("", "版本更新日志", "Release Notes")),
                                            )
                                            .when(!latest_tag_disp.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px(px(8.5))
                                                        .py(px(1.5))
                                                        .rounded(px(999.0))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .whitespace_nowrap()
                                                        .text_color(pal.text_primary)
                                                        .child(ltr_isolate(&latest_tag_disp)),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(fmt_bilingual(
                                                "离线完整收录 {{releases}} 个双语正式发行版本（共 {{changes}} 条结构化变更 · 零截断）",
                                                "Bundled {{releases}} bilingual releases ({{changes}} structured changes · zero truncation)",
                                                &[
                                                    ("releases", &all_releases.len().to_string()),
                                                    ("changes", &cnt_total.to_string()),
                                                ],
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        stop_modal_header_double_click(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .items_center(),
                        )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item("wn-lang-zh", "中文", is_zh, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_lang".into(), "zh".into());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        segmented_item("wn-lang-en", "EN", !is_zh, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_lang".into(), "en".into());
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(self.render_modal_expand_button("wn-expand", "modal_expanded", cx))
                            .child(
                                icon_button(
                                    "close-whatsnew",
                                    "x",
                                    i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                                    BTN_H_COMPACT,
                                )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                                        }
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // ── 升级迁移横幅（若有跨版本升级上下文） ──
            .when(show_upgrade_banner, |col| {
                let span_cnt = missed_count.max(1);
                col.child(
                    h_dir()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("sparkles", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(fmt_bilingual(
                                            "已从 {{prev}} 升级至 {{latest}}（跨越 {{count}} 个版本更新）",
                                            "Upgraded from {{prev}} to {{latest}} (spanning {{count}} releases)",
                                            &[
                                                ("prev", &prev_tag_disp),
                                                ("latest", &latest_tag_disp),
                                                ("count", &span_cnt.to_string()),
                                            ],
                                        )),
                                ),
                        ),
                )
            })
            // ── 双层工具栏：搜索 + 密度 + 全展控 + 4 态分类胶囊 ──
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .child(t3k_input(&search_inp, BTN_H_COMPACT).cleanable(true)),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item("wn-dens-detail", i18n::t_or("", "详览", "Detailed"), !compact_mode, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_density".into(), "detailed".into());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        segmented_item("wn-dens-compact", i18n::t_or("", "简览", "Compact"), compact_mode, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_density".into(), "compact".into());
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "wn-expand-all-btn",
                                    if all_expanded {
                                        i18n::t_or("", "全部收起", "Collapse All")
                                    } else {
                                        i18n::t_or("", "全部展开", "Expand All")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if all_expanded { icon_chevron_forward() } else { "chevron-down" }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.retain(|k, _| !k.starts_with("wn_rel:"));
                                    this.ui_strings.remove("wn_focus_ver");
                                    this.ui_strings.insert(
                                        "wn_expand_all".into(),
                                        if all_expanded { "collapsed" } else { "expanded" }.into(),
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(
                                        [
                                            ("all", fmt_bilingual("全部 ({{count}})", "All ({{count}})", &[("count", &cnt_total.to_string())])),
                                            ("feature", fmt_bilingual("新功能 ({{count}})", "Features ({{count}})", &[("count", &cnt_feat.to_string())])),
                                            ("improvement", fmt_bilingual("优化改进 ({{count}})", "Improvements ({{count}})", &[("count", &cnt_impr.to_string())])),
                                            ("fix", fmt_bilingual("问题修复 ({{count}})", "Fixes ({{count}})", &[("count", &cnt_fix.to_string())])),
                                        ]
                                        .into_iter()
                                        .map(|(cid, lbl)| {
                                            let active = cat_filter == cid;
                                            let next_c = cid.to_string();
                                            selectable_chip(
                                                SharedString::from(format!("wn-cat-{cid}")),
                                                lbl,
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let cur = this.ui_strings.get("wn_cat").map(String::as_str).unwrap_or("all");
                                                let target = if cur == next_c && next_c != "all" {
                                                    "all".to_string()
                                                } else {
                                                    next_c.clone()
                                                };
                                                this.ui_strings.insert("wn_cat".into(), target);
                                                cx.notify();
                                            }))
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(fmt_bilingual(
                                        "当前展示 {{shown}} / {{total}} 版",
                                        "Showing {{shown}} of {{total}} releases",
                                        &[
                                            ("shown", &displayed.len().to_string()),
                                            ("total", &filtered.len().to_string()),
                                        ],
                                    )),
                            ),
                    ),
            )
            // ── 主体区：左侧紧凑时间轴 + 右侧结构化版本卡片流（响应式 flex_1 绝不在矮屏裁切底部栏）──
            .child(
                div()
                    .flex()
                    .flex_row_dir()
                    .items_stretch()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .gap(px(10.0))
                    .overflow_hidden()
                    .when(!timeline_items.is_empty(), |row| {
                        row.child(
                            div()
                                .id("wn-timeline-scroll")
                                .w(px(148.0))
                                .flex_shrink_0()
                                .h_full()
                                .min_h_0()
                                .rounded(px(R_CARD))
                                .bg(pal.paper_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .p(px(6.0))
                                        .gap(px(3.0))
                                        .children(timeline_items),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("wn-releases-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .track_scroll(&self.whats_new_scroll)
                            .overflow_y_scrollbar()
                            .child(if release_cards.is_empty() {
                                v_flex()
                                    .w_full()
                                    .py(px(48.0))
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "未找到匹配的版本或条目", "No matching releases found")),
                                    )
                                    .child(
                                        std_button("wn-reset-flt", i18n::t_or("", "重置筛选条件", "Reset Filters"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings.insert("wn_cat".into(), "all".into());
                                                search_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                cx.notify();
                                            })),
                                    )
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .when(rtl, |col| col.pl(px(10.0)))
                                    .when(!rtl, |col| col.pr(px(10.0)))
                                    .gap(px(10.0))
                                    .children(release_cards)
                                    .when(remaining_count > 0, |col| {
                                        let next_lim = visible_limit + 10;
                                        col.child(
                                            std_button(
                                                "wn-load-more",
                                                fmt_bilingual(
                                                    "加载更多历史版本（还剩 {{count}} 个）",
                                                    "Load more releases ({{count}} remaining)",
                                                    &[("count", &remaining_count.to_string())],
                                                ),
                                                BTN_H_STANDARD,
                                            )
                                            .outline()
                                            .w_full()
                                            .icon(t3k_btn_icon("chevron-down"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_strings.insert("wn_limit".into(), next_lim.to_string());
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .into_any_element()
                            }),
                    ),
            )
            // ── 底部固定栏：双向自动显示开关 + GitHub 全部版本 + 我知道了 ──
            .child(
                h_dir()
                    .flex_shrink_0()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                Switch::new("wn-auto-show-sw")
                                    .checked(show_on_update)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let next = *checked;
                                        let dom = this.domains.entry("general".into()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "showChangelogOnUpdate", json!(next));
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "showChangelogOnUpdate": next }),
                                            );
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or("", "更新后自动显示更新日志", "Show release notes after updates")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("wn-open-gh-all", i18n::t_or("", "查看 GitHub 全部版本", "All GitHub Releases"), BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": GITHUB_RELEASES_URL }),
                                            i18n::t_or_str("", "已打开 GitHub Releases 全部发行版本页面", "Opened GitHub Releases page"),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("wn-ack-btn", i18n::t_or("", "我知道了", "Got it"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                                        }
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
}
