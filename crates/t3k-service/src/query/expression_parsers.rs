//! 搜索表达式底层分词、子句解析（大小/数值/日期/22 过滤器/7 宏/正则）、通配符与拼音首字母原语。

use std::sync::Arc;

use tools3000_content_rs::matcher::{LinearUtf16Regex, RegexCompileStatus};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::LocalFileTimeToFileTime;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};

use crate::index::exclude_store::wildcard_match_lower;
use crate::ipc::protocol::MAX_REGEX_CHARACTERS;
use crate::query::expression::{
    CATEGORY_MACROS, CategoryMacroSpec, ClauseScopeFilter, SearchClause, SearchDuplicateMode,
    SearchFilterType, SearchParseOptions, SizeOp,
};
use crate::win_utils::{ONE_DAY_FILETIME, filetime_to_u64, fold_path_char_lower};

#[derive(Debug, Clone)]
pub(crate) struct RawToken {
    pub text: String,
    pub quoted_literal: bool,
}

pub(crate) fn match_text_pattern(
    clause: &SearchClause,
    raw_target: &str,
    lower_target: &str,
    case_sensitive: bool,
) -> bool {
    if clause.has_wildcard {
        if case_sensitive {
            wildcard_match_case_sensitive(raw_target, &clause.raw_pattern)
        } else {
            wildcard_match_lower(lower_target, &clause.pattern)
        }
    } else if case_sensitive {
        raw_target.contains(&clause.raw_pattern)
    } else {
        lower_target.contains(&clause.pattern)
    }
}

pub(crate) fn wildcard_match_case_sensitive(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut match_ti = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            match_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub(crate) fn match_whole_word(name: &str, needle: &str, case_sensitive: bool) -> bool {
    if needle.is_empty() {
        return false;
    }
    let hay: Vec<char> = if case_sensitive {
        name.chars().collect()
    } else {
        name.to_lowercase().chars().collect()
    };
    let ndl: Vec<char> = if case_sensitive {
        needle.chars().collect()
    } else {
        needle.to_lowercase().chars().collect()
    };
    if ndl.len() > hay.len() {
        return false;
    }
    let is_word = |c: char| c.is_ascii_alphanumeric();
    for start in 0..=(hay.len() - ndl.len()) {
        let left_ok = start == 0 || !is_word(hay[start - 1]);
        let end = start + ndl.len();
        let right_ok = end == hay.len() || !is_word(hay[end]);
        if left_ok && right_ok && hay[start..end] == ndl[..] {
            return true;
        }
    }
    false
}

pub(crate) fn match_ends_with(
    raw_name: &str,
    lower_name: &str,
    clause: &SearchClause,
    case_sensitive: bool,
) -> bool {
    if clause.pattern.is_empty() {
        return false;
    }
    if case_sensitive {
        if raw_name.ends_with(&clause.raw_pattern) {
            return true;
        }
        if let Some(dot) = raw_name.rfind('.')
            && dot > 0
            && raw_name[..dot].ends_with(&clause.raw_pattern)
        {
            return true;
        }
        false
    } else {
        if lower_name.ends_with(&clause.pattern) {
            return true;
        }
        if let Some(dot) = lower_name.rfind('.')
            && dot > 0
            && lower_name[..dot].ends_with(&clause.pattern)
        {
            return true;
        }
        false
    }
}

pub(crate) fn is_directory_empty_on_disk(dir_path: &str) -> bool {
    std::fs::read_dir(dir_path)
        .map(|mut rd| rd.next().is_none())
        .unwrap_or(false)
}

pub fn compute_path_depth(full_path: &str) -> u64 {
    let bytes = full_path.as_bytes();
    let mut depth = 0u64;
    for (i, &b) in bytes.iter().enumerate() {
        if (b == b'\\' || b == b'/') && i + 1 < bytes.len() {
            depth += 1;
        }
    }
    depth
}

pub(crate) fn normalize_query_text(raw: &str) -> String {
    raw.trim().to_lowercase()
}

pub(crate) fn normalize_path_slashes_lower(raw: &str) -> String {
    raw.chars().map(fold_path_char_lower).collect()
}

/// 将全角操作符冒号 `：`（U+FF1A）归一化为 ASCII `:`。
pub fn normalize_fullwidth_colon(token: &str) -> String {
    if !token.contains('\u{FF1A}') {
        return token.to_string();
    }
    token.replace('\u{FF1A}', ":")
}

pub(crate) fn strip_duplicate_directive(token: &str) -> Option<(SearchDuplicateMode, &str)> {
    const SIZE_ALIASES: &[&str] = &["sizedupe:", "size-dupe:", "同大小:"];
    for alias in SIZE_ALIASES {
        if let Some(rest) = strip_prefix_ignore_ascii_case(token, alias) {
            return Some((SearchDuplicateMode::FileSize, rest));
        }
    }
    const NAME_ALIASES: &[&str] = &["dupe:", "namedupe:", "name-dupe:", "重复:"];
    for alias in NAME_ALIASES {
        if let Some(rest) = strip_prefix_ignore_ascii_case(token, alias) {
            return Some((SearchDuplicateMode::FileName, rest));
        }
    }
    None
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    let head = &s[..prefix.len()];
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

pub(crate) fn match_category_macro_with_suffix(
    token: &str,
) -> Option<(&'static CategoryMacroSpec, &str)> {
    for spec in CATEGORY_MACROS {
        for alias in spec.aliases {
            if let Some(rest) = strip_prefix_ignore_ascii_case(token, alias) {
                return Some((spec, rest));
            }
        }
    }
    None
}

fn match_category_macro(token: &str) -> Option<&'static CategoryMacroSpec> {
    match_category_macro_with_suffix(token).map(|(spec, _)| spec)
}

fn is_comparison_filter_prefix(prefix_lower: &str) -> bool {
    let clean = prefix_lower.trim_start_matches('!');
    matches!(
        clean,
        "size:"
            | "大小:"
            | "dm:"
            | "datemodified:"
            | "修改时间:"
            | "修改日期:"
            | "dc:"
            | "datecreated:"
            | "创建时间:"
            | "创建日期:"
            | "len:"
            | "length:"
            | "文件名长度:"
            | "depth:"
            | "parents:"
            | "路径深度:"
    )
}

fn split_group_top_level_or(inner: &str) -> Vec<String> {
    let mut branches = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut angle_depth = 0usize;
    for ch in inner.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
            continue;
        }
        if !in_quotes {
            if ch == '<' {
                angle_depth += 1;
            } else if ch == '>' && angle_depth > 0 {
                angle_depth -= 1;
            } else if ch == '|' && angle_depth == 0 {
                let trimmed = cur.trim();
                if !trimmed.is_empty() {
                    branches.push(trimmed.to_string());
                }
                cur.clear();
                continue;
            }
        }
        cur.push(ch);
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        branches.push(trimmed.to_string());
    }
    branches
}

fn split_group_and_terms(branch: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut angle_depth = 0usize;
    for ch in branch.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
            continue;
        }
        if !in_quotes {
            if ch == '<' {
                angle_depth += 1;
            } else if ch == '>' && angle_depth > 0 {
                angle_depth -= 1;
            } else if ch.is_whitespace() && angle_depth == 0 {
                if !cur.is_empty() {
                    terms.push(std::mem::take(&mut cur));
                }
                continue;
            }
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        terms.push(cur);
    }
    terms
}

fn apply_negated_prefix_to_term(term: &str) -> String {
    if let Some(stripped) = term.strip_prefix('!') {
        stripped.to_string()
    } else {
        format!("!{term}")
    }
}

/// 展开 Everything 风格 `<...>` 括号分组、前缀分配（如 `ext:<jpg|png>` / `path:<a b>`）
/// 与否定分组德摩根律（`!<a|b>` -> `!a !b`，`!<a b>` -> `!a | !b`），
/// 同时严格保护 `size:<10mb` / `dm:<2026` 等比较运算符不被误展开。
pub(crate) fn expand_angle_groups(input: &str) -> String {
    expand_angle_groups_depth(input, 0)
}

fn expand_angle_groups_depth(input: &str, depth: usize) -> String {
    if depth >= 4 || !input.contains('<') {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 16);
    let mut i = 0usize;
    let mut in_quotes = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            in_quotes = !in_quotes;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_quotes && ch == '<' && let Some(close) = find_matching_angle(&chars, i) {
            // 提取紧邻 '<' 之前同一词元内的前缀（如 "!"、"ext:"、"path:"、"!ext:"）
            let mut prefix_len_chars = 0usize;
            for prev_ch in out.chars().rev() {
                if prev_ch.is_whitespace() || prev_ch == '|' {
                    break;
                }
                prefix_len_chars += 1;
            }
            let prefix_byte_start = out
                .char_indices()
                .rev()
                .nth(prefix_len_chars.saturating_sub(1))
                .map(|(idx, _)| idx)
                .unwrap_or(out.len());
            let raw_prefix = if prefix_len_chars > 0 {
                out[prefix_byte_start..].to_string()
            } else {
                String::new()
            };
            let norm_prefix = normalize_fullwidth_colon(&raw_prefix);
            let norm_prefix_lower = norm_prefix.to_ascii_lowercase();

            if is_comparison_filter_prefix(&norm_prefix_lower) {
                out.push(ch);
                i += 1;
                continue;
            }

            let inner_raw: String = chars[i + 1..close].iter().collect();
            let inner = expand_angle_groups_depth(&inner_raw, depth + 1);

            if !raw_prefix.is_empty() {
                out.truncate(prefix_byte_start);
            }
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }

            if norm_prefix == "!" {
                // 德摩根律：!<a|b> -> !a !b；!<a b> -> !a | !b
                let or_branches = split_group_top_level_or(&inner);
                if or_branches.len() > 1 {
                    let parts: Vec<String> = or_branches
                        .into_iter()
                        .map(|b| {
                            let terms = split_group_and_terms(&b);
                            if terms.len() == 1 {
                                apply_negated_prefix_to_term(&terms[0])
                            } else {
                                terms
                                    .into_iter()
                                    .map(|t| apply_negated_prefix_to_term(&t))
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            }
                        })
                        .collect();
                    out.push_str(&parts.join(" "));
                } else {
                    let terms = split_group_and_terms(&inner);
                    let parts: Vec<String> = terms
                        .into_iter()
                        .map(|t| apply_negated_prefix_to_term(&t))
                        .collect();
                    out.push_str(&parts.join(" | "));
                }
            } else if !norm_prefix.is_empty() && norm_prefix.ends_with(':') {
                // 前缀分配：ext:<jpg|png> -> ext:jpg | ext:png；!ext:<tmp|log> -> !ext:tmp !ext:log
                let negated_prefix = norm_prefix.starts_with('!');
                let or_branches = split_group_top_level_or(&inner);
                let distributed: Vec<String> = or_branches
                    .into_iter()
                    .map(|branch| {
                        let terms = split_group_and_terms(&branch);
                        terms
                            .into_iter()
                            .map(|t| format!("{norm_prefix}{t}"))
                            .collect::<Vec<_>>()
                            .join(if negated_prefix { " | " } else { " " })
                    })
                    .collect();
                let joiner = if negated_prefix { " " } else { " | " };
                out.push_str(&distributed.join(joiner));
            } else {
                if !raw_prefix.is_empty() {
                    out.push_str(&raw_prefix);
                }
                out.push_str(&inner);
            }
            out.push(' ');
            i = close + 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn find_matching_angle(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quotes = false;
    for (idx, &ch) in chars.iter().enumerate().skip(open + 1) {
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if in_quotes {
            continue;
        }
        if ch == '<' {
            depth += 1;
        } else if ch == '>' {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

pub(crate) fn tokenize_raw_query(input: &str) -> Vec<RawToken> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '|' {
            out.push(RawToken {
                text: "|".to_string(),
                quoted_literal: false,
            });
            i += 1;
            continue;
        }
        if chars[i] == '"' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            if i < chars.len() {
                i += 1;
            }
            if !text.is_empty() {
                out.push(RawToken {
                    text,
                    quoted_literal: true,
                });
            }
            continue;
        }
        let mut buf = String::new();
        let mut in_quotes = false;
        while i < chars.len() {
            let c = chars[i];
            if c == '"' {
                in_quotes = !in_quotes;
                buf.push(c);
                i += 1;
                continue;
            }
            if !in_quotes && (c.is_whitespace() || c == '|') {
                break;
            }
            buf.push(c);
            i += 1;
        }
        if !buf.is_empty() {
            out.push(RawToken {
                text: buf,
                quoted_literal: false,
            });
        }
    }
    out
}

fn strip_outer_quotes(s: &str) -> &str {
    let trimmed = s.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

pub(crate) fn split_content_terms(raw: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            let phrase: String = chars[start..i].iter().collect();
            if !phrase.is_empty() {
                terms.push(phrase);
            }
            if i < chars.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if !word.is_empty() {
                terms.push(word);
            }
        }
    }
    terms
}

pub(crate) fn parse_single_token(raw_tok: &RawToken, options: SearchParseOptions) -> SearchClause {
    let mut clause = SearchClause::default();
    if raw_tok.text.is_empty() {
        return clause;
    }

    if raw_tok.quoted_literal {
        let norm_sep = raw_tok.text.replace('/', "\\");
        if is_drive_path_prefix(&norm_sep) || norm_sep.starts_with(r"\\") {
            clause.filter_type = SearchFilterType::Path;
            clause.match_full_path = true;
        }
        finalize_literal(&mut clause, &norm_sep, false);
        return clause;
    }

    let mut token = normalize_fullwidth_colon(&raw_tok.text);
    if token.starts_with('!') && token.len() > 1 {
        clause.is_negated = true;
        token.remove(0);
        if token.len() >= 2 && token.starts_with('"') && token.ends_with('"') {
            let inner = strip_outer_quotes(&token).replace('/', "\\");
            finalize_literal(&mut clause, &inner, false);
            return clause;
        }
    }

    let bytes = token.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.len() == 2 {
            clause.filter_type = SearchFilterType::Drive;
            clause.drive_letter = Some((bytes[0] as char).to_ascii_uppercase());
            return clause;
        } else if matches!(bytes[2], b'\\' | b'/') {
            clause.filter_type = SearchFilterType::Path;
            clause.match_full_path = true;
            let cleaned = strip_outer_quotes(&token).replace('/', "\\");
            finalize_literal(&mut clause, &cleaned, false);
            return clause;
        }
    }

    if token.starts_with(r"\\") || token.starts_with("//") {
        clause.filter_type = SearchFilterType::Path;
        clause.match_full_path = true;
        let cleaned = strip_outer_quotes(&token).replace('/', "\\");
        finalize_literal(&mut clause, &cleaned, false);
        return clause;
    }

    // 对照 `main:src/service/SearchExpression.cpp:786-825`：
    // 最多 16 轮多修饰符循环剥离，支持 `case:path:` / `file:ww:` / `path:regex:` 等任意组合堆叠。
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ModPath {
        Default,
        ForcePath,
        ForceNoPath,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ModGran {
        Default,
        Exact,
        WholeWord,
        StartsWith,
        EndsWith,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ModScope {
        Default,
        FileOnly,
        FolderOnly,
        Parent,
        Child,
    }

    let mut mod_path = ModPath::Default;
    let mut mod_gran = ModGran::Default;
    let mut mod_scope = ModScope::Default;
    let mut mod_case: Option<bool> = None;
    let mut mod_no_wildcards = false;
    let mut mod_no_regex = false;
    let mut mod_stripped_any = false;

    for _ in 0..16 {
        if token.is_empty() {
            break;
        }
        let tb = token.as_bytes();
        if token.starts_with('"')
            || is_drive_path_prefix(&token)
            || token.starts_with(r"\\")
            || token.starts_with("//")
            || (tb.len() == 2 && tb[0].is_ascii_alphabetic() && tb[1] == b':')
        {
            break;
        }

        let mut consumed: Option<&str> = None;
        if let Some(r) = strip_prefix_ignore_ascii_case(&token, "path:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "路径:"))
        {
            mod_path = ModPath::ForcePath;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "nopath:") {
            mod_path = ModPath::ForceNoPath;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "case:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "cs:"))
        {
            mod_case = Some(true);
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "nocase:") {
            mod_case = Some(false);
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "wildcards:") {
            mod_no_wildcards = false;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "nowildcards:") {
            mod_no_wildcards = true;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "exact:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "wfn:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "wholefilename:"))
        {
            mod_gran = ModGran::Exact;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "nowfn:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "nowholefilename:"))
        {
            mod_gran = ModGran::Default;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "ww:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "wholeword:"))
        {
            mod_gran = ModGran::WholeWord;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "noww:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "nowholeword:"))
        {
            mod_gran = ModGran::Default;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "startwith:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "startswith:"))
        {
            mod_gran = ModGran::StartsWith;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "endwith:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "endswith:"))
        {
            mod_gran = ModGran::EndsWith;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "infolder:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "nosubfolders:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "parent:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "p:"))
        {
            mod_scope = ModScope::Parent;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "child:") {
            mod_scope = ModScope::Child;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "file:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "files:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "文件:"))
        {
            mod_scope = ModScope::FileOnly;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "folder:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "folders:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "dir:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "文件夹:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "目录:"))
        {
            mod_scope = ModScope::FolderOnly;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "noregex:") {
            mod_no_regex = true;
            consumed = Some(r);
        } else if let Some(r) = strip_prefix_ignore_ascii_case(&token, "diacritics:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "nodiacritics:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "ascii:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "noascii:"))
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "utf8:"))
        {
            consumed = Some(r);
        }

        if let Some(rest) = consumed {
            token = normalize_fullwidth_colon(rest);
            mod_stripped_any = true;
        } else {
            break;
        }
    }

    // 透传已剥离修饰符到子句元数据（无论后续走过滤器分支还是普通文本分支均保留叠加语义）
    clause.case_override = mod_case;
    clause.scope_filter = match mod_scope {
        ModScope::FileOnly => ClauseScopeFilter::FilesOnly,
        ModScope::FolderOnly => ClauseScopeFilter::FoldersOnly,
        _ => ClauseScopeFilter::Any,
    };
    if mod_path == ModPath::ForcePath {
        clause.match_full_path = true;
    } else if mod_path == ModPath::ForceNoPath {
        clause.no_path_override = true;
    }

    if let Some(spec) = match_category_macro(&token) {
        clause.filter_type = SearchFilterType::Extension;
        clause.ext_list = spec.extensions.iter().map(|s| (*s).to_string()).collect();
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "ext:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "后缀:"))
    {
        clause.filter_type = SearchFilterType::Extension;
        for part in strip_outer_quotes(rest).split([';', ',', '|']) {
            let ext = part.trim().trim_start_matches('.').to_lowercase();
            if !ext.is_empty() {
                clause.ext_list.push(ext);
            }
        }
        return clause;
    }

    if !mod_no_regex
        && let Some(rest) = strip_prefix_ignore_ascii_case(&token, "regex:")
            .or_else(|| strip_prefix_ignore_ascii_case(&token, "r:"))
    {
        let pat = strip_outer_quotes(rest).to_string();
        clause.filter_type = SearchFilterType::Regex;
        clause.raw_pattern = pat.clone();
        clause.pattern = pat.to_lowercase();
        if pat.chars().count() > MAX_REGEX_CHARACTERS || pat.is_empty() {
            clause.regex_invalid = true;
            return clause;
        }
        let pat_u16: Vec<u16> = pat.encode_utf16().collect();
        let regex_case = mod_case.unwrap_or(options.case_sensitive);
        match LinearUtf16Regex::compile(&pat_u16, regex_case) {
            Ok(compiled) => {
                clause.linear_regex = Some(Arc::new(compiled));
                clause.regex_invalid = false;
            }
            Err(RegexCompileStatus::InvalidSyntax | RegexCompileStatus::UnsupportedFeature) => {
                clause.regex_invalid = true;
            }
            Err(RegexCompileStatus::Compiled) => {}
        }
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "content:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "文档内容:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "内容:"))
        .or_else(|| {
            if token.len() > 2
                && strip_prefix_ignore_ascii_case(&token, "c:").is_some()
                && !matches!(token.as_bytes()[2], b'\\' | b'/')
            {
                Some(&token[2..])
            } else {
                None
            }
        })
    {
        let trimmed = rest.trim();
        clause.filter_type = SearchFilterType::Content;
        finalize_literal(&mut clause, trimmed, mod_no_wildcards);
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "pinyin:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "py:"))
    {
        clause.filter_type = SearchFilterType::PinyinOnly;
        finalize_literal(&mut clause, strip_outer_quotes(rest), true);
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "nopy:") {
        clause.filter_type = SearchFilterType::NoPinyin;
        finalize_literal(&mut clause, strip_outer_quotes(rest), mod_no_wildcards);
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "size:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "大小:"))
    {
        parse_size_clause(strip_outer_quotes(rest), &mut clause);
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "dm:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "datemodified:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "date:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "modified:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "日期:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "修改日期:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "修改时间:"))
    {
        parse_date_clause(
            strip_outer_quotes(rest),
            &mut clause,
            SearchFilterType::DateModified,
        );
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "dc:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "datecreated:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "创建日期:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "创建时间:"))
    {
        parse_date_clause(
            strip_outer_quotes(rest),
            &mut clause,
            SearchFilterType::DateCreated,
        );
        return clause;
    }

    if strip_prefix_ignore_ascii_case(&token, "empty:").is_some() {
        clause.filter_type = SearchFilterType::Empty;
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "len:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "length:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "文件名长度:"))
    {
        parse_numeric_clause(
            strip_outer_quotes(rest),
            &mut clause,
            SearchFilterType::NameLength,
        );
        return clause;
    }

    if let Some(rest) = strip_prefix_ignore_ascii_case(&token, "depth:")
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "parents:"))
        .or_else(|| strip_prefix_ignore_ascii_case(&token, "路径深度:"))
    {
        parse_numeric_clause(
            strip_outer_quotes(rest),
            &mut clause,
            SearchFilterType::PathDepth,
        );
        return clause;
    }

    if mod_stripped_any {
        let mut cleaned = strip_outer_quotes(&token).replace('/', "\\");
        if mod_scope == ModScope::Parent {
            clause.filter_type = SearchFilterType::Parent;
            clause.match_full_path = true;
            while cleaned.ends_with('\\') {
                cleaned.pop();
            }
            if cleaned.len() == 2
                && cleaned.as_bytes()[0].is_ascii_alphabetic()
                && cleaned.as_bytes()[1] == b':'
            {
                clause.parent_drive_root_only = true;
            }
            finalize_literal(&mut clause, &cleaned, true);
            return clause;
        }
        if mod_scope == ModScope::Child {
            if clause.is_negated && cleaned.is_empty() {
                clause.is_negated = false;
                clause.filter_type = SearchFilterType::Empty;
            } else {
                clause.filter_type = SearchFilterType::FolderOnly;
                clause.scope_filter = ClauseScopeFilter::FoldersOnly;
            }
            return clause;
        }

        // 剥离修饰符后若紧跟纯盘符 `D:` 或带分隔符绝对路径 `C:\Work`，透传 Drive / Path 同时保留 scope/case 叠加
        let cb = cleaned.as_bytes();
        if mod_path != ModPath::ForceNoPath
            && mod_gran == ModGran::Default
            && cb.len() == 2
            && cb[0].is_ascii_alphabetic()
            && cb[1] == b':'
        {
            clause.filter_type = SearchFilterType::Drive;
            clause.drive_letter = Some((cb[0] as char).to_ascii_uppercase());
            return clause;
        }
        if mod_path != ModPath::ForceNoPath
            && mod_gran == ModGran::Default
            && (is_drive_path_prefix(&cleaned) || cleaned.starts_with(r"\\"))
        {
            clause.filter_type = SearchFilterType::Path;
            clause.match_full_path = true;
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }

        if mod_path == ModPath::ForcePath {
            clause.filter_type = SearchFilterType::Path;
            clause.match_full_path = true;
            if mod_gran == ModGran::StartsWith && !cleaned.is_empty() && !cleaned.ends_with('*') {
                cleaned.push('*');
            } else if mod_gran == ModGran::EndsWith
                && !cleaned.is_empty()
                && !cleaned.starts_with('*')
            {
                cleaned.insert(0, '*');
            }
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }

        match mod_gran {
            ModGran::Exact => {
                clause.filter_type = SearchFilterType::Exact;
                finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
                return clause;
            }
            ModGran::WholeWord => {
                clause.filter_type = SearchFilterType::WholeWord;
                finalize_literal(&mut clause, &cleaned, true);
                return clause;
            }
            ModGran::StartsWith => {
                clause.filter_type = SearchFilterType::StartsWith;
                finalize_literal(&mut clause, &cleaned, true);
                return clause;
            }
            ModGran::EndsWith => {
                clause.filter_type = SearchFilterType::EndsWith;
                finalize_literal(&mut clause, &cleaned, true);
                return clause;
            }
            ModGran::Default => {}
        }

        if mod_scope == ModScope::FileOnly {
            clause.filter_type = SearchFilterType::FileOnly;
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }
        if mod_scope == ModScope::FolderOnly {
            clause.filter_type = SearchFilterType::FolderOnly;
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }
        if mod_path == ModPath::ForceNoPath {
            clause.no_path_override = true;
            clause.match_full_path = false;
            clause.filter_type = if mod_case == Some(true) {
                SearchFilterType::CaseSensitive
            } else {
                SearchFilterType::None
            };
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }
        if mod_case == Some(true) {
            clause.filter_type = SearchFilterType::CaseSensitive;
            finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
            return clause;
        }

        if cleaned.contains('\\') {
            clause.match_full_path = true;
        }
        finalize_literal(&mut clause, &cleaned, mod_no_wildcards);
        return clause;
    }

    let cleaned = strip_outer_quotes(&token).replace('/', "\\");
    if cleaned.contains('\\') {
        clause.match_full_path = true;
    }
    finalize_literal(&mut clause, &cleaned, false);
    clause
}

fn finalize_literal(clause: &mut SearchClause, text: &str, no_wildcard: bool) {
    clause.raw_pattern = text.to_string();
    clause.pattern = text.to_lowercase();
    clause.has_wildcard = !no_wildcard && (clause.pattern.contains('*') || clause.pattern.contains('?'));
}

fn is_drive_path_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

fn parse_size_value(expr: &str) -> u64 {
    let clean = expr.trim().to_lowercase();
    match clean.as_str() {
        "empty" | "0" => return 0,
        "tiny" => return 10 * 1024,
        "small" => return 100 * 1024,
        "medium" => return 1024 * 1024,
        "large" => return 16 * 1024 * 1024,
        "huge" | "gigantic" => return 128 * 1024 * 1024,
        _ => {}
    }
    let split_idx = clean
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(clean.len());
    let num: f64 = clean[..split_idx].parse().unwrap_or(0.0);
    let unit = clean[split_idx..].trim();
    let mult: u64 = match unit {
        "kb" | "k" => 1024,
        "mb" | "m" => 1024 * 1024,
        "gb" | "g" => 1024 * 1024 * 1024,
        "tb" | "t" => 1024 * 1024 * 1024 * 1024,
        _ => 1,
    };
    (num * (mult as f64)).max(0.0) as u64
}

fn parse_size_clause(raw: &str, clause: &mut SearchClause) {
    clause.filter_type = SearchFilterType::Size;
    let s = raw.trim();
    if let Some((l, r)) = s.split_once("..").or_else(|| {
        if s.len() > 2 && !s.starts_with('-') {
            s.split_once('-')
        } else {
            None
        }
    }) {
        clause.size_op = SizeOp::Range;
        let a = parse_size_value(l);
        let b = parse_size_value(r);
        clause.size_bytes = a.min(b);
        clause.size_max_bytes = a.max(b);
        return;
    }

    if let Some(rest) = s.strip_prefix(">=") {
        clause.size_op = SizeOp::GreaterEqual;
        clause.size_bytes = parse_size_value(rest);
    } else if let Some(rest) = s.strip_prefix("<=") {
        clause.size_op = SizeOp::LessEqual;
        clause.size_bytes = parse_size_value(rest);
    } else if let Some(rest) = s.strip_prefix('>') {
        clause.size_op = SizeOp::Greater;
        clause.size_bytes = parse_size_value(rest);
    } else if let Some(rest) = s.strip_prefix('<') {
        clause.size_op = SizeOp::Less;
        clause.size_bytes = parse_size_value(rest);
    } else if let Some(rest) = s.strip_prefix('=') {
        clause.size_op = SizeOp::Equal;
        clause.size_bytes = parse_size_value(rest);
    } else {
        match s.to_lowercase().as_str() {
            "empty" => {
                clause.size_op = SizeOp::Equal;
                clause.size_bytes = 0;
            }
            "tiny" => {
                clause.size_op = SizeOp::Range;
                clause.size_bytes = 1;
                clause.size_max_bytes = 10 * 1024;
            }
            "small" => {
                clause.size_op = SizeOp::Range;
                clause.size_bytes = 10 * 1024;
                clause.size_max_bytes = 100 * 1024;
            }
            "medium" => {
                clause.size_op = SizeOp::Range;
                clause.size_bytes = 100 * 1024;
                clause.size_max_bytes = 16 * 1024 * 1024;
            }
            "large" => {
                clause.size_op = SizeOp::Range;
                clause.size_bytes = 16 * 1024 * 1024;
                clause.size_max_bytes = 128 * 1024 * 1024;
            }
            "huge" | "gigantic" => {
                clause.size_op = SizeOp::GreaterEqual;
                clause.size_bytes = 128 * 1024 * 1024;
            }
            _ => {
                clause.size_op = SizeOp::Equal;
                clause.size_bytes = parse_size_value(s);
            }
        }
    }
}

fn parse_numeric_clause(raw: &str, clause: &mut SearchClause, target: SearchFilterType) {
    clause.filter_type = target;
    let s = raw.trim();
    if let Some((l, r)) = s.split_once("..").or_else(|| {
        if s.len() > 1 && !s.starts_with('-') {
            s.split_once('-')
        } else {
            None
        }
    }) {
        let a: u64 = l.trim().parse().unwrap_or(0);
        let b: u64 = r.trim().parse().unwrap_or(0);
        clause.size_op = SizeOp::Range;
        clause.size_bytes = a.min(b);
        clause.size_max_bytes = a.max(b);
        return;
    }
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (SizeOp::GreaterEqual, r)
    } else if let Some(r) = s.strip_prefix("<=") {
        (SizeOp::LessEqual, r)
    } else if let Some(r) = s.strip_prefix('>') {
        (SizeOp::Greater, r)
    } else if let Some(r) = s.strip_prefix('<') {
        (SizeOp::Less, r)
    } else if let Some(r) = s.strip_prefix('=') {
        (SizeOp::Equal, r)
    } else {
        (SizeOp::Equal, s)
    };
    clause.size_op = op;
    clause.size_bytes = rest.trim().parse().unwrap_or(0);
}

pub(crate) const fn eval_numeric_comparison(actual: u64, op: SizeOp, lo: u64, hi: u64) -> bool {
    match op {
        SizeOp::Equal => actual == lo,
        SizeOp::Greater => actual > lo,
        SizeOp::GreaterEqual => actual >= lo,
        SizeOp::Less => actual < lo,
        SizeOp::LessEqual => actual <= lo,
        SizeOp::Range => actual >= lo && actual <= hi,
    }
}

fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}

fn local_system_time_to_filetime(local_st: &SYSTEMTIME) -> u64 {
    let mut utc_st = SYSTEMTIME::default();
    let mut ft = FILETIME::default();
    // SAFETY: local_st / utc_st / ft 均为有效栈变量。
    unsafe {
        if TzSpecificLocalTimeToSystemTime(None, local_st, &mut utc_st).is_ok()
            && SystemTimeToFileTime(&utc_st, &mut ft).is_ok()
        {
            return filetime_to_u64(ft);
        }
        let mut local_ft = FILETIME::default();
        if SystemTimeToFileTime(local_st, &mut local_ft).is_ok()
            && LocalFileTimeToFileTime(&local_ft, &mut ft).is_ok()
        {
            return filetime_to_u64(ft);
        }
    }
    0
}

fn parse_explicit_date_span(text: &str) -> Option<(u64, u64)> {
    let parts: Vec<u16> = text
        .split(['-', '/', '.'])
        .map(|s| s.parse::<u16>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let year = parts[0];
    if !(1970..=2100).contains(&year) {
        return None;
    }
    let (m1, d1, m2, d2) = match parts.len() {
        1 => (1, 1, 12, 31),
        2 => {
            let m = parts[1];
            if !(1..=12).contains(&m) {
                return None;
            }
            (m, 1, m, days_in_month(year, m))
        }
        3 => {
            let (m, d) = (parts[1], parts[2]);
            if !(1..=12).contains(&m) || d < 1 || d > days_in_month(year, m) {
                return None;
            }
            (m, d, m, d)
        }
        _ => return None,
    };
    let start_st = SYSTEMTIME {
        wYear: year,
        wMonth: m1,
        wDay: d1,
        ..Default::default()
    };
    let end_st = SYSTEMTIME {
        wYear: year,
        wMonth: m2,
        wDay: d2,
        wHour: 23,
        wMinute: 59,
        wSecond: 59,
        wMilliseconds: 999,
        ..Default::default()
    };
    let s = local_system_time_to_filetime(&start_st);
    let e = local_system_time_to_filetime(&end_st);
    if s > 0 && e >= s { Some((s, e)) } else { None }
}

fn parse_date_clause(raw: &str, clause: &mut SearchClause, target: SearchFilterType) {
    clause.filter_type = target;
    let lower = raw.trim().to_lowercase();
    if lower.is_empty() {
        return;
    }

    let now_local = unsafe { GetLocalTime() };
    let today_start_st = SYSTEMTIME {
        wYear: now_local.wYear,
        wMonth: now_local.wMonth,
        wDay: now_local.wDay,
        ..Default::default()
    };
    let today_start = local_system_time_to_filetime(&today_start_st);
    let now_ft = local_system_time_to_filetime(&now_local);

    match lower.as_str() {
        "today" | "今天" => {
            clause.date_min_filetime = today_start;
            clause.date_max_filetime = today_start + ONE_DAY_FILETIME - 1;
            clause.has_valid_date_range = true;
            return;
        }
        "yesterday" | "昨天" => {
            clause.date_min_filetime = today_start.saturating_sub(ONE_DAY_FILETIME).max(1);
            clause.date_max_filetime = today_start.saturating_sub(1);
            clause.has_valid_date_range = true;
            return;
        }
        "thisweek" | "week" | "本周" => {
            let days_since_mon = if now_local.wDayOfWeek == 0 {
                6u64
            } else {
                (now_local.wDayOfWeek - 1) as u64
            };
            let week_start = today_start
                .saturating_sub(days_since_mon * ONE_DAY_FILETIME)
                .max(1);
            clause.date_min_filetime = week_start;
            clause.date_max_filetime = week_start + 7 * ONE_DAY_FILETIME - 1;
            clause.has_valid_date_range = true;
            return;
        }
        "lastweek" | "上周" => {
            let days_since_mon = if now_local.wDayOfWeek == 0 {
                6u64
            } else {
                (now_local.wDayOfWeek - 1) as u64
            };
            let this_week = today_start
                .saturating_sub(days_since_mon * ONE_DAY_FILETIME)
                .max(1);
            clause.date_min_filetime = this_week.saturating_sub(7 * ONE_DAY_FILETIME).max(1);
            clause.date_max_filetime = this_week.saturating_sub(1);
            clause.has_valid_date_range = true;
            return;
        }
        "thismonth" | "month" | "本月" => {
            if let Some((s, e)) =
                parse_explicit_date_span(&format!("{:04}-{:02}", now_local.wYear, now_local.wMonth))
            {
                clause.date_min_filetime = s;
                clause.date_max_filetime = e;
                clause.has_valid_date_range = true;
            }
            return;
        }
        "lastmonth" | "上月" => {
            let (py, pm) = if now_local.wMonth <= 1 {
                (now_local.wYear.saturating_sub(1).max(1970), 12)
            } else {
                (now_local.wYear, now_local.wMonth - 1)
            };
            if let Some((s, e)) = parse_explicit_date_span(&format!("{py:04}-{pm:02}")) {
                clause.date_min_filetime = s;
                clause.date_max_filetime = e;
                clause.has_valid_date_range = true;
            }
            return;
        }
        "thisyear" | "year" | "今年" => {
            if let Some((s, e)) = parse_explicit_date_span(&format!("{:04}", now_local.wYear)) {
                clause.date_min_filetime = s;
                clause.date_max_filetime = e;
                clause.has_valid_date_range = true;
            }
            return;
        }
        "lastyear" | "去年" => {
            let py = now_local.wYear.saturating_sub(1).max(1970);
            if let Some((s, e)) = parse_explicit_date_span(&format!("{py:04}")) {
                clause.date_min_filetime = s;
                clause.date_max_filetime = e;
                clause.has_valid_date_range = true;
            }
            return;
        }
        "last7days" | "past7days" | "pastweek" | "7d" | "近7天" => {
            clause.date_min_filetime = now_ft.saturating_sub(7 * ONE_DAY_FILETIME).max(1);
            clause.date_max_filetime = u64::MAX;
            clause.has_valid_date_range = true;
            return;
        }
        "last30days" | "past30days" | "pastmonth" | "30d" | "近30天" => {
            clause.date_min_filetime = now_ft.saturating_sub(30 * ONE_DAY_FILETIME).max(1);
            clause.date_max_filetime = u64::MAX;
            clause.has_valid_date_range = true;
            return;
        }
        _ => {}
    }

    if let Some((l, r)) = lower.split_once("..").or_else(|| lower.split_once('~')) {
        if let (Some((s1, _)), Some((_, e2))) =
            (parse_explicit_date_span(l.trim()), parse_explicit_date_span(r.trim()))
            && e2 >= s1
        {
            clause.date_min_filetime = s1;
            clause.date_max_filetime = e2;
            clause.has_valid_date_range = true;
        }
        return;
    }

    let (op, rest) = if let Some(r) = lower.strip_prefix(">=") {
        (SizeOp::GreaterEqual, r)
    } else if let Some(r) = lower.strip_prefix("<=") {
        (SizeOp::LessEqual, r)
    } else if let Some(r) = lower.strip_prefix('>') {
        (SizeOp::Greater, r)
    } else if let Some(r) = lower.strip_prefix('<') {
        (SizeOp::Less, r)
    } else if let Some(r) = lower.strip_prefix('=') {
        (SizeOp::Equal, r)
    } else {
        (SizeOp::Equal, lower.as_str())
    };

    if let Some((span_start, span_end)) = parse_explicit_date_span(rest.trim()) {
        clause.has_valid_date_range = true;
        match op {
            SizeOp::Equal => {
                clause.date_min_filetime = span_start;
                clause.date_max_filetime = span_end;
            }
            SizeOp::Greater => {
                clause.date_min_filetime = span_end.saturating_add(1);
                clause.date_max_filetime = u64::MAX;
            }
            SizeOp::GreaterEqual => {
                clause.date_min_filetime = span_start;
                clause.date_max_filetime = u64::MAX;
            }
            SizeOp::Less => {
                clause.date_min_filetime = 1;
                clause.date_max_filetime = span_start.saturating_sub(1);
            }
            SizeOp::LessEqual => {
                clause.date_min_filetime = 1;
                clause.date_max_filetime = span_end;
            }
            SizeOp::Range => {}
        }
    }
}

/// 全量汉字（3755+ 一级汉字 + 44 高频覆写字）与 ASCII 首字母提取（用于 `pinyin:` 过滤与快速拼音检索）。
pub fn compute_pinyin_initials_ascii(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !ch.is_ascii()
            && let Some(init) = t3k_search::hanzi_pinyin_initial(ch)
        {
            out.push(init);
        }
    }
    out
}

#[derive(Clone, Copy)]
enum PinyinToken {
    Ascii(u8),
    Hanzi(&'static str, Option<&'static str>),
}

/// 高性能拼音匹配：支持 3755+ 一级汉字首字母、多音字副读音首字母与音节对齐全拼/前缀 DP。
pub(crate) fn matches_pinyin_query(file_name: &str, pattern_lower: &str) -> bool {
    if pattern_lower.is_empty() || !pattern_lower.is_ascii() {
        return false;
    }
    let pat = pattern_lower.as_bytes();

    // 纯 ASCII 文件名快路径：零 CJK 查表，仅需紧缩字母数字小写子串比对（栈缓冲零堆分配）
    if file_name.is_ascii() {
        if file_name.len() <= 256 {
            let mut buf = [0u8; 256];
            let mut len = 0usize;
            for b in file_name.bytes() {
                if b.is_ascii_alphanumeric() {
                    buf[len] = b.to_ascii_lowercase();
                    len += 1;
                }
            }
            return len >= pat.len() && buf[..len].windows(pat.len()).any(|w| w == pat);
        }
        let mut compact = String::with_capacity(file_name.len());
        for b in file_name.bytes() {
            if b.is_ascii_alphanumeric() {
                compact.push((b as char).to_ascii_lowercase());
            }
        }
        return compact.contains(pattern_lower);
    }

    // 第一遍扫描：提取 (主首字母, 多音字副首字母) 序列（常规长度零堆分配）
    let mut stack_inits = [(0u8, 0u8); 256];
    let mut heap_inits: Vec<(u8, u8)> = Vec::new();
    let use_heap = file_name.len() > 256;
    if use_heap {
        heap_inits.reserve(file_name.len());
    }
    let mut init_len = 0usize;
    let mut has_hanzi = false;
    let mut has_first_byte = false;
    let first_pat_byte = pat[0];

    for ch in file_name.chars() {
        let pair = if ch.is_ascii_alphanumeric() {
            let b = (ch as u8).to_ascii_lowercase();
            if b == first_pat_byte {
                has_first_byte = true;
            }
            (b, b)
        } else if !ch.is_ascii()
            && let Some(primary) = t3k_search::lookup_hanzi_primary_pinyin(ch)
            && let Some(&p0) = primary.as_bytes().first()
        {
            has_hanzi = true;
            let a0 = t3k_search::lookup_hanzi_alt_pinyin(ch)
                .and_then(|s| s.as_bytes().first().copied())
                .unwrap_or(0);
            if p0 == first_pat_byte || a0 == first_pat_byte {
                has_first_byte = true;
            }
            (p0, a0)
        } else {
            continue;
        };
        if use_heap {
            heap_inits.push(pair);
        } else {
            stack_inits[init_len] = pair;
            init_len += 1;
        }
    }

    let inits: &[(u8, u8)] = if use_heap {
        &heap_inits
    } else {
        &stack_inits[..init_len]
    };

    if inits.len() < pat.len() && !has_hanzi {
        return false;
    }
    if !has_first_byte {
        return false;
    }

    // 1. 首字母连续子串比对（天然支持任意数量多音字组合，O(N*M) 零分配）
    if inits.len() >= pat.len()
        && inits
            .windows(pat.len())
            .any(|w| w.iter().zip(pat).all(|(&(p, a), &q)| p == q || a == q))
    {
        return true;
    }

    // 2. 音节边界全拼 / 混合全拼+首字母连续 DP（仅在含汉字且查询 >= 2 字节时触发）
    if !has_hanzi || pat.len() < 2 {
        return false;
    }

    let mut tokens = Vec::with_capacity(inits.len());
    for ch in file_name.chars() {
        if ch.is_ascii_alphanumeric() {
            tokens.push(PinyinToken::Ascii((ch as u8).to_ascii_lowercase()));
        } else if !ch.is_ascii()
            && let Some(primary) = t3k_search::lookup_hanzi_primary_pinyin(ch)
        {
            let alt = t3k_search::lookup_hanzi_alt_pinyin(ch).filter(|&a| a != primary);
            tokens.push(PinyinToken::Hanzi(primary, alt));
        }
    }

    match_syllable_prefix_dp(&tokens, pat)
}

fn match_syllable_prefix_dp(tokens: &[PinyinToken], pat: &[u8]) -> bool {
    let q_len = pat.len();
    if q_len == 0 {
        return true;
    }
    if q_len <= 127 {
        let target_bit = 1u128 << q_len;
        let mut dp = 0u128;
        for &tok in tokens {
            let active = dp | 1u128;
            let mut next = 0u128;
            match tok {
                PinyinToken::Ascii(b) => {
                    let mut mask = active;
                    while mask != 0 {
                        let k = mask.trailing_zeros() as usize;
                        mask &= mask - 1;
                        if k < q_len && pat[k] == b {
                            next |= 1u128 << (k + 1);
                        }
                    }
                }
                PinyinToken::Hanzi(primary, alt_opt) => {
                    let mut mask = active;
                    while mask != 0 {
                        let k = mask.trailing_zeros() as usize;
                        mask &= mask - 1;
                        if k >= q_len {
                            continue;
                        }
                        let rem = &pat[k..];
                        for syl in [Some(primary), alt_opt].into_iter().flatten() {
                            let sb = syl.as_bytes();
                            let max_l = sb.len().min(rem.len());
                            let mut lcp = 0usize;
                            while lcp < max_l && sb[lcp] == rem[lcp] {
                                lcp += 1;
                            }
                            if lcp > 0 {
                                let bits = ((1u128 << lcp) - 1) << (k + 1);
                                next |= bits;
                            }
                        }
                    }
                }
            }
            if (next & target_bit) != 0 {
                return true;
            }
            dp = next;
        }
        false
    } else {
        let mut dp = vec![false; q_len + 1];
        for &tok in tokens {
            dp[0] = true;
            let mut next = vec![false; q_len + 1];
            for (k, &ok) in dp.iter().enumerate().take(q_len) {
                if !ok {
                    continue;
                }
                match tok {
                    PinyinToken::Ascii(b) => {
                        if pat[k] == b {
                            next[k + 1] = true;
                        }
                    }
                    PinyinToken::Hanzi(primary, alt_opt) => {
                        let rem = &pat[k..];
                        for syl in [Some(primary), alt_opt].into_iter().flatten() {
                            let sb = syl.as_bytes();
                            let max_l = sb.len().min(rem.len());
                            let mut lcp = 0usize;
                            while lcp < max_l && sb[lcp] == rem[lcp] {
                                lcp += 1;
                            }
                            for slot in next.iter_mut().skip(k + 1).take(lcp) {
                                *slot = true;
                            }
                        }
                    }
                }
            }
            if next[q_len] {
                return true;
            }
            dp = next;
        }
        false
    }
}

/// 单路径段/文件名通配符 + 拼音混合匹配（支持 `*gzml*`、`gzml*`、`g*z` 与全拼/多音字）。
pub(crate) fn match_segment_with_pinyin(
    seg_raw: &str,
    seg_lower: &str,
    pat_seg_lower: &str,
) -> bool {
    if pat_seg_lower.is_empty() {
        return true;
    }
    let has_wc = pat_seg_lower.contains('*') || pat_seg_lower.contains('?');
    if has_wc {
        if wildcard_match_lower(seg_lower, pat_seg_lower) {
            return true;
        }
    } else if seg_lower.contains(pat_seg_lower) {
        return true;
    }

    if !pat_seg_lower.is_ascii() || seg_raw.is_empty() {
        return false;
    }
    if !has_wc {
        return matches_pinyin_query(seg_raw, pat_seg_lower);
    }

    let core = pat_seg_lower.trim_matches('*');
    if core.is_empty() {
        return true;
    }
    if !core.contains('*') && !core.contains('?') {
        let leading_star = pat_seg_lower.starts_with('*');
        let trailing_star = pat_seg_lower.ends_with('*');
        if leading_star && trailing_star {
            return matches_pinyin_query(seg_raw, core);
        }
        if !leading_star && trailing_star {
            let initials = compute_pinyin_initials_ascii(seg_raw);
            if initials.starts_with(core) {
                return true;
            }
            // 支持全拼前缀（如 gongzuo* 匹配 工作目录）
            if matches_pinyin_query(seg_raw, core) {
                let first_b = core.as_bytes()[0];
                if let Some(first_ch) = seg_raw.chars().find(|c| c.is_ascii_alphanumeric() || !c.is_ascii()) {
                    let ok_head = if first_ch.is_ascii_alphanumeric() {
                        (first_ch as u8).to_ascii_lowercase() == first_b
                    } else {
                        t3k_search::lookup_hanzi_primary_pinyin(first_ch)
                            .and_then(|s| s.as_bytes().first().copied())
                            == Some(first_b)
                            || t3k_search::lookup_hanzi_alt_pinyin(first_ch)
                                .and_then(|s| s.as_bytes().first().copied())
                                == Some(first_b)
                    };
                    if ok_head {
                        return true;
                    }
                }
            }
        } else if leading_star && !trailing_star {
            let initials = compute_pinyin_initials_ascii(seg_raw);
            if initials.ends_with(core) {
                return true;
            }
        }
    }

    let initials = compute_pinyin_initials_ascii(seg_raw);
    wildcard_match_lower(&initials, pat_seg_lower)
}

/// 跨斜杠路径段通配符 + 拼音匹配（如 `*gzml*\*user*` 匹配 `C:\Work\工作目录\Demo\user_guide.txt`）。
pub(crate) fn matches_cross_slash_pinyin_path(
    full_path_raw: &str,
    lower_path: &str,
    pat_lower: &str,
) -> bool {
    if pat_lower.is_empty() || !pat_lower.is_ascii() {
        return false;
    }
    let norm_raw = if full_path_raw.contains('/') {
        std::borrow::Cow::Owned(full_path_raw.replace('/', "\\"))
    } else {
        std::borrow::Cow::Borrowed(full_path_raw)
    };
    let raw_segs: Vec<&str> = norm_raw.split('\\').filter(|s| !s.is_empty()).collect();
    let low_segs: Vec<&str> = lower_path.split('\\').filter(|s| !s.is_empty()).collect();
    if raw_segs.is_empty() || raw_segs.len() != low_segs.len() {
        return false;
    }

    if !pat_lower.contains('\\') {
        return raw_segs
            .iter()
            .zip(low_segs.iter())
            .any(|(r, l)| match_segment_with_pinyin(r, l, pat_lower));
    }

    let is_abs_anchored = is_drive_path_prefix(pat_lower) || pat_lower.starts_with(r"\\");
    let mut steps: Vec<(&str, bool)> = Vec::new();
    let mut pending_skip = false;
    let mut prev_ended_with_star = false;

    for raw_part in pat_lower.split('\\') {
        if raw_part.is_empty() || raw_part.bytes().all(|b| b == b'*') {
            pending_skip = true;
            continue;
        }
        let allow_skip = if steps.is_empty() {
            !is_abs_anchored || pending_skip || raw_part.starts_with('*')
        } else {
            pending_skip || prev_ended_with_star || raw_part.starts_with('*')
        };
        steps.push((raw_part, allow_skip));
        pending_skip = false;
        prev_ended_with_star = raw_part.ends_with('*');
    }

    if steps.is_empty() {
        return true;
    }
    if steps.len() > raw_segs.len() {
        return false;
    }

    let n_paths = raw_segs.len();
    let n_steps = steps.len();
    let mut dead = vec![false; (n_paths + 1) * (n_steps + 1)];

    fn dfs(
        p_idx: usize,
        s_idx: usize,
        raw_segs: &[&str],
        low_segs: &[&str],
        steps: &[(&str, bool)],
        dead: &mut [bool],
    ) -> bool {
        let n_paths = raw_segs.len();
        let n_steps = steps.len();
        if s_idx == n_steps {
            return true;
        }
        if p_idx >= n_paths {
            return false;
        }
        let key = p_idx * (n_steps + 1) + s_idx;
        if dead[key] {
            return false;
        }
        let (pat_seg, allow_skip) = steps[s_idx];
        let max_start = if allow_skip {
            n_paths.saturating_sub(n_steps - s_idx)
        } else {
            p_idx
        };
        for i in p_idx..=max_start {
            if match_segment_with_pinyin(raw_segs[i], low_segs[i], pat_seg)
                && dfs(i + 1, s_idx + 1, raw_segs, low_segs, steps, dead)
            {
                return true;
            }
        }
        dead[key] = true;
        false
    }

    dfs(0, 0, &raw_segs, &low_segs, &steps, &mut dead)
}
