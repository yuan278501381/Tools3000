//! 动作流无状态纯文本变换原语与变量插值引擎。

use std::collections::{HashMap, HashSet};

use base64::Engine as _;

/// 合并 PDF/文档硬折行与连字符断词，保留双换行段落结构。
pub fn clean_pdf_newlines(input: &str) -> String {
    let norm = input.replace("\r\n", "\n").replace('\r', "\n");
    let bytes = norm.as_bytes();
    let mut out = String::with_capacity(norm.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut nl_count = 0usize;
            while i < bytes.len() && bytes[i] == b'\n' {
                nl_count += 1;
                i += 1;
            }
            if nl_count >= 2 {
                out.push_str("\n\n");
            } else if out.ends_with('-') {
                out.pop();
            } else if let (Some(prev), Some(&next)) = (out.bytes().last(), bytes.get(i))
                && prev < 0x80
                && next < 0x80
                && !prev.is_ascii_whitespace()
                && !next.is_ascii_whitespace()
            {
                out.push(' ');
            }
        } else {
            let ch = norm[i..].chars().next().expect("valid utf8 boundary");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// 将连续空格/制表符压缩为单个空格。
pub fn normalize_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == ' ' || ch == '\t' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

#[derive(Clone, Copy)]
enum CaseStyle {
    Camel,
    Snake,
    Pascal,
    Kebab,
    Constant,
}

fn split_identifier_words(core: &str) -> Vec<String> {
    let chars: Vec<char> = core.chars().collect();
    let mut words = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let is_word = c.is_ascii_alphanumeric() || !c.is_ascii();
        if !is_word {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(prev) = cur.chars().last() {
            let split_low_to_up =
                c.is_ascii_uppercase() && (prev.is_ascii_lowercase() || prev.is_ascii_digit());
            let split_acronym_end = c.is_ascii_uppercase()
                && prev.is_ascii_uppercase()
                && chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
            if split_low_to_up || split_acronym_end {
                words.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn format_words_case(words: &[String], style: CaseStyle) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        match style {
            CaseStyle::Snake => {
                if i > 0 {
                    out.push('_');
                }
                out.push_str(&w.to_ascii_lowercase());
            }
            CaseStyle::Kebab => {
                if i > 0 {
                    out.push('-');
                }
                out.push_str(&w.to_ascii_lowercase());
            }
            CaseStyle::Constant => {
                if i > 0 {
                    out.push('_');
                }
                out.push_str(&w.to_ascii_uppercase());
            }
            CaseStyle::Pascal => {
                let mut low = w.to_ascii_lowercase();
                if let Some(first) = low.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                out.push_str(&low);
            }
            CaseStyle::Camel => {
                let mut low = w.to_ascii_lowercase();
                if i > 0
                    && let Some(first) = low.get_mut(0..1)
                {
                    first.make_ascii_uppercase();
                }
                out.push_str(&low);
            }
        }
    }
    out
}

fn transform_identifier_lines(input: &str, style: CaseStyle) -> String {
    input
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| {
            let lead_len = line
                .bytes()
                .take_while(|&b| b == b' ' || b == b'\t')
                .count();
            let trail_start = line.len()
                - line
                    .bytes()
                    .rev()
                    .take_while(|&b| b == b' ' || b == b'\t')
                    .count();
            if trail_start <= lead_len {
                return line.to_string();
            }
            let core = &line[lead_len..trail_start];
            let words = split_identifier_words(core);
            if words.is_empty() {
                line.to_string()
            } else {
                format!(
                    "{}{}{}",
                    &line[..lead_len],
                    format_words_case(&words, style),
                    &line[trail_start..]
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn to_camel_case(input: &str) -> String {
    transform_identifier_lines(input, CaseStyle::Camel)
}

pub fn to_snake_case(input: &str) -> String {
    transform_identifier_lines(input, CaseStyle::Snake)
}

pub fn to_pascal_case(input: &str) -> String {
    transform_identifier_lines(input, CaseStyle::Pascal)
}

pub fn to_kebab_case(input: &str) -> String {
    transform_identifier_lines(input, CaseStyle::Kebab)
}

pub fn to_constant_case(input: &str) -> String {
    transform_identifier_lines(input, CaseStyle::Constant)
}

/// 标准 Base64 编码。
pub fn base64_encode(input: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
}

/// 标准 Base64 解码为 UTF-8。
pub fn base64_decode(input: &str) -> Result<String, &'static str> {
    let clean: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() {
        return Ok(String::new());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .map_err(|_| "invalid_base64")?;
    String::from_utf8(bytes).map_err(|_| "invalid_utf8")
}

/// RFC 3986 UTF-8 百分号编码。
pub fn url_encode_utf8(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[((b >> 4) & 0x0F) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// RFC 3986 UTF-8 百分号解码。
pub fn url_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + (b - b'a')),
        b'A'..=b'F' => Some(10 + (b - b'A')),
        _ => None,
    }
}

/// 从任意文本中提取全部 HTTP/HTTPS URL。
pub fn extract_urls(input: &str) -> String {
    let mut urls = Vec::new();
    let mut pos = 0usize;
    while pos < input.len() {
        let rest = &input[pos..];
        let next_rel = match (rest.find("https://"), rest.find("http://")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(rel) = next_rel else {
            break;
        };
        let start = pos + rel;
        let tail = &input[start..];
        let end_rel = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']')
            })
            .unwrap_or(tail.len());
        let mut candidate = tail[..end_rel].to_string();
        while candidate.ends_with(['.', ',', ';']) {
            candidate.pop();
        }
        if candidate.len() > 10 {
            urls.push(candidate);
        }
        pos = start + end_rel;
    }
    urls.join("\n")
}

/// 判断文本是否像单个网页链接。
pub fn looks_like_url(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 8 || trimmed.len() > 2_048 || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("https://") || low.starts_with("http://")
}

/// 判断文本是否像代码或 JSON 片段。
pub fn looks_like_code_or_json(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 2 {
        return false;
    }
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        return true;
    }
    let mut signals = 0;
    if ["function ", "const ", "class ", "fn ", "#include", "SELECT "]
        .iter()
        .any(|kw| trimmed.contains(kw))
    {
        signals += 2;
    }
    if ["::", "=>", "->"].iter().any(|op| trimmed.contains(op)) {
        signals += 1;
    }
    if trimmed.contains(';') && trimmed.contains('(') {
        signals += 1;
    }
    signals >= 2
}

/// 按行保序去重。
pub fn dedupe_lines(input: &str) -> String {
    let norm = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for line in norm.split('\n') {
        if seen.insert(line) {
            unique.push(line);
        }
    }
    unique.join("\n")
}

/// 按行字典序排序。
pub fn sort_lines(input: &str) -> String {
    let norm = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = norm.split('\n').collect();
    lines.sort_unstable();
    lines.join("\n")
}

/// 剥离常见 Markdown 标记（标题/列表/粗斜体/链接/围栏）。
pub fn strip_markdown(input: &str) -> String {
    let norm = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for raw in norm.split('\n') {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            continue;
        }
        let mut line = trimmed.trim_start_matches(['#', '>']).trim();
        if let Some(rest) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "))
        {
            line = rest.trim();
        }
        let clean = line
            .replace("**", "")
            .replace("__", "")
            .replace("~~", "")
            .replace('`', "");
        if !clean.is_empty() {
            out.push(clean);
        }
    }
    out.join("\n")
}

/// 字数、字符数、行数与字节数统计摘要。
pub fn compute_word_count_summary(input: &str) -> String {
    let mut total_chars = 0usize;
    let mut non_space = 0usize;
    let mut words = 0usize;
    let mut in_word = false;
    for ch in input.chars() {
        if ch == '\r' {
            continue;
        }
        total_chars += 1;
        if !ch.is_whitespace() {
            non_space += 1;
        }
        let cp = ch as u32;
        let is_cjk = (0x4E00..=0x9FFF).contains(&cp)
            || (0x3400..=0x4DBF).contains(&cp)
            || (0x3040..=0x30FF).contains(&cp)
            || (0xAC00..=0xD7AF).contains(&cp);
        if is_cjk {
            words += 1;
            in_word = false;
        } else if ch.is_alphanumeric() || ch == '_' {
            if !in_word {
                words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    let lines = if input.is_empty() {
        0
    } else {
        input.replace("\r\n", "\n").split('\n').count()
    };
    format!(
        "Words: {words} | Chars: {total_chars} (NoSpace: {non_space}) | Lines: {lines} | Bytes: {}",
        input.len()
    )
}

/// 模板包裹与变量插值（支持 `{{text}}` / `{{input}}` / `{{prev}}` 及任意自定义上下文变量）。
pub fn interpolate_variables(template: &str, vars: &HashMap<String, String>) -> String {
    let mut out = template.to_string();
    for (k, v) in vars {
        let token = format!("{{{{{k}}}}}");
        if out.contains(&token) {
            out = out.replace(&token, v);
        }
    }
    out
}

/// 模板包裹（缺省为 Markdown 代码块）。
pub fn apply_wrap_template(
    input: &str,
    template_str: &str,
    extra_vars: &HashMap<String, String>,
) -> String {
    let tpl = if template_str.is_empty() {
        "```\n{{text}}\n```"
    } else {
        template_str
    };
    let mut vars = extra_vars.clone();
    vars.insert("text".to_string(), input.to_string());
    if tpl.contains("{{") {
        interpolate_variables(tpl, &vars)
    } else {
        format!("{tpl}{input}")
    }
}
