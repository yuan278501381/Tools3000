//! 搜索表达式解析与匹配引擎（22 过滤器 + 7 大分类宏 + dupe/sizedupe + 零 FFI Thompson NFA 正则核）。
//!
//! 100% 语义对齐 `SearchExpression.h/cpp` 与 `SearchCategoryMacros.h`，直接链接
//! `tools3000_content_rs::matcher::LinearUtf16Regex` 确保所有正则线性时间 O(N) 免疫 ReDoS。

use std::sync::Arc;

use tools3000_content_rs::matcher::LinearUtf16Regex;

use crate::index::exclude_store::wildcard_match_lower;
use crate::index::store::{
    RawNameRef, ScanScratch, SearchResultItem, ascii_contains_exact, ascii_contains_ignore_case,
    fast_lower_u16, wide_contains_ascii_ignore_case, wide_contains_exact,
    wide_contains_ignore_case,
};
pub use crate::query::expression_parsers::{
    compute_path_depth, compute_pinyin_initials_ascii, normalize_fullwidth_colon,
};

/// 1:1 对齐 `main:src/service/SearchExpression.cpp:36-46`：
/// 判定单个字符是否属于无大小写区分字符（CJK 汉字/标点 `0x2000..=0x9FFF` 与非字母 ASCII）。
#[inline]
pub const fn is_caseless_char(ch: char) -> bool {
    let u = ch as u32;
    if u >= 0x2000 && u <= 0x9FFF {
        return true;
    }
    if u < 0x80 {
        return !((u >= b'a' as u32 && u <= b'z' as u32) || (u >= b'A' as u32 && u <= b'Z' as u32));
    }
    false
}

/// 判定查询模式串是否 100% 由无大小写字符组成（如纯中文 `建邦`、`账号密码`），可跳过全部大小写折叠。
#[inline]
pub fn is_caseless_pattern(pat: &str) -> bool {
    !pat.is_empty() && pat.chars().all(is_caseless_char)
}
use crate::query::expression_parsers::{
    RawToken, eval_numeric_comparison, expand_angle_groups, is_directory_empty_on_disk,
    match_category_macro_with_suffix, match_ends_with, match_segment_with_pinyin,
    match_text_pattern, match_whole_word, matches_cross_slash_pinyin_path, matches_pinyin_query,
    normalize_path_slashes_lower, normalize_query_text, parse_single_token, split_content_terms,
    strip_duplicate_directive, tokenize_raw_query, wildcard_match_case_sensitive,
};

/// 重复文件模式（`dupe:` / `sizedupe:`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchDuplicateMode {
    #[default]
    None,
    FileName,
    FileSize,
}

/// 全部 22 种搜索过滤器类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchFilterType {
    #[default]
    None,
    FileOnly,
    FolderOnly,
    Extension,
    Path,
    Parent,
    Drive,
    Exact,
    WholeWord,
    StartsWith,
    EndsWith,
    Regex,
    CaseSensitive,
    PinyinOnly,
    NoPinyin,
    Content,
    Size,
    DateModified,
    DateCreated,
    Empty,
    NameLength,
    PathDepth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizeOp {
    #[default]
    Equal,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Range,
}

/// 复合修饰符施加的对象类型范围（支持 `file:ww:` / `folder:startwith:` / `file:regex:` 等任意堆叠）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClauseScopeFilter {
    #[default]
    Any,
    FilesOnly,
    FoldersOnly,
}

/// 7 大分类语义宏真值表（100% 对齐 `SearchCategoryMacros.h`）。
pub struct CategoryMacroSpec {
    pub canonical_id: &'static str,
    pub aliases: &'static [&'static str],
    pub extensions: &'static [&'static str],
}

pub const CATEGORY_MACROS: &[CategoryMacroSpec] = &[
    CategoryMacroSpec {
        canonical_id: "doc",
        aliases: &["doc:", "docs:", "document:", "文档:"],
        extensions: &[
            "doc", "docx", "docm", "dot", "dotx", "dotm", "xls", "xlsx", "xlsm", "xlsb", "xlt",
            "xltx", "xltm", "xlam", "ppt", "pptx", "pptm", "pot", "potx", "potm", "pps", "ppsx",
            "ppsm", "sldx", "sldm", "pdf", "txt", "md", "markdown", "rtf", "csv", "tsv", "wri",
            "wps", "wpt", "et", "ett", "dps", "dpt", "ofd", "xps", "odt", "ods", "odp", "ott",
            "ots", "otp", "fodt", "fods", "fodp", "wpd", "vsd", "vsdx", "pub", "pages", "numbers",
            "key", "epub", "mobi", "azw", "azw3", "djvu", "fb2", "chm", "mht", "mhtml", "eml",
            "msg", "one", "xmind", "mmap", "opml", "tex", "bib", "rst", "adoc", "org",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "image",
        aliases: &["pic:", "img:", "image:", "图片:"],
        extensions: &[
            "jpg", "jpeg", "png", "webp", "gif", "bmp", "svg", "ico", "tif", "tiff", "avif",
            "heic", "heif", "jxl", "raw", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf",
            "psd", "psb", "ai", "eps", "cdr", "xcf", "sketch", "fig", "tga", "dds", "exr", "hdr",
            "cur",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "video",
        aliases: &["video:", "vid:", "视频:"],
        extensions: &[
            "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg", "m2ts", "rm",
            "rmvb", "3gp", "vob", "asf", "f4v", "ogv", "mp2", "divx",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "audio",
        aliases: &["audio:", "音频:"],
        extensions: &[
            "mp3", "wav", "flac", "aac", "m4a", "ogg", "opus", "wma", "ape", "alac", "aiff", "aif",
            "amr", "mid", "midi", "wv", "dsf", "dff", "mka", "ac3", "m4b",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "archive",
        aliases: &["archive:", "zip:", "压缩包:"],
        extensions: &[
            "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "cab", "iso", "img",
            "dmg", "wim", "esd", "jar", "war", "ear", "apk", "ipa", "crx", "xpi", "deb",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "code",
        aliases: &["code:", "代码:"],
        extensions: &[
            "cpp", "c", "h", "hpp", "hxx", "cc", "cxx", "inl", "cs", "rs", "go", "zig", "v", "nim",
            "odin", "d", "java", "kt", "kts", "scala", "groovy", "dart", "swift", "m", "mm", "ts",
            "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "vue", "svelte", "astro", "html",
            "htm", "css", "scss", "sass", "less", "py", "pyw", "pyi", "rb", "php", "pl", "pm",
            "lua", "sh", "bash", "zsh", "ps1", "psm1", "psd1", "bat", "cmd", "vbs", "ahk", "au3",
            "sql", "prc", "fnc", "trg", "pks", "pkb", "pls", "ch", "pld", "abap", "asm", "s",
            "glsl", "hlsl", "wgsl", "json", "jsonc", "json5", "yaml", "yml", "toml", "xml", "xaml",
            "ini", "cfg", "conf", "proto", "graphql", "gql", "cmake", "gradle", "diff", "patch",
        ],
    },
    CategoryMacroSpec {
        canonical_id: "shortcut",
        aliases: &["lnk:", "shortcut:", "shortcuts:", "快捷方式:"],
        extensions: &["lnk", "url", "appref-ms", "desklink"],
    },
];

/// 解析配置选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchParseOptions {
    pub pinyin_enabled: bool,
    pub match_path: bool,
    pub case_sensitive: bool,
}

impl Default for SearchParseOptions {
    fn default() -> Self {
        Self {
            pinyin_enabled: true,
            match_path: false,
            case_sensitive: false,
        }
    }
}

/// 单个搜索子句。
#[derive(Clone)]
pub struct SearchClause {
    pub is_negated: bool,
    pub filter_type: SearchFilterType,
    pub pattern: String,
    pub raw_pattern: String,
    pub ext_list: Vec<String>,
    pub linear_regex: Option<Arc<LinearUtf16Regex>>,
    pub regex_invalid: bool,
    pub has_wildcard: bool,
    pub match_full_path: bool,
    pub no_path_override: bool,
    pub case_override: Option<bool>,
    pub scope_filter: ClauseScopeFilter,
    pub drive_letter: Option<char>,
    pub size_op: SizeOp,
    pub size_bytes: u64,
    pub size_max_bytes: u64,
    pub has_valid_date_range: bool,
    pub date_min_filetime: u64,
    pub date_max_filetime: u64,
    pub parent_drive_root_only: bool,
    // ── 编译期零分配热路径加速字段 ──
    pub is_caseless: bool,
    pub has_non_ascii: bool,
    pub pattern_ascii: Option<Vec<u8>>,
    pub raw_pattern_ascii: Option<Vec<u8>>,
    pub pattern_utf16: Vec<u16>,
    pub raw_pattern_utf16: Vec<u16>,
    pub ext_list_ascii: Vec<Vec<u8>>,
    /// 若该子句满足可分离路径匹配条件（`matchPath=true` 无 `\`/`*`/`?`），分配位索引 `0..64` 供两遍目录位图预筛。
    pub separable_bit: Option<u8>,
}

impl Default for SearchClause {
    fn default() -> Self {
        Self {
            is_negated: false,
            filter_type: SearchFilterType::None,
            pattern: String::new(),
            raw_pattern: String::new(),
            ext_list: Vec::new(),
            linear_regex: None,
            regex_invalid: false,
            has_wildcard: false,
            match_full_path: false,
            no_path_override: false,
            case_override: None,
            scope_filter: ClauseScopeFilter::Any,
            drive_letter: None,
            size_op: SizeOp::Equal,
            size_bytes: 0,
            size_max_bytes: u64::MAX,
            has_valid_date_range: false,
            date_min_filetime: 0,
            date_max_filetime: u64::MAX,
            parent_drive_root_only: false,
            is_caseless: false,
            has_non_ascii: false,
            pattern_ascii: None,
            raw_pattern_ascii: None,
            pattern_utf16: Vec::new(),
            raw_pattern_utf16: Vec::new(),
            ext_list_ascii: Vec::new(),
            separable_bit: None,
        }
    }
}

impl SearchClause {
    /// 编译热路径所需的 ASCII/UTF-16 预编码切片与 `is_caseless`/`has_non_ascii` 标志。
    pub(crate) fn compile_fast_fields(&mut self) {
        self.has_non_ascii = !self.pattern.is_ascii() || !self.raw_pattern.is_ascii();
        self.is_caseless = is_caseless_pattern(&self.raw_pattern);
        self.pattern_ascii = if self.pattern.is_ascii() {
            Some(self.pattern.as_bytes().to_vec())
        } else {
            None
        };
        self.raw_pattern_ascii = if self.raw_pattern.is_ascii() {
            Some(self.raw_pattern.as_bytes().to_vec())
        } else {
            None
        };
        self.pattern_utf16 = self.pattern.encode_utf16().collect();
        self.raw_pattern_utf16 = self.raw_pattern.encode_utf16().collect();
        self.ext_list_ascii = self
            .ext_list
            .iter()
            .filter(|e| e.is_ascii())
            .map(|e| e.as_bytes().to_vec())
            .collect();
    }
}

impl std::fmt::Debug for SearchClause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchClause")
            .field("is_negated", &self.is_negated)
            .field("filter_type", &self.filter_type)
            .field("pattern", &self.pattern)
            .field("ext_list", &self.ext_list)
            .field("has_regex", &self.linear_regex.is_some())
            .field("regex_invalid", &self.regex_invalid)
            .finish()
    }
}

/// 逻辑 OR 组（组内子句按 AND 连接，组间按 OR 连接）。
#[derive(Debug, Clone, Default)]
pub struct SearchOrGroup {
    pub clauses: Vec<SearchClause>,
}

/// 多词排序预编译词项（零堆分配热比较）。
#[derive(Debug, Clone, Default)]
struct RankTerm {
    ascii_lower: Option<Vec<u8>>,
    utf16_lower: Vec<u16>,
}

/// 编译后的搜索表达式 AST。
#[derive(Debug, Clone, Default)]
pub struct SearchExpression {
    raw_query: String,
    normalized_query: String,
    normalized_query_ascii: Option<Vec<u8>>,
    normalized_query_utf16: Vec<u16>,
    normalized_query_caseless: bool,
    rank_terms: Vec<RankTerm>,
    or_groups: Vec<SearchOrGroup>,
    requires_full_path: bool,
    needs_metadata: bool,
    has_content_filter: bool,
    has_regex_clause: bool,
    duplicate_mode: SearchDuplicateMode,
    pinyin_enabled: bool,
    case_sensitive: bool,
    content_terms: Vec<String>,
    // ── `matchPath=true` 两遍乐观目录位图预筛编译元数据 ──
    separable_clause_count: u8,
    fully_separable_path: bool,
    negated_separable_mask: u64,
    group_pos_masks: Vec<u64>,
    group_neg_masks: Vec<u64>,
}

/// 全文内容搜索计划（分离文件筛选表达式与正文关键词）。
#[derive(Debug, Clone)]
pub struct ContentSearchPlan {
    pub file_filter_expr: SearchExpression,
    pub content_terms: Vec<String>,
    pub has_explicit_content_syntax: bool,
    pub case_sensitive: bool,
}

#[inline]
fn ensure_lower_cached<'a>(cache: &'a mut Option<String>, raw: &str) -> &'a str {
    cache.get_or_insert_with(|| raw.to_lowercase()).as_str()
}

/// 零堆分配纯子串匹配（1:1 复刻 `main:isCaselessPattern` + 纯 ASCII 瞬间跳过非 ASCII 词）。
#[inline]
fn match_plain_literal_raw(
    clause: &SearchClause,
    raw_name: RawNameRef<'_>,
    case_sensitive: bool,
) -> bool {
    if clause.pattern.is_empty() {
        return true;
    }
    match raw_name {
        RawNameRef::Ascii(bytes) => {
            if clause.has_non_ascii {
                // 356 万项中 ~70% 为纯 ASCII 文件名，遇到中文查询词 1 条指令瞬间淘汰！
                return false;
            }
            if case_sensitive || clause.is_caseless {
                clause
                    .raw_pattern_ascii
                    .as_deref()
                    .is_some_and(|p| ascii_contains_exact(bytes, p))
            } else {
                clause
                    .pattern_ascii
                    .as_deref()
                    .is_some_and(|p| ascii_contains_ignore_case(bytes, p))
            }
        }
        RawNameRef::Wide(units) => {
            if clause.is_caseless || case_sensitive {
                wide_contains_exact(units, &clause.raw_pattern_utf16)
            } else if let Some(ref ascii_pat) = clause.pattern_ascii {
                wide_contains_ascii_ignore_case(units, ascii_pat)
            } else {
                wide_contains_ignore_case(units, &clause.pattern_utf16)
            }
        }
    }
}

#[inline]
fn match_clause_text_raw(
    clause: &SearchClause,
    raw_name: RawNameRef<'_>,
    case_sensitive: bool,
    scratch: &mut ScanScratch,
) -> bool {
    if !clause.has_wildcard {
        return match_plain_literal_raw(clause, raw_name, case_sensitive);
    }
    let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
    if case_sensitive {
        wildcard_match_case_sensitive(s, &clause.raw_pattern)
    } else {
        scratch.lower_utf8_buf.clear();
        for ch in s.chars() {
            for lc in ch.to_lowercase() {
                scratch.lower_utf8_buf.push(lc);
            }
        }
        wildcard_match_lower(&scratch.lower_utf8_buf, &clause.pattern)
    }
}

#[inline]
fn match_exact_raw(clause: &SearchClause, raw_name: RawNameRef<'_>, case_sensitive: bool) -> bool {
    match raw_name {
        RawNameRef::Ascii(bytes) => {
            if clause.has_non_ascii {
                return false;
            }
            if case_sensitive || clause.is_caseless {
                clause
                    .raw_pattern_ascii
                    .as_deref()
                    .is_some_and(|p| bytes == p)
            } else {
                clause
                    .pattern_ascii
                    .as_deref()
                    .is_some_and(|p| raw_name.eq_ascii_ignore_case(p))
            }
        }
        RawNameRef::Wide(units) => {
            if clause.is_caseless || case_sensitive {
                units == clause.raw_pattern_utf16.as_slice()
            } else {
                units.len() == clause.pattern_utf16.len()
                    && units
                        .iter()
                        .zip(clause.pattern_utf16.iter())
                        .all(|(&a, &b)| a == b || fast_lower_u16(a) == b)
            }
        }
    }
}

#[inline]
fn match_starts_with_raw(
    clause: &SearchClause,
    raw_name: RawNameRef<'_>,
    case_sensitive: bool,
) -> bool {
    if clause.pattern.is_empty() {
        return true;
    }
    match raw_name {
        RawNameRef::Ascii(bytes) => {
            if clause.has_non_ascii {
                return false;
            }
            if case_sensitive || clause.is_caseless {
                clause
                    .raw_pattern_ascii
                    .as_deref()
                    .is_some_and(|p| bytes.starts_with(p))
            } else {
                clause.pattern_ascii.as_deref().is_some_and(|p| {
                    bytes.len() >= p.len()
                        && bytes[..p.len()]
                            .iter()
                            .zip(p.iter())
                            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
                })
            }
        }
        RawNameRef::Wide(units) => {
            if clause.is_caseless || case_sensitive {
                units.starts_with(&clause.raw_pattern_utf16)
            } else {
                let p = &clause.pattern_utf16;
                units.len() >= p.len()
                    && units[..p.len()]
                        .iter()
                        .zip(p.iter())
                        .all(|(&a, &b)| a == b || fast_lower_u16(a) == b)
            }
        }
    }
}

#[inline]
fn match_pinyin_raw(raw_name: RawNameRef<'_>, pattern_lower: &str, scratch: &mut ScanScratch) -> bool {
    if pattern_lower.is_empty() || !pattern_lower.is_ascii() {
        return false;
    }
    match raw_name {
        RawNameRef::Ascii(bytes) => {
            let pat = pattern_lower.as_bytes();
            // 若文件名不含分隔符号，纯字母数字紧缩串已与原串一致，不可能额外命中
            if bytes.len() < pat.len() || bytes.iter().all(u8::is_ascii_alphanumeric) {
                return false;
            }
            if bytes.len() <= 256 {
                let mut buf = [0u8; 256];
                let mut len = 0usize;
                for &b in bytes {
                    if b.is_ascii_alphanumeric() {
                        buf[len] = b.to_ascii_lowercase();
                        len += 1;
                    }
                }
                return len >= pat.len() && buf[..len].windows(pat.len()).any(|w| w == pat);
            }
            let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
            matches_pinyin_query(s, pattern_lower)
        }
        RawNameRef::Wide(_) => {
            let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
            matches_pinyin_query(s, pattern_lower)
        }
    }
}

impl SearchExpression {
    /// 解析查询表达式（支持全角冒号、引号、`<...>` 分组、`|`/`OR`、`!`、22 过滤器、7 宏与 `dupe:`/`sizedupe:`）。
    pub fn parse(query: &str, options: SearchParseOptions) -> Self {
        let mut expr = Self {
            raw_query: query.to_string(),
            normalized_query: normalize_query_text(query),
            pinyin_enabled: options.pinyin_enabled,
            case_sensitive: options.case_sensitive,
            ..Self::default()
        };

        let expanded = expand_angle_groups(query);
        let tokens = tokenize_raw_query(&expanded);
        if tokens.is_empty() {
            return expr;
        }

        let mut current_group = SearchOrGroup::default();

        for raw_tok in tokens {
            if !raw_tok.quoted_literal
                && (raw_tok.text == "|" || raw_tok.text.eq_ignore_ascii_case("OR"))
            {
                if !current_group.clauses.is_empty() {
                    expr.or_groups.push(current_group);
                    current_group = SearchOrGroup::default();
                }
                continue;
            }

            // 检查重复文件指令前缀（`dupe:` / `sizedupe:` / `重复:` / `同大小:`）
            let mut working = raw_tok.clone();
            if !working.quoted_literal {
                let norm_tok = normalize_fullwidth_colon(&working.text);
                if let Some((mode, rest)) = strip_duplicate_directive(&norm_tok) {
                    expr.duplicate_mode = mode;
                    if rest.is_empty() {
                        continue;
                    }
                    working.text = rest.to_string();
                }
            }

            // 检查分类宏紧邻后缀（如 `doc:报告`、`pic:logo`、`!doc:草稿`）：
            // 拆分为「扩展名分类宏子句 AND 文件名关键词子句」，不再丢弃紧邻后缀！
            if !working.quoted_literal {
                let norm_macro = normalize_fullwidth_colon(&working.text);
                let (macro_negated, macro_body) = if let Some(s) = norm_macro.strip_prefix('!') {
                    (true, s)
                } else {
                    (false, norm_macro.as_str())
                };
                if let Some((spec, rest)) = match_category_macro_with_suffix(macro_body)
                    && !rest.trim().is_empty()
                {
                    let macro_clause = SearchClause {
                        is_negated: macro_negated,
                        filter_type: SearchFilterType::Extension,
                        ext_list: spec.extensions.iter().map(|s| (*s).to_string()).collect(),
                        ..SearchClause::default()
                    };
                    current_group.clauses.push(macro_clause);
                    let suffix_tok = RawToken {
                        text: rest.to_string(),
                        quoted_literal: false,
                    };
                    let mut suffix_clause = parse_single_token(&suffix_tok, options);
                    if options.match_path
                        && !suffix_clause.no_path_override
                        && suffix_clause.filter_type == SearchFilterType::None
                    {
                        suffix_clause.match_full_path = true;
                        expr.requires_full_path = true;
                    }
                    if !suffix_clause.pattern.is_empty() || !suffix_clause.raw_pattern.is_empty() {
                        current_group.clauses.push(suffix_clause);
                    }
                    continue;
                }
            }

            let mut clause = parse_single_token(&working, options);
            if clause.filter_type == SearchFilterType::Content {
                expr.has_content_filter = true;
                if clause.case_override == Some(true) {
                    expr.case_sensitive = true;
                }
                if !clause.raw_pattern.is_empty() {
                    for t in split_content_terms(&clause.raw_pattern) {
                        if !t.is_empty() {
                            expr.content_terms.push(t);
                        }
                    }
                }
                continue;
            }

            if clause.filter_type == SearchFilterType::Regex {
                expr.has_regex_clause = true;
            }
            if matches!(
                clause.filter_type,
                SearchFilterType::Size
                    | SearchFilterType::DateModified
                    | SearchFilterType::DateCreated
                    | SearchFilterType::Empty
            ) {
                expr.needs_metadata = true;
            }
            if matches!(
                clause.filter_type,
                SearchFilterType::Path | SearchFilterType::Parent | SearchFilterType::PathDepth
            ) || clause.match_full_path
                || (options.match_path
                    && !clause.no_path_override
                    && clause.filter_type == SearchFilterType::None)
            {
                clause.match_full_path = true;
                expr.requires_full_path = true;
            }

            // 过滤掉无效空子句
            let is_meaningful = match clause.filter_type {
                SearchFilterType::FileOnly
                | SearchFilterType::FolderOnly
                | SearchFilterType::Empty => true,
                SearchFilterType::Drive => clause.drive_letter.is_some(),
                SearchFilterType::Extension => !clause.ext_list.is_empty(),
                SearchFilterType::Size
                | SearchFilterType::NameLength
                | SearchFilterType::PathDepth => true,
                SearchFilterType::DateModified | SearchFilterType::DateCreated => true,
                SearchFilterType::Regex => !clause.raw_pattern.is_empty() || clause.regex_invalid,
                _ => {
                    !clause.pattern.is_empty()
                        || !clause.raw_pattern.is_empty()
                        || clause.scope_filter != ClauseScopeFilter::Any
                }
            };
            if is_meaningful {
                current_group.clauses.push(clause);
            }
        }

        if !current_group.clauses.is_empty() {
            expr.or_groups.push(current_group);
        }

        expr.finalize_fast_tables();
        expr
    }

    /// 编译全部子句的零分配字节/UTF-16 预编码表与 `matchPath=true` 两遍目录位图预筛掩码。
    pub(crate) fn finalize_fast_tables(&mut self) {
        let trimmed_norm = self.normalized_query.trim();
        self.normalized_query_caseless = is_caseless_pattern(trimmed_norm);
        self.normalized_query_ascii = if trimmed_norm.is_ascii() {
            Some(trimmed_norm.as_bytes().to_vec())
        } else {
            None
        };
        self.normalized_query_utf16 = trimmed_norm.encode_utf16().collect();

        let mut next_bit: u8 = 0;
        let mut all_path_clauses_separable = true;
        let mut neg_sep_mask = 0u64;
        self.group_pos_masks.clear();
        self.group_neg_masks.clear();

        for group in &mut self.or_groups {
            let mut g_pos = 0u64;
            let mut g_neg = 0u64;
            for clause in &mut group.clauses {
                clause.compile_fast_fields();
                clause.separable_bit = None;

                let is_path_dep = clause.match_full_path
                    || matches!(
                        clause.filter_type,
                        SearchFilterType::Path
                            | SearchFilterType::Parent
                            | SearchFilterType::PathDepth
                    );
                if is_path_dep {
                    let separable_kind = matches!(
                        clause.filter_type,
                        SearchFilterType::None | SearchFilterType::Path
                    ) && !clause.has_wildcard
                        && !clause.pattern.is_empty()
                        && !clause.pattern.contains('\\')
                        && !clause.pattern.contains(':');
                    if separable_kind && next_bit < 64 {
                        let bit = next_bit;
                        next_bit += 1;
                        clause.separable_bit = Some(bit);
                        let mask = 1u64 << bit;
                        if clause.is_negated {
                            g_neg |= mask;
                            neg_sep_mask |= mask;
                        } else {
                            g_pos |= mask;
                        }
                    } else {
                        all_path_clauses_separable = false;
                    }
                }
            }
            self.group_pos_masks.push(g_pos);
            self.group_neg_masks.push(g_neg);
        }

        self.separable_clause_count = next_bit;
        self.negated_separable_mask = neg_sep_mask;
        self.fully_separable_path =
            self.requires_full_path && next_bit > 0 && all_path_clauses_separable;

        // 预提取多词相关度评分词项（用于 "chrome exe" 精准识别 chrome.exe 等多词文件名命中）
        self.rank_terms.clear();
        if let Some(first_group) = self.or_groups.first() {
            for clause in &first_group.clauses {
                if clause.is_negated || clause.has_wildcard || clause.pattern.is_empty() {
                    continue;
                }
                if matches!(
                    clause.filter_type,
                    SearchFilterType::None
                        | SearchFilterType::FileOnly
                        | SearchFilterType::Exact
                        | SearchFilterType::WholeWord
                        | SearchFilterType::StartsWith
                        | SearchFilterType::EndsWith
                        | SearchFilterType::NoPinyin
                        | SearchFilterType::CaseSensitive
                        | SearchFilterType::PinyinOnly
                ) {
                    let ascii_lower = if clause.pattern.is_ascii() {
                        Some(clause.pattern.as_bytes().to_vec())
                    } else {
                        None
                    };
                    let utf16_lower = clause.pattern.encode_utf16().collect();
                    self.rank_terms.push(RankTerm {
                        ascii_lower,
                        utf16_lower,
                    });
                }
            }
        }
    }

    /// 构造全文内容搜索计划（分离文件名/扩展名/路径/大小过滤与正文检索词）。
    pub fn build_content_plan(
        query: &str,
        implicit_content_mode: bool,
        options: SearchParseOptions,
    ) -> ContentSearchPlan {
        let parsed = Self::parse(query, options);
        if parsed.has_content_filter {
            let mut filter_expr = parsed.clone();
            filter_expr.has_content_filter = false;
            filter_expr.content_terms.clear();
            return ContentSearchPlan {
                file_filter_expr: filter_expr,
                content_terms: parsed.content_terms,
                has_explicit_content_syntax: true,
                case_sensitive: parsed.case_sensitive,
            };
        }

        if !implicit_content_mode {
            return ContentSearchPlan {
                file_filter_expr: parsed,
                content_terms: Vec::new(),
                has_explicit_content_syntax: false,
                case_sensitive: options.case_sensitive,
            };
        }

        // 隐式内容模式（searchMode = "content" / "both"）：
        // 非过滤器普通词转入 content_terms，其余过滤器（ext:/path:/size:/dm:/doc: 等）保留到 file_filter_expr。
        let mut content_terms = Vec::new();
        let mut filter_groups = Vec::new();
        for g in &parsed.or_groups {
            let mut kept = Vec::new();
            for c in &g.clauses {
                if !c.is_negated
                    && matches!(
                        c.filter_type,
                        SearchFilterType::None | SearchFilterType::CaseSensitive | SearchFilterType::NoPinyin
                    )
                    && !c.raw_pattern.is_empty()
                    && !c.has_wildcard
                {
                    content_terms.push(c.raw_pattern.clone());
                } else {
                    kept.push(c.clone());
                }
            }
            if !kept.is_empty() {
                filter_groups.push(SearchOrGroup { clauses: kept });
            }
        }

        let mut file_filter_expr = parsed.clone();
        file_filter_expr.or_groups = filter_groups;
        file_filter_expr.content_terms.clear();
        file_filter_expr.finalize_fast_tables();

        ContentSearchPlan {
            file_filter_expr,
            content_terms,
            has_explicit_content_syntax: false,
            case_sensitive: options.case_sensitive,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.or_groups.is_empty() && self.duplicate_mode == SearchDuplicateMode::None
    }

    pub fn requires_full_path(&self) -> bool {
        self.requires_full_path
    }

    pub fn needs_metadata(&self) -> bool {
        self.needs_metadata
    }

    pub fn has_content_filter(&self) -> bool {
        self.has_content_filter
    }

    pub fn has_regex_clause(&self) -> bool {
        self.has_regex_clause
    }

    pub fn duplicate_mode(&self) -> SearchDuplicateMode {
        self.duplicate_mode
    }

    pub fn has_duplicate_filter(&self) -> bool {
        self.duplicate_mode != SearchDuplicateMode::None
    }

    pub fn content_terms(&self) -> &[String] {
        &self.content_terms
    }

    pub fn or_groups(&self) -> &[SearchOrGroup] {
        &self.or_groups
    }

    pub fn raw_query(&self) -> &str {
        &self.raw_query
    }

    pub fn normalized_query(&self) -> &str {
        &self.normalized_query
    }

    /// 是否包含可用两遍乐观目录位图预筛的可分离路径子句。
    #[inline]
    pub fn has_separable_path_clauses(&self) -> bool {
        self.separable_clause_count > 0
    }

    /// 表达式的全部路径子句是否均为单段可分离（可在 0 次 `build_full_path` 下实现 100% 精确裁决）。
    #[inline]
    pub fn is_fully_separable_path(&self) -> bool {
        self.fully_separable_path
    }

    /// 所有否定可分离路径子句的位掩码并集。
    #[inline]
    pub fn negated_separable_mask(&self) -> u64 {
        self.negated_separable_mask
    }

    /// 判定当前表达式是否安全允许使用卷级增量前缀候选缓存（单一 AND 组、无否定词、无重复文件、无正则/磁盘元数据依赖）。
    pub fn can_use_incremental_prefix_cache(&self) -> bool {
        if self.or_groups.len() != 1
            || self.has_content_filter
            || self.has_regex_clause
            || self.needs_metadata
            || self.duplicate_mode != SearchDuplicateMode::None
        {
            return false;
        }
        let g = &self.or_groups[0];
        if g.clauses.is_empty() {
            return false;
        }
        g.clauses.iter().all(|c| {
            !c.is_negated
                && !c.has_wildcard
                && matches!(
                    c.filter_type,
                    SearchFilterType::None
                        | SearchFilterType::FileOnly
                        | SearchFilterType::FolderOnly
                        | SearchFilterType::Extension
                        | SearchFilterType::Drive
                        | SearchFilterType::Path
                        | SearchFilterType::CaseSensitive
                        | SearchFilterType::NoPinyin
                        | SearchFilterType::PinyinOnly
                )
        })
    }

    /// 计算卷挂载根路径（如 `C:\` 或 `\\server\share\`）对可分离路径子句命中的初始位掩码。
    pub fn compute_root_clause_mask(&self, mount_root: &str, drive_letter: Option<char>) -> u64 {
        if self.separable_clause_count == 0 {
            return 0;
        }
        let root_str = if !mount_root.is_empty() {
            mount_root.to_string()
        } else if let Some(d) = drive_letter {
            format!("{d}:\\")
        } else {
            return 0;
        };
        let mut mask = 0u64;
        let root_lower = root_str.to_lowercase();
        for group in &self.or_groups {
            for clause in &group.clauses {
                let Some(bit) = clause.separable_bit else {
                    continue;
                };
                let eff_case = clause.case_override.unwrap_or(self.case_sensitive);
                let hit = if eff_case {
                    root_str.contains(&clause.raw_pattern)
                } else {
                    root_lower.contains(&clause.pattern)
                };
                if hit {
                    mask |= 1u64 << bit;
                }
            }
        }
        mask
    }

    /// 零堆分配计算单个目录段或文件名段命中的可分离路径子句位掩码。
    #[inline]
    pub fn compute_segment_clause_mask(&self, raw_name: RawNameRef<'_>) -> u64 {
        if self.separable_clause_count == 0 || raw_name.is_empty() {
            return 0;
        }
        let mut mask = 0u64;
        for group in &self.or_groups {
            for clause in &group.clauses {
                let Some(bit) = clause.separable_bit else {
                    continue;
                };
                let eff_case = clause.case_override.unwrap_or(self.case_sensitive);
                if match_plain_literal_raw(clause, raw_name, eff_case) {
                    mask |= 1u64 << bit;
                }
            }
        }
        mask
    }

    /// 快速判定给定 `(self_mask | upper_bound_dir_mask)` 是否仍有可能满足任意一个 OR 组。
    /// 若返回 `false`，可 100% 跳过 `parent_frn` 查树与路径物化。
    #[inline]
    pub fn is_separable_mask_potentially_satisfiable(
        &self,
        self_mask: u64,
        dir_mask_upper_bound: u64,
    ) -> bool {
        let combined = self_mask | dir_mask_upper_bound;
        for idx in 0..self.group_pos_masks.len() {
            let pos = self.group_pos_masks[idx];
            let neg = self.group_neg_masks[idx];
            if (combined & pos) == pos && (self_mask & neg) == 0 {
                return true;
            }
        }
        false
    }

    /// 快速判定 `self_mask` 自身是否已满足某个 OR 组且无需检查父目录的否定子句（0 祖先查表直接命中）。
    #[inline]
    pub fn is_self_mask_sufficient_without_dir(&self, self_mask: u64) -> bool {
        for idx in 0..self.group_pos_masks.len() {
            let pos = self.group_pos_masks[idx];
            let neg = self.group_neg_masks[idx];
            if neg == 0 && (self_mask & pos) == pos {
                return true;
            }
        }
        false
    }

    /// 零堆分配全表热扫描入口（直接消费 `RawNameRef::Ascii(&[u8])` / `RawNameRef::Wide(&[u16])`）：
    /// - 当 `dir_mask_opt = Some(dir_mask)` 时，用 `dir_mask | self_mask` 精确裁决所有可分离路径子句；
    /// - 返回 `Some(true)` 表示无需完整路径即已 100% 命中，`Some(false)` 表示确定淘汰，`None` 表示需物化完整路径/磁盘元数据二次确认。
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_raw_slot(
        &self,
        raw_name: RawNameRef<'_>,
        is_directory: bool,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
        drive_letter: Option<char>,
        cached_pinyin_ascii: Option<&str>,
        dir_mask_opt: Option<u64>,
        self_sep_mask_opt: Option<u64>,
        scratch: &mut ScanScratch,
    ) -> Option<bool> {
        if self.or_groups.is_empty() {
            return Some(true);
        }
        let mut any_group_needs_slow = false;

        for group in &self.or_groups {
            let mut group_rejected = false;
            let mut group_needs_slow = false;

            for clause in &group.clauses {
                let eval = if let (Some(bit), Some(dir_mask)) = (clause.separable_bit, dir_mask_opt)
                {
                    let bit_mask = 1u64 << bit;
                    let hit = if (dir_mask & bit_mask) != 0 {
                        true
                    } else if let Some(sm) = self_sep_mask_opt {
                        (sm & bit_mask) != 0
                    } else {
                        let eff_case = clause.case_override.unwrap_or(self.case_sensitive);
                        match_plain_literal_raw(clause, raw_name, eff_case)
                    };
                    let scope_ok = match clause.scope_filter {
                        ClauseScopeFilter::FilesOnly => !is_directory,
                        ClauseScopeFilter::FoldersOnly => is_directory,
                        ClauseScopeFilter::Any => true,
                    };
                    Some(scope_ok && hit)
                } else {
                    self.eval_clause_raw(
                        clause,
                        raw_name,
                        is_directory,
                        file_size,
                        creation_time,
                        last_write_time,
                        drive_letter,
                        cached_pinyin_ascii,
                        scratch,
                    )
                };

                match eval {
                    Some(raw_hit) => {
                        let final_hit = if clause.is_negated { !raw_hit } else { raw_hit };
                        if !final_hit {
                            group_rejected = true;
                            break;
                        }
                    }
                    None => {
                        group_needs_slow = true;
                    }
                }
            }

            if !group_rejected {
                if !group_needs_slow {
                    return Some(true);
                }
                any_group_needs_slow = true;
            }
        }

        if any_group_needs_slow {
            None
        } else {
            Some(false)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_clause_raw(
        &self,
        clause: &SearchClause,
        raw_name: RawNameRef<'_>,
        is_directory: bool,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
        drive_letter: Option<char>,
        cached_pinyin_ascii: Option<&str>,
        scratch: &mut ScanScratch,
    ) -> Option<bool> {
        match clause.scope_filter {
            ClauseScopeFilter::FilesOnly if is_directory => return Some(false),
            ClauseScopeFilter::FoldersOnly if !is_directory => return Some(false),
            _ => {}
        }
        let eff_case = clause.case_override.unwrap_or(self.case_sensitive);

        match clause.filter_type {
            SearchFilterType::FileOnly => {
                if is_directory {
                    return Some(false);
                }
                if clause.pattern.is_empty() {
                    Some(true)
                } else {
                    Some(match_clause_text_raw(clause, raw_name, eff_case, scratch))
                }
            }
            SearchFilterType::FolderOnly => {
                if !is_directory {
                    return Some(false);
                }
                if clause.pattern.is_empty() {
                    Some(true)
                } else {
                    Some(match_clause_text_raw(clause, raw_name, eff_case, scratch))
                }
            }
            SearchFilterType::Extension => {
                if is_directory {
                    return Some(false);
                }
                let mut ext_buf = [0u8; 32];
                if let Some(ext_len) = raw_name.extract_ascii_ext_lower(&mut ext_buf) {
                    let ext = &ext_buf[..ext_len];
                    return Some(clause.ext_list_ascii.iter().any(|a| a.as_slice() == ext));
                }
                // 非 ASCII 或超长扩展名回退
                let name_str = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                let Some(dot) = name_str.rfind('.') else {
                    return Some(false);
                };
                if dot + 1 >= name_str.len() {
                    return Some(false);
                }
                let ext = &name_str[dot + 1..];
                let ext_l = ext.to_lowercase();
                Some(clause.ext_list.iter().any(|allowed| allowed == &ext_l))
            }
            SearchFilterType::Drive => match (drive_letter, clause.drive_letter) {
                (Some(actual), Some(want)) => Some(actual.eq_ignore_ascii_case(&want)),
                _ => None,
            },
            SearchFilterType::Path
            | SearchFilterType::Parent
            | SearchFilterType::PathDepth
            | SearchFilterType::Empty => None,
            SearchFilterType::Exact => {
                if !clause.has_wildcard {
                    return Some(match_exact_raw(clause, raw_name, eff_case));
                }
                let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                if eff_case {
                    Some(wildcard_match_case_sensitive(s, &clause.raw_pattern))
                } else {
                    scratch.lower_utf8_buf.clear();
                    for ch in s.chars() {
                        for lc in ch.to_lowercase() {
                            scratch.lower_utf8_buf.push(lc);
                        }
                    }
                    Some(wildcard_match_lower(&scratch.lower_utf8_buf, &clause.pattern))
                }
            }
            SearchFilterType::WholeWord => {
                if !match_plain_literal_raw(clause, raw_name, eff_case) {
                    return Some(false);
                }
                let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                Some(match_whole_word(s, &clause.raw_pattern, eff_case))
            }
            SearchFilterType::StartsWith => {
                Some(match_starts_with_raw(clause, raw_name, eff_case))
            }
            SearchFilterType::EndsWith => {
                if !match_plain_literal_raw(clause, raw_name, eff_case) {
                    return Some(false);
                }
                let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                scratch.lower_utf8_buf.clear();
                for ch in s.chars() {
                    for lc in ch.to_lowercase() {
                        scratch.lower_utf8_buf.push(lc);
                    }
                }
                Some(match_ends_with(s, &scratch.lower_utf8_buf, clause, eff_case))
            }
            SearchFilterType::Regex => {
                if clause.match_full_path {
                    return None;
                }
                if clause.regex_invalid {
                    return Some(false);
                }
                let Some(ref re) = clause.linear_regex else {
                    return Some(false);
                };
                match raw_name {
                    RawNameRef::Wide(units) => Some(re.is_match(units)),
                    RawNameRef::Ascii(bytes) => {
                        scratch.wide_lower.clear();
                        scratch.wide_lower.extend(bytes.iter().map(|&b| b as u16));
                        Some(re.is_match(&scratch.wide_lower))
                    }
                }
            }
            SearchFilterType::CaseSensitive => {
                Some(match_clause_text_raw(clause, raw_name, true, scratch))
            }
            SearchFilterType::PinyinOnly => {
                if clause.pattern.is_empty() {
                    return Some(true);
                }
                if match_plain_literal_raw(clause, raw_name, false) {
                    return Some(true);
                }
                if let Some(py) = cached_pinyin_ascii
                    && py.contains(&clause.pattern)
                {
                    return Some(true);
                }
                Some(match_pinyin_raw(raw_name, &clause.pattern, scratch))
            }
            SearchFilterType::NoPinyin => {
                Some(match_clause_text_raw(clause, raw_name, eff_case, scratch))
            }
            SearchFilterType::Size => {
                if is_directory {
                    return Some(false);
                }
                if file_size == 0 && last_write_time == 0 {
                    return None;
                }
                Some(eval_numeric_comparison(
                    file_size,
                    clause.size_op,
                    clause.size_bytes,
                    clause.size_max_bytes,
                ))
            }
            SearchFilterType::DateModified => {
                if !clause.has_valid_date_range {
                    return Some(false);
                }
                if last_write_time == 0 {
                    return None;
                }
                Some(
                    last_write_time >= clause.date_min_filetime
                        && last_write_time <= clause.date_max_filetime,
                )
            }
            SearchFilterType::DateCreated => {
                if !clause.has_valid_date_range {
                    return Some(false);
                }
                if creation_time == 0 {
                    return None;
                }
                Some(
                    creation_time >= clause.date_min_filetime
                        && creation_time <= clause.date_max_filetime,
                )
            }
            SearchFilterType::NameLength => {
                let len = match raw_name {
                    RawNameRef::Ascii(b) => b.len() as u64,
                    RawNameRef::Wide(w) => {
                        // BMP 字符 1:1 等于 char 计数，仅存在代理项时精确解码
                        if w.iter().any(|&u| (0xD800..=0xDFFF).contains(&u)) {
                            raw_name
                                .as_str_with_buf(&mut scratch.utf8_buf)
                                .chars()
                                .count() as u64
                        } else {
                            w.len() as u64
                        }
                    }
                };
                Some(eval_numeric_comparison(
                    len,
                    clause.size_op,
                    clause.size_bytes,
                    clause.size_max_bytes,
                ))
            }
            SearchFilterType::Content => Some(true),
            SearchFilterType::None => {
                if clause.match_full_path {
                    return None;
                }
                if match_clause_text_raw(clause, raw_name, eff_case, scratch) {
                    return Some(true);
                }
                if self.pinyin_enabled
                    && clause.case_override != Some(true)
                    && !clause.has_non_ascii
                {
                    if !clause.has_wildcard {
                        if let Some(py) = cached_pinyin_ascii
                            && py.contains(&clause.pattern)
                        {
                            return Some(true);
                        }
                        if match_pinyin_raw(raw_name, &clause.pattern, scratch) {
                            return Some(true);
                        }
                    } else if matches!(raw_name, RawNameRef::Wide(_)) {
                        let s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                        scratch.lower_utf8_buf.clear();
                        for ch in s.chars() {
                            for lc in ch.to_lowercase() {
                                scratch.lower_utf8_buf.push(lc);
                            }
                        }
                        if match_segment_with_pinyin(s, &scratch.lower_utf8_buf, &clause.pattern) {
                            return Some(true);
                        }
                    }
                }
                Some(false)
            }
        }
    }

    #[inline]
    fn calculate_multi_term_rank_ascii(&self, bytes: &[u8]) -> i32 {
        if self.rank_terms.len() < 2 {
            return 4;
        }
        // 检查所有词项均在文件名内命中
        for term in &self.rank_terms {
            let Some(ref t_ascii) = term.ascii_lower else {
                return 4;
            };
            if !ascii_contains_ignore_case(bytes, t_ascii) {
                return 4;
            }
        }
        // 检查按常见分隔符（./_/-/空格）拆段后，多词是否依次精确匹配段边界（如 "chrome exe" -> "chrome.exe"）
        let mut seg_matches = true;
        let mut seg_iter = bytes
            .split(|&b| matches!(b, b'.' | b'_' | b'-' | b' '))
            .filter(|s| !s.is_empty());
        for term in &self.rank_terms {
            let t_bytes = term.ascii_lower.as_deref().unwrap_or(&[]);
            let Some(seg) = seg_iter.next() else {
                seg_matches = false;
                break;
            };
            if seg.len() != t_bytes.len()
                || !seg
                    .iter()
                    .zip(t_bytes.iter())
                    .all(|(&a, &b)| a.to_ascii_lowercase() == b)
            {
                seg_matches = false;
                break;
            }
        }
        if seg_matches && seg_iter.next().is_none() {
            return 1;
        }
        // 检查首词是否命中文件名起始前缀
        if let Some(ref first_ascii) = self.rank_terms[0].ascii_lower
            && bytes.len() >= first_ascii.len()
            && bytes[..first_ascii.len()]
                .iter()
                .zip(first_ascii.iter())
                .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            return 2;
        }
        3
    }

    #[inline]
    fn calculate_multi_term_rank_wide(&self, units: &[u16]) -> i32 {
        if self.rank_terms.len() < 2 {
            return 4;
        }
        for term in &self.rank_terms {
            if !wide_contains_ignore_case(units, &term.utf16_lower) {
                return 4;
            }
        }
        let mut seg_matches = true;
        let mut seg_iter = units
            .split(|&u| u == b'.' as u16 || u == b'_' as u16 || u == b'-' as u16 || u == b' ' as u16)
            .filter(|s| !s.is_empty());
        for term in &self.rank_terms {
            let t_u16 = &term.utf16_lower;
            let Some(seg) = seg_iter.next() else {
                seg_matches = false;
                break;
            };
            if seg.len() != t_u16.len()
                || !seg
                    .iter()
                    .zip(t_u16.iter())
                    .all(|(&a, &b)| a == b || fast_lower_u16(a) == b)
            {
                seg_matches = false;
                break;
            }
        }
        if seg_matches && seg_iter.next().is_none() {
            return 1;
        }
        let first_u16 = &self.rank_terms[0].utf16_lower;
        if units.len() >= first_u16.len()
            && units[..first_u16.len()]
                .iter()
                .zip(first_u16.iter())
                .all(|(&a, &b)| a == b || fast_lower_u16(a) == b)
        {
            return 2;
        }
        3
    }

    /// 零堆分配计算名称匹配相关度等级（越小越靠前，0 = 精确文件名，1 = 精确主名/多词分段对齐，2 = 前缀，3 = 包含，4 = 其他）。
    #[inline]
    pub fn calculate_rank_raw(&self, raw_name: RawNameRef<'_>) -> i32 {
        if self.normalized_query_utf16.is_empty() {
            return 100;
        }
        match raw_name {
            RawNameRef::Ascii(bytes) => {
                let Some(ref q_ascii) = self.normalized_query_ascii else {
                    return 4;
                };
                let qlen = q_ascii.len();
                if bytes.len() == qlen
                    && bytes
                        .iter()
                        .zip(q_ascii.iter())
                        .all(|(&a, &b)| a.to_ascii_lowercase() == b)
                {
                    return 0;
                }
                if let Some(dot) = bytes.iter().rposition(|&b| b == b'.')
                    && dot == qlen
                    && bytes[..dot]
                        .iter()
                        .zip(q_ascii.iter())
                        .all(|(&a, &b)| a.to_ascii_lowercase() == b)
                {
                    return 1;
                }
                if bytes.len() >= qlen
                    && bytes[..qlen]
                        .iter()
                        .zip(q_ascii.iter())
                        .all(|(&a, &b)| a.to_ascii_lowercase() == b)
                {
                    return 2;
                }
                if ascii_contains_ignore_case(bytes, q_ascii) {
                    return 3;
                }
                self.calculate_multi_term_rank_ascii(bytes)
            }
            RawNameRef::Wide(units) => {
                let q_u16 = &self.normalized_query_utf16;
                let qlen = q_u16.len();
                let eq_slice = |a: &[u16], b: &[u16]| -> bool {
                    if self.normalized_query_caseless {
                        a == b
                    } else {
                        a.iter()
                            .zip(b.iter())
                            .all(|(&x, &y)| x == y || fast_lower_u16(x) == y)
                    }
                };
                if units.len() == qlen && eq_slice(units, q_u16) {
                    return 0;
                }
                if let Some(dot) = units.iter().rposition(|&u| u == b'.' as u16)
                    && dot == qlen
                    && eq_slice(&units[..dot], q_u16)
                {
                    return 1;
                }
                if units.len() >= qlen && eq_slice(&units[..qlen], q_u16) {
                    return 2;
                }
                let contains = if self.normalized_query_caseless {
                    wide_contains_exact(units, q_u16)
                } else {
                    wide_contains_ignore_case(units, q_u16)
                };
                if contains {
                    3
                } else {
                    self.calculate_multi_term_rank_wide(units)
                }
            }
        }
    }

    /// 零路径拼接快速预筛（在调用 `materialize_slot` 拼完整路径前淘汰 95%+ 不匹配记录，严格 0 假阴性）。
    #[allow(clippy::too_many_arguments)]
    pub fn quick_prefilter_name_and_meta(
        &self,
        file_name: &str,
        is_directory: bool,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
        drive_letter: Option<char>,
        cached_pinyin_ascii: Option<&str>,
    ) -> bool {
        if self.or_groups.is_empty() {
            return true;
        }
        let mut lower_name_cache: Option<String> = None;

        for group in &self.or_groups {
            let mut group_possible = true;
            for clause in &group.clauses {
                let Some(raw_hit) = self.eval_clause_prefilter(
                    clause,
                    file_name,
                    &mut lower_name_cache,
                    is_directory,
                    file_size,
                    creation_time,
                    last_write_time,
                    drive_letter,
                    cached_pinyin_ascii,
                ) else {
                    // 依赖完整路径或未水合元数据的子句：保守放行，待物化完整路径后精确裁决
                    continue;
                };
                let final_hit = if clause.is_negated { !raw_hit } else { raw_hit };
                if !final_hit {
                    group_possible = false;
                    break;
                }
            }
            if group_possible {
                return true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_clause_prefilter(
        &self,
        clause: &SearchClause,
        file_name: &str,
        lower_name_cache: &mut Option<String>,
        is_directory: bool,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
        drive_letter: Option<char>,
        cached_pinyin_ascii: Option<&str>,
    ) -> Option<bool> {
        match clause.scope_filter {
            ClauseScopeFilter::FilesOnly if is_directory => return Some(false),
            ClauseScopeFilter::FoldersOnly if !is_directory => return Some(false),
            _ => {}
        }

        let eff_case = clause.case_override.unwrap_or(self.case_sensitive);

        match clause.filter_type {
            SearchFilterType::FileOnly => {
                if is_directory {
                    return Some(false);
                }
                if clause.pattern.is_empty() {
                    Some(true)
                } else {
                    let ln = ensure_lower_cached(lower_name_cache, file_name);
                    Some(match_text_pattern(clause, file_name, ln, eff_case))
                }
            }
            SearchFilterType::FolderOnly => {
                if !is_directory {
                    return Some(false);
                }
                if clause.pattern.is_empty() {
                    Some(true)
                } else {
                    let ln = ensure_lower_cached(lower_name_cache, file_name);
                    Some(match_text_pattern(clause, file_name, ln, eff_case))
                }
            }
            SearchFilterType::Extension => {
                if is_directory {
                    return Some(false);
                }
                let Some(dot) = file_name.rfind('.') else {
                    return Some(false);
                };
                if dot + 1 >= file_name.len() {
                    return Some(false);
                }
                let ext = &file_name[dot + 1..];
                if ext.is_ascii() {
                    Some(clause.ext_list.iter().any(|allowed| allowed.eq_ignore_ascii_case(ext)))
                } else {
                    let ext_l = ext.to_lowercase();
                    Some(clause.ext_list.iter().any(|allowed| allowed == &ext_l))
                }
            }
            SearchFilterType::Drive => match (drive_letter, clause.drive_letter) {
                (Some(actual), Some(want)) => Some(actual.eq_ignore_ascii_case(&want)),
                _ => None,
            },
            SearchFilterType::Path | SearchFilterType::Parent | SearchFilterType::PathDepth | SearchFilterType::Empty => {
                None
            }
            SearchFilterType::Exact => {
                let ln = ensure_lower_cached(lower_name_cache, file_name);
                if clause.has_wildcard {
                    if eff_case {
                        Some(wildcard_match_case_sensitive(file_name, &clause.raw_pattern))
                    } else {
                        Some(wildcard_match_lower(ln, &clause.pattern))
                    }
                } else if eff_case {
                    Some(file_name == clause.raw_pattern)
                } else {
                    Some(ln == clause.pattern)
                }
            }
            SearchFilterType::WholeWord => {
                Some(match_whole_word(file_name, &clause.raw_pattern, eff_case))
            }
            SearchFilterType::StartsWith => {
                if eff_case {
                    Some(file_name.starts_with(&clause.raw_pattern))
                } else {
                    let ln = ensure_lower_cached(lower_name_cache, file_name);
                    Some(ln.starts_with(&clause.pattern))
                }
            }
            SearchFilterType::EndsWith => {
                let ln = ensure_lower_cached(lower_name_cache, file_name);
                Some(match_ends_with(file_name, ln, clause, eff_case))
            }
            SearchFilterType::Regex => {
                if clause.match_full_path {
                    return None;
                }
                if clause.regex_invalid {
                    return Some(false);
                }
                let Some(ref re) = clause.linear_regex else {
                    return Some(false);
                };
                let units: Vec<u16> = file_name.encode_utf16().collect();
                Some(re.is_match(&units))
            }
            SearchFilterType::CaseSensitive => {
                if clause.has_wildcard {
                    Some(wildcard_match_case_sensitive(file_name, &clause.raw_pattern))
                } else {
                    Some(file_name.contains(&clause.raw_pattern))
                }
            }
            SearchFilterType::PinyinOnly => {
                if clause.pattern.is_empty() {
                    return Some(true);
                }
                let ln = ensure_lower_cached(lower_name_cache, file_name);
                if ln.contains(&clause.pattern) {
                    return Some(true);
                }
                if let Some(py) = cached_pinyin_ascii
                    && py.contains(&clause.pattern)
                {
                    return Some(true);
                }
                Some(matches_pinyin_query(file_name, &clause.pattern))
            }
            SearchFilterType::NoPinyin => {
                let ln = ensure_lower_cached(lower_name_cache, file_name);
                Some(match_text_pattern(clause, file_name, ln, eff_case))
            }
            SearchFilterType::Size => {
                if is_directory {
                    return Some(false);
                }
                if file_size == 0 && last_write_time == 0 {
                    return None;
                }
                Some(eval_numeric_comparison(
                    file_size,
                    clause.size_op,
                    clause.size_bytes,
                    clause.size_max_bytes,
                ))
            }
            SearchFilterType::DateModified => {
                if !clause.has_valid_date_range {
                    return Some(false);
                }
                if last_write_time == 0 {
                    return None;
                }
                Some(
                    last_write_time >= clause.date_min_filetime
                        && last_write_time <= clause.date_max_filetime,
                )
            }
            SearchFilterType::DateCreated => {
                if !clause.has_valid_date_range {
                    return Some(false);
                }
                if creation_time == 0 {
                    return None;
                }
                Some(
                    creation_time >= clause.date_min_filetime
                        && creation_time <= clause.date_max_filetime,
                )
            }
            SearchFilterType::NameLength => {
                let len = file_name.chars().count() as u64;
                Some(eval_numeric_comparison(
                    len,
                    clause.size_op,
                    clause.size_bytes,
                    clause.size_max_bytes,
                ))
            }
            SearchFilterType::Content => Some(true),
            SearchFilterType::None => {
                if clause.match_full_path {
                    return None;
                }
                let ln = ensure_lower_cached(lower_name_cache, file_name);
                if match_text_pattern(clause, file_name, ln, eff_case) {
                    return Some(true);
                }
                if self.pinyin_enabled
                    && clause.case_override != Some(true)
                    && !clause.has_wildcard
                    && clause.pattern.is_ascii()
                {
                    if let Some(py) = cached_pinyin_ascii
                        && py.contains(&clause.pattern)
                    {
                        return Some(true);
                    }
                    if matches_pinyin_query(file_name, &clause.pattern) {
                        return Some(true);
                    }
                }
                Some(false)
            }
        }
    }

    /// 评估单条文件记录是否匹配当前表达式。
    pub fn matches_item(&self, item: &SearchResultItem, drive_letter: Option<char>) -> bool {
        if self.or_groups.is_empty() {
            return true;
        }
        let lower_name = item.file_name.to_lowercase();
        let lower_path = normalize_path_slashes_lower(&item.full_path);

        for group in &self.or_groups {
            let mut group_ok = true;
            for clause in &group.clauses {
                let raw_hit = self.eval_clause(clause, item, drive_letter, &lower_name, &lower_path);
                let final_hit = if clause.is_negated { !raw_hit } else { raw_hit };
                if !final_hit {
                    group_ok = false;
                    break;
                }
            }
            if group_ok {
                return true;
            }
        }
        false
    }

    fn eval_clause(
        &self,
        clause: &SearchClause,
        item: &SearchResultItem,
        drive_letter: Option<char>,
        lower_name: &str,
        lower_path: &str,
    ) -> bool {
        match clause.scope_filter {
            ClauseScopeFilter::FilesOnly if item.is_directory => return false,
            ClauseScopeFilter::FoldersOnly if !item.is_directory => return false,
            _ => {}
        }
        let eff_case = clause.case_override.unwrap_or(self.case_sensitive);

        match clause.filter_type {
            SearchFilterType::FileOnly => {
                if item.is_directory {
                    return false;
                }
                if clause.pattern.is_empty() {
                    true
                } else {
                    match_text_pattern(clause, &item.file_name, lower_name, eff_case)
                }
            }
            SearchFilterType::FolderOnly => {
                if !item.is_directory {
                    return false;
                }
                if clause.pattern.is_empty() {
                    true
                } else {
                    match_text_pattern(clause, &item.file_name, lower_name, eff_case)
                }
            }
            SearchFilterType::Extension => {
                if item.is_directory {
                    return false;
                }
                let Some(dot) = lower_name.rfind('.') else {
                    return false;
                };
                if dot + 1 >= lower_name.len() {
                    return false;
                }
                let ext = &lower_name[dot + 1..];
                clause.ext_list.iter().any(|allowed| allowed == ext)
            }
            SearchFilterType::Drive => match (drive_letter, clause.drive_letter) {
                (Some(actual), Some(want)) => actual.eq_ignore_ascii_case(&want),
                _ => {
                    if let Some(want) = clause.drive_letter {
                        lower_path.starts_with(&format!("{}:", want.to_ascii_lowercase()))
                    } else {
                        false
                    }
                }
            },
            SearchFilterType::Path => {
                if clause.pattern.is_empty() {
                    return true;
                }
                if eff_case {
                    let norm_path_case = item.full_path.replace('/', "\\");
                    if clause.has_wildcard {
                        wildcard_match_case_sensitive(&norm_path_case, &clause.raw_pattern)
                    } else {
                        norm_path_case.contains(&clause.raw_pattern)
                    }
                } else if clause.has_wildcard {
                    if wildcard_match_lower(lower_path, &clause.pattern) {
                        return true;
                    }
                    self.pinyin_enabled
                        && clause.case_override != Some(true)
                        && clause.pattern.is_ascii()
                        && matches_cross_slash_pinyin_path(
                            &item.full_path,
                            lower_path,
                            &clause.pattern,
                        )
                } else if lower_path.contains(&clause.pattern) {
                    true
                } else {
                    self.pinyin_enabled
                        && clause.case_override != Some(true)
                        && clause.pattern.is_ascii()
                        && matches_cross_slash_pinyin_path(
                            &item.full_path,
                            lower_path,
                            &clause.pattern,
                        )
                }
            }
            SearchFilterType::Parent => {
                let parent_dir = match lower_path.rfind('\\') {
                    Some(pos) => &lower_path[..pos],
                    None => "",
                };
                if clause.parent_drive_root_only {
                    parent_dir.eq_ignore_ascii_case(&clause.pattern)
                } else if clause.pattern.contains('\\') || clause.pattern.contains(':') {
                    parent_dir == clause.pattern
                } else {
                    let parent_leaf = match parent_dir.rfind('\\') {
                        Some(pos) => &parent_dir[pos + 1..],
                        None => parent_dir,
                    };
                    parent_leaf == clause.pattern
                }
            }
            SearchFilterType::Exact => {
                if clause.has_wildcard {
                    if eff_case {
                        wildcard_match_case_sensitive(&item.file_name, &clause.raw_pattern)
                    } else {
                        wildcard_match_lower(lower_name, &clause.pattern)
                    }
                } else if eff_case {
                    item.file_name == clause.raw_pattern
                } else {
                    lower_name == clause.pattern
                }
            }
            SearchFilterType::WholeWord => {
                match_whole_word(&item.file_name, &clause.raw_pattern, eff_case)
            }
            SearchFilterType::StartsWith => {
                if eff_case {
                    item.file_name.starts_with(&clause.raw_pattern)
                } else {
                    lower_name.starts_with(&clause.pattern)
                }
            }
            SearchFilterType::EndsWith => {
                match_ends_with(&item.file_name, lower_name, clause, eff_case)
            }
            SearchFilterType::Regex => {
                if clause.regex_invalid {
                    return false;
                }
                let Some(ref re) = clause.linear_regex else {
                    return false;
                };
                let target = if clause.match_full_path {
                    item.full_path.as_str()
                } else {
                    item.file_name.as_str()
                };
                let units: Vec<u16> = target.encode_utf16().collect();
                re.is_match(&units)
            }
            SearchFilterType::CaseSensitive => {
                if clause.has_wildcard {
                    wildcard_match_case_sensitive(&item.file_name, &clause.raw_pattern)
                } else {
                    item.file_name.contains(&clause.raw_pattern)
                }
            }
            SearchFilterType::PinyinOnly => {
                if clause.pattern.is_empty() {
                    return true;
                }
                lower_name.contains(&clause.pattern)
                    || matches_pinyin_query(&item.file_name, &clause.pattern)
            }
            SearchFilterType::NoPinyin => {
                match_text_pattern(clause, &item.file_name, lower_name, eff_case)
            }
            SearchFilterType::Size => {
                if item.is_directory {
                    return false;
                }
                eval_numeric_comparison(item.file_size, clause.size_op, clause.size_bytes, clause.size_max_bytes)
            }
            SearchFilterType::DateModified => {
                if !clause.has_valid_date_range || item.last_write_time == 0 {
                    return false;
                }
                item.last_write_time >= clause.date_min_filetime
                    && item.last_write_time <= clause.date_max_filetime
            }
            SearchFilterType::DateCreated => {
                if !clause.has_valid_date_range || item.creation_time == 0 {
                    return false;
                }
                item.creation_time >= clause.date_min_filetime
                    && item.creation_time <= clause.date_max_filetime
            }
            SearchFilterType::Empty => {
                if item.is_directory {
                    is_directory_empty_on_disk(&item.full_path)
                } else {
                    item.file_size == 0
                }
            }
            SearchFilterType::NameLength => {
                let len = item.file_name.chars().count() as u64;
                eval_numeric_comparison(len, clause.size_op, clause.size_bytes, clause.size_max_bytes)
            }
            SearchFilterType::PathDepth => {
                let depth = compute_path_depth(&item.full_path);
                eval_numeric_comparison(depth, clause.size_op, clause.size_bytes, clause.size_max_bytes)
            }
            SearchFilterType::Content => true,
            SearchFilterType::None => {
                let target_raw = if clause.match_full_path {
                    item.full_path.as_str()
                } else {
                    item.file_name.as_str()
                };
                let target_lower = if clause.match_full_path {
                    lower_path
                } else {
                    lower_name
                };
                if match_text_pattern(clause, target_raw, target_lower, eff_case) {
                    return true;
                }
                if self.pinyin_enabled
                    && clause.case_override != Some(true)
                    && !eff_case
                    && clause.pattern.is_ascii()
                {
                    if clause.match_full_path {
                        if matches_cross_slash_pinyin_path(
                            &item.full_path,
                            lower_path,
                            &clause.pattern,
                        ) {
                            return true;
                        }
                    } else if !clause.has_wildcard {
                        if matches_pinyin_query(&item.file_name, &clause.pattern) {
                            return true;
                        }
                    } else if match_segment_with_pinyin(
                        &item.file_name,
                        lower_name,
                        &clause.pattern,
                    ) {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// 计算名称匹配相关度等级（越小越靠前，0 = 精确文件名命中）。
    pub fn calculate_rank(&self, file_name: &str) -> i32 {
        if self.normalized_query.is_empty() {
            return 100;
        }
        let lower = file_name.to_lowercase();
        let q = self.normalized_query.trim();
        if lower == q {
            return 0;
        }
        let stem = match lower.rfind('.') {
            Some(dot) if dot > 0 => &lower[..dot],
            _ => lower.as_str(),
        };
        if stem == q {
            return 1;
        }
        if lower.starts_with(q) {
            return 2;
        }
        if lower.contains(q) {
            return 3;
        }
        if self.rank_terms.len() >= 2 {
            if file_name.is_ascii() {
                return self.calculate_multi_term_rank_ascii(file_name.as_bytes());
            }
            let units: Vec<u16> = file_name.encode_utf16().collect();
            return self.calculate_multi_term_rank_wide(&units);
        }
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_item(full_path: &str) -> SearchResultItem {
        let file_name = full_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(full_path)
            .to_string();
        SearchResultItem {
            full_path: full_path.to_string(),
            file_name,
            is_directory: false,
            file_size: 1024,
            ..Default::default()
        }
    }

    #[test]
    fn e2e_regression_full_cjk_pinyin_initials_and_full_pinyin_match() {
        let opts = SearchParseOptions::default();
        let target = test_item(r"C:\Temp\星云科技-采购阶梯价_20300_9ed65d.ch");

        assert_eq!(
            compute_pinyin_initials_ascii(&target.file_name),
            "xykjcgjtj203009ed65dch"
        );
        // E2E 用例精确回归断言："星云科技-采购阶梯价_20300_9ed65d.ch" 必须命中 "xykj cgjtj 20300_9ed65d"
        assert!(
            SearchExpression::parse("xykj cgjtj 20300_9ed65d", opts).matches_item(&target, Some('C'))
        );
        assert!(SearchExpression::parse("pinyin:xykj", opts).matches_item(&target, Some('C')));
        assert!(SearchExpression::parse("pinyin:cgjtj", opts).matches_item(&target, Some('C')));
        // 全拼与混合全拼+首字母
        assert!(SearchExpression::parse("xingyun caigou", opts).matches_item(&target, Some('C')));
        assert!(SearchExpression::parse("xingyunkj", opts).matches_item(&target, Some('C')));
        assert!(SearchExpression::parse("pinyin:jietijia", opts).matches_item(&target, Some('C')));
    }

    #[test]
    fn polyphonic_pinyin_initials_and_syllable_boundaries_avoid_false_positives() {
        let opts = SearchParseOptions::default();
        let music = test_item(r"D:\Media\音乐.mp3");
        assert!(SearchExpression::parse("yl", opts).matches_item(&music, Some('D')));
        assert!(SearchExpression::parse("yy", opts).matches_item(&music, Some('D')));
        assert!(SearchExpression::parse("yinle", opts).matches_item(&music, Some('D')));
        assert!(SearchExpression::parse("yinyue", opts).matches_item(&music, Some('D')));

        let bank = test_item(r"D:\Finance\银行账单.xlsx");
        assert!(SearchExpression::parse("yhzd", opts).matches_item(&bank, Some('D')));
        assert!(SearchExpression::parse("yxzd", opts).matches_item(&bank, Some('D')));

        // 超过 2 个多音字时仍能命中任意多音字组合首字母
        let multi_poly = test_item(r"D:\Docs\长乐银行.txt");
        assert!(SearchExpression::parse("clyh", opts).matches_item(&multi_poly, Some('D')));
        assert!(SearchExpression::parse("zlyh", opts).matches_item(&multi_poly, Some('D')));

        // 非音节起点的韵母片段不可误命中（避免 "wenjian" 误命中 "an"）
        let doc = test_item(r"D:\Docs\文件.txt");
        assert!(SearchExpression::parse("wj", opts).matches_item(&doc, Some('D')));
        assert!(SearchExpression::parse("wenjian", opts).matches_item(&doc, Some('D')));
        assert!(!SearchExpression::parse("an", opts).matches_item(&doc, Some('D')));
        assert!(!SearchExpression::parse("wt", opts).matches_item(&doc, Some('D')));

        // nopy: 与 pinyin_enabled=false 严格生效
        assert!(!SearchExpression::parse("nopy:yl", opts).matches_item(&music, Some('D')));
        let no_py = SearchParseOptions {
            pinyin_enabled: false,
            ..opts
        };
        assert!(!SearchExpression::parse("yl", no_py).matches_item(&music, Some('D')));
        assert!(SearchExpression::parse("pinyin:yl", no_py).matches_item(&music, Some('D')));
    }

    #[test]
    fn phase6_category_macro_suffix_prefix_distribution_and_demorgan_negation() {
        let opts = SearchParseOptions::default();

        // 1. 分类宏紧邻后缀：doc:报告 必须同时要求是文档扩展名且包含“报告”
        let report_docx = test_item(r"D:\Work\年度报告.docx");
        let report_png = test_item(r"D:\Work\年度报告.png");
        let memo_docx = test_item(r"D:\Work\备忘录.docx");
        let e_doc = SearchExpression::parse("doc:报告", opts);
        assert!(e_doc.matches_item(&report_docx, Some('D')));
        assert!(!e_doc.matches_item(&report_png, Some('D')));
        assert!(!e_doc.matches_item(&memo_docx, Some('D')));

        let e_pic = SearchExpression::parse("pic:logo", opts);
        assert!(e_pic.matches_item(&test_item(r"D:\Brand\logo_dark.png"), Some('D')));
        assert!(!e_pic.matches_item(&test_item(r"D:\Brand\logo_dark.txt"), Some('D')));

        // 2. 前缀分配：ext:<jpg|png> -> ext:jpg | ext:png
        let e_ext = SearchExpression::parse("ext:<jpg|png>", opts);
        assert!(e_ext.matches_item(&test_item(r"D:\a.jpg"), Some('D')));
        assert!(e_ext.matches_item(&test_item(r"D:\b.png"), Some('D')));
        assert!(!e_ext.matches_item(&test_item(r"D:\c.txt"), Some('D')));

        // 3. 德摩根律否定分组：!<tmp|bak> -> !tmp !bak（两者均排除）
        let e_not_or = SearchExpression::parse("!<tmp|bak>", opts);
        assert!(!e_not_or.matches_item(&test_item(r"D:\foo_tmp.txt"), Some('D')));
        assert!(!e_not_or.matches_item(&test_item(r"D:\foo_bak.txt"), Some('D')));
        assert!(e_not_or.matches_item(&test_item(r"D:\foo_ok.txt"), Some('D')));

        // 4. 德摩根律否定与分组：!<foo bar> -> !foo | !bar（仅同时含 foo 和 bar 时排除）
        let e_not_and = SearchExpression::parse("!<foo bar>", opts);
        assert!(!e_not_and.matches_item(&test_item(r"D:\foo_bar.txt"), Some('D')));
        assert!(e_not_and.matches_item(&test_item(r"D:\foo_only.txt"), Some('D')));
        assert!(e_not_and.matches_item(&test_item(r"D:\bar_only.txt"), Some('D')));

        // 5. 比较运算符保护：size:<10kb 绝不可被 <...> 分组误展开
        let mut small = test_item(r"D:\small.bin");
        small.file_size = 1024;
        let mut big = test_item(r"D:\big.bin");
        big.file_size = 50 * 1024;
        let e_size = SearchExpression::parse("size:<10kb", opts);
        assert!(e_size.needs_metadata());
        assert!(e_size.matches_item(&small, Some('D')));
        assert!(!e_size.matches_item(&big, Some('D')));
    }

    #[test]
    fn stacked_modifiers_all_aliases_and_zero_alloc_prefilter() {
        let opts = SearchParseOptions::default();
        let mut file_item = test_item(r"C:\Work\Alpha\my-engine.rs");
        file_item.creation_time = 133_500_000_000_000_000;
        file_item.last_write_time = 133_800_000_000_000_000;
        let mut dir_item = test_item(r"C:\Work\Alpha\engine");
        dir_item.is_directory = true;

        // 1. 复合修饰符堆叠：case:path: / file:ww: / path:regex: / case:regex:
        let e_cp = SearchExpression::parse(r"case:path:Work\Alpha", opts);
        assert!(e_cp.matches_item(&file_item, Some('C')));
        assert!(!SearchExpression::parse(r"case:path:work\alpha", opts).matches_item(&file_item, Some('C')));

        let e_fww = SearchExpression::parse("file:ww:engine", opts);
        assert!(e_fww.matches_item(&file_item, Some('C')));
        assert!(!e_fww.matches_item(&dir_item, Some('C')));

        let e_pr = SearchExpression::parse(r"path:regex:^C:\\Work\\Alpha", opts);
        assert!(e_pr.matches_item(&file_item, Some('C')));

        let e_cr = SearchExpression::parse("case:regex:Alpha", opts);
        assert!(!e_cr.matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("case:path:regex:Alpha", opts).matches_item(&file_item, Some('C')));

        // 2. nopath: / nocase: / nowfn: / noww: / nowildcards: / noregex: / child: / diacritics:
        let path_opts = SearchParseOptions {
            match_path: true,
            case_sensitive: true,
            ..opts
        };
        assert!(!SearchExpression::parse("nopath:Alpha", path_opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("nocase:ENGINE", path_opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("wfn:nowfn:engine", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("ww:noww:eng", opts).matches_item(&file_item, Some('C')));
        assert!(!SearchExpression::parse("nowildcards:my-*.rs", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("diacritics:nodiacritics:ascii:noascii:utf8:engine", opts)
            .matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("child:", opts).matches_item(&dir_item, Some('C')));
        assert!(!SearchExpression::parse("child:", opts).matches_item(&file_item, Some('C')));
        assert!(!SearchExpression::parse("noregex:regex:.*", opts).matches_item(&file_item, Some('C')));

        // 3. 补齐过滤别名：length: / 文件名长度: / 路径深度: / 修改时间: / 创建时间:
        assert!(SearchExpression::parse("length:12", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("文件名长度:10..15", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("路径深度:3", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("修改时间:>=2020-01-01", opts).matches_item(&file_item, Some('C')));
        assert!(SearchExpression::parse("创建时间:>=2020-01-01", opts).matches_item(&file_item, Some('C')));

        // 4. 零分配预筛无假阴性
        assert!(e_fww.quick_prefilter_name_and_meta(
            &file_item.file_name,
            false,
            file_item.file_size,
            file_item.creation_time,
            file_item.last_write_time,
            Some('C'),
            None,
        ));
        assert!(!e_fww.quick_prefilter_name_and_meta(
            &dir_item.file_name,
            true,
            0,
            0,
            0,
            Some('C'),
            None,
        ));
    }

    #[test]
    fn cross_slash_pinyin_wildcard_and_multi_term_chrome_exe_ranking() {
        let opts = SearchParseOptions::default();

        // 1. 跨斜杠目录拼音 + 通配符：*gzml*\*user* 必须命中多级子目录与直接父子路径
        let nested = test_item(r"C:\Work\工作目录\Demo\user_guide.txt");
        let direct = test_item(r"D:\工作目录\user.md");
        let wrong_order = test_item(r"C:\user\工作目录\readme.txt");

        let e_cross = SearchExpression::parse(r"*gzml*\*user*", opts);
        assert!(e_cross.matches_item(&nested, Some('C')));
        assert!(e_cross.matches_item(&direct, Some('D')));
        assert!(!e_cross.matches_item(&wrong_order, Some('C')));

        let e_path_cross = SearchExpression::parse(r"path:*gzml*\*user*", opts);
        assert!(e_path_cross.matches_item(&nested, Some('C')));
        assert!(!e_path_cross.matches_item(&wrong_order, Some('C')));

        // 禁用拼音时不走跨斜杠拼音回退
        let no_py = SearchParseOptions {
            pinyin_enabled: false,
            ..opts
        };
        assert!(!SearchExpression::parse(r"*gzml*\*user*", no_py).matches_item(&nested, Some('C')));

        // 2. 多词 "chrome exe" 排序对齐 v1.7.25：chrome.exe > chrome_setup.exe > my_chrome.exe > helper.exe
        let e_multi = SearchExpression::parse("chrome exe", opts);
        let r_exact = e_multi.calculate_rank_raw(RawNameRef::Ascii(b"chrome.exe"));
        let r_prefix = e_multi.calculate_rank_raw(RawNameRef::Ascii(b"chrome_setup.exe"));
        let r_contains = e_multi.calculate_rank_raw(RawNameRef::Ascii(b"my_chrome_tool.exe"));
        let r_other = e_multi.calculate_rank_raw(RawNameRef::Ascii(b"helper.exe"));

        assert_eq!(r_exact, 1);
        assert_eq!(r_prefix, 2);
        assert_eq!(r_contains, 3);
        assert_eq!(r_other, 4);
        assert!(r_exact < r_prefix && r_prefix < r_contains && r_contains < r_other);
        assert_eq!(e_multi.calculate_rank("chrome.exe"), 1);
    }
}
