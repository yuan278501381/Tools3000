// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/whats_new.rs — 杂志风双语结构化更新日志弹窗 (Editorial Changelog)
//
// 视觉架构（对标 Linear / Raycast / Apple 杂志阅读体验）：
//   1. 极简单行顶栏：标题 + 中文/EN 轻切换 + 放大 + 关闭，零工程自夸副标题与重复胶囊；
//   2. 纯净主从单版本画布 (Master-Detail)：
//      - 左栏 (~184px，sidebar_bg + 1px 逻辑分割线)：轻搜索框 + 纯净版本号与日期列表，
//        仅最新版版本号前附 6px 主题蓝圆点，彻底消灭噪杂计数圆圈与多版手风琴；
//      - 右栏 (paper_bg，零外框嵌套，严格 max_w(720px) 居中阅读列)：
//        杂志刊头 + 柔化导语 + 克制文字式下划线分类过滤 + 按分类分组无框排版；
//   3. 行内代码/快捷键采用中性炭灰 + 微灰底，与真实蓝色外链形成泾渭分明的语义层级。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::typography::{
    fpx, lh_display_px, spx, TypographyExt as _, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY,
    TYPE_SUBHEAD, TYPE_TITLE,
};
use tools3000_settings_model::ReleaseLocaleBlock;

/// 杂志风分组固定展示顺序：新功能 -> 体验改进 -> 问题修复
const CHANGELOG_GROUP_ORDER: [(&str, &str, &str); 3] = [
    ("feature", "新功能", "New Features"),
    ("improvement", "体验改进", "Improvements"),
    ("fix", "问题修复", "Bug Fixes"),
];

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
    if strip_markdown_inline(&sec.title)
        .to_ascii_lowercase()
        .contains(q_lower)
    {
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

/// 判定某版本的刊头元数据（版本号 / 日期 / 导语）是否命中搜索词
fn release_header_matches(rel: &StructuredRelease, blk: &ReleaseLocaleBlock, q_lower: &str) -> bool {
    rel.tag.to_ascii_lowercase().contains(q_lower)
        || rel.version.to_ascii_lowercase().contains(q_lower)
        || rel.date_day().to_ascii_lowercase().contains(q_lower)
        || strip_markdown_inline(&blk.summary)
            .to_ascii_lowercase()
            .contains(q_lower)
}

/// 筛选命中关键词的版本列表（空关键词时返回全部内置版本）
fn filter_matching_releases<'a>(
    all_releases: &'a [StructuredRelease],
    is_zh: bool,
    q_lower: &str,
) -> Vec<&'a StructuredRelease> {
    if q_lower.is_empty() {
        return all_releases.iter().collect();
    }
    all_releases
        .iter()
        .filter(|rel| {
            let blk = rel.locale_block(is_zh);
            release_header_matches(rel, blk, q_lower)
                || blk
                    .sections
                    .iter()
                    .any(|sec| changelog_section_matches(sec, q_lower))
        })
        .collect()
}

/// 解析当前右侧画布应当展示的唯一选中版本（失配时平滑回落至首个命中版本）
fn resolve_selected_release<'a>(
    matched: &[&'a StructuredRelease],
    selected_ver: &str,
) -> Option<&'a StructuredRelease> {
    if !selected_ver.is_empty() {
        if let Some(hit) = matched.iter().copied().find(|r| r.version == selected_ver) {
            return Some(hit);
        }
    }
    matched.first().copied()
}

/// 将单版本的变更条目按「新功能 -> 体验改进 -> 问题修复」顺序分组
fn group_sections_by_category<'a>(
    sections: &[&'a ReleaseSection],
    effective_cat: &str,
) -> Vec<(&'static str, &'static str, &'static str, Vec<&'a ReleaseSection>)> {
    let mut out = Vec::with_capacity(3);
    for (cat_key, zh, en) in CHANGELOG_GROUP_ORDER {
        if effective_cat != "all" && effective_cat != cat_key {
            continue;
        }
        let items: Vec<&'a ReleaseSection> = sections
            .iter()
            .copied()
            .filter(|sec| normalize_changelog_cat(&sec.category) == cat_key)
            .collect();
        if !items.is_empty() {
            out.push((cat_key, zh, en, items));
        }
    }
    out
}

/// 节标题与社区致谢的排版模式（标题绝对优先，杜绝超长多人致谢将主标题挤成 1 字宽竖排 #547）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttributionLayout {
    /// 简短单人/单号致谢：与主标题同排尾置，容器启用 flex_wrap 且主标题保底最小宽度
    InlineTrailing,
    /// 多人致谢（>= 2 位贡献者）或较长致谢文案：优雅排列在节标题正下方作为自动换行浅灰副行
    SubtitleBelow,
}

/// 统计致谢文案中提及的社区贡献者人数（统计合法 `@handle` 出现次数）
fn count_attribution_contributors(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'.');
            let next_is_ident = i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'_');
            if !prev_is_ident && next_is_ident {
                count += 1;
                i += 2;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric()
                        || bytes[i] == b'_'
                        || bytes[i] == b'-')
                {
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
    count
}

/// 统计致谢文案中 `#123` 形式 Issue / PR 编号的数量
fn count_attribution_issue_refs(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            count += 1;
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    count
}

/// 估算文案视觉列宽单位（ASCII 计 1、CJK 等全角字符计 2，供同行/副行自适应决策）
fn visual_width_units(text: &str) -> usize {
    text.chars().map(|ch| if ch.is_ascii() { 1 } else { 2 }).sum()
}

/// 裁决社区致谢与节标题的排版方式（标题优先 + 自适应副行 #547）
fn choose_attribution_layout(formatted_attr: &str, section_title: &str) -> AttributionLayout {
    const INLINE_ATTR_MAX_UNITS: usize = 30;
    const LONG_TITLE_UNITS: usize = 48;
    const LONG_TITLE_INLINE_ATTR_MAX_UNITS: usize = 16;

    let attr_trimmed = formatted_attr.trim();
    if attr_trimmed.is_empty() {
        return AttributionLayout::InlineTrailing;
    }

    // 1. 多人致谢（>= 2 位贡献者）一律排至标题正下方副行，彻底避免压缩主标题宽度
    if count_attribution_contributors(attr_trimmed) >= 2 {
        return AttributionLayout::SubtitleBelow;
    }

    let attr_units = visual_width_units(attr_trimmed);
    // 2. 较长致谢文案（或含多个 Issue 编号且超过紧凑宽度）一律排至标题正下方副行
    if attr_units > INLINE_ATTR_MAX_UNITS
        || (count_attribution_issue_refs(attr_trimmed) >= 2 && attr_units > 18)
    {
        return AttributionLayout::SubtitleBelow;
    }

    // 3. 当主标题本身较长且致谢非极短（如纯 `#484`）时，优先让主标题独占整行清爽阅读
    let title_units = visual_width_units(strip_markdown_inline(section_title).trim());
    if title_units > LONG_TITLE_UNITS && attr_units > LONG_TITLE_INLINE_ATTR_MAX_UNITS {
        return AttributionLayout::SubtitleBelow;
    }

    AttributionLayout::InlineTrailing
}

/// 将社区致谢标签格式化为克制的杂志内联形式（如 `#477 感谢 @user` -> `#477 · 感谢 @user`）
fn format_attribution_inline(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len > 0 && digits_len < rest.len() {
            let after_num = &rest[digits_len..];
            if after_num.starts_with(' ') {
                let tail = after_num.trim_start();
                if !tail.is_empty() && !tail.starts_with('·') {
                    return format!("#{} · {}", &rest[..digits_len], tail);
                }
            }
        }
    }
    trimmed.to_string()
}

/// 分组眉标 6px 低饱和色点令牌（严格克制，兼容浅深双主题）
fn changelog_group_dot_color(cat: &str, pal: GpuiPalette) -> Hsla {
    let hex = match cat {
        "feature" => {
            if pal.dark {
                0x60A5FA
            } else {
                0x3B82F6
            }
        }
        "fix" => {
            if pal.dark {
                0xFBBF24
            } else {
                0xD97706
            }
        }
        _ => {
            if pal.dark {
                0x34D399
            } else {
                0x16A34A
            }
        }
    };
    Hsla::from(rgb(hex))
}

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 1. WhatsNewModal — 杂志风 Editorial Changelog（主从单版本纯净阅读画布）
    // ═════════════════════════════════════════════════════════════════════════
    #[allow(clippy::too_many_arguments)]
    fn render_inline_markdown_flow(
        &self,
        raw: &str,
        base_color: Hsla,
        text_size_px: f32,
        base_weight: FontWeight,
        line_height_px: f32,
        soften_bold: bool,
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
                    // 导语中剥离过度黑粗轰炸，正文保留克制的层级加粗
                    if !soften_bold && end > start {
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
                    // 中性炭灰 + 微灰底，严禁亮蓝冒充可点击外链
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(pal.text_primary),
                            background_color: Some(pal.control_track),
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
            .text_size(fpx(text_size_px))
            .font_weight(base_weight)
            .line_height(spx(line_height_px))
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
                    .px(px(8.0))
                    .py(px(1.5))
                    .rounded(px(999.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(4.0))
                    .items_center()
                    .cursor_pointer()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(pal.accent_text)
                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                    .tooltip(move |w, cx| Tooltip::new(url.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke_host_action(
                            "system.openUrl",
                            json!({ "url": open_url }),
                            i18n::t_or_str(
                                "",
                                "已在默认浏览器中打开链接",
                                "Link opened in default browser",
                            ),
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
            .gap(px(5.0))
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

        // 正文语言偏好：仅 zh/zh-TW 默认中文，其余语种默认英文，支持右上角随时切换
        let is_zh = match self.ui_strings.get("wn_lang").map(String::as_str) {
            Some("zh") => true,
            Some("en") => false,
            _ => {
                let loc = i18n::locale_code();
                loc == "zh" || loc == "zh-TW"
            }
        };
        let cat_filter = self
            .ui_strings
            .get("wn_cat")
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let selected_ver = self
            .ui_strings
            .get("wn_focus_ver")
            .cloned()
            .unwrap_or_default();

        // 左栏顶部轻搜索框
        let wn_search_ph = i18n::t_or_str(
            "",
            "搜索版本或功能...",
            "Search versions or features...",
        );
        let search_inp = self.get_or_create_input("wn-search-input", &wn_search_ph, window, cx);
        let raw_query = search_inp.read(cx).value().to_string();
        let q_lower = raw_query.trim().to_ascii_lowercase();
        let has_query = !q_lower.is_empty();

        // 升级迁移轻量上下文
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
            .unwrap_or_else(|| {
                all_releases
                    .first()
                    .map(|r| r.tag.clone())
                    .unwrap_or_default()
            });
        let missed_count = self
            .changelog_state
            .get("missedCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let show_upgrade_banner =
            !prev_tag.is_empty() && !latest_tag.is_empty() && (missed_count > 0 || prev_tag != latest_tag);
        let prev_tag_disp = if prev_tag.starts_with('v') {
            prev_tag.clone()
        } else {
            format!("v{prev_tag}")
        };
        let latest_tag_disp = if latest_tag.starts_with('v') {
            latest_tag.clone()
        } else {
            format!("v{latest_tag}")
        };

        let matched_releases = filter_matching_releases(all_releases, is_zh, &q_lower);
        let active_release = resolve_selected_release(&matched_releases, &selected_ver);
        let active_ver_id = active_release.map(|r| r.version.as_str()).unwrap_or("");
        let latest_ver_id = all_releases.first().map(|r| r.version.as_str()).unwrap_or("");

        let show_on_update = self
            .domains
            .get("general")
            .and_then(|g| g.get("showChangelogOnUpdate"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // ── 左栏：纯净版本列表（仅最新版带 6px 主题蓝圆点，彻底删除噪杂计数圆圈） ──
        let rail_items: Vec<AnyElement> = matched_releases
            .iter()
            .enumerate()
            .map(|(idx, rel)| {
                let is_active = rel.version == active_ver_id;
                let is_latest = rel.version == latest_ver_id;
                let v_click = rel.version.clone();
                v_flex()
                    .id(SharedString::from(format!("wn-tl-{idx}")))
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.5))
                    .rounded(px(R_CONTROL))
                    .cursor_pointer()
                    .border_1()
                    .bg(if is_active {
                        pal.nav_active_bg
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_color(if is_active {
                        pal.border_subtle
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .when(!is_active, |el| el.hover(move |s| s.bg(pal.wash)))
                    .items_start_dir()
                    .gap(px(2.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_strings.insert("wn_focus_ver".into(), v_click.clone());
                        this.modal_feedback.whats_new_scroll.set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    }))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_latest, |row| {
                                row.child(
                                    div()
                                        .size(px(6.0))
                                        .rounded(px(99.0))
                                        .flex_shrink_0()
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .tabular_nums()
                                    .text_size(fpx(TYPE_BODY))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_active {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    })
                                    .child(ltr_isolate(&rel.tag)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .tabular_nums()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(rel.date_day())),
                    )
                    .into_any_element()
            })
            .collect();

        // ── 右栏：纯净单版本杂志画布（零外框嵌套，严格 max_w(720px) 居中阅读列） ──
        let detail_canvas: AnyElement = if let Some(rel) = active_release {
            let blk = rel.locale_block(is_zh);
            let ver_copy = rel.version.clone();
            let tag_open = rel.tag.clone();
            let plain_export = rel.to_plain_text(is_zh);

            // 若搜索词命中版本刊头则保留本版全量条目，否则仅呈现命中该词的条目
            let header_hit = !has_query || release_header_matches(rel, blk, &q_lower);
            let scoped_sections: Vec<&ReleaseSection> = blk
                .sections
                .iter()
                .filter(|sec| header_hit || changelog_section_matches(sec, &q_lower))
                .collect();

            let mut cnt_feat = 0usize;
            let mut cnt_impr = 0usize;
            let mut cnt_fix = 0usize;
            for sec in &scoped_sections {
                match normalize_changelog_cat(&sec.category) {
                    "feature" => cnt_feat += 1,
                    "fix" => cnt_fix += 1,
                    _ => cnt_impr += 1,
                }
            }
            let cnt_all = cnt_feat + cnt_impr + cnt_fix;
            let non_empty_cat_kinds =
                usize::from(cnt_feat > 0) + usize::from(cnt_impr > 0) + usize::from(cnt_fix > 0);
            let effective_cat = match cat_filter.as_str() {
                "feature" if cnt_feat > 0 => "feature",
                "improvement" if cnt_impr > 0 => "improvement",
                "fix" if cnt_fix > 0 => "fix",
                _ => "all",
            };

            // 导语：剥离过度黑粗轰炸，保留柔和阅读节奏
            let summary_el = (!blk.summary.trim().is_empty()).then(|| {
                self.render_inline_markdown_flow(
                    blk.summary.trim(),
                    pal.text_secondary,
                    TYPE_BODY,
                    FontWeight::MEDIUM,
                    22.0,
                    true,
                    "wn-lead",
                    pal,
                    cx,
                )
            });

            // 文字式极淡分类过滤条（仅当前版本含 >= 2 类变更时显示）
            let filter_bar_el = if non_empty_cat_kinds >= 2 {
                let mut tab_defs: Vec<(&'static str, SharedString, usize)> = vec![(
                    "all",
                    i18n::t_or("", "全部", "All"),
                    cnt_all,
                )];
                if cnt_feat > 0 {
                    tab_defs.push(("feature", i18n::t_or("", "新功能", "New Features"), cnt_feat));
                }
                if cnt_impr > 0 {
                    tab_defs.push((
                        "improvement",
                        i18n::t_or("", "体验改进", "Improvements"),
                        cnt_impr,
                    ));
                }
                if cnt_fix > 0 {
                    tab_defs.push(("fix", i18n::t_or("", "问题修复", "Bug Fixes"), cnt_fix));
                }
                h_dir()
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(20.0))
                    .border_b_1()
                    .border_color(pal.divider)
                    .children(tab_defs.into_iter().map(|(cid, lbl, count)| {
                        let active = effective_cat == cid;
                        let next_c = cid.to_string();
                        h_dir()
                            .id(SharedString::from(format!("wn-cat-{cid}")))
                            .pt(px(2.0))
                            .pb(px(9.0))
                            .gap(px(5.0))
                            .items_center()
                            .cursor_pointer()
                            .border_b_2()
                            .border_color(if active {
                                pal.accent
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("wn_cat".into(), next_c.clone());
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_BODY))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    })
                                    .when(!active, |el| el.hover(move |s| s.text_color(pal.text_secondary)))
                                    .child(lbl),
                            )
                            .child(
                                div()
                                    .tabular_nums()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(count.to_string()),
                            )
                    }))
                    .into_any_element()
            } else {
                div().w_full().h(px(1.0)).bg(pal.divider).into_any_element()
            };

            // 按分类分组排版（新功能 -> 体验改进 -> 问题修复），0 嵌套卡片
            let grouped = group_sections_by_category(&scoped_sections, effective_cat);
            let mut group_blocks: Vec<AnyElement> = Vec::with_capacity(grouped.len());

            for (g_idx, (cat_key, cat_zh, cat_en, secs)) in grouped.into_iter().enumerate() {
                let dot_color = changelog_group_dot_color(cat_key, pal);
                let sec_count = secs.len();
                let mut entry_els: Vec<AnyElement> = Vec::with_capacity(sec_count);

                for (s_idx, sec) in secs.into_iter().enumerate() {
                    let title_el = self.render_inline_markdown_flow(
                        &sec.title,
                        pal.text_primary,
                        TYPE_SUBHEAD,
                        FontWeight::SEMIBOLD,
                        22.0,
                        false,
                        &format!("wn-st-{g_idx}-{s_idx}"),
                        pal,
                        cx,
                    );

                    // 社区致谢（标题优先 + 自适应副行 #547）：
                    // - 简短单人/单号致谢：与主标题同排尾置（容器启用 flex_wrap + 主标题最小保底宽）；
                    // - 多人致谢（>= 2 位贡献者）或较长致谢：优雅置于节标题正下方浅灰自动换行副行，
                    //   主标题 100% 独占整行宽度，彻底杜绝 v1.7.0 等多贡献者条目将标题挤成 1 字宽竖排。
                    let attr_block: Option<(AttributionLayout, AnyElement)> =
                        sec.attribution.as_ref().and_then(|attr| {
                            let text = format_attribution_inline(&attr.label);
                            if text.is_empty() {
                                return None;
                            }
                            let layout = choose_attribution_layout(&text, &sec.title);
                            let issue_num = attr.issue_number;
                            let attr_id = SharedString::from(format!("wn-attr-{g_idx}-{s_idx}"));
                            let el = div()
                                .id(attr_id)
                                .tabular_nums()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .when(layout == AttributionLayout::InlineTrailing, |el| {
                                    el.flex_shrink_0().max_w_full().whitespace_normal()
                                })
                                .when(layout == AttributionLayout::SubtitleBelow, |el| {
                                    el.w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .line_height(spx(18.0))
                                })
                                .when_some(issue_num, |el, num| {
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
                                    el.cursor_pointer()
                                        .hover(move |s| s.text_color(pal.accent_text))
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
                                .child(ltr_isolate(&text));
                            Some((layout, el.into_any_element()))
                        });

                    let header_el: AnyElement = match attr_block {
                        Some((AttributionLayout::SubtitleBelow, meta)) => v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(div().w_full().min_w_0().child(title_el))
                            .child(meta)
                            .into_any_element(),
                        Some((AttributionLayout::InlineTrailing, meta)) => h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_baseline()
                            .justify_between()
                            .gap_x(px(12.0))
                            .gap_y(px(4.0))
                            .child(div().flex_1().min_w(px(220.0)).max_w_full().child(title_el))
                            .child(meta)
                            .into_any_element(),
                        None => div().w_full().min_w_0().child(title_el).into_any_element(),
                    };

                    let mut bullet_els: Vec<AnyElement> = Vec::with_capacity(sec.items.len());
                    for (b_idx, item) in sec.items.iter().enumerate() {
                        let item_el = self.render_inline_markdown_flow(
                            item,
                            pal.text_secondary,
                            TYPE_BODY,
                            FontWeight::MEDIUM,
                            22.0,
                            false,
                            &format!("wn-it-{g_idx}-{s_idx}-{b_idx}"),
                            pal,
                            cx,
                        );
                        bullet_els.push(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_start()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .mt(px(9.0))
                                        .size(px(4.0))
                                        .rounded(px(99.0))
                                        .flex_shrink_0()
                                        .bg(pal.text_muted)
                                        .opacity(0.55),
                                )
                                .child(div().flex_1().min_w_0().child(item_el))
                                .into_any_element(),
                        );
                    }

                    entry_els.push(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .when(s_idx > 0, |col| {
                                col.mt(px(18.0))
                                    .pt(px(18.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                            })
                            .child(header_el)
                            .when(!bullet_els.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(7.0))
                                        .children(bullet_els),
                                )
                            })
                            .into_any_element(),
                    );
                }

                group_blocks.push(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .gap(px(8.0))
                                .pb(px(12.0))
                                .child(
                                    div()
                                        .size(px(6.0))
                                        .rounded(px(99.0))
                                        .flex_shrink_0()
                                        .bg(dot_color),
                                )
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or("", cat_zh, cat_en)),
                                )
                                .child(
                                    div()
                                        .tabular_nums()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(sec_count.to_string()),
                                ),
                        )
                        .child(v_flex().w_full().min_w_0().children(entry_els))
                        .into_any_element(),
                );
            }

            let title_str = format!("Tools3000 {}", rel.tag);
            v_flex()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .px(px(32.0))
                .pt(px(26.0))
                .pb(px(36.0))
                .gap(px(22.0))
                // 轻量升级提示条（仅跨版本更新自动弹出时展示）
                .when(show_upgrade_banner, |col| {
                    let span_cnt = missed_count.max(1);
                    col.child(
                        h_dir()
                            .w_full()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.accent_soft)
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                lucide_svg("sparkles", 14.0)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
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
                    )
                })
                // 杂志刊头区：大号版本号 + 淡灰日期 + 轻量复制/GitHub + 柔化导语 + 克制下划线分类过滤
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_baseline()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .tabular_nums()
                                                .text_size(fpx(TYPE_DISPLAY))
                                                .line_height(lh_display_px())
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(pal.text_primary)
                                                .child(ltr_isolate(&title_str)),
                                        )
                                        .when(!rel.date_day().is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .tabular_nums()
                                                    .text_size(fpx(TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(rel.date_day())),
                                            )
                                        }),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(
                                            icon_button(
                                                "wn-copy-cur",
                                                "copy",
                                                i18n::t_or(
                                                    "",
                                                    "复制本版纯文本日志",
                                                    "Copy plain text release notes",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    plain_export.clone(),
                                                ));
                                                this.toast_text = Some((
                                                    fmt_bilingual(
                                                        "已复制 v{{ver}} 纯文本更新日志",
                                                        "Copied plain text release notes for v{{ver}}",
                                                        &[("ver", &ver_copy)],
                                                    ),
                                                    false,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                "wn-gh-cur",
                                                "external-link",
                                                i18n::t_or(
                                                    "",
                                                    "在 GitHub 查看此版本",
                                                    "View this release on GitHub",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let url =
                                                    format!("{GITHUB_RELEASES_URL}/tag/{tag_open}");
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
                        .when_some(summary_el, |col, lead| col.child(lead))
                        .child(filter_bar_el),
                )
                // 分组正文或空态
                .child(if group_blocks.is_empty() {
                    v_flex()
                        .w_full()
                        .py(px(44.0))
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("search", 20.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "该版本暂无匹配变更",
                                    "No matching changes in this release",
                                )),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(28.0))
                        .children(group_blocks)
                        .into_any_element()
                })
                .into_any_element()
        } else {
            let search_inp_reset = search_inp.clone();
            v_flex()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .px(px(32.0))
                .py(px(64.0))
                .items_center()
                .gap(px(10.0))
                .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_size(fpx(TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::t_or(
                            "",
                            "未找到匹配的版本或条目",
                            "No matching releases found",
                        )),
                )
                .child(
                    std_button(
                        "wn-reset-flt",
                        i18n::t_or("", "重置筛选条件", "Reset Filters"),
                        BTN_H_COMPACT,
                    )
                    .outline()
                    .icon(t3k_btn_icon("rotate-ccw"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ui_strings.insert("wn_cat".into(), "all".into());
                        this.ui_strings.remove("wn_focus_ver");
                        search_inp_reset.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    })),
                )
                .into_any_element()
        };

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            // ── 极简单行顶栏（双击放大/还原） ──
            .child(
                attach_modal_header_double_click(
                    h_dir()
                        .flex_shrink_0()
                        .px(px(20.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .gap(px(12.0)),
                    "modal_expanded",
                    cx,
                )
                .child(
                    div()
                        .text_size(fpx(TYPE_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(i18n::t_or("", "版本更新日志", "Release Notes")),
                )
                .child(
                    stop_modal_header_double_click(
                        h_dir().flex_shrink_0().gap(px(6.0)).items_center(),
                    )
                    .child(
                        segmented_track(pal)
                            .child(
                                segmented_item("wn-lang-zh", "中文", is_zh, 24.0, pal).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.ui_strings.insert("wn_lang".into(), "zh".into());
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                segmented_item("wn-lang-en", "EN", !is_zh, 24.0, pal).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.ui_strings.insert("wn_lang".into(), "en".into());
                                        cx.notify();
                                    }),
                                ),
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
                                call_rpc_fire_and_forget(
                                    "settings",
                                    "app.markChangelogSeen",
                                    json!({}),
                                );
                            }
                            this.modal_feedback.active_modal = None;
                            cx.notify();
                        })),
                    ),
                ),
            )
            // ── 主从单版本双栏主体（Master Version Rail + Detail Pure Paper） ──
            .child(
                div()
                    .flex()
                    .flex_row_dir()
                    .items_stretch()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    // 左栏：~184px 极浅中性侧栏 + 1px 逻辑分割线
                    .child(
                        v_flex()
                            .w(px(184.0))
                            .flex_shrink_0()
                            .h_full()
                            .min_h_0()
                            .bg(pal.sidebar_bg)
                            .border_end_1()
                            .border_color(pal.divider)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(10.0))
                                    .pt(px(12.0))
                                    .pb(px(10.0))
                                    .child(t3k_input(&search_inp, BTN_H_COMPACT).cleanable(true)),
                            )
                            .child(
                                div()
                                    .id("wn-timeline-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_y_scrollbar()
                                    .child(if rail_items.is_empty() {
                                        div()
                                            .w_full()
                                            .px(px(12.0))
                                            .py(px(24.0))
                                            .text_center()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "无匹配版本",
                                                "No matching releases",
                                            ))
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .w_full()
                                            .px(px(8.0))
                                            .pb(px(12.0))
                                            .gap(px(2.0))
                                            .children(rail_items)
                                            .into_any_element()
                                    }),
                            ),
                    )
                    // 右栏：纯净阅读纸面，点击左栏哪版即纯粹渲染哪版
                    .child(
                        div()
                            .id("wn-releases-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .bg(pal.paper_bg)
                            .track_scroll(&self.modal_feedback.whats_new_scroll)
                            .overflow_y_scrollbar()
                            .child(detail_canvas),
                    ),
            )
            // ── 价值兑现后的顺手位 GitHub Star 轻条带（满足门槛时显示，点击即全局收敛） ──
            .when_some(self.render_whats_new_star_prompt_strip(pal, cx), |root, strip| {
                root.child(strip)
            })
            // ── 极简收口底栏：自动显示轻开关 + GitHub 全部版本 + 我知道了 ──
            .child(
                h_dir()
                    .flex_shrink_0()
                    .px(px(20.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .bg(pal.surface_bg)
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
                                        let dom = this
                                            .domains
                                            .entry("general".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            dom,
                                            "showChangelogOnUpdate",
                                            json!(next),
                                        );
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
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "更新后自动显示更新日志",
                                        "Show release notes after updates",
                                    )),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "wn-open-gh-all",
                                    i18n::t_or("", "GitHub 全部版本", "All GitHub Releases"),
                                    BTN_H_STANDARD,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("external-link"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "system.openUrl",
                                        json!({ "url": GITHUB_RELEASES_URL }),
                                        i18n::t_or_str(
                                            "",
                                            "已打开 GitHub Releases 全部发行版本页面",
                                            "Opened GitHub Releases page",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "wn-ack-btn",
                                    i18n::t_or("", "我知道了", "Got it"),
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if is_ipc_connected() {
                                        call_rpc_fire_and_forget(
                                            "settings",
                                            "app.markChangelogSeen",
                                            json!({}),
                                        );
                                    }
                                    this.modal_feedback.active_modal = None;
                                    cx.notify();
                                })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_attribution_inline_inserts_clean_middle_dot_without_duplicating() {
        assert_eq!(format_attribution_inline(""), "");
        assert_eq!(format_attribution_inline("  #484  "), "#484");
        assert_eq!(
            format_attribution_inline("#477 感谢 @holt22003"),
            "#477 · 感谢 @holt22003"
        );
        assert_eq!(
            format_attribution_inline("#476 感谢 @0o-0 · #488"),
            "#476 · 感谢 @0o-0 · #488"
        );
        assert_eq!(
            format_attribution_inline("#482 · Thanks @alice"),
            "#482 · Thanks @alice"
        );
    }

    #[test]
    fn group_sections_orders_feature_improvement_fix_and_respects_filter() {
        let s_fix = ReleaseSection {
            title: "Fix A".into(),
            category: "fix".into(),
            ..Default::default()
        };
        let s_imp = ReleaseSection {
            title: "Improve B".into(),
            category: "improvement".into(),
            ..Default::default()
        };
        let s_feat = ReleaseSection {
            title: "Feature C".into(),
            category: "feature".into(),
            ..Default::default()
        };
        let refs = [&s_fix, &s_imp, &s_feat];

        let all_groups = group_sections_by_category(&refs, "all");
        assert_eq!(all_groups.len(), 3);
        assert_eq!(all_groups[0].0, "feature");
        assert_eq!(all_groups[1].0, "improvement");
        assert_eq!(all_groups[2].0, "fix");

        let only_fix = group_sections_by_category(&refs, "fix");
        assert_eq!(only_fix.len(), 1);
        assert_eq!(only_fix[0].0, "fix");
        assert_eq!(only_fix[0].3[0].title, "Fix A");
    }

    #[test]
    fn attribution_layout_moves_multi_contributor_or_long_credits_to_subtitle_below() {
        // 1. 简短单人或单号致谢：保持同行尾置（且容器启用 flex_wrap + 标题最小保底宽）
        assert_eq!(count_attribution_contributors("#484"), 0);
        assert_eq!(count_attribution_contributors("#477 · 感谢 @holt22003"), 1);
        assert_eq!(
            choose_attribution_layout("#484", "多显示器截屏流畅度底层重构"),
            AttributionLayout::InlineTrailing
        );
        assert_eq!(
            choose_attribution_layout("#535 · 感谢 @ttbadr", "纯离线自动深浅色切换"),
            AttributionLayout::InlineTrailing
        );
        assert_eq!(
            choose_attribution_layout("#537 · @MohannedElfatih", "Per-Rule Fullscreen Exemption"),
            AttributionLayout::InlineTrailing
        );

        // 2. 多人致谢（>= 2 位贡献者，包括 v1.7.0 的 5+ / 14 位贡献者）：一律下沉至标题正下方副行
        let two_contributors = "#363，感谢 @Heathcliff-third-space、@xchongwong";
        assert_eq!(count_attribution_contributors(two_contributors), 2);
        assert_eq!(
            choose_attribution_layout(two_contributors, "SMB/NAS 网络驱动器"),
            AttributionLayout::SubtitleBelow
        );

        let v170_many = "感谢 @zsedcbm #272、@iverjun #216、@fenraoA PR #238、@holt22003 #153、@sean12591 Discussion #226";
        assert_eq!(count_attribution_contributors(v170_many), 5);
        assert_eq!(
            choose_attribution_layout(
                v170_many,
                "窗口管理、超级面板与动作流、鼠标手势、剪贴板、QuickLook、对话框助手与 16 国语言全球化"
            ),
            AttributionLayout::SubtitleBelow
        );

        // 3. 单人但文案过长，或多 Issue 编号偏长：同样下沉至副行防止压缩标题
        assert_eq!(
            choose_attribution_layout(
                "#425、#429、#424、#421",
                "翻译凭据防连坐、桌面图标去重与发版加固"
            ),
            AttributionLayout::SubtitleBelow
        );
        assert_eq!(
            choose_attribution_layout(
                "#477 · 感谢 @very-long-github-username-contributor",
                "离线 OCR 兜底修复"
            ),
            AttributionLayout::SubtitleBelow
        );
    }

    #[test]
    fn master_detail_search_filters_releases_and_falls_back_cleanly() {
        let releases = &structured_changelog().releases;
        assert!(releases.len() >= 10);

        let all = filter_matching_releases(releases, true, "");
        assert_eq!(all.len(), releases.len());

        let latest_ver = releases[0].version.as_str();
        let older_ver = releases[2].version.as_str();
        assert_eq!(
            resolve_selected_release(&all, older_ver).map(|r| r.version.as_str()),
            Some(older_ver)
        );
        assert_eq!(
            resolve_selected_release(&all, "99.99.99").map(|r| r.version.as_str()),
            Some(latest_ver)
        );

        let hit_older = filter_matching_releases(releases, true, older_ver);
        assert!(hit_older.iter().any(|r| r.version == older_ver));
        assert!(hit_older.len() < releases.len());
    }
}
