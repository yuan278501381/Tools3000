// ─────────────────────────────────────────────────────────────────────────────
// search/query_pipeline/mod.rs — 检索辅助纯函数与管线子模块聚合
// ─────────────────────────────────────────────────────────────────────────────

mod async_pump;
mod execution;

use super::*;
pub(in crate::views::search) use super::query_guards::*;

pub(in crate::views::search) fn is_recordable_search_query(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with(':') && has_search_scope_prefix(trimmed) {
        return false;
    }
    trimmed.chars().count() >= 2 || trimmed.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

pub(in crate::views::search) fn extract_dot_extension_lower(value: &str) -> String {
    let clean = value.replace('/', "\\");
    let base = clean.rsplit('\\').next().unwrap_or(&clean);
    if let Some(pos) = base.rfind('.')
        && pos > 0 {
            return base[pos..].to_ascii_lowercase();
        }
    String::new()
}

pub(in crate::views::search) fn is_per_instance_icon_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".exe"
            | ".lnk"
            | ".ico"
            | ".cur"
            | ".ani"
            | ".scr"
            | ".cpl"
            | ".msc"
            | ".appref-ms"
            | ".url"
    )
}

pub(in crate::views::search) fn resolve_icon_request_fields(
    name: &str,
    path: &str,
    is_dir: bool,
    result_type: &str,
    browser_source: Option<&str>,
) -> (String, String, Option<String>) {
    if is_dir {
        return ("::dir::".into(), String::new(), None);
    }
    if result_type == "bookmark" && !path.is_empty() {
        let host_key = if let Some(scheme_pos) = path.find("://") {
            let rest = &path[scheme_pos + 3..];
            let host = rest.split('/').next().unwrap_or(rest);
            format!("{}://{}/", &path[..scheme_pos], host).to_ascii_lowercase()
        } else {
            path.to_ascii_lowercase()
        };
        let btag = browser_source.unwrap_or("").to_ascii_lowercase();
        return (
            format!("bm:{btag}:{host_key}"),
            String::new(),
            Some(path.to_string()),
        );
    }
    if result_type == "command" && !path.is_empty() {
        return (
            format!("cmd:{}", path.to_ascii_lowercase()),
            String::new(),
            Some(path.to_string()),
        );
    }
    let name_ext = extract_dot_extension_lower(name);
    let path_ext = extract_dot_extension_lower(path);
    let ext = if !name_ext.is_empty() { name_ext } else { path_ext };

    if result_type == "app" && !path.is_empty() {
        let norm_path = path.replace('/', "\\").to_ascii_lowercase();
        let is_shell = norm_path.starts_with("shell:appsfolder\\");
        let resolved_ext = if !is_shell && !ext.is_empty() && !ext.contains('!') && ext.len() <= 12
        {
            ext
        } else {
            ".exe".into()
        };
        return (
            format!("path:{norm_path}"),
            resolved_ext,
            Some(path.to_string()),
        );
    }
    if !path.is_empty() && is_per_instance_icon_ext(&ext) {
        let norm_path = path.replace('/', "\\").to_ascii_lowercase();
        return (format!("path:{norm_path}"), ext, Some(path.to_string()));
    }
    let cache_key = if ext.is_empty() {
        "ext:__none__".into()
    } else {
        ext.clone()
    };
    (cache_key, ext, None)
}

pub(in crate::views::search) fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
    let path = v
        .get("path")
        .or_else(|| v.get("fullPath"))
        .and_then(Value::as_str)?
        .to_string();
    let pb = PathBuf::from(&path);
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            pb.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
    let result_type = v
        .get("resultType")
        .and_then(Value::as_str)
        .unwrap_or("file")
        .to_string();
    let is_dir = v
        .get("isDir")
        .or_else(|| v.get("isDirectory"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let browser_source = v
        .get("browserSource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let bookmark_folder = v
        .get("bookmarkFolder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let command_hint = v
        .get("commandHint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let icon_hint = v
        .get("iconHint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let is_system_setting = v
        .get("isSystemSetting")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || path.to_ascii_lowercase().starts_with("ms-settings:");

    let parent_dir = if result_type == "bookmark" {
        v.get("bookmarkFolder")
            .or_else(|| v.get("browserSource"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| path.clone())
    } else if result_type == "command" {
        command_hint
            .clone()
            .unwrap_or_else(|| {
                if is_system_setting {
                    i18n::tr_zh_str("Windows 系统设置")
                } else {
                    i18n::tr_zh_str("Windows 系统命令")
                }
            })
    } else {
        pb.parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    };

    let size_bytes = parse_u64_field(v, "size");
    let last_write_time = parse_u64_field(v, "lastWriteTime");
    let creation_time = parse_u64_field(v, "creationTime");
    let last_access_time = parse_u64_field(v, "lastAccessTime");
    let attributes = parse_u64_field(v, "attributes") as u32;

    let modified_label = format_windows_filetime_local(last_write_time)
        .or_else(|| {
            v.get("modifiedTime")
                .or_else(|| v.get("mtime"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
        .unwrap_or_else(|| match result_type.as_str() {
            "app" => i18n::tr_zh_str("本地应用"),
            "shortcut" => i18n::tr_zh_str("快捷方式"),
            "bookmark" => browser_source
                .as_deref()
                .map(|b| i18n::tr_zh_fmt_str("{{browser}} 书签", &[("browser", b)]))
                .unwrap_or_else(|| i18n::tr_zh_str("浏览器书签")),
            "command" if is_system_setting => i18n::tr_zh_str("系统设置"),
            "command" => i18n::tr_zh_str("系统命令"),
            _ => "—".into(),
        });

    let created_label = format_windows_filetime_local(creation_time).unwrap_or_else(|| "—".into());
    let accessed_label =
        format_windows_filetime_local(last_access_time).unwrap_or_else(|| "—".into());

    let snippets: Vec<ContentSnippet> = v
        .get("snippets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let content = s
                        .get("lineContent")
                        .and_then(Value::as_str)
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())?;
                    let line_number = parse_u64_field(s, "lineNumber").max(1);
                    Some(ContentSnippet {
                        line_number,
                        line_content: content,
                    })
                })
                .take(MAX_SNIPPETS_PER_HIT)
                .collect()
        })
        .unwrap_or_default();

    let category = match result_type.as_str() {
        "app" => "app",
        "command" => "command",
        "shortcut" => "shortcut",
        "bookmark" => "bookmark",
        _ => visual_category_for_ext(&name, is_dir),
    };
    let ext_label = match result_type.as_str() {
        "app" => "APP".into(),
        "shortcut" => pb
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .unwrap_or_else(|| "LNK".into()),
        "bookmark" => browser_source
            .as_deref()
            .map(|b| b.to_ascii_uppercase())
            .unwrap_or_else(|| "URL".into()),
        "command" if is_system_setting => i18n::tr_zh_str("设置"),
        "command" => i18n::tr_zh_str("命令"),
        _ if is_dir => "DIR".into(),
        _ => pb
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .unwrap_or_else(|| "FILE".into()),
    };

    let run_count = parse_u64_field(v, "runCount");
    let top_hit_pinned = v
        .get("topHitPinned")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pinned_keyword_match = v
        .get("pinnedKeywordMatch")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let matched_keyword = v
        .get("matchedKeyword")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let launch_args = v
        .get("launchArgs")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let match_rank = v
        .get("matchRank")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX);
    let content_relevance_tier = v.get("contentRelevanceTier").and_then(Value::as_i64);
    let content_relevance_score = v
        .get("contentRelevanceScore")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);

    let (icon_cache_key, icon_ext, icon_request_path) = resolve_icon_request_fields(
        &name,
        &path,
        is_dir,
        &result_type,
        browser_source.as_deref(),
    );

    Some(SearchHit {
        name,
        path,
        parent_dir,
        is_dir,
        size_bytes,
        last_write_time,
        creation_time,
        last_access_time,
        modified_label,
        created_label,
        accessed_label,
        attributes,
        category,
        result_type,
        ext_label,
        browser_source,
        bookmark_folder,
        command_hint,
        icon_hint,
        is_system_setting,
        run_count,
        top_hit_pinned,
        pinned_keyword_match,
        matched_keyword,
        launch_args,
        match_rank,
        content_relevance_tier,
        content_relevance_score,
        snippets,
        icon_cache_key,
        icon_ext,
        icon_request_path,
    })
}

pub(in crate::views::search) fn sort_hits(
    hits: &mut [SearchHit],
    sort_field: &str,
    sort_direction: &str,
    prop_cache: &ViewportPropertyCache,
) {
    sort_hits_by_field(hits, sort_field, sort_direction, prop_cache);
}

pub(in crate::views::search) fn sort_progressive_content_hits(hits: &mut [SearchHit]) {
    if hits.len() <= 1 {
        return;
    }
    hits.sort_by(|a, b| {
        b.top_hit_pinned
            .cmp(&a.top_hit_pinned)
            .then_with(|| match (a.content_relevance_tier, b.content_relevance_tier) {
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(ta), Some(tb)) => ta.cmp(&tb).then_with(|| {
                    b.content_relevance_score
                        .partial_cmp(&a.content_relevance_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                }),
                (None, None) => std::cmp::Ordering::Equal,
            })
    });
}

pub(in crate::views::search) fn escape_csv_cell(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

pub(in crate::views::search) fn build_results_csv_utf8_bom(
    hits: &[SearchHit],
    visible_cols: &[TableColId],
    prop_cache: &ViewportPropertyCache,
) -> String {
    let cols: Vec<TableColId> = if visible_cols.is_empty() {
        search_table::default_visible_col_ids()
    } else {
        visible_cols.to_vec()
    };
    let mut out = String::from("\u{FEFF}");
    let header_row = cols
        .iter()
        .map(|c| escape_csv_cell(&c.label_zh()))
        .collect::<Vec<_>>()
        .join(",");
    out.push_str(&header_row);
    out.push_str("\r\n");
    for h in hits {
        let row = cols
            .iter()
            .map(|c| {
                let txt = resolve_any_column_text(c, h, prop_cache);
                escape_csv_cell(if txt == "—" { "" } else { &txt })
            })
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&row);
        out.push_str("\r\n");
    }
    out
}

pub(in crate::views::search) fn standalone_local_scan(
    query: &str,
    folder_scope: Option<&str>,
    category: &str,
    limit: usize,
) -> Vec<SearchHit> {
    let stripped = query
        .trim()
        .strip_prefix("app:")
        .or_else(|| query.trim().strip_prefix("b:"))
        .or_else(|| query.trim().strip_prefix("lnk:"))
        .or_else(|| query.trim().strip_prefix("shortcut:"))
        .or_else(|| query.trim().strip_prefix("content:"))
        .or_else(|| query.trim().strip_prefix("folder:"))
        .or_else(|| query.trim().strip_prefix("doc:"))
        .or_else(|| query.trim().strip_prefix("pic:"))
        .or_else(|| query.trim().strip_prefix("code:"))
        .or_else(|| query.trim().strip_prefix("video:"))
        .or_else(|| query.trim().strip_prefix("audio:"))
        .or_else(|| query.trim().strip_prefix("archive:"))
        .unwrap_or(query);
    let tokens = tokenize_search_query(stripped);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(scope) = folder_scope {
        roots.push(PathBuf::from(scope));
    } else {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let base = PathBuf::from(profile);
            roots.push(base.join("Desktop"));
            roots.push(base.join("Downloads"));
            roots.push(base.join("Documents"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
    }

    let mut hits = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if hits.len() >= limit || visited > 6000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if hits.len() >= limit || visited > 6000 {
                break;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build"
            {
                continue;
            }
            let path = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            if is_dir && depth < 3 {
                stack.push((path.clone(), depth + 1));
            }
            let cat = visual_category_for_ext(&name, is_dir);
            if category != "all" && category != "content" && cat != category {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let path_lower = path_str.to_lowercase();
            let matched = tokens.is_empty() || tokens.iter().all(|tok| path_lower.contains(tok));
            if matched {
                let parent_dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let ext_label = if is_dir {
                    "DIR".into()
                } else {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| "FILE".into())
                };
                let (last_write_time, modified_label) = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|st| st.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| {
                        let ft = FILETIME_UNIX_EPOCH_TICKS
                            + d.as_secs().saturating_mul(FILETIME_TICKS_PER_SEC);
                        (
                            ft,
                            format_windows_filetime_local(ft)
                                .unwrap_or_else(|| i18n::tr_zh_str("本地目录")),
                        )
                    })
                    .unwrap_or_else(|| (0, i18n::tr_zh_str("本地目录")));
                let (icon_cache_key, icon_ext, icon_request_path) =
                    resolve_icon_request_fields(&name, &path_str, is_dir, "file", None);
                hits.push(SearchHit {
                    name,
                    path: path_str,
                    parent_dir,
                    is_dir,
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    last_write_time,
                    creation_time: 0,
                    last_access_time: 0,
                    modified_label,
                    created_label: "—".into(),
                    accessed_label: "—".into(),
                    attributes: if is_dir { 0x10 } else { 0x20 },
                    category: cat,
                    result_type: "file".into(),
                    ext_label,
                    browser_source: None,
                    bookmark_folder: None,
                    command_hint: None,
                    icon_hint: None,
                    is_system_setting: false,
                    run_count: 0,
                    top_hit_pinned: false,
                    pinned_keyword_match: false,
                    matched_keyword: None,
                    launch_args: None,
                    match_rank: 0,
                    content_relevance_tier: None,
                    content_relevance_score: 0.0,
                    snippets: Vec::new(),
                    icon_cache_key,
                    icon_ext,
                    icon_request_path,
                });
            }
        }
    }
    hits
}

pub(in crate::views::search) fn apply_local_window_topmost(pinned: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    if let Some(hwnd) = find_own_window_by_title(SEARCH_WINDOW_TITLE) {
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub(in crate::views::search) fn notify_search_window_shown_only() {
    if !is_ipc_connected() {
        return;
    }
    // 两级惰性唤醒：窗口显式展示仅上报 windowShown 预热进程内应用索引，绝不盲目拉起全盘 MFT 服务
    call_rpc_fire_and_forget("search", "search.windowShown", json!({}));
}

pub(in crate::views::search) fn request_search_service_warmup() {
    if !is_ipc_connected() {
        return;
    }
    // 严格遵守 DEMAND_START：先置显式展示标记再按需预热索引服务
    call_rpc("search", "search.windowShown", json!({}), |_| {
        call_rpc("search", "search.warmup", json!({}), |_| {});
    });
}

pub(in crate::views::search) fn matches_preview_shortcut(shortcut: &str, key: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut need_ctrl = false;
    let mut need_alt = false;
    let mut need_shift = false;
    let mut target_key = "";
    for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        if part.eq_ignore_ascii_case("ctrl") || part.eq_ignore_ascii_case("control") {
            need_ctrl = true;
        } else if part.eq_ignore_ascii_case("alt") {
            need_alt = true;
        } else if part.eq_ignore_ascii_case("shift") {
            need_shift = true;
        } else {
            target_key = part;
        }
    }
    if target_key.is_empty() {
        return false;
    }
    let norm_key = if target_key.eq_ignore_ascii_case("space") {
        "space"
    } else {
        target_key
    };
    let key_match = key.eq_ignore_ascii_case(norm_key) || (norm_key == "space" && key == " ");
    key_match && ctrl == need_ctrl && alt == need_alt && shift == need_shift
}

pub(in crate::views::search) fn parse_pinned_searches_from_value(val: &Value) -> Vec<PinnedSearchItem> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let query = obj
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let folder_scope = obj
            .get("folderScope")
            .and_then(Value::as_str)
            .and_then(normalize_folder_scope_path);
        if query.is_empty() && folder_scope.is_none() {
            continue;
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("pin-{idx}"));
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| {
                if !query.is_empty() {
                    query.clone()
                } else {
                    folder_scope
                        .as_deref()
                        .map(folder_scope_display_label)
                        .unwrap_or_else(|| i18n::tr_zh_str("常用搜索"))
                }
            });
        let category = obj
            .get("category")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let search_mode = obj
            .get("searchMode")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "name" | "both" | "content"))
            .map(String::from);
        out.push(PinnedSearchItem {
            id,
            name,
            query,
            folder_scope,
            category,
            search_mode,
        });
        if out.len() >= 24 {
            break;
        }
    }
    out
}

pub(in crate::views::search) fn normalize_category_order(raw: &[String]) -> Vec<String> {
    let valid: HashSet<&'static str> = SEARCH_CATEGORIES.iter().map(|c| c.id).collect();
    let mut out = vec!["all".to_string()];
    for item in raw {
        if item != "all" && valid.contains(item.as_str()) && !out.contains(item) {
            out.push(item.clone());
        }
    }
    for spec in SEARCH_CATEGORIES {
        if !out.iter().any(|s| s == spec.id) {
            out.push(spec.id.to_string());
        }
    }
    out
}
