//! 动作流无状态纯文本/文件变换原语与变量插值引擎（1:1 对齐 `main:ActionPipelineTextTransforms.cpp`）。

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use base64::Engine as _;

use crate::constants::{MAX_FILE_HASH_BYTES, MAX_FILE_HASH_COUNT};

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

/// 判断文本是否包含中文汉字（供超级面板 `preset.zh_convert_replace` 上下文推荐判断）。
pub fn contains_han_characters(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        (0x4E00..=0x9FFF).contains(&cp)
            || (0x3400..=0x4DBF).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
            || (0x20000..=0x2A6DF).contains(&cp)
    })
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

fn strip_html_tags_and_entities(raw: &str) -> String {
    let mut work = raw.replace("\r\n", "\n").replace('\r', "\n");
    while let Some(open) = work.find("<!--") {
        if let Some(rel_close) = work[open + 4..].find("-->") {
            let end = open + 4 + rel_close + 3;
            work.replace_range(open..end, "");
        } else {
            work.truncate(open);
            break;
        }
    }
    let bytes = work.as_bytes();
    let mut out = String::with_capacity(work.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' && i + 1 < bytes.len() {
            let mut j = i + 1;
            let is_close = bytes[j] == b'/';
            if is_close {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                let ns = j;
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b':')
                {
                    j += 1;
                }
                let tag = work[ns..j].to_ascii_lowercase();
                if let Some(rel_gt) = work[j..].find('>') {
                    let gt = j + rel_gt;
                    if !is_close && (tag == "script" || tag == "style") {
                        let needle = format!("</{tag}");
                        let rest_low = work[gt + 1..].to_ascii_lowercase();
                        if let Some(rel_end) = rest_low.find(&needle) {
                            let after_needle = gt + 1 + rel_end + needle.len();
                            if let Some(rel_cgt) = work[after_needle..].find('>') {
                                i = after_needle + rel_cgt + 1;
                            } else {
                                i = bytes.len();
                            }
                            continue;
                        }
                    }
                    let is_block_close = is_close
                        && (matches!(tag.as_str(), "p" | "div" | "li")
                            || (tag.len() == 2
                                && tag.starts_with('h')
                                && matches!(tag.as_bytes()[1], b'1'..=b'6')));
                    if tag == "br" || is_block_close {
                        out.push('\n');
                    }
                    i = gt + 1;
                    continue;
                }
            }
        }
        let ch = work[i..].chars().next().expect("utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    for (ent, rep) in [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ] {
        if out.contains(ent) {
            out = out.replace(ent, rep);
        }
    }
    out
}

fn strip_inline_markdown(line: &str) -> String {
    let mut pass1 = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if ((bytes[i] == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'[') || bytes[i] == b'[')
            && let Some(rel_cb) = line[i..].find(']')
        {
            let ob = if bytes[i] == b'!' { i + 1 } else { i };
            let cb = i + rel_cb;
            if cb > ob && cb + 1 < bytes.len() && bytes[cb + 1] == b'('
                && let Some(rel_cp) = line[cb + 2..].find(')')
            {
                pass1.push_str(&line[ob + 1..cb]);
                i = cb + 2 + rel_cp + 1;
                continue;
            }
        }
        let ch = line[i..].chars().next().expect("utf8 boundary");
        pass1.push(ch);
        i += ch.len_utf8();
    }
    pass1
        .replace("***", "")
        .replace("___", "")
        .replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "")
}

/// 剥离 HTML 标签与常见 Markdown 标记（标题/引用/列表/围栏/链接/粗斜体，对齐 `main:stripMarkdown`）。
pub fn strip_markdown(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let stripped_html = strip_html_tags_and_entities(input);
    let mut cleaned = Vec::new();
    for raw in stripped_html.split('\n') {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            continue;
        }
        // 水平分割线 (--- / *** / ___)
        if trimmed.len() >= 3 {
            let non_ws: Vec<char> = trimmed.chars().filter(|c| !matches!(c, ' ' | '\t')).collect();
            if non_ws.len() >= 3
                && matches!(non_ws[0], '-' | '*' | '_')
                && non_ws.iter().all(|&c| c == non_ws[0])
            {
                continue;
            }
        }
        let mut cur = raw;
        loop {
            let t = cur.trim_start_matches([' ', '\t']);
            if let Some(rest) = t.strip_prefix('>') {
                cur = rest.strip_prefix(' ').unwrap_or(rest);
            } else {
                cur = t;
                break;
            }
        }
        let hash_cnt = cur.bytes().take_while(|&b| b == b'#').count();
        if hash_cnt > 0
            && hash_cnt <= 6
            && cur.as_bytes().get(hash_cnt).is_some_and(|&b| b == b' ' || b == b'\t')
        {
            cur = cur[hash_cnt + 1..].trim_end_matches([' ', '\t', '#']);
        } else if let Some(rest) = cur
            .strip_prefix("- ")
            .or_else(|| cur.strip_prefix("* "))
            .or_else(|| cur.strip_prefix("+ "))
        {
            cur = rest
                .strip_prefix("[ ] ")
                .or_else(|| rest.strip_prefix("[x] "))
                .or_else(|| rest.strip_prefix("[X] "))
                .unwrap_or(rest);
        } else {
            let digits = cur.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits > 0
                && matches!(cur.as_bytes().get(digits), Some(b'.' | b')'))
                && matches!(cur.as_bytes().get(digits + 1), Some(b' ' | b'\t'))
            {
                cur = &cur[digits + 2..];
            }
        }
        cleaned.push(strip_inline_markdown(cur));
    }

    let mut compact: Vec<String> = Vec::with_capacity(cleaned.len());
    let mut prev_empty = true;
    for l in cleaned {
        let is_empty = l.trim().is_empty();
        if !is_empty {
            compact.push(l);
        } else if !prev_empty {
            compact.push(String::new());
        }
        prev_empty = is_empty;
    }
    while compact.last().is_some_and(|s| s.is_empty()) {
        compact.pop();
    }
    compact.join("\n").trim().to_string()
}

/// 智能中英文标点与空格规范化（1:1 复刻 `main:ActionPipelineEngine::normalizePunctuation`）。
pub fn normalize_punctuation(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut cps: Vec<char> = input.chars().collect();
    let mut cjk_count = 0usize;
    let mut latin_count = 0usize;
    for ch in &mut cps {
        if matches!(*ch, '\u{3000}' | '\u{00A0}' | '\t') {
            *ch = ' ';
        }
        if is_cjk_char(*ch) {
            cjk_count += 1;
        } else if ch.is_ascii_alphabetic() {
            latin_count += 1;
        }
    }
    let cjk_dom = cjk_count > 0 && cjk_count * 2 >= latin_count;
    let mut mapped: Vec<char> = Vec::with_capacity(cps.len() + 16);

    let next_non_sp = |idx: usize, slice: &[char]| -> Option<char> {
        slice[idx + 1..].iter().copied().find(|&c| c != ' ')
    };
    let is_cjk_punct = |c: char| -> bool {
        matches!(
            c,
            '\u{FF0C}'
                | '\u{3002}'
                | '\u{FF01}'
                | '\u{FF1F}'
                | '\u{FF1B}'
                | '\u{FF1A}'
                | '\u{FF08}'
                | '\u{FF09}'
                | '\u{3001}'
                | '\u{3010}'
                | '\u{3011}'
        )
    };

    for i in 0..cps.len() {
        let mut ch = cps[i];
        if ch == '\r' {
            if cps.get(i + 1) == Some(&'\n') {
                continue;
            }
            ch = '\n';
        }
        if cjk_dom {
            let prev = i.checked_sub(1).map(|k| cps[k]).unwrap_or('\0');
            let next = cps.get(i + 1).copied().unwrap_or('\0');
            if ch == ',' && !(prev.is_ascii_digit() && next.is_ascii_digit()) {
                ch = '\u{FF0C}';
            } else if ch == '.'
                && !prev.is_ascii_digit()
                && !next.is_ascii_digit()
                && !(prev.is_ascii_alphabetic() && next.is_ascii_alphabetic())
                && prev != '.'
                && next != '.'
            {
                ch = '\u{3002}';
            } else if ch == '!' {
                ch = '\u{FF01}';
            } else if ch == '?' {
                ch = '\u{FF1F}';
            } else if ch == ';' {
                ch = '\u{FF1B}';
            } else if ch == ':'
                && !(prev.is_ascii_digit() && next.is_ascii_digit())
                && !(next == '/' && cps.get(i + 2) == Some(&'/'))
            {
                ch = '\u{FF1A}';
            } else if ch == '(' {
                ch = '\u{FF08}';
            } else if ch == ')' {
                ch = '\u{FF09}';
            }

            if is_cjk_punct(ch) {
                while mapped.last() == Some(&' ') {
                    mapped.pop();
                }
                mapped.push(ch);
                continue;
            }
            if ch == ' ' {
                let nns = next_non_sp(i, &cps);
                if mapped.is_empty()
                    || mapped.last() == Some(&' ')
                    || mapped.last() == Some(&'\n')
                    || mapped.last().is_some_and(|&c| is_cjk_punct(c))
                    || nns.is_none()
                    || nns == Some('\n')
                {
                    continue;
                }
            }
            mapped.push(ch);
        } else {
            let mut add_sp = false;
            let mut trim_before = false;
            match ch {
                '\u{FF0C}' | '\u{3001}' => {
                    ch = ',';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{3002}' => {
                    ch = '.';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{FF01}' => {
                    ch = '!';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{FF1F}' => {
                    ch = '?';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{FF1B}' => {
                    ch = ';';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{FF1A}' => {
                    ch = ':';
                    trim_before = true;
                    add_sp = true;
                }
                '\u{FF08}' => ch = '(',
                '\u{FF09}' => {
                    ch = ')';
                    trim_before = true;
                }
                '\u{3010}' => ch = '[',
                '\u{3011}' => {
                    ch = ']';
                    trim_before = true;
                }
                '\u{201C}' | '\u{201D}' => ch = '"',
                '\u{2018}' | '\u{2019}' => ch = '\'',
                _ => {}
            }
            if trim_before {
                while mapped.last() == Some(&' ') {
                    mapped.pop();
                }
            }
            if ch == ' ' {
                let nns = next_non_sp(i, &cps);
                if mapped.is_empty()
                    || mapped.last() == Some(&' ')
                    || mapped.last() == Some(&'\n')
                    || nns.is_none()
                    || nns == Some('\n')
                {
                    continue;
                }
            }
            mapped.push(ch);
            if add_sp {
                let nxt = cps.get(i + 1).copied().unwrap_or('\0');
                if !matches!(
                    nxt,
                    '\0' | ' '
                        | '\n'
                        | '\r'
                        | ')'
                        | ']'
                        | '"'
                        | '\''
                        | '\u{FF09}'
                        | '\u{3011}'
                ) {
                    mapped.push(' ');
                }
            }
        }
    }

    mapped.into_iter().collect::<String>().trim().to_string()
}

/// 智能时间戳与本地日期时间双向互转（1:1 复刻 `main:convertTimestampSmart`）：
/// - 纯数字（1~14 位，支持秒与毫秒）-> `YYYY-MM-DD HH:MM:SS[.mmm]`（本地时区）；
/// - `YYYY-MM-DD[ HH:MM[:SS[.mmm]]]` 或 `/`、`T` 分隔 -> Unix 秒（带毫秒则输出毫秒）。
pub fn convert_timestamp_smart(input: &str) -> Result<String, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("invalid_timestamp");
    }
    let bytes = s.as_bytes();
    let digit_start = usize::from(matches!(bytes[0], b'+' | b'-'));
    let digit_count = bytes.len().saturating_sub(digit_start);
    if (1..=14).contains(&digit_count)
        && bytes[digit_start..].iter().all(|b| b.is_ascii_digit())
    {
        let val: i64 = s.parse().map_err(|_| "invalid_timestamp")?;
        let is_ms = digit_count >= 12 || val.abs() >= 100_000_000_000;
        let mut sec = if is_ms { val / 1000 } else { val };
        let mut ms = if is_ms { val % 1000 } else { 0 };
        if ms < 0 {
            ms += 1000;
            sec -= 1;
        }
        if !(0..=32_503_680_000).contains(&sec) {
            return Err("invalid_timestamp");
        }
        let (y, mo, d, h, mi, se) = unix_secs_to_local_ymdhms(sec).ok_or("invalid_timestamp")?;
        if is_ms && ms != 0 {
            return Ok(format!(
                "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{se:02}.{ms:03}"
            ));
        }
        return Ok(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{se:02}"));
    }

    let mut pos = 0usize;
    let read_digits = |p: &mut usize, min_l: usize, max_l: usize| -> Option<i32> {
        let st = *p;
        while *p < bytes.len() && bytes[*p].is_ascii_digit() && (*p - st) < max_l {
            *p += 1;
        }
        if *p - st < min_l {
            return None;
        }
        s[st..*p].parse::<i32>().ok()
    };

    let year = read_digits(&mut pos, 4, 4).ok_or("invalid_timestamp")?;
    if !matches!(bytes.get(pos), Some(b'-' | b'/')) {
        return Err("invalid_timestamp");
    }
    pos += 1;
    let month = read_digits(&mut pos, 1, 2).ok_or("invalid_timestamp")?;
    if !matches!(bytes.get(pos), Some(b'-' | b'/')) {
        return Err("invalid_timestamp");
    }
    pos += 1;
    let day = read_digits(&mut pos, 1, 2).ok_or("invalid_timestamp")?;
    let (mut hour, mut minute, mut second, mut ms, mut has_ms) = (0, 0, 0, 0, false);

    if pos < bytes.len() {
        if !matches!(bytes[pos], b' ' | b'T' | b't') {
            return Err("invalid_timestamp");
        }
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'T' | b't') {
            pos += 1;
        }
        hour = read_digits(&mut pos, 1, 2).ok_or("invalid_timestamp")?;
        if bytes.get(pos) != Some(&b':') {
            return Err("invalid_timestamp");
        }
        pos += 1;
        minute = read_digits(&mut pos, 1, 2).ok_or("invalid_timestamp")?;
        if bytes.get(pos) == Some(&b':') {
            pos += 1;
            second = read_digits(&mut pos, 1, 2).ok_or("invalid_timestamp")?;
        }
        if bytes.get(pos) == Some(&b'.') {
            pos += 1;
            let ms_start = pos;
            while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                pos += 1;
            }
            if pos == ms_start {
                return Err("invalid_timestamp");
            }
            let take_len = (pos - ms_start).min(3);
            let mut ms_str = s[ms_start..ms_start + take_len].to_string();
            while ms_str.len() < 3 {
                ms_str.push('0');
            }
            ms = ms_str.parse::<i32>().map_err(|_| "invalid_timestamp")?;
            has_ms = true;
        }
        if pos != bytes.len() {
            return Err("invalid_timestamp");
        }
    }

    if !(1970..=3000).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
        || !(0..=999).contains(&ms)
    {
        return Err("invalid_timestamp");
    }

    let epoch = local_ymdhms_to_unix_secs(year, month, day, hour, minute, second)
        .ok_or("invalid_timestamp")?;
    if has_ms {
        Ok((epoch * 1000 + i64::from(ms)).to_string())
    } else {
        Ok(epoch.to_string())
    }
}

#[cfg(windows)]
fn unix_secs_to_local_ymdhms(unix_sec: i64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SystemTimeW {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(ft: *const FileTime, st: *mut SystemTimeW) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            tz: *const std::ffi::c_void,
            utc: *const SystemTimeW,
            local: *mut SystemTimeW,
        ) -> i32;
    }
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let ticks = EPOCH_DIFF_100NS.checked_add((unix_sec as u64).checked_mul(10_000_000)?)?;
    let ft = FileTime {
        low: (ticks & 0xFFFF_FFFF) as u32,
        high: (ticks >> 32) as u32,
    };
    let mut utc_st = SystemTimeW::default();
    let mut local_st = SystemTimeW::default();
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc_st) == 0 {
            return None;
        }
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) == 0 {
            return None;
        }
    }
    Some((
        i32::from(local_st.year),
        i32::from(local_st.month),
        i32::from(local_st.day),
        i32::from(local_st.hour),
        i32::from(local_st.minute),
        i32::from(local_st.second),
    ))
}

#[cfg(windows)]
fn local_ymdhms_to_unix_secs(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> Option<i64> {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SystemTimeW {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn TzSpecificLocalTimeToSystemTime(
            tz: *const std::ffi::c_void,
            local: *const SystemTimeW,
            utc: *mut SystemTimeW,
        ) -> i32;
        fn SystemTimeToFileTime(st: *const SystemTimeW, ft: *mut FileTime) -> i32;
    }
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let local_st = SystemTimeW {
        year: year as u16,
        month: month as u16,
        day: day as u16,
        hour: hour as u16,
        minute: minute as u16,
        second: second as u16,
        ..Default::default()
    };
    let mut utc_st = SystemTimeW::default();
    let mut ft = FileTime::default();
    unsafe {
        if TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local_st, &mut utc_st) == 0 {
            return None;
        }
        if SystemTimeToFileTime(&utc_st, &mut ft) == 0 {
            return None;
        }
    }
    let ticks = (u64::from(ft.high) << 32) | u64::from(ft.low);
    let since_epoch = ticks.checked_sub(EPOCH_DIFF_100NS)?;
    Some((since_epoch / 10_000_000) as i64)
}

#[cfg(not(windows))]
fn unix_secs_to_local_ymdhms(unix_sec: i64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let days = unix_sec.div_euclid(86_400);
    let rem = unix_sec.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    Some((
        year as i32,
        m as i32,
        d as i32,
        (rem / 3600) as i32,
        ((rem % 3600) / 60) as i32,
        (rem % 60) as i32,
    ))
}

#[cfg(not(windows))]
fn local_ymdhms_to_unix_secs(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> Option<i64> {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    Some(days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))
}

/// 解析多行文件路径输入（去首尾空白与成对双引号）。
pub fn parse_file_paths_input(input: &str) -> Vec<String> {
    input
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .filter_map(|raw| {
            let mut s = raw.trim();
            if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
                s = s[1..s.len() - 1].trim();
            }
            (!s.is_empty()).then(|| s.to_string())
        })
        .collect()
}

/// 批量计算文件 SHA-256 或 MD5（严格限制单文件 <= 256MB、最多 32 个文件，零外部 crate 依赖）。
pub fn run_file_hash_step(input: &str, use_md5: bool) -> Result<String, String> {
    let paths = parse_file_paths_input(input);
    if paths.is_empty() {
        return Err("no_file_paths".to_string());
    }
    let limit = paths.len().min(MAX_FILE_HASH_COUNT);
    let mut results = Vec::with_capacity(limit);
    for raw in paths.iter().take(limit) {
        let p = Path::new(raw);
        let hex = compute_file_hash_hex(p, use_md5)?;
        if limit == 1 {
            results.push(hex);
        } else {
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(raw.as_str());
            results.push(format!("{hex}  {name}"));
        }
    }
    Ok(results.join("\n"))
}

/// 流式分块计算单个文件的 SHA-256 或 MD5 小写十六进制摘要（上限 256 MiB）。
pub fn compute_file_hash_hex(path: &Path, use_md5: bool) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|_| "file_not_found_or_unreadable".to_string())?;
    if !meta.is_file() {
        return Err("file_not_found_or_unreadable".to_string());
    }
    if meta.len() > MAX_FILE_HASH_BYTES {
        return Err("file_too_large".to_string());
    }
    let mut file =
        std::fs::File::open(path).map_err(|_| "file_not_found_or_unreadable".to_string())?;
    let mut buf = [0u8; 65_536];
    if use_md5 {
        let mut hasher = Md5Hasher::new();
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|_| "file_not_found_or_unreadable".to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(bytes_to_lower_hex(&hasher.finalize()))
    } else {
        let mut hasher = Sha256Hasher::new();
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|_| "file_not_found_or_unreadable".to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(bytes_to_lower_hex(&hasher.finalize()))
    }
}

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// 纯 Rust 流式 SHA-256（FIPS 180-4，0 外部依赖）。
struct Sha256Hasher {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Sha256Hasher {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k_i, &w_i) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let blk = self.buf;
                self.compress(&blk);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            self.compress(&blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            self.update(&pad[..64 - self.buf_len]);
        }
        let pad_zeros = 56 - self.buf_len;
        if pad_zeros > 0 {
            self.buf[self.buf_len..56].fill(0);
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        let blk = self.buf;
        self.compress(&blk);
        let mut out = [0u8; 32];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }
}

/// 纯 Rust 流式 MD5（RFC 1321，0 外部依赖）。
struct Md5Hasher {
    state: [u32; 4],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Md5Hasher {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(Self::K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(Self::S[i]));
            a = tmp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let blk = self.buf;
                self.compress(&blk);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            self.compress(&blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 16] {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            self.update(&pad[..64 - self.buf_len]);
        }
        let pad_zeros = 56 - self.buf_len;
        if pad_zeros > 0 {
            self.buf[self.buf_len..56].fill(0);
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_le_bytes());
        let blk = self.buf;
        self.compress(&blk);
        let mut out = [0u8; 16];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

/// 基础 Win32 `LCMapStringEx` 离线简繁转换兜底（宿主 `t3k-app` 会用完整 OpenCC 词典覆盖此步骤）。
pub fn lcmap_chinese_convert_fallback(input: &str, to_traditional: bool) -> String {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LCMapStringEx(
                locale_name: *const u16,
                map_flags: u32,
                src_str: *const u16,
                cch_src: i32,
                dest_str: *mut u16,
                cch_dest: i32,
                version_info: *const std::ffi::c_void,
                reserved: *const std::ffi::c_void,
                sort_handle: isize,
            ) -> i32;
        }
        const LCMAP_SIMPLIFIED_CHINESE: u32 = 0x0200_0000;
        const LCMAP_TRADITIONAL_CHINESE: u32 = 0x0400_0000;
        if input.is_empty() {
            return String::new();
        }
        let wide: Vec<u16> = input.encode_utf16().collect();
        let flags = if to_traditional {
            LCMAP_TRADITIONAL_CHINESE
        } else {
            LCMAP_SIMPLIFIED_CHINESE
        };
        let locale: [u16; 6] = [b'z' as u16, b'h' as u16, b'-' as u16, b'C' as u16, b'N' as u16, 0];
        let needed = unsafe {
            LCMapStringEx(
                locale.as_ptr(),
                flags,
                wide.as_ptr(),
                wide.len() as i32,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if needed <= 0 {
            return input.to_string();
        }
        let mut out = vec![0u16; needed as usize];
        let written = unsafe {
            LCMapStringEx(
                locale.as_ptr(),
                flags,
                wide.as_ptr(),
                wide.len() as i32,
                out.as_mut_ptr(),
                needed,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if written > 0 {
            String::from_utf16_lossy(&out[..written as usize])
        } else {
            input.to_string()
        }
    }
    #[cfg(not(windows))]
    {
        let _ = to_traditional;
        input.to_string()
    }
}

fn is_cjk_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2A6DF).contains(&cp)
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
        if is_cjk_char(ch) {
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
