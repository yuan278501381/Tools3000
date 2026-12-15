// ─────────────────────────────────────────────────────────────────────────────
// changelog.rs — 全量双语结构化更新日志单一事实源 (SSOT) 与安全行内 Markdown AST
//
// 直接消费编译期嵌入的 `ui/src/generated/changelogData.json`（与 WebView2 共享 100% 同源数据，
// 零行数截断、支持全部历史版本、精确中英双语分离、分类计数与社区 Issue 致谢芯片）。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StructuredChangelog {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub total_known_releases: usize,
    #[serde(default)]
    pub bundled_count: usize,
    #[serde(default)]
    pub releases: Vec<StructuredRelease>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StructuredRelease {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub zh: ReleaseLocaleBlock,
    #[serde(default)]
    pub en: ReleaseLocaleBlock,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseLocaleBlock {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub counts: ReleaseCounts,
    #[serde(default)]
    pub sections: Vec<ReleaseSection>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCounts {
    #[serde(default)]
    pub feature: usize,
    #[serde(default)]
    pub improvement: usize,
    #[serde(default)]
    pub fix: usize,
    #[serde(default)]
    pub total: usize,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseSection {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub attribution: Option<ReleaseAttribution>,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAttribution {
    #[serde(default)]
    pub issue_number: Option<u32>,
    #[serde(default)]
    pub label: String,
}

impl StructuredRelease {
    pub fn locale_block(&self, is_zh: bool) -> &ReleaseLocaleBlock {
        if is_zh {
            if !self.zh.sections.is_empty() || !self.zh.summary.is_empty() {
                &self.zh
            } else {
                &self.en
            }
        } else if !self.en.sections.is_empty() || !self.en.summary.is_empty() {
            &self.en
        } else {
            &self.zh
        }
    }

    pub fn date_day(&self) -> &str {
        if self.published_at.len() >= 10 {
            &self.published_at[..10]
        } else {
            self.published_at.as_str()
        }
    }

    /// 导出可一键复制的纯净文本日志
    pub fn to_plain_text(&self, is_zh: bool) -> String {
        let blk = self.locale_block(is_zh);
        let mut out = String::new();
        out.push_str(&format!("Tools3000 {} ({})\n", self.tag, self.date_day()));
        if !blk.summary.trim().is_empty() {
            out.push_str(&strip_markdown_inline(&blk.summary));
            out.push_str("\n\n");
        }
        for sec in &blk.sections {
            let cat = match sec.category.as_str() {
                "feature" => if is_zh { "[新功能]" } else { "[Feature]" },
                "fix" => if is_zh { "[问题修复]" } else { "[Fix]" },
                _ => if is_zh { "[优化改进]" } else { "[Improvement]" },
            };
            out.push_str(&format!("{} {}\n", cat, strip_markdown_inline(&sec.title)));
            if let Some(attr) = &sec.attribution {
                if !attr.label.is_empty() {
                    out.push_str(&format!("  ({})\n", attr.label));
                }
            }
            for item in &sec.items {
                out.push_str(&format!("  - {}\n", strip_markdown_inline(item)));
            }
            out.push('\n');
        }
        out.trim().to_string()
    }
}

/// 解析后的行内富文本片段（彻底告别原始 `**...**` 与 `` `...` `` 符号裸露）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Code(String),
    Link { label: String, url: String },
}

/// 安全解析行内 Markdown（支持 `**bold**`、`` `code` ``、`[label](url)` 与 `*italic*` 清洗）
pub fn parse_inline_markdown(input: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    let flush_plain = |plain: &mut String, out: &mut Vec<InlineSpan>| {
        if !plain.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(plain)));
        }
    };

    while i < len {
        // 1. 行内代码 `...`
        if bytes[i] == b'`' {
            if let Some(rel_end) = input[i + 1..].find('`') {
                let code_txt = &input[i + 1..i + 1 + rel_end];
                if !code_txt.is_empty() {
                    flush_plain(&mut plain, &mut out);
                    out.push(InlineSpan::Code(code_txt.to_string()));
                    i = i + 2 + rel_end;
                    continue;
                }
            }
        }

        // 2. 粗体 **...**
        if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            if let Some(rel_end) = input[i + 2..].find("**") {
                let bold_raw = &input[i + 2..i + 2 + rel_end];
                if !bold_raw.is_empty() {
                    flush_plain(&mut plain, &mut out);
                    // 内部若含 `code`，拆成多个 span，保留可读性
                    if bold_raw.contains('`') {
                        for sub in parse_inline_markdown(bold_raw) {
                            match sub {
                                InlineSpan::Text(t) => out.push(InlineSpan::Bold(t)),
                                other => out.push(other),
                            }
                        }
                    } else {
                        out.push(InlineSpan::Bold(bold_raw.to_string()));
                    }
                    i = i + 4 + rel_end;
                    continue;
                }
            }
        }

        // 3. 链接 [label](url)
        if bytes[i] == b'[' {
            if let Some(mid) = input[i + 1..].find("](") {
                let url_start = i + 1 + mid + 2;
                if let Some(end_paren) = input[url_start..].find(')') {
                    let label = &input[i + 1..i + 1 + mid];
                    let url = &input[url_start..url_start + end_paren];
                    if !label.is_empty() && !url.is_empty() {
                        flush_plain(&mut plain, &mut out);
                        out.push(InlineSpan::Link {
                            label: strip_markdown_inline(label),
                            url: url.to_string(),
                        });
                        i = url_start + end_paren + 1;
                        continue;
                    }
                }
            }
        }

        // 4. 单个斜体包裹 *(Thanks ...)* -> 剥离星号保留正文
        if bytes[i] == b'*' && (i + 1 >= len || bytes[i + 1] != b'*') {
            if let Some(rel_end) = input[i + 1..].find('*') {
                let inner = &input[i + 1..i + 1 + rel_end];
                if !inner.is_empty() && !inner.starts_with(' ') {
                    flush_plain(&mut plain, &mut out);
                    out.extend(parse_inline_markdown(inner));
                    i = i + 2 + rel_end;
                    continue;
                }
            }
        }

        // 推进一个完整 UTF-8 字符
        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut out);
    out
}

pub fn strip_markdown_inline(input: &str) -> String {
    let mut s = String::with_capacity(input.len());
    for span in parse_inline_markdown(input) {
        match span {
            InlineSpan::Text(t) | InlineSpan::Bold(t) | InlineSpan::Code(t) => s.push_str(&t),
            InlineSpan::Link { label, .. } => s.push_str(&label),
        }
    }
    s
}

/// 获取编译期嵌入的全量结构化更新日志（O(1) OnceLock 单例，0 磁盘 I/O）
pub fn structured_changelog() -> &'static StructuredChangelog {
    static CACHE: OnceLock<StructuredChangelog> = OnceLock::new();
    CACHE.get_or_init(|| {
        serde_json::from_str::<StructuredChangelog>(crate::i18n::STRUCTURED_CHANGELOG_JSON)
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_changelog_loads_all_bundled_releases_without_truncation() {
        let log = structured_changelog();
        assert!(
            log.releases.len() >= 14,
            "expected rich structured releases from changelogData.json, got {}",
            log.releases.len()
        );
        let latest = &log.releases[0];
        assert!(!latest.version.is_empty());
        assert!(!latest.zh.sections.is_empty());
        assert!(!latest.en.sections.is_empty());
    }

    #[test]
    fn inline_markdown_parser_strips_raw_markers_cleanly() {
        let spans = parse_inline_markdown("新增**一键启用** `Ctrl+V` 并感谢 [@xgeed](https://github.com/xgeed)");
        assert!(spans.contains(&InlineSpan::Bold("一键启用".into())));
        assert!(spans.contains(&InlineSpan::Code("Ctrl+V".into())));
        assert!(spans.contains(&InlineSpan::Link {
            label: "@xgeed".into(),
            url: "https://github.com/xgeed".into(),
        }));
    }
}
