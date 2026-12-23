// ─────────────────────────────────────────────────────────────────────────────
// search/file_exclusions.rs — 指定文件与扩展名排除规则引擎与胶囊设置组件 (#181)
//
// 职责：
//   1. 宽容输入归一化（`tmp` / `.tmp` / `*.tmp` / `*.bak; ~$*` / `Thumbs.db` 自动拆分规整为胶囊）；
//   2. 常用噪音预设一键切换（`*.tmp`、`*.bak`、`*.log`、`~$*`、`desktop.ini`、`Thumbs.db`、`*.lnk`）；
//   3. 搜索结果右键「排除所有 .xxx 文件 / 排除同名文件」即时过滤 + 撤销横幅；
//   4. 生成服务线协议排除项（非通配符精确文件名自动加 `file:` 前缀，确保绝不误剪目录）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::theme_bridge::cached_mono_font_family;

pub(super) const EXCLUDED_FILE_PATTERNS_MAX_ITEMS: usize = 64;

pub(super) const COMMON_FILE_EXCLUSION_PRESETS: &[&str] = &[
    "*.tmp",
    "*.bak",
    "*.log",
    "~$*",
    "desktop.ini",
    "Thumbs.db",
    "*.lnk",
];

fn file_exclusion_preset_desc(pat: &str) -> SharedString {
    match pat {
        "*.tmp" => i18n::tr_zh("临时文件"),
        "*.bak" => i18n::tr_zh("备份文件"),
        "*.log" => i18n::tr_zh("日志文件"),
        "~$*" => i18n::tr_zh("Office 锁文件"),
        "desktop.ini" => i18n::tr_zh("桌面配置"),
        "Thumbs.db" => i18n::tr_zh("缩略图缓存"),
        "*.lnk" => i18n::tr_zh("快捷方式"),
        _ => SharedString::from(pat.to_string()),
    }
}

/// 单条文件/扩展名排除规则宽容规整（与 C++ `normalizeSingleExcludedFilePattern` 100% 对齐）
pub(super) fn normalize_file_exclusion_pattern(raw: &str) -> Option<String> {
    let mut t = raw.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t = t[1..t.len() - 1].trim();
    }
    if t.is_empty() || t.len() > 128 || t.contains('/') || t.contains('\\') {
        return None;
    }
    if t.len() > 5 && t[..5].eq_ignore_ascii_case("file:") {
        t = t[5..].trim();
    }
    if t.is_empty() {
        return None;
    }
    let has_wildcard = t.contains('*') || t.contains('?');
    if !has_wildcard {
        if let Some(dot) = t.find('.') {
            if dot == 0 && t.len() > 1 && !t[1..].contains('.') {
                let tail = &t[1..];
                let is_simple_ext = tail.len() <= 8
                    && tail.chars().all(|c| c.is_ascii_alphanumeric())
                    && !t.eq_ignore_ascii_case(".gitignore")
                    && !t.eq_ignore_ascii_case(".env");
                if is_simple_ext {
                    return Some(format!("*.{}", tail.to_ascii_lowercase()));
                }
            }
            return Some(t.to_string());
        }
        return Some(format!("*.{}", t.to_ascii_lowercase()));
    }
    if t.len() >= 3 && t.starts_with("*.") && !t[2..].contains('*') && !t[2..].contains('?') {
        return Some(format!("*.{}", t[2..].to_ascii_lowercase()));
    }
    Some(t.to_string())
}

/// 批量拆分并归一化用户输入（支持 `,` `;` `，` `；` 空白换行分隔）
pub(super) fn parse_file_exclusion_patterns_input(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c: char| matches!(c, ',' | ';' | '，' | '；' | '\r' | '\n' | '\t' | ' ')) {
        if let Some(norm) = normalize_file_exclusion_pattern(part) {
            if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
                out.push(norm);
            }
        }
    }
    out
}

/// 编码为发往 `PathExclusionMatcher` 的线协议规则：无通配符精确文件名加 `file:` 前缀防误剪目录
pub(super) fn encode_file_exclusion_for_service(rule: &str) -> String {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('*') || trimmed.contains('?') {
        return trimmed.to_string();
    }
    if trimmed.len() > 5 && trimmed[..5].eq_ignore_ascii_case("file:") {
        return trimmed.to_string();
    }
    format!("file:{trimmed}")
}

/// 从本地文件命中项提取右键快捷排除规则与菜单文案
pub(super) fn resolve_hit_file_exclusion_rule(hit: &SearchHit) -> Option<(String, String)> {
    if hit.is_dir || !matches!(hit.result_type.as_str(), "file" | "shortcut") {
        return None;
    }
    let name = hit.name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            let ext = name[dot + 1..].to_ascii_lowercase();
            if !ext.is_empty() && ext.len() <= 16 && ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                let rule = format!("*.{ext}");
                let label = i18n::tr_zh_fmt_str("排除所有 .{{ext}} 文件", &[("ext", ext.as_str())]);
                return Some((rule, label));
            }
        }
    }
    let rule = name.to_string();
    let label = i18n::tr_zh_fmt_str("排除同名文件「{{name}}」", &[("name", name)]);
    Some((rule, label))
}

fn wildcard_match_ci(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            pi += 1;
            match_idx = ti;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 客户端即时过滤判定（配合右键屏蔽实现 0ms 消失）
pub(super) fn matches_file_exclusion_rule(file_name: &str, rule: &str) -> bool {
    let r = rule.trim();
    if file_name.is_empty() || r.is_empty() {
        return false;
    }
    if r.len() >= 3 && r.starts_with("*.") && !r[2..].contains('*') && !r[2..].contains('?') {
        let suffix = &r[1..]; // ".tmp"
        let fl = file_name.to_lowercase();
        let sl = suffix.to_lowercase();
        return fl.ends_with(&sl);
    }
    if r.contains('*') || r.contains('?') {
        return wildcard_match_ci(file_name, r);
    }
    file_name.eq_ignore_ascii_case(r)
}

impl SearchAppView {
    pub(super) fn add_excluded_file_patterns_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.excl_file_pattern_input.read(cx).value().to_string();
        let parsed = parse_file_exclusion_patterns_input(&raw);
        if parsed.is_empty() {
            return;
        }
        let mut added = 0usize;
        let mut hit_limit = false;
        for rule in parsed {
            if self
                .settings
                .custom_excluded_file_patterns
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&rule))
            {
                continue;
            }
            if self.settings.custom_excluded_file_patterns.len() >= EXCLUDED_FILE_PATTERNS_MAX_ITEMS {
                hit_limit = true;
                break;
            }
            self.settings.custom_excluded_file_patterns.push(rule);
            added += 1;
        }
        self.excl_file_pattern_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        if added > 0 {
            self.save_settings_patch(json!({
                "customExcludedFilePatterns": self.settings.custom_excluded_file_patterns
            }));
            self.trigger_search(cx);
        }
        if hit_limit {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已达到排除文件规则上限 ({{max}} 条)",
                &[("max", &EXCLUDED_FILE_PATTERNS_MAX_ITEMS.to_string())],
            ));
            cx.notify();
        }
    }

    pub(super) fn toggle_excluded_file_preset(&mut self, rule: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self
            .settings
            .custom_excluded_file_patterns
            .iter()
            .position(|x| x.eq_ignore_ascii_case(rule))
        {
            self.settings.custom_excluded_file_patterns.remove(pos);
        } else {
            if self.settings.custom_excluded_file_patterns.len() >= EXCLUDED_FILE_PATTERNS_MAX_ITEMS {
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已达到排除文件规则上限 ({{max}} 条)",
                    &[("max", &EXCLUDED_FILE_PATTERNS_MAX_ITEMS.to_string())],
                ));
                cx.notify();
                return;
            }
            self.settings
                .custom_excluded_file_patterns
                .push(rule.to_string());
        }
        self.save_settings_patch(json!({
            "customExcludedFilePatterns": self.settings.custom_excluded_file_patterns
        }));
        self.trigger_search(cx);
    }

    pub(super) fn remove_excluded_file_pattern(&mut self, rule: &str, cx: &mut Context<Self>) {
        let before = self.settings.custom_excluded_file_patterns.len();
        self.settings
            .custom_excluded_file_patterns
            .retain(|x| !x.eq_ignore_ascii_case(rule));
        if self.settings.custom_excluded_file_patterns.len() != before {
            self.save_settings_patch(json!({
                "customExcludedFilePatterns": self.settings.custom_excluded_file_patterns
            }));
            self.trigger_search(cx);
        }
    }

    pub(super) fn undo_last_excluded_file_pattern(&mut self, cx: &mut Context<Self>) {
        let Some(rule) = self.last_excluded_undo_file_pattern.take() else {
            return;
        };
        self.remove_excluded_file_pattern(&rule, cx);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已撤销排除文件规则：{{rule}}",
            &[("rule", rule.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn exclude_hit_file_type(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        let Some((rule, _)) = resolve_hit_file_exclusion_rule(hit) else {
            return;
        };
        if self
            .settings
            .custom_excluded_file_patterns
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&rule))
        {
            self.action_notice = Some(i18n::tr_zh_str("该文件排除规则已在列表中"));
            cx.notify();
            return;
        }
        if self.settings.custom_excluded_file_patterns.len() >= EXCLUDED_FILE_PATTERNS_MAX_ITEMS {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已达到排除文件规则上限 ({{max}} 条)",
                &[("max", &EXCLUDED_FILE_PATTERNS_MAX_ITEMS.to_string())],
            ));
            cx.notify();
            return;
        }
        self.settings
            .custom_excluded_file_patterns
            .push(rule.clone());
        self.save_settings_patch(json!({
            "customExcludedFilePatterns": self.settings.custom_excluded_file_patterns
        }));
        self.results.retain(|item| {
            item.is_dir
                || !matches!(item.result_type.as_str(), "file" | "shortcut")
                || !matches_file_exclusion_rule(&item.name, &rule)
        });
        if let Some(sel) = self.selected_idx {
            if sel >= self.total_row_count() {
                self.selected_idx = None;
            }
        }
        self.last_excluded_undo_path = None;
        self.last_excluded_undo_file_pattern = Some(rule.clone());
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已从搜索中排除文件类型：{{rule}}",
            &[("rule", rule.as_str())],
        ));
        if self.viewport.active {
            self.trigger_search_internal(None, true, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn render_file_exclude_undo_banner(
        &self,
        rule: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_dir()
            .w_full()
            .px(spx(12.0))
            .py(spx(6.0))
            .gap(spx(8.0))
            .items_center()
            .justify_between()
            .bg(pal.accent_soft)
            .border_t_1()
            .border_color(pal.accent_border)
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(spx(6.0))
                    .items_center()
                    .child(lucide_svg("filter-x", 13.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_fmt(
                                "已排除文件规则：{{rule}}",
                                &[("rule", rule)],
                            )),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(spx(6.0))
                    .items_center()
                    .child(
                        div()
                            .id("search-undo-file-excl")
                            .h(spx(22.0))
                            .px(spx(8.0))
                            .rounded(px(5.0))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.undo_last_excluded_file_pattern(cx);
                            }))
                            .child(i18n::tr_zh("撤销")),
                    )
                    .child(
                        div()
                            .id("search-dismiss-file-excl-undo")
                            .size(spx(20.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.last_excluded_undo_file_pattern = None;
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 11.5).text_color(pal.text_muted)),
                    ),
            )
    }

    pub(super) fn render_excluded_file_patterns_card(
        &self,
        card_w: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = self.settings.custom_excluded_file_patterns.len();
        v_flex()
            .gap(px(6.0))
            .p(px(9.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_fmt(
                                "排除指定文件与类型 ({{count}}/{{max}})",
                                &[
                                    ("count", &count.to_string()),
                                    ("max", &EXCLUDED_FILE_PATTERNS_MAX_ITEMS.to_string()),
                                ],
                            )),
                    )
                    .when(count > 0, |r| {
                        r.child(
                            div()
                                .id("prefs-excl-file-clear")
                                .h(px(24.0))
                                .px(px(7.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .text_size(fpx(TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.custom_excluded_file_patterns.clear();
                                    this.save_settings_patch(json!({
                                        "customExcludedFilePatterns": []
                                    }));
                                    this.trigger_search(cx);
                                }))
                                .child(i18n::t("common.clear")),
                        )
                    }),
            )
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t3k_input(&self.excl_file_pattern_input, BTN_H_COMPACT).cleanable(true)),
                    )
                    .child(
                        div()
                            .id("prefs-excl-file-add")
                            .flex_shrink_0()
                            .h(spx(BTN_H_COMPACT))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_excluded_file_patterns_from_input(window, cx);
                            }))
                            .child(i18n::t("common.add")),
                    ),
            )
            // 常用噪音预设胶囊（点击一键开关）
            .child(
                h_dir()
                    .flex_wrap()
                    .gap(px(5.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh("常用预设:")),
                    )
                    .children(COMMON_FILE_EXCLUSION_PRESETS.iter().enumerate().map(|(i, &pat)| {
                        let desc = file_exclusion_preset_desc(pat);
                        let active = self
                            .settings
                            .custom_excluded_file_patterns
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(pat));
                        h_dir()
                            .id(SharedString::from(format!("prefs-excl-file-preset-{i}")))
                            .h(px(22.0))
                            .px(px(7.0))
                            .gap(px(4.0))
                            .rounded(px(99.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active { pal.accent_soft } else { pal.surface_bg })
                            .border_1()
                            .border_color(if active { pal.accent_border } else { pal.border_hairline })
                            .hover(|s| s.bg(if active { pal.accent_soft } else { pal.wash }))
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(desc.clone())
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_excluded_file_preset(pat, cx);
                            }))
                            .when(active, |r| {
                                r.child(lucide_svg("check", 10.5).text_color(pal.accent_text))
                            })
                            .child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                    .child(ltr_isolate(pat)),
                            )
                    })),
            )
            .child(if self.settings.custom_excluded_file_patterns.is_empty() {
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .text_start_dir()
                    .child(i18n::tr_zh(
                        "未添加排除文件类型；支持输入 tmp / *.bak / ~$*，也可在结果右键一键排除",
                    ))
                    .into_any_element()
            } else {
                h_dir()
                    .flex_wrap()
                    .gap(px(5.0))
                    .children(self.settings.custom_excluded_file_patterns.iter().enumerate().map(|(i, pat)| {
                        let p_rem = pat.clone();
                        h_dir()
                            .id(SharedString::from(format!("prefs-excl-file-item-{i}")))
                            .h(px(24.0))
                            .px(px(7.0))
                            .gap(px(5.0))
                            .rounded(px(5.0))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .child(
                                div()
                                    .max_w(px((card_w - 110.0).max(160.0)))
                                    .truncate()
                                    .font_family(cached_mono_font_family())
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(ltr_isolate(pat)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("prefs-excl-file-rm-{i}")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_excluded_file_pattern(&p_rem, cx);
                                    }))
                                    .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                            )
                    }))
                    .into_any_element()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_tolerant_file_exclusion_inputs_and_splits_delimiters() {
        assert_eq!(normalize_file_exclusion_pattern("tmp"), Some("*.tmp".to_string()));
        assert_eq!(normalize_file_exclusion_pattern(".BAK"), Some("*.bak".to_string()));
        assert_eq!(normalize_file_exclusion_pattern(".DS_Store"), Some(".DS_Store".to_string()));
        assert_eq!(normalize_file_exclusion_pattern(".bak"), Some("*.bak".to_string()));
        assert_eq!(normalize_file_exclusion_pattern("*.LOG"), Some("*.log".to_string()));
        assert_eq!(normalize_file_exclusion_pattern("~$*"), Some("~$*".to_string()));
        assert_eq!(normalize_file_exclusion_pattern("Thumbs.db"), Some("Thumbs.db".to_string()));
        assert_eq!(normalize_file_exclusion_pattern("D:\\Temp\\a.tmp"), None);

        let parsed = parse_file_exclusion_patterns_input("tmp; .bak, *.LOG，~$* Thumbs.db tmp");
        assert_eq!(parsed, vec!["*.tmp", "*.bak", "*.log", "~$*", "Thumbs.db"]);
    }

    #[test]
    fn encodes_exact_file_names_with_file_prefix_for_service() {
        assert_eq!(encode_file_exclusion_for_service("*.tmp"), "*.tmp");
        assert_eq!(encode_file_exclusion_for_service("~$*"), "~$*");
        assert_eq!(encode_file_exclusion_for_service("Thumbs.db"), "file:Thumbs.db");
        assert_eq!(encode_file_exclusion_for_service("desktop.ini"), "file:desktop.ini");
    }

    #[test]
    fn matches_file_exclusion_rule_precisely_without_false_positives() {
        assert!(matches_file_exclusion_rule("foo.tmp", "*.tmp"));
        assert!(matches_file_exclusion_rule("FOO.TMP", "*.tmp"));
        assert!(!matches_file_exclusion_rule("a.tmp.docx", "*.tmp"));
        assert!(matches_file_exclusion_rule("~$Plan.xlsx", "~$*"));
        assert!(!matches_file_exclusion_rule("Plan.xlsx", "~$*"));
        assert!(matches_file_exclusion_rule("Thumbs.db", "thumbs.db"));
        assert!(!matches_file_exclusion_rule("my_thumbs.db.bak", "thumbs.db"));
    }
}
