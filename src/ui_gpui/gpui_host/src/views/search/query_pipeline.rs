// ─────────────────────────────────────────────────────────────────────────────
// search/query_pipeline.rs — 查询词解析合成、排序导出、异步回包泵与检索管线
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
pub(super) use super::query_guards::*;

pub(super) fn is_recordable_search_query(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with(':') && has_search_scope_prefix(trimmed) {
        return false;
    }
    trimmed.chars().count() >= 2 || trimmed.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

pub(super) fn extract_dot_extension_lower(value: &str) -> String {
    let clean = value.replace('/', "\\");
    let base = clean.rsplit('\\').next().unwrap_or(&clean);
    if let Some(pos) = base.rfind('.') {
        if pos > 0 {
            return base[pos..].to_ascii_lowercase();
        }
    }
    String::new()
}

pub(super) fn is_per_instance_icon_ext(ext: &str) -> bool {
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

pub(super) fn resolve_icon_request_fields(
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

pub(super) fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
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

pub(super) fn sort_hits(
    hits: &mut [SearchHit],
    sort_field: &str,
    sort_direction: &str,
    prop_cache: &ViewportPropertyCache,
) {
    sort_hits_by_field(hits, sort_field, sort_direction, prop_cache);
}

pub(super) fn sort_progressive_content_hits(hits: &mut [SearchHit]) {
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

pub(super) fn escape_csv_cell(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

pub(super) fn build_results_csv_utf8_bom(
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

pub(super) fn standalone_local_scan(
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

pub(super) fn apply_local_window_topmost(pinned: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    if let Some(hwnd) = find_own_window_by_title(SEARCH_WINDOW_TITLE) {
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub(super) fn notify_search_window_shown_only() {
    if !is_ipc_connected() {
        return;
    }
    // 两级惰性唤醒：窗口显式展示仅上报 windowShown 预热进程内应用索引，绝不盲目拉起全盘 MFT 服务
    call_rpc_fire_and_forget("search", "search.windowShown", json!({}));
}

pub(super) fn request_search_service_warmup() {
    if !is_ipc_connected() {
        return;
    }
    // 严格遵守 DEMAND_START：先置显式展示标记再按需预热索引服务
    call_rpc("search", "search.windowShown", json!({}), |_| {
        call_rpc("search", "search.warmup", json!({}), |_| {});
    });
}

pub(super) fn matches_preview_shortcut(shortcut: &str, key: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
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

pub(super) fn parse_pinned_searches_from_value(val: &Value) -> Vec<PinnedSearchItem> {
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

pub(super) fn normalize_category_order(raw: &[String]) -> Vec<String> {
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


impl SearchAppView {
    // ── 异步队列推送与按需唤醒泵 ─────────────────────────────────────────────

    pub(super) fn push_async(queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>, msg: AsyncUiUpdate) {
        if let Ok(mut q) = queue.lock() {
            q.push_back(msg);
        }
    }

    pub(super) fn ensure_async_pump(&mut self, cx: &mut Context<Self>) {
        if self.pump_active {
            return;
        }
        self.pump_active = true;
        cx.spawn(async move |this, cx| {
            let mut idle_ticks = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let mut had_work = false;
                let mut keep_running = false;
                let ok = this
                    .update(cx, |view, cx| {
                        had_work = view.drain_async_updates(cx);
                        if let Some(until) = view.calc_copied_until {
                            if Instant::now() >= until {
                                view.calc_copied_until = None;
                                view.calc_copied_label = None;
                                had_work = true;
                            } else {
                                keep_running = true;
                            }
                        }
                        if view.batch.as_ref().is_some_and(|b| b.busy)
                            || view.recycling
                            || view.inline_rename.as_ref().is_some_and(|edit| edit.saving)
                            || view.searching
                            || view.service_initializing
                            || view.progressive_scan.is_some()
                            || view.folder_picker_open
                            || view.settings_fetch_singleflight.is_in_flight()
                            || view.db_stats_fetch_in_flight
                            || view.live_watch_guard.has_any_in_flight(Instant::now())
                            || !view.icon_in_flight.is_empty()
                            || !view.viewport.pages_in_flight.is_empty()
                        {
                            keep_running = true;
                        }
                        if had_work {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if had_work || keep_running {
                    idle_ticks = 0;
                } else {
                    idle_ticks += 1;
                    // 空闲 1.6s 后自动休眠泵，保持 0% 后台 CPU
                    if idle_ticks >= 80 {
                        let _ = this.update(cx, |view, _| {
                            view.pump_active = false;
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn drain_async_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let drained: Vec<AsyncUiUpdate> = {
            let Ok(mut q) = self.async_queue.lock() else {
                return false;
            };
            if q.is_empty() {
                return false;
            }
            q.drain(..).collect()
        };

        let mut need_icon_prefetch = false;
        let mut need_settings_rerun = false;
        let mut need_db_stats_refresh = false;
        let mut next_progressive_slice: Option<(u64, String, &'static str, u64, u64, usize)> = None;
        let mut need_cold_retry_seq: Option<u64> = None;
        let mut need_cancel_heal_seq: Option<u64> = None;

        for msg in drained {
            match msg {
                AsyncUiUpdate::SettingsLoaded {
                    payload,
                    is_initial,
                } => {
                    if self.settings_fetch_singleflight.finish_and_take_pending() {
                        need_settings_rerun = true;
                    }
                    let was_initial_pending = !self.initial_settings_loaded;
                    self.initial_settings_loaded = true;
                    let prev_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    let applied_launch_scope =
                        self.apply_remote_settings_payload(&payload, is_initial);
                    let next_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    if prev_snap.seasonal != next_snap.seasonal {
                        self.seasonal_entrance_epoch = self.seasonal_entrance_epoch.wrapping_add(1);
                        self.sync_seasonal_motion_loop(cx);
                    }
                    if !self.settings.web_search.enabled {
                        self.active_web_engine_id = None;
                    }
                    if !self.settings.pinned_items.is_empty()
                        && self.settings.icon_style == "native"
                    {
                        self.prefetch_pinned_item_native_icons(cx);
                    }
                    if prev_snap.icon_style != next_snap.icon_style
                        && self.settings.icon_style == "native"
                    {
                        need_icon_prefetch = true;
                    }
                    // 严格遵守 DEMAND_START：窗口隐藏期间收到后台配置同步绝不唤醒搜索服务或发起全盘检索
                    if !self.window_visible {
                        cx.notify();
                        continue;
                    }
                    if is_initial || was_initial_pending || applied_launch_scope {
                        if should_warmup_service_on_window_show(
                            &self.settings,
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.search_mode,
                        ) {
                            request_search_service_warmup();
                        }
                    }
                    let is_bare_empty = self.query.trim().is_empty()
                        && self.folder_scope.is_none()
                        && self.category == "all";
                    if is_bare_empty && !self.settings.empty_query_show_all {
                        // Issue #318：无论首次加载还是后续热同步，只要配置为「快捷启动页」且当前裸空输入，
                        // 必须立即清空任何残余视口与列表并停留在快捷启动页。
                        if self.has_any_rows() || self.viewport.active || self.searching {
                            self.query_seq = self.query_seq.wrapping_add(1);
                            self.close_active_viewport_session();
                            self.results.clear();
                            self.elapsed_ms = 0;
                            self.searching = false;
                            self.service_initializing = false;
                            self.error_banner = None;
                            self.selected_idx = None;
                            self.vscroll_row_pos = 0.0;
                            self.var_vscroll_px = 0.0;
                        }
                        cx.notify();
                    } else if is_initial || was_initial_pending || applied_launch_scope {
                        let should_boot_search = applied_launch_scope
                            || (!self.has_any_rows()
                                && !self.searching
                                && (!self.query.trim().is_empty()
                                    || self.folder_scope.is_some()
                                    || self.category != "all"
                                    || self.settings.empty_query_show_all));
                        if should_boot_search
                            || (prev_snap.needs_requery(&next_snap)
                                && (!self.query.trim().is_empty()
                                    || self.folder_scope.is_some()
                                    || self.has_any_rows()
                                    || self.settings.empty_query_show_all))
                        {
                            self.trigger_search_internal(None, false, cx);
                        } else if prev_snap.needs_redraw(&next_snap) {
                            cx.notify();
                        }
                    } else if prev_snap.needs_requery(&next_snap)
                        && (!self.query.trim().is_empty()
                            || self.folder_scope.is_some()
                            || self.has_any_rows()
                            || self.settings.empty_query_show_all)
                    {
                        self.trigger_search_internal(None, false, cx);
                    } else if prev_snap.needs_redraw(&next_snap) {
                        cx.notify();
                    }
                }
                AsyncUiUpdate::PinnedLoaded(p) => {
                    self.pinned = p;
                    apply_local_window_topmost(p);
                }
                AsyncUiUpdate::DbStatsLoaded(val) => {
                    self.db_stats_fetch_in_flight = false;
                    self.apply_db_stats_payload(&val);
                }
                AsyncUiUpdate::HistoryLoaded(items) => {
                    self.search_history = items;
                }
                AsyncUiUpdate::DrivesLoaded(drives) => {
                    self.drives = drives;
                }
                AsyncUiUpdate::LocalInstantResults {
                    seq,
                    hits,
                    elapsed_ms,
                } => {
                    // 仅当主查询尚未返回时，用 0ms 本地瞬搜填充首屏消除空白转圈
                    if seq == self.query_seq
                        && self.main_query_arrived_for_seq < seq
                        && !hits.is_empty()
                    {
                        self.viewport.reset();
                        self.results = hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(sel) = self.selected_idx {
                            if sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        }
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::ViewportOpened {
                    seq,
                    session_id,
                    session_mode,
                    total_matched,
                    total_indexed,
                    pinned_hits,
                    first_page,
                    elapsed_ms,
                    initializing,
                    busy,
                    error,
                    silent,
                } => {
                    let now_vp = Instant::now();
                    let ready_for_pending_live =
                        self.live_watch_guard.finish_viewport_open(seq, now_vp);
                    if silent {
                        self.last_live_refresh_at = now_vp;
                    }
                    if seq < self.query_seq {
                        if session_id != 0 && is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "search",
                                "search.closeViewport",
                                json!({ "sessionId": session_id }),
                            );
                        }
                        continue;
                    }
                    if !initializing
                        && !busy
                        && should_reject_viewport_open_for_empty_start_page(
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.settings.empty_query_show_all,
                        )
                    {
                        self.service_initializing = false;
                        self.searching = false;
                        self.results.clear();
                        self.close_active_viewport_session();
                        if session_id != 0 && is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "search",
                                "search.closeViewport",
                                json!({ "sessionId": session_id }),
                            );
                        }
                        continue;
                    }
                    self.main_query_arrived_for_seq = seq;
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if initializing || busy {
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !pinned_hits.is_empty() && !self.has_any_rows() {
                            self.viewport.reset();
                            self.results = pinned_hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }
                    self.service_initializing = false;
                    self.searching = false;
                    self.scan_progress = None;
                    self.progressive_scan = None;
                    self.content_scan_paused = None;
                    let had_error = error.is_some();
                    self.error_banner = error;
                    if !had_error && !self.db_stats_loaded {
                        need_db_stats_refresh = true;
                    }
                    self.results.clear();
                    self.elapsed_ms = elapsed_ms;

                    // 离线前缀（app:/b:/cmd:）全量在 page 0，按前端当前列排序对齐
                    let mut initial_page = first_page;
                    if session_id == 0 && !initial_page.is_empty() {
                        sort_hits(
                            &mut initial_page,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                    }
                    self.viewport.install_open(
                        session_id,
                        session_mode,
                        total_matched,
                        pinned_hits,
                        initial_page,
                    );
                    let total_now = self.total_row_count();
                    if !silent {
                        self.selected_idx = None;
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                    } else if total_now == 0 {
                        self.selected_idx = None;
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                    } else {
                        if let Some(sel) = self.selected_idx {
                            if sel >= total_now {
                                self.selected_idx = Some(total_now - 1);
                            }
                        }
                        // 静默重开会话后若用户当前滚动位置不在第 0 页，立即预拉当前视口所在页，避免闪现空白骨架
                        let row_stride = table_row_stride(self.settings.density) as f64;
                        let vp_rows =
                            ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                        let max_top = ((total_now as f64) - vp_rows).max(0.0);
                        if self.vscroll_row_pos > max_top {
                            self.vscroll_row_pos = max_top;
                        }
                        let first_vis = self.vscroll_row_pos.floor() as usize;
                        let end_vis = first_vis
                            .saturating_add((vp_rows.ceil() as usize) + 2)
                            .min(total_now);
                        if first_vis >= VIEWPORT_PAGE_SIZE && first_vis < end_vis {
                            self.ensure_viewport_pages_loaded(first_vis..end_vis, cx);
                        }
                    }
                    need_icon_prefetch = true;
                    // 若本次在途期间累计了后台索引变更且此时已空闲满足节流，合并触发最多 1 次最新刷新
                    if ready_for_pending_live && !had_error {
                        self.try_dispatch_deferred_live_refresh(now_vp, cx);
                    }
                }
                AsyncUiUpdate::ViewportPageLoaded {
                    seq,
                    session_id,
                    page_idx,
                    total_matched,
                    items,
                    stale,
                } => {
                    // 即使 query_seq 已被后台静默刷新推进，若仍是当前活跃 session 的滞留页回包，也务必释放 in-flight 占位
                    if !self.viewport.active || self.viewport.session_id != session_id {
                        continue;
                    }
                    if seq != self.query_seq {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        continue;
                    }
                    if stale {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    if total_matched > 0 {
                        self.viewport.tighten_service_total(total_matched);
                    }
                    let outcome = self.viewport.insert_page(page_idx, items);
                    if outcome == ViewportPageInsertOutcome::UnexpectedEmptyNonTail {
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    // Bug #1 尾页精确收紧后同步钳位滚动位置与选中行，杜绝末尾灰色骨架占位
                    let total_now = self.total_row_count();
                    if let Some(sel) = self.selected_idx {
                        if total_now == 0 {
                            self.selected_idx = None;
                        } else if sel >= total_now {
                            self.selected_idx = Some(total_now - 1);
                        }
                    }
                    let row_stride = table_row_stride(self.settings.density) as f64;
                    let vp_rows =
                        ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                    let max_top = ((total_now as f64) - vp_rows).max(0.0);
                    if self.vscroll_row_pos > max_top {
                        self.vscroll_row_pos = max_top;
                    }
                    need_icon_prefetch = true;
                }
                AsyncUiUpdate::QueryResults {
                    seq,
                    hits,
                    elapsed_ms,
                    total_indexed,
                    initializing,
                    busy,
                    error,
                    has_more,
                    next_cursor,
                    plan_id,
                    total_candidates,
                    progressive_slice,
                    silent,
                } => {
                    if seq < self.query_seq {
                        continue;
                    }
                    if !initializing
                        && !busy
                        && should_reject_viewport_open_for_empty_start_page(
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.settings.empty_query_show_all,
                        )
                    {
                        self.service_initializing = false;
                        self.searching = false;
                        self.results.clear();
                        self.close_active_viewport_session();
                        continue;
                    }
                    self.main_query_arrived_for_seq = seq;
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }

                    if initializing || busy {
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !hits.is_empty() && self.results.is_empty() {
                            self.results = hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }

                    self.service_initializing = false;
                    let had_error = error.is_some();
                    self.error_banner = error;
                    if !had_error && !self.db_stats_loaded {
                        need_db_stats_refresh = true;
                    }

                    if progressive_slice {
                        if let Some(ref mut ps) = self.progressive_scan {
                            if ps.seq == seq {
                                ps.accumulated_ms = ps.accumulated_ms.saturating_add(elapsed_ms);
                                if plan_id > 0 {
                                    ps.plan_id = plan_id;
                                }
                                if total_candidates > 0 {
                                    ps.total_candidates = total_candidates;
                                }
                                let mut added = 0usize;
                                for h in hits {
                                    let dedup_key = h.path.replace('/', "\\").to_lowercase();
                                    if ps.seen_paths.insert(dedup_key) {
                                        self.results.push(h);
                                        added += 1;
                                    }
                                }
                                if added > 0 {
                                    if self.settings.sort_field == "relevance" {
                                        sort_progressive_content_hits(&mut self.results);
                                    } else {
                                        sort_hits(
                                            &mut self.results,
                                            &self.settings.sort_field,
                                            self.settings.sort_direction,
                                            &self.prop_cache,
                                        );
                                    }
                                    need_icon_prefetch = true;
                                }
                                self.elapsed_ms = ps.accumulated_ms;
                                let hit_time_budget = ps.accumulated_ms >= 20_000;
                                let hit_candidate_budget = next_cursor >= 30_000;
                                let should_continue = has_more
                                    && next_cursor > ps.cursor
                                    && self.results.len() < ps.target_limit
                                    && !hit_time_budget
                                    && !hit_candidate_budget;
                                ps.cursor = next_cursor;
                                if should_continue {
                                    self.searching = true;
                                    self.content_scan_paused = None;
                                    if ps.total_candidates > 0 {
                                        self.scan_progress = Some((
                                            ps.cursor.min(ps.total_candidates),
                                            ps.total_candidates,
                                        ));
                                    }
                                    next_progressive_slice = Some((
                                        ps.seq,
                                        ps.backend_query.clone(),
                                        ps.mode,
                                        ps.cursor,
                                        ps.plan_id,
                                        ps.target_limit.saturating_sub(self.results.len()).max(1),
                                    ));
                                } else {
                                    self.searching = false;
                                    self.scan_progress = None;
                                    // 若仍有更多候选文件但触达单轮时间/数量软预算 -> 转为非阻断暂停态，支持一键「继续深扫」
                                    if has_more
                                        && next_cursor > 0
                                        && self.results.len() < ps.target_limit
                                        && (hit_time_budget || hit_candidate_budget)
                                    {
                                        self.content_scan_paused = Some(ContentScanPausedState {
                                            scanned: ps.cursor.min(ps.total_candidates.max(ps.cursor)),
                                            total: ps.total_candidates.max(ps.cursor),
                                            reason: if hit_time_budget {
                                                i18n::tr_zh_str("本轮扫描耗时已达 20s")
                                            } else {
                                                i18n::tr_zh_str("已深度扫描 3 万候选文件")
                                            },
                                            next_cursor: ps.cursor as usize,
                                            plan_id: ps.plan_id,
                                        });
                                    } else {
                                        self.progressive_scan = None;
                                        self.content_scan_paused = None;
                                    }
                                }
                            }
                        } else {
                            self.searching = false;
                            self.scan_progress = None;
                        }
                    } else {
                        self.searching = false;
                        self.scan_progress = None;
                        self.progressive_scan = None;
                        self.content_scan_paused = None;
                        let mut sorted_hits = hits;
                        sort_hits(
                            &mut sorted_hits,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                        let prev_selected_path = if silent {
                            self.selected_idx
                                .and_then(|i| self.results.get(i))
                                .map(|h| h.path.clone())
                        } else {
                            None
                        };
                        self.results = sorted_hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(prev_path) = prev_selected_path {
                            self.selected_idx =
                                self.results.iter().position(|h| h.path == prev_path);
                        } else if !silent {
                            self.selected_idx = None;
                        } else if let Some(sel) = self.selected_idx {
                            if sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        }
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::QueryCancelled { seq } => {
                    let _ = self.live_watch_guard.finish_viewport_open(seq, Instant::now());
                    // 仅当被取消的是当前最新活跃代际时才接管收尾与单次自愈，绝不让转圈态永久挂死
                    if seq == self.query_seq && (self.searching || self.progressive_scan.is_some()) {
                        self.searching = false;
                        self.service_initializing = false;
                        self.progressive_scan = None;
                        self.scan_progress = None;
                        let has_active_intent = !self.query.trim().is_empty()
                            || self.folder_scope.is_some()
                            || self.settings.empty_query_show_all;
                        if has_active_intent && self.cancel_heal_budget_seq != seq {
                            self.cancel_heal_budget_seq = seq;
                            need_cancel_heal_seq = Some(seq);
                        }
                    }
                }
                AsyncUiUpdate::IconsLoaded(entries) => {
                    for (k, img_opt) in entries {
                        self.icon_in_flight.remove(&k);
                        self.insert_icon_cache_lru(k, img_opt);
                    }
                }
                AsyncUiUpdate::IndexGeneration {
                    running,
                    ready,
                    generation,
                    total_indexed,
                } => {
                    self.live_watch_guard.finish_generation_poll();
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if running && ready {
                        if !self.db_stats_loaded {
                            need_db_stats_refresh = true;
                        }
                        let prev = self.last_index_generation;
                        self.last_index_generation = Some(generation);
                        if let Some(p) = prev {
                            let now_gen = Instant::now();
                            let eligible_for_live = self.is_live_refresh_eligible();
                            let throttle_ok =
                                now_gen.saturating_duration_since(self.last_live_refresh_at)
                                    >= self.live_refresh_min_interval();
                            if p != generation && eligible_for_live {
                                match self
                                    .live_watch_guard
                                    .on_generation_changed(now_gen, throttle_ok)
                                {
                                    LiveWatchGenerationAction::DispatchNow => {
                                        self.last_live_refresh_at = now_gen;
                                        self.trigger_search_internal(None, true, cx);
                                    }
                                    LiveWatchGenerationAction::DeferredUntilIdle => {}
                                }
                            } else if eligible_for_live
                                && throttle_ok
                                && self.live_watch_guard.has_dirty_pending()
                            {
                                self.try_dispatch_deferred_live_refresh(now_gen, cx);
                            }
                        }
                    }
                }
                AsyncUiUpdate::BatchFinished(result) => self.finish_batch(result, cx),
                AsyncUiUpdate::RecycleFinished(requested, result) => {
                    self.recycling = false;
                    match result {
                        Ok(Some(paths)) => {
                            let removed: HashSet<_> = paths.into_iter().collect();
                            self.results.retain(|hit| !removed.contains(&hit.path));
                            self.viewport.hide_recycled(&removed);
                            self.selection = batch::Selection::default();
                            self.selected_idx = None;
                            self.trigger_search_internal(None, true, cx);
                            self.action_notice = Some(if removed.len() == requested {
                                format!("✓ {}  ({})", i18n::t_str("search.recycled"), requested)
                            } else {
                                format!("{} / {}  ·  {}", removed.len(), requested, i18n::t_str("search.recycleFailed"))
                            });
                        }
                        Ok(None) => {}
                        Err(()) => self.action_notice = Some(i18n::t_str("search.recycleFailed")),
                    }
                }
                AsyncUiUpdate::RenameFinished {
                    old_path,
                    ok,
                    new_path,
                    new_name,
                    error,
                } => {
                    if let Some(edit) = &mut self.inline_rename {
                        if edit.saving && edit.hit.path == old_path {
                            if ok {
                                self.inline_rename = None;
                                self.restore_query_focus = true;
                            } else {
                                edit.saving = false;
                            }
                        }
                    }
                    if ok {
                        if let Some(np) = new_path {
                            let apply_rename = |hit: &mut SearchHit| {
                                hit.name = new_name.clone();
                                hit.path = np.clone();
                                let pb = PathBuf::from(&np);
                                hit.parent_dir = pb
                                    .parent()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                if !hit.is_dir {
                                    hit.ext_label = pb
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .map(|e| e.to_ascii_uppercase())
                                        .unwrap_or_else(|| "FILE".into());
                                    hit.category = visual_category_for_ext(&hit.name, false);
                                }
                            };
                            for hit in &mut self.results {
                                if hit.path == old_path {
                                    apply_rename(hit);
                                    break;
                                }
                            }
                            self.viewport.update_path_in_cache(&old_path, apply_rename);
                        }
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已重命名为：{{name}}",
                            &[("name", new_name.as_str())],
                        ));
                    } else {
                        let fallback_err = i18n::tr_zh_str("请检查文件占用");
                        let detail =
                            friendly_backend_error(error.as_deref().unwrap_or(fallback_err.as_str()));
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "重命名失败：{{detail}}",
                            &[("detail", detail.as_str())],
                        ));
                    }
                }
                AsyncUiUpdate::PropertiesBatchLoaded {
                    gen: _gen,
                    paths,
                    props,
                    values,
                } => {
                    self.prop_cache.finish_in_flight_batch(&paths, &props);
                    self.prop_cache.insert_batch(values, &paths, &props);
                }
                AsyncUiUpdate::PinnedBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已选择限定目录：{{path}}",
                            &[("path", norm.as_str())],
                        ));
                    }
                    // 由于此处无 &mut Window，将在下次 render 前同步到待填入字段
                    self.last_excluded_undo_path = None;
                    // 复用临时字段通过 render 写入 InputState（安全零 panic）
                    let picked = normalize_folder_scope_path(&dir).unwrap_or(dir);
                    if self.pinned_editor_modal.is_some() {
                        // 用剪贴/队列或专用字段同步；这里直接走 async_queue 专有状态在 render(window) 消费
                        self.action_notice = Some(format!("__PIN_FOLDER_PICKED__:{picked}"));
                    }
                }
                AsyncUiUpdate::LocalLaunchTargetPicked {
                    path,
                    relocate_item_id,
                } => {
                    let clean = path.trim().to_string();
                    if !clean.is_empty() {
                        if let Some(reloc_id) = relocate_item_id {
                            if let Some(item) =
                                self.settings.pinned_items.iter_mut().find(|p| p.id == reloc_id)
                            {
                                item.target = clean.clone();
                                item.is_directory = std::path::Path::new(&clean).is_dir();
                                item.kind = infer_pinned_item_kind(&clean, item.is_directory);
                                item.missing = false;
                                let title = item.title.clone();
                                self.persist_pinned_items(cx);
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已重新定位「{{name}}」的目标路径",
                                    &[("name", title.as_str())],
                                ));
                            }
                        } else if self.pinned_item_editor_modal.is_some() {
                            self.pending_pitem_target_from_picker = Some(clean);
                        }
                    }
                }
                AsyncUiUpdate::ScopeBrowseFolderPicked(dir) => {
                    self.folder_picker_open = false;
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        self.pending_scope_from_picker = Some(norm);
                    }
                }
                AsyncUiUpdate::ExcludeBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        if !self
                            .settings
                            .custom_excluded_paths
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&norm))
                        {
                            if self.settings.custom_excluded_paths.len() < EXCLUDED_PATHS_MAX_ITEMS
                            {
                                self.settings.custom_excluded_paths.push(norm.clone());
                                self.save_settings_patch(json!({
                                    "customExcludedPaths": self.settings.custom_excluded_paths
                                }));
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已添加排除目录：{{path}}",
                                    &[("path", norm.as_str())],
                                ));
                                self.trigger_search(cx);
                            } else {
                                let max_s = EXCLUDED_PATHS_MAX_ITEMS.to_string();
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "最多支持添加 {{max}} 条自定义排除目录",
                                    &[("max", max_s.as_str())],
                                ));
                            }
                        }
                    }
                }
                AsyncUiUpdate::ActionNotice(note) => {
                    self.rebuilding_index = false;
                    self.action_notice = Some(note);
                }
                AsyncUiUpdate::OpenHitFinished {
                    name,
                    reveal,
                    ok,
                    not_found,
                } => self.finish_open_hit(name, reveal, ok, not_found),
                AsyncUiUpdate::MicroGuidesLoaded(store) => {
                    self.micro_guides = store;
                    if !self.search_home_guide_counted {
                        self.search_home_guide_counted = true;
                        let show = self
                            .micro_guides
                            .should_show(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
                        self.search_home_guide_visible = show;
                        if show {
                            let changed = self.micro_guides.record_use(
                                crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
                                crate::views::micro_guide::DEFAULT_MICRO_GUIDE_GRADUATE_USES,
                            );
                            if changed {
                                crate::views::micro_guide::persist_micro_guide_tip(
                                    "search",
                                    crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
                                    &self.micro_guides,
                                );
                            }
                        }
                    }
                }
                AsyncUiUpdate::GeneralSeasonalLoaded(val) => {
                    self.apply_general_seasonal_payload(&val, cx);
                }
            }
        }

        if need_settings_rerun {
            self.fetch_remote_settings(false, cx);
        }
        if need_db_stats_refresh {
            self.fetch_db_stats(cx);
        }
        if need_icon_prefetch {
            self.prefetch_visible_native_icons(cx);
        }
        if let Some((seq, backend_q, mode, cursor, plan_id, remaining)) = next_progressive_slice {
            self.dispatch_progressive_slice(seq, backend_q, mode, cursor, plan_id, remaining, cx);
        }
        if let Some(retry_seq) = need_cold_retry_seq {
            self.schedule_cold_start_retry(retry_seq, cx);
        }
        if let Some(heal_seq) = need_cancel_heal_seq {
            self.schedule_cancel_self_heal(heal_seq, cx);
        }
        true
    }

    // ── 远程配置、统计、历史、驱动器、Live Watch 拉取 ────────────────────────

    pub(super) fn fetch_micro_guides(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            if !self.search_home_guide_counted {
                self.search_home_guide_counted = true;
                self.search_home_guide_visible = self
                    .micro_guides
                    .should_show(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
            }
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        crate::views::micro_guide::fetch_micro_guides("search", move |store| {
            Self::push_async(&q, AsyncUiUpdate::MicroGuidesLoaded(store));
        });
    }

    pub(super) fn fetch_remote_settings(&mut self, is_initial: bool, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        if !self.settings_fetch_singleflight.begin_or_coalesce() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getSettings", json!({}), move |val| {
            Self::push_async(
                &q,
                AsyncUiUpdate::SettingsLoaded {
                    payload: val,
                    is_initial,
                },
            );
        });
    }

    /// 将已解析的呼出默认范围（内置分类或常用搜索）套用到当前内存状态，并标记待同步输入框与占位符。
    /// 返回值：是否发生了需要触发或刷新检索的状态变更。
    pub(super) fn apply_resolved_default_launch_scope_state(
        &mut self,
        scope: &ResolvedDefaultLaunchScope,
    ) -> bool {
        match scope {
            ResolvedDefaultLaunchScope::Category(cat) => {
                let prev_cat = self.category;
                let had_scope = self.folder_scope.is_some();
                let had_query = !self.query.is_empty();
                self.folder_scope = None;
                self.query.clear();
                self.highlight_keywords.clear();
                self.calc_result = None;
                self.url_direct = None;
                self.category = *cat;
                self.content_sub_scope = None;
                self.selected_idx = None;
                self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
                self.pending_sync_query_input_and_placeholder = true;
                prev_cat != *cat || had_scope || had_query || *cat != "all"
            }
            ResolvedDefaultLaunchScope::PinnedSearch(item) => {
                self.folder_scope = item.folder_scope.clone();
                self.search_mode = canonical_backend_search_mode(
                    item.search_mode
                        .as_deref()
                        .unwrap_or(self.settings.default_search_mode.as_str()),
                );
                self.category = resolved_pinned_search_category(item);
                self.content_sub_scope = None;
                self.query = item.query.clone();
                self.highlight_keywords = extract_highlight_keywords(&self.query);
                self.calc_result = eval_quick_calculator(&self.query);
                self.url_direct = parse_direct_url_query(&self.query);
                self.selected_idx = None;
                self.pending_sync_query_input_and_placeholder = true;
                true
            }
        }
    }

    pub(super) fn apply_remote_settings_payload(&mut self, val: &Value, is_initial: bool) -> bool {
        if !val.is_object() {
            return false;
        }
        if val.get("resolvedRegion").is_some() {
            if let Some(reg) = val
                .get("resolvedRegion")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.seasonal_region_code = reg.to_string();
            }
            self.region = tools3000_settings_model::region::RegionProfile::from_general(Some(val));
        }
        let prev_default_mode = self.settings.default_search_mode.clone();
        apply_remote_settings_to_struct(&mut self.settings, val);
        self.settings.empty_query_show_all = resolve_empty_query_show_all_with_override(
            self.settings.empty_query_show_all,
            &mut self.local_empty_query_override,
            Instant::now(),
        );

        if is_initial {
            self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
        } else if self.settings.default_search_mode != prev_default_mode {
            self.search_mode =
                canonical_backend_search_mode(&self.settings.default_search_mode);
        } else if self.search_mode == "both" && self.settings.default_search_mode == "name" {
            // 同步一次性迁移后的极速默认模式
            self.search_mode = "name";
        }

        let mut applied_launch_scope = false;
        if self.window_visible && self.pending_apply_default_scope_on_settings_sync {
            self.pending_apply_default_scope_on_settings_sync = false;
            let resolved = resolve_default_launch_scope(&self.settings);
            let eligible_to_apply = match &self.last_applied_launch_scope {
                None => should_apply_default_launch_scope(
                    false,
                    false,
                    &self.query,
                    self.folder_scope.as_deref(),
                    self.active_web_engine_id.is_some(),
                ),
                Some(prev_scope) if prev_scope == &resolved => false,
                Some(ResolvedDefaultLaunchScope::Category(prev_cat)) => {
                    self.active_web_engine_id.is_none()
                        && self.query.trim().is_empty()
                        && self.folder_scope.is_none()
                        && self.category == *prev_cat
                }
                Some(ResolvedDefaultLaunchScope::PinnedSearch(prev_item)) => {
                    self.active_web_engine_id.is_none()
                        && self.query == prev_item.query
                        && self.folder_scope == prev_item.folder_scope
                        && self.category == resolved_pinned_search_category(prev_item)
                }
            };
            if eligible_to_apply {
                applied_launch_scope = self.apply_resolved_default_launch_scope_state(&resolved);
                self.last_applied_launch_scope = Some(resolved);
            }
        }

        // 若当前选中分类已被用户隐藏，自动安全回退到「全部」
        if self.category != "all"
            && self
                .settings
                .hidden_categories
                .iter()
                .any(|h| h.eq_ignore_ascii_case(self.category))
        {
            self.category = "all";
            self.content_sub_scope = None;
        }
        applied_launch_scope
    }

    pub(super) fn fetch_pinned_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.isPinned", json!({}), move |val| {
            if let Some(pinned) = val.get("pinned").and_then(Value::as_bool) {
                Self::push_async(&q, AsyncUiUpdate::PinnedLoaded(pinned));
            }
        });
    }

    pub(super) fn fetch_db_stats(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.db_stats_fetch_in_flight {
            return;
        }
        self.db_stats_fetch_in_flight = true;
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDbStats", json!({}), move |val| {
            Self::push_async(&q, AsyncUiUpdate::DbStatsLoaded(val));
        });
    }

    pub(super) fn apply_db_stats_payload(&mut self, val: &Value) {
        if !val.is_object() {
            return;
        }
        if val.get("success").and_then(Value::as_bool) == Some(false)
            || val.get("ok").and_then(Value::as_bool) == Some(false)
        {
            return;
        }
        let has_record_count = val.get("totalRecords").is_some()
            || val.get("totalFiles").is_some()
            || val.get("totalIndexedFiles").is_some();
        let total = parse_u64_field(val, "totalRecords")
            .max(parse_u64_field(val, "totalFiles"))
            .max(parse_u64_field(val, "totalIndexedFiles"));
        let indexing = val
            .get("indexing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rebuild_in_progress = val
            .get("rebuildInProgress")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if has_record_count {
            self.db_stats_loaded = true;
            if total > 0 || (!indexing && !rebuild_in_progress) {
                self.db_stats.total_records = total;
                self.total_indexed = total;
            }
        }
        let vol = parse_u64_field(val, "volumeCount");
        if vol > 0 {
            self.db_stats.volume_count = vol;
        }
        self.db_stats.indexing = indexing;
        self.db_stats.rebuild_in_progress = rebuild_in_progress;
        self.db_stats.phase = val
            .get("phase")
            .and_then(Value::as_str)
            .unwrap_or("idle")
            .to_string();
        self.db_stats.current_drive = val
            .get("currentDrive")
            .or_else(|| val.get("activeDrive"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.db_stats.scanned_records = parse_u64_field(val, "scannedRecords");
        self.db_stats.estimated_records = parse_u64_field(val, "estimatedRecords");
        self.db_stats.progress_percent = val
            .get("progressPercent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let db_sz = parse_u64_field(val, "dbSize")
            .max(parse_u64_field(val, "snapshotSize"))
            .max(parse_u64_field(val, "indexSizeBytes"));
        if db_sz > 0 {
            self.db_stats.db_size_bytes = db_sz;
        }
        if let Some(arr) = val.get("excludedDrives").and_then(Value::as_array) {
            self.db_stats.excluded_drives = arr.iter().filter_map(Value::as_str).filter_map(super::model::normalize_exclude_volume_key).collect();
        }
    }

    pub(super) fn fetch_search_history(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.getSearchHistory",
            json!({ "limit": SEARCH_HISTORY_MAX_ITEMS }),
            move |val| {
                let Some(arr) = val.get("history").and_then(Value::as_array) else {
                    return;
                };
                let mut items: Vec<SearchHistoryItem> = arr
                    .iter()
                    .filter_map(|item| {
                        let term = item
                            .get("search")
                            .or_else(|| item.get("query"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
                        let count = parse_u64_field(item, "searchCount").max(1);
                        let date = parse_u64_field(item, "lastSearchDate");
                        Some(SearchHistoryItem {
                            search: term,
                            search_count: count,
                            last_search_date: date,
                        })
                    })
                    .collect();
                if items.iter().any(|it| it.last_search_date > 0) {
                    items.sort_by(|a, b| {
                        b.last_search_date
                            .cmp(&a.last_search_date)
                            .then_with(|| b.search_count.cmp(&a.search_count))
                    });
                }
                items.truncate(SEARCH_HISTORY_MAX_ITEMS);
                Self::push_async(&q, AsyncUiUpdate::HistoryLoaded(items));
            },
        );
    }

    pub(super) fn fetch_system_drives(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDrives", json!({}), move |val| {
            let arr = val
                .as_array()
                .or_else(|| val.get("drives").and_then(Value::as_array));
            let Some(arr) = arr else {
                return;
            };
            let drives: Vec<DriveInfo> = arr
                .iter()
                .filter_map(|d| {
                    let letter = d
                        .get("letter")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_ascii_uppercase();
                    if letter.is_empty() {
                        return None;
                    }
                    Some(DriveInfo {
                        letter,
                        volume_label: d
                            .get("volumeLabel")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        file_system: d
                            .get("fileSystem")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        total_bytes: parse_u64_field(d, "totalBytes"),
                        free_bytes: parse_u64_field(d, "freeBytes"),
                    })
                })
                .collect();
            Self::push_async(&q, AsyncUiUpdate::DrivesLoaded(drives));
        });
    }

    pub(super) fn live_refresh_min_interval(&self) -> Duration {
        let is_large_viewport = self.viewport.active && self.viewport.service_total > 10_000;
        if is_large_viewport {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(6)
        }
    }

    pub(super) fn is_live_refresh_eligible(&self) -> bool {
        // 当用户正在向下翻阅列表、拖拽滚动条或已选中条目时，绝不静默重开服务端会话抽走脚下分页！
        let user_browsing_deep = self.vscroll_row_pos > 1.0
            || self.vscroll_drag.is_some()
            || self.selected_idx.is_some();
        !user_browsing_deep
            && self.window_visible
            && self.settings.live_refresh_enabled
            && (!self.query.trim().is_empty()
                || self.settings.empty_query_show_all
                || self.category != "all")
            && !self.searching
            && !self.service_initializing
            && self.context_menu.is_none()
            && self.inline_rename.is_none()
            && !is_effective_content_search(&self.query, self.category, self.search_mode)
            && !is_local_only_prefix_query(&self.query, self.category)
    }

    pub(super) fn try_dispatch_deferred_live_refresh(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live_watch_guard.has_dirty_pending()
            || self.live_watch_guard.has_viewport_open_in_flight(now)
            || !self.is_live_refresh_eligible()
            || now.saturating_duration_since(self.last_live_refresh_at)
                < self.live_refresh_min_interval()
        {
            return false;
        }
        if self.live_watch_guard.consume_dirty_pending() {
            self.last_live_refresh_at = now;
            self.trigger_search_internal(None, true, cx);
            return true;
        }
        false
    }

    pub(super) fn start_live_watch_loop(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(LIVE_WATCH_INTERVAL_MS))
                    .await;
                let mut should_poll = false;
                let mut queue_opt = None;
                let ok = this
                    .update(cx, |view, cx| {
                        let now = Instant::now();
                        let visible =
                            view.window_visible && is_own_window_visible(SEARCH_WINDOW_TITLE);
                        if !visible && !view.warm_trimmed_after_hide {
                            if let Some(since) = view.hidden_at {
                                if since.elapsed() >= Duration::from_secs(SEARCH_HIDE_WARM_TRIM_SECS) {
                                    view.trim_warm_hidden_caches(cx);
                                }
                            }
                        }
                        if visible && view.try_dispatch_deferred_live_refresh(now, cx) {
                            return;
                        }
                        if visible
                            && view.settings.live_refresh_enabled
                            && (!view.query.trim().is_empty()
                                || view.settings.empty_query_show_all)
                            && !view.searching
                            && !view.service_initializing
                            && view.context_menu.is_none()
                            && view.inline_rename.is_none()
                            && !is_effective_content_search(
                                &view.query,
                                view.category,
                                view.search_mode,
                            )
                            && !is_local_only_prefix_query(&view.query, view.category)
                            && view.live_watch_guard.begin_generation_poll(now)
                        {
                            should_poll = true;
                            queue_opt = Some(view.async_queue.clone());
                            view.ensure_async_pump(cx);
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if should_poll {
                    if let Some(q) = queue_opt {
                        call_rpc("search", "search.getIndexGeneration", json!({}), move |val| {
                            let running =
                                val.get("running").and_then(Value::as_bool).unwrap_or(false);
                            let ready = val.get("ready").and_then(Value::as_bool).unwrap_or(false);
                            let generation = parse_u64_field(&val, "indexGeneration");
                            let total_indexed = parse_u64_field(&val, "totalIndexedFiles");
                            Self::push_async(
                                &q,
                                AsyncUiUpdate::IndexGeneration {
                                    running,
                                    ready,
                                    generation,
                                    total_indexed,
                                },
                            );
                        });
                    }
                }
            }
        })
        .detach();
    }

    // ── 图标微批拉取 (search.batchGetIcons) ──────────────────────────────────

    pub(super) fn prefetch_visible_native_icons(&mut self, cx: &mut Context<Self>) {
        let start = self.vscroll_row_pos.floor() as usize;
        let end = start.saturating_add(ICON_BATCH_MAX_ITEMS).min(self.total_row_count());
        self.prefetch_native_icons_for_range(start..end, cx);
    }

    pub(super) fn prefetch_native_icons_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let total_rows = self.total_row_count();
        if !is_ipc_connected() || self.settings.icon_style != "native" || total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(8);
        let end = range.end.saturating_add(12).min(total_rows);
        if start >= end {
            return;
        }
        let mut batch = Vec::new();
        let mut requested_keys = Vec::new();
        for idx in start..end {
            if batch.len() >= ICON_BATCH_MAX_ITEMS {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            let key = &hit.icon_cache_key;
            if self.icon_cache.contains_key(key)
                || self.icon_in_flight.contains(key)
                || requested_keys.contains(key)
            {
                continue;
            }
            requested_keys.push(key.clone());
            let mut item = json!({
                "key": key,
                "ext": hit.icon_ext,
                "isDirectory": hit.is_dir,
                "resultType": hit.result_type,
            });
            if let Some(ref p) = hit.icon_request_path {
                item["path"] = json!(p);
            }
            if let Some(ref bs) = hit.browser_source {
                item["browserSource"] = json!(bs);
            }
            batch.push(item);
        }
        if batch.is_empty() {
            return;
        }
        for k in &requested_keys {
            self.icon_in_flight.insert(k.clone());
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetIcons",
            json!({ "items": batch }),
            move |val| {
                let mut decoded = Vec::new();
                if let Some(icons_obj) = val.get("icons").and_then(Value::as_object) {
                    for k in &requested_keys {
                        if let Some(raw_uri) = icons_obj.get(k).and_then(Value::as_str) {
                            decoded.push((k.clone(), decode_icon_data_uri(raw_uri)));
                        } else {
                            decoded.push((k.clone(), None));
                        }
                    }
                } else {
                    for k in requested_keys {
                        decoded.push((k, None));
                    }
                }
                Self::push_async(&q, AsyncUiUpdate::IconsLoaded(decoded));
            },
        );
    }

    // ── 48+ Windows Shell 扩展属性视口惰性微批拉取 (search.batchGetProperties) ──

    pub(super) fn prefetch_extended_properties_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let active_props = self.columns_config.active_backend_property_ids();
        if active_props.is_empty() {
            return;
        }
        let total_rows = self.total_row_count();
        if total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(4);
        let end = range.end.saturating_add(8).min(total_rows);
        let mut items_json = Vec::new();
        let mut req_paths = Vec::new();
        for idx in start..end {
            if items_json.len() >= PROPERTY_BATCH_MAX_FILES {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            if hit.result_type != "file"
                && hit.result_type != "app"
                && hit.result_type != "shortcut"
            {
                continue;
            }
            let needs_any = active_props
                .iter()
                .any(|p| !self.prop_cache.is_cached_or_in_flight(&hit.path, p));
            if !needs_any {
                continue;
            }
            req_paths.push(hit.path.clone());
            items_json.push(json!({
                "path": hit.path,
                "isDirectory": hit.is_dir,
                "size": hit.size_bytes,
                "lastWriteTime": hit.last_write_time,
            }));
        }
        if items_json.is_empty() {
            return;
        }
        for p in &req_paths {
            for prop in &active_props {
                self.prop_cache.mark_in_flight(p, prop);
            }
        }
        self.prop_cache.request_gen = self.prop_cache.request_gen.wrapping_add(1);
        let gen = self.prop_cache.request_gen;
        let q = self.async_queue.clone();
        let props_clone = active_props.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetProperties",
            json!({
                "requestGen": gen,
                "properties": active_props,
                "items": items_json,
            }),
            move |val| {
                let mut parsed: HashMap<String, HashMap<String, PropertyCellValue>> =
                    HashMap::new();
                if let Some(vals_obj) = val.get("values").and_then(Value::as_object) {
                    for (path_k, prop_map_val) in vals_obj {
                        let Some(pm) = prop_map_val.as_object() else {
                            continue;
                        };
                        let mut cell_map = HashMap::new();
                        for (pid, cv) in pm {
                            if let Some(co) = cv.as_object() {
                                let d = co
                                    .get("d")
                                    .or_else(|| co.get("display"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let n = co.get("n").or_else(|| co.get("num")).and_then(Value::as_f64);
                                cell_map.insert(pid.clone(), PropertyCellValue { display: d, sort_number: n });
                            } else if let Some(s) = cv.as_str() {
                                cell_map.insert(
                                    pid.clone(),
                                    PropertyCellValue {
                                        display: s.to_string(),
                                        sort_number: None,
                                    },
                                );
                            }
                        }
                        parsed.insert(path_k.clone(), cell_map);
                    }
                }
                Self::push_async(
                    &q,
                    AsyncUiUpdate::PropertiesBatchLoaded {
                        gen,
                        paths: req_paths,
                        props: props_clone,
                        values: parsed,
                    },
                );
            },
        );
    }

    // ── 核心检索引擎（0ms 瞬搜快轨 + 渐进流式全文 + 冷启动自动重试）────────────

    pub(super) fn build_query_payload(
        &self,
        backend_query: &str,
        mode: &str,
        limit: u64,
        progressive: bool,
        cursor: u64,
        plan_id: u64,
    ) -> Value {
        let mut excludes: Vec<String> = Vec::new();
        if self.settings.exclude_git_and_modules {
            for def in [
                "$Recycle.Bin",
                "System Volume Information",
                "node_modules",
                ".git",
                "__pycache__",
            ] {
                excludes.push(def.to_string());
            }
        }
        for custom in &self.settings.custom_excluded_paths {
            if !custom.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(custom)) {
                excludes.push(custom.clone());
            }
        }
        for rule in &self.settings.custom_excluded_file_patterns {
            let encoded = encode_file_exclusion_for_service(rule);
            if !encoded.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(&encoded)) {
                excludes.push(encoded);
            }
        }

        let effective_match_path =
            self.settings.match_path || query_requests_path_match(backend_query);

        let mut payload = json!({
            "query": backend_query,
            "queryId": self.query_seq,
            "searchMode": mode,
            "pinyinEnabled": self.settings.pinyin_enabled,
            "matchPath": effective_match_path,
            "caseSensitive": self.settings.case_sensitive,
            "excludeHidden": self.settings.exclude_hidden,
            "excludeSystem": self.settings.exclude_system,
            "excludeSystemMetadata": self.settings.exclude_system_metadata,
            "rankingProfile": self.settings.ranking_profile,
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": self.settings.disabled_result_types,
            "enableAppsAndCommands": self.settings.enable_apps_and_commands,
            "includeBookmarks": self.settings.include_bookmarks,
            "limit": limit,
        });
        if !self.settings.enabled_drives.is_empty() {
            payload["drives"] = json!(self.settings.enabled_drives);
        }
        if !excludes.is_empty() {
            payload["excludes"] = json!(excludes);
        }
        if !self.settings.custom_content_formats.is_empty() {
            payload["contentCustomExts"] = json!(self.settings.custom_content_formats);
        }
        if !self.settings.disabled_content_formats.is_empty() {
            payload["contentDisabledExts"] = json!(self.settings.disabled_content_formats);
        }
        if progressive {
            payload["progressive"] = json!(true);
            payload["cursor"] = json!(cursor);
            if plan_id > 0 {
                payload["planId"] = json!(plan_id);
            }
        }
        payload
    }

    pub(super) fn effective_result_limit_for_mode(&self, is_content: bool) -> u64 {
        if is_content {
            if self.settings.max_results == 0 {
                DEFAULT_CONTENT_QUERY_LIMIT
            } else {
                self.settings.max_results.clamp(20, 2000)
            }
        } else if self.settings.max_results == 0 {
            // 传 0 由 C++ SearchPlugin 自动放开至 Everything 级 10,000 条（配 GPUI uniform_list O(1) 虚拟化零卡顿）
            0
        } else {
            self.settings.max_results.clamp(20, DEFAULT_UNLIMITED_QUERY_LIMIT)
        }
    }

    pub(super) fn stop_active_search(&mut self, cx: &mut Context<Self>) {
        let was_running = self.searching || self.progressive_scan.is_some();
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        self.query_seq = self.query_seq.wrapping_add(1);
        self.searching = false;
        self.service_initializing = false;
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;
        self.live_watch_guard.clear_dirty_pending();
        if was_running && is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }
        cx.notify();
    }

    pub(super) fn schedule_debounced_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        // 计算器与高亮词 0ms 瞬时响应，绝不等待防抖
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        // 网址直达同样 0ms 瞬时响应（全文模式除外，避免与正文检索语义冲突）
        self.url_direct = if is_content_only {
            None
        } else {
            parse_direct_url_query(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        let backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        let delay_ms = resolve_search_debounce_ms(&backend_q, self.category, mode);
        if delay_ms == 0 {
            self.trigger_search(cx);
            return;
        }

        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        let my_debounce = self.debounce_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.debounce_seq == my_debounce {
                    view.trigger_search(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn schedule_cancel_self_heal(&mut self, cancelled_seq: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(45))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq == cancelled_seq
                    && view.window_visible
                    && (!view.query.trim().is_empty()
                        || view.folder_scope.is_some()
                        || view.settings.empty_query_show_all)
                {
                    view.trigger_search_internal(None, false, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn build_viewport_open_payload(&self, backend_query: &str) -> Value {
        compose_viewport_open_payload(&self.settings, self.query_seq, backend_query)
    }

    pub(super) fn trigger_search(&mut self, cx: &mut Context<Self>) {
        self.trigger_search_internal(None, false, cx);
    }

    pub(super) fn trigger_search_internal(
        &mut self,
        retry_started: Option<Instant>,
        silent: bool,
        cx: &mut Context<Self>,
    ) {
        self.selection = batch::Selection::default();
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        // 处于显式网页搜索引擎胶囊态时跳过本地文件服务查询，零磁盘/管道开销
        if self.active_web_engine_id.is_some() {
            self.searching = false;
            self.progressive_scan = None;
            self.content_scan_paused = None;
            self.scan_progress = None;
            self.calc_result = None;
            self.url_direct = None;
            self.error_banner = None;
            cx.notify();
            return;
        }
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        self.url_direct = if is_content_only {
            None
        } else {
            parse_direct_url_query(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let was_running = self.searching || self.progressive_scan.is_some();
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        self.query_seq = self.query_seq.wrapping_add(1);
        let my_seq = self.query_seq;
        if retry_started.is_none() && !silent {
            self.action_notice = None;
        }

        let mut backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        // 显式点选任意文件分类标签（文档/图片/代码/视频/音频/压缩包/文件夹）时始终列出该分类全量文件，
        // 即使关闭「空输入显示全盘文件」也能点击分类即见完整列表
        if backend_q.is_empty()
            && self.folder_scope.is_none()
            && self.category != "all"
            && self.category != "content"
        {
            if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == self.category) {
                if !spec.prefix.is_empty() {
                    backend_q = spec.prefix.to_string();
                }
            }
        }

        let is_content = is_effective_content_search(&backend_q, self.category, mode);
        let is_explicit_calc =
            (q.starts_with('=') || q.starts_with('\u{FF1D}')) && self.calc_result.is_some();
        let needs_file_service = query_requires_file_service(
            &self.settings,
            &q,
            &backend_q,
            self.category,
            mode,
            self.folder_scope.is_some(),
            is_explicit_calc,
        );
        let empty_browse_enabled =
            backend_q.is_empty() && !is_content && self.settings.empty_query_show_all && needs_file_service;
        let next_will_query_service = (!backend_q.is_empty() && !is_explicit_calc) || empty_browse_enabled;

        // 仅在真正清空回经典首页且此前有在途查询时发送显式 search.cancel；
        // 非空或全量浏览新查询交由服务端 issueServerEpoch 原子顶替旧查询，杜绝 detached cancel 竞态误杀！
        if should_dispatch_explicit_cancel_before_query(was_running, !next_will_query_service)
            && retry_started.is_none()
            && is_ipc_connected()
        {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }

        if is_ipc_connected() {
            if !next_will_query_service {
                self.close_active_viewport_session();
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                cx.notify();
                return;
            }

            if !silent {
                self.searching = true;
            }
            if retry_started.is_some() {
                self.service_initializing = true;
                self.error_banner = None;
            }

            let limit = self.effective_result_limit_for_mode(is_content);

            // 1. 0ms 瞬搜快轨：仅当后续确需等待全盘文件服务时并发先出本地高置信应用/书签；
            // 纯本地免服务模式直接由 openViewport local_offline 单次 0ms 返回完整结果，无需双发
            if !silent
                && needs_file_service
                && !is_content
                && self.folder_scope.is_none()
                && self.category == "all"
                && !has_search_scope_prefix(&q)
                && q.chars().count() >= 2
            {
                let q_slot = self.async_queue.clone();
                let raw_q = q.clone();
                call_rpc(
                    "search",
                    "search.queryLocalInstant",
                    json!({
                        "query": raw_q,
                        "rankingProfile": self.settings.ranking_profile,
                        "resultTypeOrder": self.settings.result_type_order,
                        "disabledResultTypes": self.settings.disabled_result_types,
                        "enableAppsAndCommands": self.settings.enable_apps_and_commands,
                        "includeBookmarks": self.settings.include_bookmarks,
                    }),
                    move |val| {
                        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
                        let hits: Vec<SearchHit> = val
                            .get("results")
                            .and_then(Value::as_array)
                            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
                            .unwrap_or_default();
                        if !hits.is_empty() {
                            Self::push_async(
                                &q_slot,
                                AsyncUiUpdate::LocalInstantResults {
                                    seq: my_seq,
                                    hits,
                                    elapsed_ms,
                                },
                            );
                        }
                    },
                );
            }

            // 2. 主检索引擎路由：全文/混合走渐进流式 search.query；文件名与空输入全盘浏览走全规模自适应虚拟视口 search.openViewport
            if is_content {
                self.close_active_viewport_session();
                self.results.clear();
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                self.progressive_scan = Some(ProgressiveScanState {
                    seq: my_seq,
                    backend_query: backend_q.clone(),
                    mode,
                    cursor: 0,
                    plan_id: 0,
                    total_candidates: 0,
                    accumulated_ms: 0,
                    target_limit: limit as usize,
                    seen_paths: HashSet::new(),
                });
                self.dispatch_progressive_slice(
                    my_seq,
                    backend_q,
                    mode,
                    0,
                    0,
                    limit as usize,
                    cx,
                );
            } else {
                // 空查询全量浏览（如开启「未输入时显示全部文件」）耗时可能较长，非静默触发前
                // 先 0ms 释放旧虚拟视口并清空旧结果以立即切入加载态，绝不滞留上一次搜索结果
                if !silent && backend_q.is_empty() {
                    self.close_active_viewport_session();
                    self.results.clear();
                    self.selected_idx = None;
                    self.vscroll_row_pos = 0.0;
                    self.var_vscroll_px = 0.0;
                    self.elapsed_ms = 0;
                }
                let payload = self.build_viewport_open_payload(&backend_q);
                let q_slot = self.async_queue.clone();
                self.live_watch_guard
                    .begin_viewport_open(my_seq, Instant::now());
                self.ensure_async_pump(cx);
                call_rpc("search", "search.openViewport", payload, move |val| {
                    Self::handle_viewport_open_rpc_response(val, my_seq, silent, &q_slot);
                });
            }
            cx.notify();
        } else {
            self.viewport.reset();
            let started = Instant::now();
            self.searching = false;
            self.service_initializing = false;
            if q.is_empty() && self.folder_scope.is_none() {
                self.results.clear();
            } else {
                let mut hits = standalone_local_scan(
                    &q,
                    self.folder_scope.as_deref(),
                    self.category,
                    if self.settings.max_results == 0 {
                        1000
                    } else {
                        self.settings.max_results.clamp(20, 2000) as usize
                    },
                );
                sort_hits(
                    &mut hits,
                    &self.settings.sort_field,
                    self.settings.sort_direction,
                    &self.prop_cache,
                );
                self.results = hits;
            }
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
            cx.notify();
        }
    }

    pub(super) fn handle_viewport_open_rpc_response(
        val: Value,
        seq: u64,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = val
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);
        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };
        let session_id = parse_u64_field(&val, "sessionId");
        let session_mode = val
            .get("sessionMode")
            .and_then(Value::as_str)
            .unwrap_or("sorted_4b")
            .to_string();
        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));
        let pinned_hits: Vec<SearchHit> = val
            .get("pinnedResults")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let first_page: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let total_matched = parse_u64_field(&val, "totalMatched") as usize;
        let effective_total = if total_matched == 0 && !first_page.is_empty() {
            first_page.len()
        } else {
            total_matched
        };

        Self::push_async(
            queue,
            AsyncUiUpdate::ViewportOpened {
                seq,
                session_id,
                session_mode,
                total_matched: effective_total,
                total_indexed,
                pinned_hits,
                first_page,
                elapsed_ms,
                initializing,
                busy,
                error: friendly_err,
                silent,
            },
        );
    }

    pub(super) fn dispatch_progressive_slice(
        &mut self,
        seq: u64,
        backend_query: String,
        mode: &'static str,
        cursor: u64,
        plan_id: u64,
        remaining_limit: usize,
        cx: &mut Context<Self>,
    ) {
        let payload = self.build_query_payload(
            &backend_query,
            mode,
            remaining_limit.max(1) as u64,
            true,
            cursor,
            plan_id,
        );
        let q_slot = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.query", payload, move |val| {
            Self::handle_query_rpc_response(val, seq, true, false, &q_slot);
        });
    }

    pub(super) fn handle_query_rpc_response(
        val: Value,
        seq: u64,
        progressive_slice: bool,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = val
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);

        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };

        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));

        // 100% 信任后端分类前缀过滤结果，绝不做会静默丢弃 .wps/.ofd/.vue/.lua 等合法文件的前端二次过滤！
        let hits: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();

        let has_more = val
            .get("hasMore")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let next_cursor = parse_u64_field(&val, "nextCursor");
        let plan_id = parse_u64_field(&val, "planId");
        let total_candidates = parse_u64_field(&val, "totalCandidates");

        Self::push_async(
            queue,
            AsyncUiUpdate::QueryResults {
                seq,
                hits,
                elapsed_ms,
                total_indexed,
                initializing,
                busy,
                error: friendly_err,
                has_more,
                next_cursor,
                plan_id,
                total_candidates,
                progressive_slice,
                silent,
            },
        );
    }

    pub(super) fn schedule_cold_start_retry(&mut self, retry_seq: u64, cx: &mut Context<Self>) {
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COLD_START_RETRY_INTERVAL_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq != retry_seq {
                    return;
                }
                if started.elapsed() < Duration::from_secs(COLD_START_RETRY_MAX_SECS) {
                    view.trigger_search_internal(Some(started), false, cx);
                } else {
                    view.service_initializing = false;
                    view.searching = false;
                    view.error_banner =
                        Some(i18n::tr_zh_str("全盘索引服务首次建库耗时较长，请稍后重试"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── 搜索历史自动沉淀与操作 ──────────────────────────────────────────────

    pub(super) fn schedule_auto_record_history(&mut self, cx: &mut Context<Self>) {
        let term = self.query.trim().to_string();
        if !is_recordable_search_query(&term) {
            return;
        }
        self.history_record_seq = self.history_record_seq.wrapping_add(1);
        let ticket = self.history_record_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_HISTORY_AUTO_RECORD_DELAY_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.history_record_seq == ticket && view.query.trim() == term {
                    view.record_search_history(&term, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn record_search_history(&mut self, raw_term: &str, cx: &mut Context<Self>) {
        let trimmed = raw_term.trim();
        if !is_recordable_search_query(trimmed) {
            return;
        }
        if self.last_recorded_query.eq_ignore_ascii_case(trimmed) {
            return;
        }
        self.last_recorded_query = trimmed.to_string();
        let lower = trimmed.to_lowercase();
        let prev_count = self
            .search_history
            .iter()
            .find(|h| h.search.to_lowercase() == lower)
            .map(|h| h.search_count)
            .unwrap_or(0);
        self.search_history
            .retain(|h| h.search.to_lowercase() != lower);
        self.search_history.insert(
            0,
            SearchHistoryItem {
                search: trimmed.to_string(),
                search_count: prev_count + 1,
                last_search_date: 0,
            },
        );
        self.search_history.truncate(SEARCH_HISTORY_MAX_ITEMS);

        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.recordSearch",
                json!({ "query": trimmed, "search": trimmed }),
            );
        }
        cx.notify();
    }

    pub(super) fn remove_history_item(&mut self, term: &str, cx: &mut Context<Self>) {
        let lower = term.trim().to_lowercase();
        self.search_history
            .retain(|h| h.search.trim().to_lowercase() != lower);
        if self.last_recorded_query.to_lowercase() == lower {
            self.last_recorded_query.clear();
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.removeSearchHistory",
                json!({ "search": term, "query": term }),
            );
        }
        cx.notify();
    }

    pub(super) fn clear_all_history(&mut self, cx: &mut Context<Self>) {
        self.search_history.clear();
        self.last_recorded_query.clear();
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.clearSearchHistory", json!({}));
        }
        self.action_notice = Some(i18n::tr_zh_str("已清空最近搜索历史"));
        cx.notify();
    }

    // ── 固定常用搜索 (Pinned Searches) ───────────────────────────────────────

    pub(super) fn is_current_search_pinned(&self) -> bool {
        let q = self.query.trim();
        if q.is_empty() && self.folder_scope.is_none() {
            return false;
        }
        self.settings.pinned_searches.iter().any(|p| {
            p.query.eq_ignore_ascii_case(q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        })
    }

    pub(super) fn toggle_pin_current_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        if q.is_empty() && self.folder_scope.is_none() {
            self.action_notice = Some(i18n::tr_zh_str("请先输入关键词或限定目录后再固定搜索"));
            cx.notify();
            return;
        }
        if let Some(pos) = self.settings.pinned_searches.iter().position(|p| {
            p.query.eq_ignore_ascii_case(&q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        }) {
            let removed = self.settings.pinned_searches.remove(pos);
            if self.settings.default_pinned_search_id == removed.id {
                self.settings.default_pinned_search_id.clear();
                self.save_settings_patch(json!({
                    "defaultPinnedSearchId": "",
                    "uiPreferences": { "defaultPinnedSearchId": "" }
                }));
            }
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已取消固定搜索：{{name}}",
                &[("name", removed.name.as_str())],
            ));
        } else {
            let label = if !q.is_empty() {
                q.clone()
            } else {
                self.folder_scope
                    .as_deref()
                    .map(folder_scope_display_label)
                    .unwrap_or_else(|| i18n::tr_zh_str("常用搜索"))
            };
            let id = format!(
                "pin-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            self.settings.pinned_searches.insert(
                0,
                PinnedSearchItem {
                    id,
                    name: label.clone(),
                    query: q,
                    folder_scope: self.folder_scope.clone(),
                    category: if self.category == "all" {
                        None
                    } else {
                        Some(self.category.to_string())
                    },
                    search_mode: if self.search_mode == "name" {
                        None
                    } else {
                        Some(self.search_mode.to_string())
                    },
                },
            );
            self.settings.pinned_searches.truncate(24);
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已固定常用搜索：{{name}}",
                &[("name", label.as_str())],
            ));
        }
        cx.notify();
    }

    pub(super) fn apply_pinned_search(
        &mut self,
        item: &PinnedSearchItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_apply_default_scope_on_settings_sync = false;
        self.last_applied_launch_scope = None;
        self.folder_scope = item.folder_scope.clone();
        self.search_mode = canonical_backend_search_mode(
            item.search_mode.as_deref().unwrap_or("name"),
        );
        self.category = resolved_pinned_search_category(item);
        self.content_sub_scope = None;
        self.query = item.query.clone();
        let q_val = item.query.clone();
        self.query_input.update(cx, |st, cx| {
            st.set_value(q_val, window, cx);
            st.focus(window, cx);
        });
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

}
