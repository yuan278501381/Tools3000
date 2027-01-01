//! 搜索查询词元遍历（`#541` 防死循环 SSOT）、快捷前缀解析与呼出默认范围策略（`#547`）。
//!
//! 严格对照原 C++ `src/search/SearchQueryConfigUtils.h` 完整移植：
//! 1. `any_query_token` / `for_each_query_token` 单一事实源 + 单调索引进度防死循环守卫，
//!    彻底免疫 `|` / `|||` / 未闭合引号等任意边界输入引发的死循环；
//! 2. 支持 `app:` / `bm:` / `b:` / `cmd:` / `set:` / `lnk:` / `content:` / `folder:` / `file:` 等
//!    快捷前缀解析（兼容全角冒号 `：` 且保护 `b:\` / `c:\` 盘符路径）；
//! 3. 完整实现 `#547` 呼出默认范围规整（`defaultCategory` + `defaultPinnedSearchId` 校验与回退）、
//!    结果类型双向对齐与两级惰性唤醒服务旁路守卫。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::constants::{
    DEFAULT_RESULT_TYPE_ORDER, MAX_DEFAULT_PINNED_SEARCH_ID_BYTES, MAX_PINNED_SEARCHES,
    WIN32_ERROR_PIPE_BUSY, WIN32_ERROR_SEM_TIMEOUT,
};

/// 快捷搜索前缀种类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryPrefixKind {
    #[default]
    All,
    App,
    Bookmark,
    Command,
    Setting,
    Shortcut,
    Content,
    FolderOnly,
    FileOnly,
}

/// 快捷前缀解析结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedQuickPrefix {
    pub kind: QueryPrefixKind,
    pub clean_query: String,
    pub explicit: bool,
}

/// 根据有效界面语言标签判定未显式配置时的默认拼音搜索开关：
/// 中文语境 (`zh-CN` / `zh-TW` / `zh-HK`) 默认开启，其余语种默认关闭防日文汉字假阳性碰撞。
pub fn default_pinyin_enabled_for_ui_language(lang_tag: &str) -> bool {
    let lower = lang_tag.trim().to_ascii_lowercase();
    lower == "zh-cn" || lower == "zh-tw" || lower == "zh-hk" || lower.starts_with("zh-")
}

/// 规范化文件扩展名令牌（去前导点与首尾空白并小写）。
pub fn normalize_extension_token(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['.', ' ', '\t'])
        .trim()
        .to_ascii_lowercase()
}

/// 合并请求侧与配置侧的全文内容禁用扩展名集合（去重、限长）。
pub fn merge_disabled_content_extensions(
    normalized_params: &Value,
    config_disabled_exts: &[String],
    max_items: usize,
) -> Vec<String> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    let mut push_ext = |raw: &str| {
        if merged.len() >= max_items {
            return;
        }
        let clean = normalize_extension_token(raw);
        if !clean.is_empty() && seen.insert(clean.clone()) {
            merged.push(clean);
        }
    };

    if let Some(arr) = normalized_params
        .get("contentDisabledExts")
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_ext(s);
            }
        }
    }
    for ext in config_disabled_exts {
        push_ext(ext);
    }
    merged
}

/// ASCII 大小写不敏感前缀匹配（零堆分配）。
#[inline]
pub fn starts_with_ignore_case_ascii(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.is_char_boundary(prefix.len())
        && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// 单一事实源查询词元遍历原语（SSOT，根治 Issue `#541`）：
/// - 跳过顶层空白与 `|` 或运算符分隔符；
/// - 保留双引号内含空白与 `|` 的完整词元（兼容未闭合引号）；
/// - 内置防御性单调索引进度守卫：无论外层或内层处于何种边界输入，单轮迭代均严格推进 `i`，
///   从结构上 100% 杜绝死循环。
pub fn any_query_token<F>(query: &str, mut predicate: F) -> bool
where
    F: FnMut(&str) -> bool,
{
    let bytes = query.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        let iter_start = i;
        while i < n && (bytes[i].is_ascii_whitespace() || bytes[i] == b'|') {
            i += 1;
        }
        if i >= n {
            break;
        }

        let token_start = i;
        let mut in_quotes = false;
        while i < n {
            let b = bytes[i];
            if b == b'"' {
                in_quotes = !in_quotes;
                i += 1;
                continue;
            }
            if !in_quotes && (b.is_ascii_whitespace() || b == b'|') {
                break;
            }
            // 安全跨过 UTF-8 多字节字符，确保切片边界始终合法
            let ch_len = query[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }

        if i > token_start && predicate(&query[token_start..i]) {
            return true;
        }
        // 防御性单调进度守卫：任何异常分支下严格推进索引
        if i <= iter_start {
            let step = query[i..].chars().next().map_or(1, char::len_utf8);
            i += step;
        }
    }
    false
}

/// 基于 `any_query_token` 派生的词元遍历器（SSOT）。
pub fn for_each_query_token<F>(query: &str, mut visitor: F)
where
    F: FnMut(&str),
{
    let _ = any_query_token(query, |token| {
        visitor(token);
        false
    });
}

/// 判定查询是否显式包含全文正文搜索语法（`content:` / `c:` / `内容:` / `文档内容:`）。
pub fn has_explicit_content_query_syntax(query: &str) -> bool {
    any_query_token(query, |raw_tok| {
        let tok = raw_tok.strip_prefix('!').unwrap_or(raw_tok);
        if tok.is_empty() {
            return false;
        }
        if starts_with_ignore_case_ascii(tok, "content:") {
            return true;
        }
        if tok.starts_with("内容:")
            || tok.starts_with("内容：")
            || tok.starts_with("文档内容:")
            || tok.starts_with("文档内容：")
        {
            return true;
        }
        if starts_with_ignore_case_ascii(tok, "c:") && tok.len() > 2 {
            let third = tok.as_bytes()[2];
            if third != b'\\' && third != b'/' {
                return true;
            }
        }
        false
    })
}

/// 判定查询是否显式请求检索 `$` 开头的 NTFS 系统元数据（如 `$Txf` / `folder:$RmMetadata` / `C:\$Extend`）。
pub fn query_requests_dollar_metadata(query: &str) -> bool {
    any_query_token(query, |raw_tok| {
        if raw_tok.is_empty() || raw_tok.starts_with('!') {
            return false;
        }
        let mut tok = raw_tok;
        while tok.len() >= 2 && tok.starts_with('"') && tok.ends_with('"') {
            tok = &tok[1..tok.len() - 1];
        }
        while !tok.is_empty() {
            let Some(colon) = tok.find(':') else {
                break;
            };
            if colon == 0 {
                break;
            }
            let b = tok.as_bytes();
            if colon == 1
                && b[0].is_ascii_alphabetic()
                && (tok.len() == 2 || b[2] == b'\\' || b[2] == b'/')
            {
                break;
            }
            tok = tok[colon + 1..].trim_start_matches('"');
        }
        if tok.is_empty() {
            return false;
        }
        tok.starts_with('$') || tok.contains(r"\$") || tok.contains("/$")
    })
}

/// 判定查询是否显式包含快捷方式筛选前缀（`lnk:` / `shortcut:` / `shortcuts:` / `快捷方式:`）。
pub fn query_has_explicit_shortcut_prefix(query: &str) -> bool {
    any_query_token(query, |raw_tok| {
        let tok = raw_tok.strip_prefix('!').unwrap_or(raw_tok);
        if tok.is_empty() {
            return false;
        }
        starts_with_ignore_case_ascii(tok, "lnk:")
            || starts_with_ignore_case_ascii(tok, "shortcut:")
            || starts_with_ignore_case_ascii(tok, "shortcuts:")
            || tok.starts_with("快捷方式:")
            || tok.starts_with("快捷方式：")
    })
}

/// 判定查询是否显式带有依赖全盘文件/正文索引服务的限定语法前缀或路径分隔符。
pub fn query_has_explicit_file_service_syntax(raw_query: &str) -> bool {
    let trimmed = raw_query.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(['\\', '/']) {
        return true;
    }
    if query_has_explicit_shortcut_prefix(trimmed) || has_explicit_content_query_syntax(trimmed) {
        return true;
    }
    const FILE_PREFIXES: &[&str] = &[
        "content:",
        "ext:",
        "folder:",
        "dir:",
        "doc:",
        "pic:",
        "img:",
        "image:",
        "audio:",
        "code:",
        "video:",
        "archive:",
        "zip:",
        "size:",
        "dm:",
        "dc:",
        "regex:",
        "r:",
        "path:",
        "file:",
        "dupe:",
        "sizedupe:",
        "namedupe:",
        "size-dupe:",
        "name-dupe:",
        "重复:",
        "同大小:",
        "重复：",
        "同大小：",
    ];
    any_query_token(trimmed, |raw_tok| {
        let tok = raw_tok.strip_prefix('!').unwrap_or(raw_tok);
        if tok.is_empty() {
            return false;
        }
        FILE_PREFIXES
            .iter()
            .any(|&pfx| starts_with_ignore_case_ascii(tok, pfx))
    })
}

/// 匹配 `<prefix>:` 或 `<prefix>：`（全角冒号），返回冒号之后的字节偏移。
pub fn match_colon_prefix_len(trimmed: &str, prefix: &str) -> Option<usize> {
    if !starts_with_ignore_case_ascii(trimmed, prefix) {
        return None;
    }
    let rest = &trimmed[prefix.len()..];
    if rest.starts_with(':') {
        return Some(prefix.len() + 1);
    }
    if rest.starts_with('：') {
        return Some(prefix.len() + '：'.len_utf8());
    }
    None
}

/// 统一快捷前缀解析（兼容全角冒号 `：` 且保护盘符路径 `b:\...` / `c:\...`）。
pub fn parse_quick_prefix(raw_query: &str) -> ParsedQuickPrefix {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return ParsedQuickPrefix {
            kind: QueryPrefixKind::All,
            clean_query: String::new(),
            explicit: false,
        };
    }

    // 优先检查多字符前缀
    let table: &[(&str, QueryPrefixKind)] = &[
        ("app", QueryPrefixKind::App),
        ("apps", QueryPrefixKind::App),
        ("bm", QueryPrefixKind::Bookmark),
        ("bookmark", QueryPrefixKind::Bookmark),
        ("cmd", QueryPrefixKind::Command),
        ("command", QueryPrefixKind::Command),
        ("settings", QueryPrefixKind::Setting),
        ("setting", QueryPrefixKind::Setting),
        ("set", QueryPrefixKind::Setting),
        ("shortcuts", QueryPrefixKind::Shortcut),
        ("shortcut", QueryPrefixKind::Shortcut),
        ("lnk", QueryPrefixKind::Shortcut),
        ("快捷方式", QueryPrefixKind::Shortcut),
        ("content", QueryPrefixKind::Content),
        ("文档内容", QueryPrefixKind::Content),
        ("内容", QueryPrefixKind::Content),
        ("folder", QueryPrefixKind::FolderOnly),
        ("dir", QueryPrefixKind::FolderOnly),
        ("file", QueryPrefixKind::FileOnly),
    ];

    for &(pfx, kind) in table {
        if let Some(off) = match_colon_prefix_len(trimmed, pfx) {
            return ParsedQuickPrefix {
                kind,
                clean_query: trimmed[off..].trim().to_string(),
                explicit: true,
            };
        }
    }

    // 单字母 `b:` / `c:` 需排除盘符路径 (`b:\...`, `c:/...`)
    if let Some(off) = match_colon_prefix_len(trimmed, "b") {
        let rest = &trimmed[off..];
        if !rest.starts_with('\\') && !rest.starts_with('/') {
            return ParsedQuickPrefix {
                kind: QueryPrefixKind::Bookmark,
                clean_query: rest.trim().to_string(),
                explicit: true,
            };
        }
    }
    if let Some(off) = match_colon_prefix_len(trimmed, "c") {
        let rest = &trimmed[off..];
        if !rest.is_empty() && !rest.starts_with('\\') && !rest.starts_with('/') {
            return ParsedQuickPrefix {
                kind: QueryPrefixKind::Content,
                clean_query: rest.trim().to_string(),
                explicit: true,
            };
        }
    }

    ParsedQuickPrefix {
        kind: QueryPrefixKind::All,
        clean_query: trimmed.to_string(),
        explicit: false,
    }
}

/// 判定管道错误是否为瞬态忙等待错误。
#[inline]
pub const fn is_pipe_transient_busy_error(win32_error: u32) -> bool {
    win32_error == WIN32_ERROR_PIPE_BUSY || win32_error == WIN32_ERROR_SEM_TIMEOUT
}

/// `#547` 规整呼出默认搜索分类 ID（非法值或 `"content"` 统一回退 `"all"`）。
pub fn normalize_default_search_category(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    const ALLOWED: &[&str] = &[
        "all", "app", "file", "folder", "bookmark", "system", "doc", "image", "video", "audio",
        "code", "archive", "shortcut",
    ];
    if ALLOWED.contains(&lower.as_str()) {
        lower
    } else {
        "all".to_string()
    }
}

/// `#547` 规整呼出默认「常用搜索」ID（去空白、限长 128 字节）。
pub fn normalize_default_pinned_search_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DEFAULT_PINNED_SEARCH_ID_BYTES {
        return String::new();
    }
    trimmed.to_string()
}

/// `#547` 校验并返回当前有效的默认「常用搜索」ID（仅当存在于 `pinnedSearches` 中时有效）。
pub fn resolve_effective_default_pinned_search_id(
    raw_id: &str,
    pinned_searches: &Value,
) -> String {
    let clean = normalize_default_pinned_search_id(raw_id);
    if clean.is_empty() {
        return String::new();
    }
    let Some(arr) = pinned_searches.as_array() else {
        return String::new();
    };
    for item in arr {
        if item
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id == clean)
        {
            return clean;
        }
    }
    String::new()
}

/// 规整并截断置顶搜索条目数组（默认上限 48 条，剔除空查询且无目录限定的无效项）。
pub fn sanitize_pinned_searches_json(raw: &Value, max_items: usize) -> Value {
    let Some(arr) = raw.as_array() else {
        return Value::Array(Vec::new());
    };
    let mut out = Vec::new();
    for item in arr {
        if out.len() >= max_items {
            break;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let q = obj
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let scope = obj
            .get("folderScope")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if q.is_empty() && scope.is_empty() {
            continue;
        }
        out.push(item.clone());
    }
    Value::Array(out)
}

/// 规整不参与综合混排的结果类型集合（白名单校验并去重）。
pub fn normalize_disabled_result_types(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = raw.as_array() {
        for item in arr {
            let Some(s) = item.as_str() else {
                continue;
            };
            let lower = s.trim().to_ascii_lowercase();
            if DEFAULT_RESULT_TYPE_ORDER.contains(&lower.as_str()) && seen.insert(lower.clone()) {
                out.push(lower);
            }
        }
    }
    out
}

/// 规整 7 类结果来源优先级配置（白名单校验、去重并自动补齐缺失项）。
pub fn normalize_result_type_order(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = raw.as_array() {
        for item in arr {
            let Some(s) = item.as_str() else {
                continue;
            };
            let lower = s.trim().to_ascii_lowercase();
            if DEFAULT_RESULT_TYPE_ORDER.contains(&lower.as_str()) && seen.insert(lower.clone()) {
                out.push(lower);
            }
        }
    }
    for &def in &DEFAULT_RESULT_TYPE_ORDER {
        if seen.insert(def.to_string()) {
            out.push(def.to_string());
        }
    }
    out
}

/// 结果类型开关双向同步当前态。
#[derive(Debug, Clone, PartialEq)]
pub struct ResultTypeSyncState {
    pub disabled_result_types: Vec<String>,
    pub include_bookmarks: bool,
    pub enable_apps_and_commands: bool,
    pub web_search: Value,
}

impl Default for ResultTypeSyncState {
    fn default() -> Self {
        Self {
            disabled_result_types: Vec::new(),
            include_bookmarks: true,
            enable_apps_and_commands: true,
            web_search: json!({ "enabled": true, "showInResults": true }),
        }
    }
}

/// 结果类型开关双向同步补丁。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultTypeSyncPatch {
    pub disabled_result_types: Option<Vec<String>>,
    pub include_bookmarks: Option<bool>,
    pub enable_apps_and_commands: Option<bool>,
    pub web_search: Option<Value>,
}

/// 单一事实源双向对齐：`includeBookmarks` / `enableAppsAndCommands` / `webSearch` 与 `disabledResultTypes`。
pub fn reconcile_search_result_type_settings(
    current: &ResultTypeSyncState,
    params: &Value,
    sanitized_incoming_web_search: Option<&Value>,
) -> ResultTypeSyncPatch {
    let mut out = ResultTypeSyncPatch::default();
    let Some(obj) = params.as_object() else {
        return out;
    };

    let req_has_disabled = obj
        .get("disabledResultTypes")
        .is_some_and(Value::is_array);
    let req_bookmarks = obj.get("includeBookmarks").and_then(Value::as_bool);
    let req_apps_cmds = obj.get("enableAppsAndCommands").and_then(Value::as_bool);
    let req_web = obj.get("webSearch").and_then(Value::as_object);
    let req_web_has_toggle = req_web.is_some_and(|w| {
        w.contains_key("enabled") || w.contains_key("showInResults")
    });

    let mut next_disabled = if req_has_disabled {
        normalize_disabled_result_types(&obj["disabledResultTypes"])
    } else {
        normalize_disabled_result_types(&json!(current.disabled_result_types))
    };

    let contains_type = |list: &[String], id: &str| list.iter().any(|t| t == id);
    let add_type = |list: &mut Vec<String>, id: &str| {
        if !list.iter().any(|t| t == id) {
            list.push(id.to_string());
        }
    };
    let remove_type = |list: &mut Vec<String>, id: &str| {
        list.retain(|t| t != id);
    };

    if req_has_disabled {
        let bm = req_bookmarks.unwrap_or_else(|| !contains_type(&next_disabled, "bookmark"));
        let ac = req_apps_cmds.unwrap_or_else(|| {
            !(contains_type(&next_disabled, "app") && contains_type(&next_disabled, "command"))
        });
        out.disabled_result_types = Some(next_disabled.clone());
        out.include_bookmarks = Some(bm);
        out.enable_apps_and_commands = Some(ac);

        if let Some(ws) = sanitized_incoming_web_search {
            out.web_search = Some(ws.clone());
        } else if current.web_search.is_object() {
            let cur_enabled = current
                .web_search
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let cur_show = current
                .web_search
                .get("showInResults")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let web_disabled = contains_type(&next_disabled, "web");
            if !web_disabled && cur_enabled && !cur_show {
                let mut ws = current.web_search.clone();
                ws["showInResults"] = Value::Bool(true);
                out.web_search = Some(ws);
            } else if web_disabled && cur_enabled && cur_show {
                let mut ws = current.web_search.clone();
                ws["showInResults"] = Value::Bool(false);
                out.web_search = Some(ws);
            }
        }
        return out;
    }

    let mut disabled_mutated = false;
    if let Some(bm) = req_bookmarks {
        out.include_bookmarks = Some(bm);
        if bm {
            remove_type(&mut next_disabled, "bookmark");
        } else {
            add_type(&mut next_disabled, "bookmark");
        }
        disabled_mutated = true;
    }
    if let Some(ac) = req_apps_cmds {
        out.enable_apps_and_commands = Some(ac);
        if ac {
            remove_type(&mut next_disabled, "app");
            remove_type(&mut next_disabled, "command");
        } else {
            add_type(&mut next_disabled, "app");
            add_type(&mut next_disabled, "command");
        }
        disabled_mutated = true;
    }
    if let Some(ws) = sanitized_incoming_web_search {
        out.web_search = Some(ws.clone());
        if req_web_has_toggle {
            let web_active = ws.get("enabled").and_then(Value::as_bool).unwrap_or(true)
                && ws
                    .get("showInResults")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
            if web_active {
                remove_type(&mut next_disabled, "web");
            } else {
                add_type(&mut next_disabled, "web");
            }
            disabled_mutated = true;
        }
    }
    if disabled_mutated {
        out.disabled_result_types = Some(next_disabled);
    }
    out
}

/// 视口过滤位与最大命中数选项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportFilterOptions {
    pub exclude_folders: bool,
    pub exclude_files: bool,
    pub exclude_shortcuts: bool,
    pub max_results: usize,
}

/// 解析 `openViewport` 的文件/文件夹/快捷方式过滤位与最大命中封顶。
pub fn resolve_viewport_filter_options(
    req: &Value,
    config_disabled_result_types: &[String],
    config_max_results: usize,
) -> ViewportFilterOptions {
    let disabled_list = req
        .get("disabledResultTypes")
        .filter(|v| v.is_array())
        .map(normalize_disabled_result_types)
        .unwrap_or_else(|| normalize_disabled_result_types(&json!(config_disabled_result_types)));

    let dis_folder = disabled_list.iter().any(|t| t == "folder");
    let dis_file = disabled_list.iter().any(|t| t == "file");
    let dis_shortcut = disabled_list.iter().any(|t| t == "shortcut");

    let mut opts = ViewportFilterOptions {
        exclude_folders: req
            .get("excludeFolders")
            .and_then(Value::as_bool)
            .unwrap_or(dis_folder),
        exclude_files: req
            .get("excludeFiles")
            .and_then(Value::as_bool)
            .unwrap_or(dis_file),
        exclude_shortcuts: req
            .get("excludeShortcuts")
            .and_then(Value::as_bool)
            .unwrap_or(dis_shortcut),
        max_results: req
            .get("maxResults")
            .and_then(Value::as_u64)
            .map(|v| v.min(usize::MAX as u64) as usize)
            .unwrap_or(config_max_results),
    };

    if let Some(q) = req.get("query").and_then(Value::as_str)
        && query_has_explicit_shortcut_prefix(q)
    {
        opts.exclude_shortcuts = false;
    }
    opts
}

/// 两级惰性唤醒服务旁路硬守卫：当用户同时关闭「文件夹」与「文件」且无目录作用域、
/// 无显式文件/全文/快捷方式限定语法时，进程内 0ms 本地融合返回，绝不拉起搜索服务。
pub fn should_bypass_file_service_for_viewport(
    opts: &ViewportFilterOptions,
    query: &str,
    has_folder_scope: bool,
) -> bool {
    opts.exclude_folders
        && opts.exclude_files
        && !has_folder_scope
        && !query_has_explicit_file_service_syntax(query)
}

/// 搜索索引库规模分级（0: 空, 1: <50万, 2: <200万, 3: >=200万）。
#[inline]
pub const fn search_db_scale_tier(total_records: u64) -> u8 {
    if total_records == 0 {
        0
    } else if total_records < 500_000 {
        1
    } else if total_records < 2_000_000 {
        2
    } else {
        3
    }
}

/// 使用默认上限（48 条）规整置顶搜索数组。
pub fn sanitize_pinned_searches_default(raw: &Value) -> Value {
    sanitize_pinned_searches_json(raw, MAX_PINNED_SEARCHES)
}

/// 4 大文档内容格式分类开关与默认后缀映射（1:1 对齐 `v1.7.25`）。
pub const CONTENT_CATEGORY_EXT_GROUPS: &[(&str, &[&str])] = &[
    (
        "contentCategory_doc",
        &[
            "docx", "xlsx", "pptx", "pdf", "doc", "xls", "ppt", "wps", "et", "dps", "odt", "ods",
            "odp", "epub", "ofd", "rtf", "txt", "md", "markdown", "csv", "tsv", "eml",
        ],
    ),
    (
        "contentCategory_code",
        &[
            "rs", "c", "h", "cpp", "hpp", "cs", "go", "java", "kt", "py", "js", "jsx", "ts", "tsx",
            "vue", "svelte", "html", "htm", "css", "scss", "json", "yaml", "yml", "toml", "xml",
            "sql", "sh", "ps1", "bat", "cmd", "lua", "php", "rb", "ini", "cfg", "conf", "log",
        ],
    ),
    ("contentCategory_design", &["svg", "xaml", "plist", "ch", "pld"]),
    ("contentCategory_archive", &["zip", "7z", "rar", "tar", "gz"]),
];

/// 为发往 `Tools3000_Service.exe` 的查询统一合并配置中的排除路径、文件规则、
/// 自定义内容扩展名与禁用内容扩展名（含设置页 4 大内容格式开关降级兼容，1:1 对齐 `v1.7.25`）。
#[allow(clippy::too_many_arguments)]
pub fn apply_service_query_config_defaults_raw(
    obj: &mut serde_json::Map<String, Value>,
    custom_content_formats: &[String],
    disabled_content_formats: &[String],
    disabled_content_exts: &[String],
    custom_excluded_paths: &[String],
    custom_excluded_file_patterns: &[String],
    extra_fields: &serde_json::Map<String, Value>,
    expand_env: impl Fn(&str) -> String,
) {
    if !obj.contains_key("contentCustomExts") {
        let mut custom = Vec::new();
        let mut seen = HashSet::new();
        for ext in custom_content_formats {
            let clean = normalize_extension_token(ext);
            if !clean.is_empty() && seen.insert(clean.clone()) {
                custom.push(clean);
            }
        }
        if let Some(arr) = extra_fields
            .get("contentExtensions")
            .and_then(Value::as_array)
        {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let clean = normalize_extension_token(s);
                    if !clean.is_empty() && seen.insert(clean.clone()) {
                        custom.push(clean);
                    }
                }
            }
        }
        if !custom.is_empty() {
            obj.insert("contentCustomExts".to_string(), json!(custom));
        }
    }

    let mut cfg_disabled = disabled_content_formats.to_vec();
    for ext in disabled_content_exts {
        if !cfg_disabled.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            cfg_disabled.push(ext.clone());
        }
    }
    for &(cat_key, exts) in CONTENT_CATEGORY_EXT_GROUPS {
        if extra_fields.get(cat_key).and_then(Value::as_bool) == Some(false) {
            for &ext in exts {
                cfg_disabled.push(ext.to_string());
            }
        }
    }
    let req_view = Value::Object(obj.clone());
    let merged_disabled = merge_disabled_content_extensions(&req_view, &cfg_disabled, 128);
    if !merged_disabled.is_empty() || obj.contains_key("contentDisabledExts") {
        obj.insert("contentDisabledExts".to_string(), json!(merged_disabled));
    }

    if !custom_excluded_paths.is_empty() || !custom_excluded_file_patterns.is_empty() {
        let mut merged_ex: Vec<String> = obj
            .get("excludes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut seen_ex: HashSet<String> =
            merged_ex.iter().map(|s| s.to_ascii_lowercase()).collect();
        for p in custom_excluded_paths
            .iter()
            .chain(custom_excluded_file_patterns.iter())
        {
            let expanded = expand_env(p);
            if !expanded.trim().is_empty() && seen_ex.insert(expanded.to_ascii_lowercase()) {
                merged_ex.push(expanded);
            }
        }
        obj.insert("excludes".to_string(), json!(merged_ex));
    }
}

/// 归整 `search.query` 服务响应：为每条结果补齐 `resultType`，仅在非纯全文首片融合本地项并去重。
pub fn finalize_service_query_response(
    svc_resp: &mut Value,
    qid: u64,
    allow_start_service: bool,
    is_content_only: bool,
    req_cursor: u64,
    local_hits: Vec<Value>,
) {
    let is_init = svc_resp
        .get("initializing")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || svc_resp
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("starting"));
    let is_cancelled = svc_resp
        .get("cancelled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(obj) = svc_resp.as_object_mut() else {
        return;
    };
    let mut service_rows: Vec<Value> = obj
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for row in &mut service_rows {
        if let Some(ro) = row.as_object_mut() {
            let is_dir = ro
                .get("isDirectory")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ro.entry("resultType".to_string())
                .or_insert_with(|| json!(if is_dir { "folder" } else { "file" }));
        }
    }

    let final_rows = if !is_content_only && req_cursor == 0 && !is_cancelled && !local_hits.is_empty() {
        let mut merged = local_hits;
        let mut seen_paths: HashSet<String> = merged
            .iter()
            .filter_map(|v| {
                v.get("path")
                    .and_then(Value::as_str)
                    .map(|s| s.to_ascii_lowercase())
            })
            .collect();
        for row in service_rows {
            let dup = row
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| !seen_paths.insert(p.to_ascii_lowercase()));
            if !dup {
                merged.push(row);
            }
        }
        merged
    } else {
        service_rows
    };

    let status_str = if is_cancelled {
        "cancelled"
    } else if is_init {
        "starting"
    } else {
        "ready"
    };
    obj.insert("status".to_string(), json!(status_str));
    obj.insert("available".to_string(), json!(!is_init && !is_cancelled));
    obj.insert("serviceTriggered".to_string(), json!(allow_start_service));
    obj.entry("queryId".to_string()).or_insert_with(|| json!(qid));
    obj.insert("results".to_string(), Value::Array(final_rows));
}
