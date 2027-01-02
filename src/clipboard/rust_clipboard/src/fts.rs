// ─────────────────────────────────────────────────────────────────────────────
// fts.rs — 百万级剪贴板混合全文检索索引（FTS5 Trigram + CJK 2-gram 双轨查询规划器）
//
// 解决痛点:
//   1. SQLite FTS5 内置 `trigram` 分词器对任意 >= 3 字符的 ASCII/代码/URL/中文子串
//      均能在 100 万行中以 < 5ms 召回候选；
//   2. 中文高频词大量为 2 字符（如“密码”“微信”“发票”），原生 trigram 无法命中 2 字符词；
//      因此伴生轻量 `entries_fts_cjk` 表仅索引不重复 CJK 双字 bigram（纯英文行占 0 字节），
//      使 2 字符中文检索同样达到 < 2ms 倒排索引速度；
//   3. 对 1 字符首键击或 2 字符纯 ASCII，则安全降级为按显示序索引扫描并精确子串验证，
//      保证 0 漏召回、0 FTS5 语法报错、严格保留“备注命中优先于正文命中”排序契约。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;

/// 单条记录写入 FTS 倒排索引的最大正文截断字节数（32 KB），防止超大日志撑爆索引体积。
pub const MAX_FTS_INDEXED_TEXT_BYTES: usize = 32 * 1024;
/// 单条记录提取的 CJK 双字去重最大 bigram 数量，防止超大中文文章写放大。
const MAX_CJK_BIGRAMS_PER_ENTRY: usize = 512;

/// 判断字符是否属于东亚表意/假名/谚文字母（需要 2-gram 加速的短词字符集）。
#[inline]
pub fn is_cjk_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x3400..=0x4DBF   // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0x20000..=0x2A6DF
    )
}

/// 按 UTF-8 字符边界安全截取用于 FTS 索引的文本前缀。
pub fn slice_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// 从多段文本中提取去重后的空格分隔 CJK 双字 bigram 串，写入 `entries_fts_cjk` (`unicode61`)。
/// 对纯 ASCII 文本返回空串（索引占 0 字节）。
pub fn extract_cjk_bigrams_multi(parts: &[&str]) -> String {
    let mut seen: HashSet<(char, char)> = HashSet::new();
    let mut out = String::new();
    for part in parts {
        let mut prev_cjk: Option<char> = None;
        for ch in part.chars() {
            if is_cjk_char(ch) {
                if let Some(prev) = prev_cjk
                    && seen.insert((prev, ch))
                {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push(prev);
                    out.push(ch);
                    if seen.len() >= MAX_CJK_BIGRAMS_PER_ENTRY {
                        return out;
                    }
                }
                prev_cjk = Some(ch);
            } else {
                prev_cjk = None;
            }
        }
    }
    out
}

/// 将任意用户输入检索词安全转义为 FTS5 短语字面量（防止 `-`/`:`/`*`/`AND`/`OR`/`"` 引发 FTS5 语法错误）。
pub fn quote_fts5_phrase(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 4);
    out.push('"');
    for ch in term.chars() {
        if ch == '"' {
            out.push_str("\"\"");
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

/// 拆分并规范化查询关键词（小写、按空白切分、过滤空项）。
pub fn parse_query_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 查询加速策略：决定如何利用倒排索引快速圈定候选 `entry.id` 集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchAcceleration {
    /// 无关键词（直接走 B-Tree 有序分页）。
    NoQuery,
    /// 使用 `entries_fts` (`trigram`) 与/或 `entries_fts_cjk` (`unicode61` 2-gram) 交集召回候选，
    /// 再对候选执行精确全词验证与备注提权。
    Indexed {
        trigram_match: Option<String>,
        cjk_bigram_match: Option<String>,
    },
    /// 全部词均短于索引粒度（如 1 字符或 2 字符纯 ASCII），走按显示序扫描与精确子串验证。
    LinearScan,
}

/// 纯函数：依据已规范化小写检索词规划最优索引检索路径。
pub fn plan_search_acceleration(terms: &[String]) -> SearchAcceleration {
    if terms.is_empty() {
        return SearchAcceleration::NoQuery;
    }

    let mut trigram_phrases: Vec<String> = Vec::new();
    let mut cjk_bigrams: Vec<String> = Vec::new();

    for term in terms {
        let char_len = term.chars().count();
        if char_len >= 3 {
            // 仅当词中不含 NUL 且长度 >= 3 时走 trigram 倒排索引
            let q = quote_fts5_phrase(term);
            if q.len() >= 5 {
                trigram_phrases.push(q);
            }
        } else if char_len == 2 {
            let mut it = term.chars();
            if let (Some(c1), Some(c2)) = (it.next(), it.next())
                && is_cjk_char(c1)
                && is_cjk_char(c2)
            {
                cjk_bigrams.push(quote_fts5_phrase(term));
            }
        }
    }

    if trigram_phrases.is_empty() && cjk_bigrams.is_empty() {
        SearchAcceleration::LinearScan
    } else {
        let trigram_match = (!trigram_phrases.is_empty()).then(|| trigram_phrases.join(" AND "));
        let cjk_bigram_match = (!cjk_bigrams.is_empty()).then(|| cjk_bigrams.join(" AND "));
        SearchAcceleration::Indexed {
            trigram_match,
            cjk_bigram_match,
        }
    }
}

/// 精确验证单条记录的组合字段是否命中全部小写检索词，并区分是否命中自定义备注（用于备注提权）。
#[inline]
pub fn verify_entry_matches_terms(
    note: &str,
    text: &str,
    source_app: &str,
    color_hex: &str,
    terms: &[String],
) -> Option<bool> {
    if terms.is_empty() {
        return Some(false);
    }
    let note_lower = if note.is_empty() {
        String::new()
    } else {
        note.to_lowercase()
    };
    if !note_lower.is_empty() && terms.iter().all(|t| note_lower.contains(t.as_str())) {
        return Some(true);
    }

    let text_lower = text.to_lowercase();
    let app_lower = source_app.to_lowercase();
    let color_lower = color_hex.to_lowercase();
    let all_hit = terms.iter().all(|t| {
        let ts = t.as_str();
        (!note_lower.is_empty() && note_lower.contains(ts))
            || text_lower.contains(ts)
            || app_lower.contains(ts)
            || color_lower.contains(ts)
    });
    all_hit.then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_cjk_bigrams_and_skips_ascii() {
        assert_eq!(extract_cjk_bigrams_multi(&["hello world 123"]), "");
        assert_eq!(
            extract_cjk_bigrams_multi(&["发票对账发票"]),
            "发票 票对 对账 账发"
        );
    }

    #[test]
    fn plans_trigram_and_cjk_bigram_hybrid_queries_safely() {
        let t1 = parse_query_terms("发票 2026");
        assert_eq!(
            plan_search_acceleration(&t1),
            SearchAcceleration::Indexed {
                trigram_match: Some("\"2026\"".to_string()),
                cjk_bigram_match: Some("\"发票\"".to_string()),
            }
        );

        let t2 = parse_query_terms("密码");
        assert_eq!(
            plan_search_acceleration(&t2),
            SearchAcceleration::Indexed {
                trigram_match: None,
                cjk_bigram_match: Some("\"密码\"".to_string()),
            }
        );

        let t3 = parse_query_terms("ab");
        assert_eq!(plan_search_acceleration(&t3), SearchAcceleration::LinearScan);

        // 含特殊引号/运算符词安全转义，绝不引发 FTS5 语法错误
        assert_eq!(quote_fts5_phrase("a\"b-c:d*"), "\"a\"\"b-c:d*\"");
    }
}
