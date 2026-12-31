//! 原位翻译文本防火墙、结构化条目分段规则与多行排版约束求解器。
//!
//! 严格对齐原 C++ `InPlaceTranslateLayoutRules.h` 与 `InPlaceTranslateEngine`：
//! 1. 代码 / URL / 工业料号 / Commit Hash / SQL / JSON 键值行不可译防火墙；
//! 2. 列表圆点、ISO 日期、时间戳、Conventional Commit、行尾 Issue/PR 引用等结构化分类，
//!    防止更新日志/列表被误粘连成单一巨段；
//! 3. 固定区域原位译文排版约束求解：自动计算最大不溢出字号、按 CJK/英文词界软换行与行高收束。

use t3k_graphics::RectI;

/// 结构化行首分类（防止多条独立更新日志/时间戳记录合并成一大段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StructuredLineHeadKind {
    None,
    IsoDate,
    Timestamp,
    ConventionalCommit,
    BracketTag,
    ShortKeyValue,
}

/// 结构化行尾分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StructuredLineTailKind {
    None,
    IssueOrCommitRef,
    BracketMetaSuffix,
}

/// 判断是否形如 URL 或本地文件路径。
pub fn looks_like_url_or_file_path(raw: &str) -> bool {
    let t = raw.trim();
    if t.len() < 4 || t.contains(' ') {
        return false;
    }
    if t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("ftp://")
        || t.starts_with("www.")
    {
        return true;
    }
    if t.starts_with(r"\\") && t.len() >= 5 && t[2..].contains('\\') {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// 判断是否形如 6~12 位十六进制 Commit Hash 核心（需同时含数字与十六进制字母）。
pub fn is_hex_commit_hash_core(core: &str) -> bool {
    if !(6..=40).contains(&core.len()) {
        return false;
    }
    let mut digits = 0usize;
    let mut letters = 0usize;
    for b in core.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if matches!(b, b'a'..=b'f' | b'A'..=b'F') {
            letters += 1;
        } else {
            return false;
        }
    }
    digits >= 2 && letters >= 1
}

/// 判断是否形如工业料号 / 序列号 / 版本号 / Commit Hash（跳过翻译保护）。
pub fn looks_like_identifier_or_serial_code(raw: &str) -> bool {
    let t = raw.trim();
    if t.len() < 4 || t.contains(' ') {
        return false;
    }
    let core = if t.len() >= 8
        && ((t.starts_with('(') && t.ends_with(')')) || (t.starts_with('[') && t.ends_with(']')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    };
    if is_hex_commit_hash_core(core) {
        return true;
    }

    let mut upper = 0usize;
    let mut lower = 0usize;
    let mut digits = 0usize;
    let mut punct = 0usize;
    for b in t.bytes() {
        if b >= 0x80 {
            return false;
        }
        if b.is_ascii_uppercase() {
            upper += 1;
        } else if b.is_ascii_lowercase() {
            lower += 1;
        } else if b.is_ascii_digit() {
            digits += 1;
        } else if matches!(b, b'-' | b'_' | b'.' | b'/' | b':') {
            punct += 1;
        } else {
            return false;
        }
    }
    if digits < 2 {
        return false;
    }
    let first = t.as_bytes()[0];
    if matches!(first, b'v' | b'V') && (upper + lower == 1) {
        return true;
    }
    if lower == 0 && upper >= 1 {
        return true;
    }
    if digits >= 4 && punct >= 1 && lower <= 2 {
        return true;
    }
    false
}

/// 识别纯 SQL 语句或 WHERE 谓词（零误杀正常英文句子如 `"Select an item from the list."`）。
pub fn looks_like_sql_statement_or_clause(raw: &str) -> bool {
    let t = raw.trim();
    if t.len() < 10 || !t.is_ascii() {
        return false;
    }
    let has_cmp = t.contains('=')
        || t.contains("<>")
        || t.contains("!=")
        || t.contains(">=")
        || t.contains("<=")
        || t.contains(" > ")
        || t.contains(" < ");
    let has_semi = t.ends_with(';');
    let has_star = t.contains(".*") || t.contains(" * ");
    let has_dotted = t.as_bytes().windows(3).any(|w| {
        w[1] == b'.' && (w[0].is_ascii_alphanumeric() || w[0] == b'_') && (w[2].is_ascii_alphabetic() || w[2] == b'_' || w[2] == b'*')
    });

    let raw_words: Vec<&str> = t
        .split(|c: char| !c.is_ascii_alphabetic() && c != '_')
        .filter(|s| !s.is_empty())
        .collect();
    let words: Vec<String> = raw_words.iter().map(|s| s.to_ascii_uppercase()).collect();
    if words.len() < 2 {
        return false;
    }
    let has_word = |target: &str| words.iter().any(|w| w == target);
    let is_article = |w: &str| {
        matches!(
            w,
            "THE" | "A" | "AN" | "YOUR" | "THIS" | "THAT" | "THESE" | "THOSE" | "ALL" | "ANY"
        )
    };

    match words[0].as_str() {
        "SELECT" => {
            if !has_word("FROM") {
                return false;
            }
            if has_star
                || has_dotted
                || has_cmp
                || has_semi
                || has_word("WHERE")
                || has_word("JOIN")
                || has_word("GROUP")
                || has_word("ORDER")
                || has_word("LIMIT")
                || has_word("HAVING")
                || has_word("UNION")
                || has_word("DISTINCT")
            {
                return true;
            }
            let from_idx = words.iter().position(|w| w == "FROM").unwrap_or(0);
            let after_select_article = words.get(1).is_some_and(|w| is_article(w));
            let after_from_article = words.get(from_idx + 1).is_some_and(|w| is_article(w));
            let has_comma_proj = t.contains(',');
            let raw_keywords_upper = raw_words[0] == "SELECT"
                && raw_words.get(from_idx).copied() == Some("FROM");
            (has_comma_proj && !after_from_article)
                || (raw_keywords_upper && !after_select_article && !after_from_article)
                || (!after_select_article && !after_from_article && !t.ends_with('.'))
        }
        "WITH" => has_word("AS") && has_word("SELECT") && has_word("FROM"),
        "UPDATE" => has_word("SET") && has_cmp,
        "DELETE" => {
            words.len() >= 3
                && words[1] == "FROM"
                && !is_article(&words[2])
                && (has_word("WHERE") || has_cmp || has_dotted || has_semi)
        }
        "INSERT" => {
            words.len() >= 3
                && words[1] == "INTO"
                && !is_article(&words[2])
                && (has_word("VALUES") || has_word("SELECT") || has_dotted || has_semi)
        }
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" => {
            words.len() >= 3
                && matches!(
                    words[1].as_str(),
                    "TABLE" | "VIEW" | "INDEX" | "DATABASE" | "SCHEMA"
                )
                && !is_article(&words[2])
        }
        _ => {
            has_dotted
                && has_cmp
                && (has_word("AND") || has_word("OR") || has_word("WHERE") || has_semi)
        }
    }
}

/// 代码 / 技术缩写 / JSON 键值 / 模板变量防火墙。
pub fn looks_like_code_or_tech_token(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return false;
    }
    if (t.starts_with('"') && (t.contains("\":") || t.contains("\" :")))
        || (t.starts_with('\'') && (t.contains("':") || t.contains("' :")))
    {
        return true;
    }
    if let Some(open) = t.find("{{")
        && t[open + 2..].contains("}}")
    {
        return true;
    }
    if looks_like_sql_statement_or_clause(t) || looks_like_url_or_file_path(t) {
        return true;
    }
    if looks_like_identifier_or_serial_code(t) {
        return true;
    }
    if !t.contains(' ') && t.is_ascii() {
        if (t.starts_with('$') || t.starts_with('/') || t.starts_with('@')) && t.len() >= 2 {
            return true;
        }
        if t.contains('@') {
            return true;
        }
        // snake_case 或 camelCase 代码标识符
        if t.contains('_') && t.bytes().any(|b| b.is_ascii_alphabetic()) {
            return true;
        }
        let has_internal_upper = t
            .as_bytes()
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
        if has_internal_upper {
            return true;
        }
        const TECH_ACRONYMS: &[&str] = &[
            "GET", "POST", "PUT", "PATCH", "DEL", "DELETE", "HEAD", "OPTIONS", "API", "SDK", "CLI",
            "GUI", "SQL", "JSON", "XML", "YAML", "TOML", "HTML", "CSS", "HTTP", "HTTPS", "TCP",
            "UDP", "DNS", "TLS", "SSL", "SSH", "JWT", "OAUTH", "CORS", "CPU", "GPU", "RAM", "SSD",
            "HDD", "DPI", "FPS", "UTF", "ASCII", "PNG", "JPG", "GIF", "SVG", "WEBP", "PDF",
        ];
        let core = t.trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')' | '{' | '}' | ':' | ','));
        if TECH_ACRONYMS.contains(&core) {
            return true;
        }
    }
    false
}

/// 判定给定 OCR 文本块是否应跳过翻译（纯技术串/代码/料号）。
#[inline]
pub fn should_skip_translation(text: &str) -> bool {
    let t = text.trim();
    t.is_empty() || looks_like_code_or_tech_token(t)
}

/// 分类结构化行首类型（ISO 日期 / 时间戳 / Conventional Commit / 方括号标签 / 短键值对）。
pub fn classify_structured_line_head(raw: &str) -> StructuredLineHeadKind {
    let mut sv = raw.trim();
    if sv.is_empty() {
        return StructuredLineHeadKind::None;
    }
    for bullet in ["•", "·", "◦", "▪", "▫", "- ", "* ", "+ "] {
        if let Some(rest) = sv.strip_prefix(bullet) {
            sv = rest.trim_start();
            break;
        }
    }
    let inner = sv.trim_start_matches(['[', '(']);
    if match_iso_date_prefix(inner) {
        return StructuredLineHeadKind::IsoDate;
    }
    if match_timestamp_prefix(inner) {
        return StructuredLineHeadKind::Timestamp;
    }
    if match_conventional_commit_prefix(sv) {
        return StructuredLineHeadKind::ConventionalCommit;
    }
    if (sv.starts_with('[') && sv.contains(']')) || (sv.starts_with('【') && sv.contains('】')) {
        return StructuredLineHeadKind::BracketTag;
    }
    if let Some((key, val)) = sv.split_once(": ").or_else(|| sv.split_once('：'))
        && !key.is_empty()
        && !val.trim().is_empty()
        && key.len() <= 28
        && !key.eq_ignore_ascii_case("http")
        && !key.eq_ignore_ascii_case("https")
    {
        return StructuredLineHeadKind::ShortKeyValue;
    }
    StructuredLineHeadKind::None
}

/// 分类结构化行尾（Issue/PR 编号或 Commit Hash 尾缀）。
pub fn classify_structured_line_tail(raw: &str) -> StructuredLineTailKind {
    let t = raw.trim().trim_end_matches(['.', ',', ';']);
    if t.len() < 4 {
        return StructuredLineTailKind::None;
    }
    let inner = if t.ends_with(')') {
        t.rfind('(').map(|p| &t[p + 1..t.len() - 1])
    } else if t.ends_with(']') {
        t.rfind('[').map(|p| &t[p + 1..t.len() - 1])
    } else {
        None
    };
    if let Some(core) = inner {
        if (core.starts_with('#')
            && core.len() >= 2
            && core[1..].bytes().all(|b| b.is_ascii_digit()))
            || is_hex_commit_hash_core(core)
        {
            return StructuredLineTailKind::IssueOrCommitRef;
        }
        if match_iso_date_prefix(core)
            || ((core.starts_with('v') || core.starts_with('V'))
                && core.len() >= 3
                && core.as_bytes()[1].is_ascii_digit())
        {
            return StructuredLineTailKind::BracketMetaSuffix;
        }
    }
    StructuredLineTailKind::None
}

fn match_iso_date_prefix(sv: &str) -> bool {
    let b = sv.as_bytes();
    if b.len() < 8 {
        return false;
    }
    if !b[0..4].iter().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let sep = b[4];
    if !matches!(sep, b'-' | b'/' | b'.') {
        return false;
    }
    let rest = &sv[5..];
    let mut parts = rest.split(sep as char);
    let (Some(m_str), Some(d_str)) = (parts.next(), parts.next()) else {
        return false;
    };
    let d_digits: String = d_str.chars().take_while(|c| c.is_ascii_digit()).collect();
    let Ok(month) = m_str.parse::<u32>() else {
        return false;
    };
    let Ok(day) = d_digits.parse::<u32>() else {
        return false;
    };
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn match_timestamp_prefix(sv: &str) -> bool {
    let b = sv.as_bytes();
    if b.len() < 5 || b[2] != b':' {
        return false;
    }
    if !(b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit())
    {
        return false;
    }
    let h = (b[0] - b'0') * 10 + (b[1] - b'0');
    let m = (b[3] - b'0') * 10 + (b[4] - b'0');
    h <= 23 && m <= 59
}

fn match_conventional_commit_prefix(sv: &str) -> bool {
    const TYPES: &[&str] = &[
        "fix", "feat", "perf", "refactor", "docs", "chore", "style", "test", "build", "ci",
        "revert",
    ];
    let lower = sv.to_ascii_lowercase();
    for &ty in TYPES {
        if let Some(rest) = lower.strip_prefix(ty) {
            if rest.starts_with(':') || rest.starts_with("!:") {
                return true;
            }
            if let Some(after_open) = rest.strip_prefix('(')
                && let Some(close) = after_open.find(')')
            {
                let after_close = &after_open[close + 1..];
                if after_close.starts_with(':') || after_close.starts_with("!:") {
                    return true;
                }
            }
        }
    }
    false
}

/// 原位翻译排版约束参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InPlaceTranslateLayoutConstraints {
    pub target_box: RectI,
    pub preferred_font_px: f32,
    pub min_font_px: f32,
    pub line_height_ratio: f32,
    pub padding_px: f32,
    pub allow_box_expand_height: bool,
    pub max_expand_height_ratio: f32,
}

impl Default for InPlaceTranslateLayoutConstraints {
    fn default() -> Self {
        Self {
            target_box: RectI::new(0, 0, 200, 40),
            preferred_font_px: 16.0,
            min_font_px: 10.0,
            line_height_ratio: 1.28,
            padding_px: 3.0,
            allow_box_expand_height: true,
            max_expand_height_ratio: 1.35,
        }
    }
}

/// 原位译图排版求解结果。
#[derive(Debug, Clone, PartialEq)]
pub struct InPlaceTranslateLayoutResult {
    pub font_size_px: f32,
    pub line_height_px: f32,
    pub lines: Vec<String>,
    pub effective_box: RectI,
    pub overflowed: bool,
}

#[inline]
fn approx_char_width_em(ch: char) -> f32 {
    if ch.is_ascii() {
        if ch.is_ascii_whitespace() {
            0.34
        } else if ch.is_ascii_uppercase() {
            0.66
        } else {
            0.56
        }
    } else {
        1.0
    }
}

#[inline]
fn is_cjk_or_fullwidth_wrap(ch: char) -> bool {
    let cp = ch as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x3000..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
}

#[inline]
fn measure_text_approx_px(s: &str, font_px: f32) -> f32 {
    s.chars()
        .map(|ch| approx_char_width_em(ch) * font_px)
        .sum()
}

fn push_char_wrapped_token(
    token: &str,
    font_px: f32,
    max_w: f32,
    cur: &mut String,
    cur_w: &mut f32,
    lines: &mut Vec<String>,
) {
    for ch in token.chars() {
        let cw = approx_char_width_em(ch) * font_px;
        if !cur.is_empty() && *cur_w + cw > max_w {
            lines.push(cur.trim_end().to_string());
            cur.clear();
            *cur_w = 0.0;
        }
        cur.push(ch);
        *cur_w += cw;
    }
}

fn wrap_text_lines(text: &str, font_px: f32, max_width_px: f32) -> Vec<String> {
    let max_w = max_width_px.max(font_px);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        let mut just_wrapped = false;

        // 按空白、单字 CJK/全角字符、拉丁单词切分原子换行单元，防止英文单词被腰斩
        let mut segments: Vec<(&str, bool)> = Vec::new();
        let mut idx = 0usize;
        let mut chars = para.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if ch.is_whitespace() {
                let mut end = start + ch.len_utf8();
                while let Some(&(next_i, next_ch)) = chars.peek() {
                    if !next_ch.is_whitespace() {
                        break;
                    }
                    end = next_i + next_ch.len_utf8();
                    chars.next();
                }
                segments.push((&para[start..end], true));
                idx = end;
            } else if is_cjk_or_fullwidth_wrap(ch) {
                let end = start + ch.len_utf8();
                segments.push((&para[start..end], false));
                idx = end;
            } else {
                let mut end = start + ch.len_utf8();
                while let Some(&(next_i, next_ch)) = chars.peek() {
                    if next_ch.is_whitespace() || is_cjk_or_fullwidth_wrap(next_ch) {
                        break;
                    }
                    end = next_i + next_ch.len_utf8();
                    chars.next();
                    // 允许在连字符/斜杠后自然断开，但不切断普通字母数字单词内部
                    if matches!(next_ch, '-' | '/') {
                        break;
                    }
                }
                segments.push((&para[start..end], false));
                idx = end;
            }
        }
        let _ = idx;

        for (seg, is_ws) in segments {
            let sw = measure_text_approx_px(seg, font_px);
            if is_ws {
                if just_wrapped {
                    continue;
                }
                if !cur.is_empty() && cur_w + sw > max_w {
                    let trimmed = cur.trim_end();
                    if !trimmed.is_empty() {
                        lines.push(trimmed.to_string());
                    }
                    cur.clear();
                    cur_w = 0.0;
                    just_wrapped = true;
                    continue;
                }
                cur.push_str(seg);
                cur_w += sw;
                continue;
            }

            just_wrapped = false;
            if !cur.is_empty() && cur_w + sw > max_w {
                let trimmed = cur.trim_end();
                if !trimmed.is_empty() {
                    lines.push(trimmed.to_string());
                }
                cur.clear();
                cur_w = 0.0;
            }

            if cur.is_empty() && sw > max_w {
                push_char_wrapped_token(seg, font_px, max_w, &mut cur, &mut cur_w, &mut lines);
            } else {
                cur.push_str(seg);
                cur_w += sw;
            }
        }

        if !cur.trim_end().is_empty() || lines.is_empty() {
            lines.push(cur.trim_end().to_string());
        }
    }
    lines
}

/// 求解原位翻译文本在目标框内的最优不溢出字号与多行换行方案。
pub fn solve_in_place_translate_layout(
    translated_text: &str,
    constraints: &InPlaceTranslateLayoutConstraints,
) -> InPlaceTranslateLayoutResult {
    let safe_box_w = constraints.target_box.width().max(16);
    let safe_box_h = constraints.target_box.height().max(14);
    let box_w = safe_box_w as f32;
    let box_h = safe_box_h as f32;
    let avail_w = (box_w - constraints.padding_px * 2.0).max(12.0);
    let max_h = if constraints.allow_box_expand_height {
        box_h * constraints.max_expand_height_ratio.clamp(1.0, 2.5)
    } else {
        box_h
    };
    let avail_h = (max_h - constraints.padding_px * 2.0).max(10.0);

    let min_px = constraints.min_font_px.clamp(8.0, 32.0);
    let mut font_px = constraints.preferred_font_px.clamp(min_px, 96.0);
    let mut chosen_lines = Vec::new();
    let mut fits = false;

    while font_px >= min_px - 0.01 {
        let lines = wrap_text_lines(translated_text, font_px, avail_w);
        let lh = font_px * constraints.line_height_ratio.clamp(1.05, 1.8);
        let total_h = (lines.len() as f32) * lh;
        if total_h <= avail_h + 0.5 {
            chosen_lines = lines;
            fits = true;
            break;
        }
        chosen_lines = lines;
        font_px -= 1.0;
    }

    let final_px = font_px.max(min_px);
    let line_height_px = final_px * constraints.line_height_ratio.clamp(1.05, 1.8);
    let required_h = ((chosen_lines.len() as f32) * line_height_px + constraints.padding_px * 2.0)
        .ceil() as i32;
    let final_h = required_h
        .max(safe_box_h)
        .min(max_h.ceil() as i32)
        .max(1);

    InPlaceTranslateLayoutResult {
        font_size_px: final_px,
        line_height_px,
        lines: chosen_lines,
        effective_box: RectI::from_xywh(
            constraints.target_box.left,
            constraints.target_box.top,
            safe_box_w,
            final_h,
        ),
        overflowed: !fits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_text_lines_preserves_latin_word_boundaries_and_wraps_cjk_cleanly() {
        // 宽度 60px、字号 10px 时，"Hello" (29px) + " " (3.4px) + "world" (28px) = 60.4px > 60px，
        // 必须整体把 "world" 折到下一行，绝不能腰斩成 "Hello wor" / "ld test"
        let wrapped = wrap_text_lines("Hello world test", 10.0, 60.0);
        assert_eq!(wrapped, vec!["Hello", "world test"]);

        // 单个超长无空格词超过整行宽度时，退化为字级换行避免溢出
        let long_word = wrap_text_lines("abcdefghij", 10.0, 28.0);
        assert!(long_word.len() >= 2);
        assert_eq!(long_word.concat(), "abcdefghij");

        // CJK 字符按单字宽度自然换行
        let cjk = wrap_text_lines("你好世界测试", 10.0, 25.0);
        assert_eq!(cjk, vec!["你好", "世界", "测试"]);
    }
}
