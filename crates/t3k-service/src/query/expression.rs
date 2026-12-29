//! 搜索表达式解析与匹配引擎（22 过滤器 + 7 大分类宏 + dupe/sizedupe + 零 FFI Thompson NFA 正则核）。
//!
//! 100% 语义对齐 `SearchExpression.h/cpp` 与 `SearchCategoryMacros.h`，直接链接
//! `tools3000_content_rs::matcher::LinearUtf16Regex` 确保所有正则线性时间 O(N) 免疫 ReDoS。

use std::sync::Arc;

use tools3000_content_rs::matcher::LinearUtf16Regex;

use crate::index::exclude_store::wildcard_match_lower;
use crate::index::store::SearchResultItem;
pub use crate::query::expression_parsers::{
    compute_path_depth, compute_pinyin_initials_ascii, normalize_fullwidth_colon,
};
use crate::query::expression_parsers::{
    RawToken, eval_numeric_comparison, expand_angle_groups, is_directory_empty_on_disk,
    match_category_macro_with_suffix, match_ends_with, match_text_pattern, match_whole_word,
    matches_pinyin_query, normalize_path_slashes_lower, normalize_query_text, parse_single_token,
    split_content_terms, strip_duplicate_directive, tokenize_raw_query,
    wildcard_match_case_sensitive,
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
        }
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

/// 编译后的搜索表达式 AST。
#[derive(Debug, Clone, Default)]
pub struct SearchExpression {
    raw_query: String,
    normalized_query: String,
    or_groups: Vec<SearchOrGroup>,
    requires_full_path: bool,
    needs_metadata: bool,
    has_content_filter: bool,
    has_regex_clause: bool,
    duplicate_mode: SearchDuplicateMode,
    pinyin_enabled: bool,
    case_sensitive: bool,
    content_terms: Vec<String>,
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

        expr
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
                    wildcard_match_lower(lower_path, &clause.pattern)
                } else {
                    lower_path.contains(&clause.pattern)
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
                    && !clause.match_full_path
                    && !clause.has_wildcard
                    && clause.pattern.is_ascii()
                    && matches_pinyin_query(&item.file_name, &clause.pattern)
                {
                    return true;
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
}
