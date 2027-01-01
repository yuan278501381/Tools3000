//! 搜索查询与虚拟视口执行引擎（多核并行名称检索、16B 排序键、视口分页、重复文件判重与内容委派）。
//!
//! 由 `ipc::dispatch` 路由调用，全面按 `client_sid` 隔离会话、取消世代与历史快照；
//! 文档内容检索与渐进扫描由高内聚兄弟模块 `ipc::search_content_exec` 承载。

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use serde_json::{Value, json};

use crate::content::extractors::ContentFormatFilter;
use crate::index::exclude_store::{PathExclusionMatcher, normalize_drive_json};
use crate::index::mft_usn::{VolumeIndex, query_disk_file_metadata_no_open};
use crate::index::store::SearchResultItem;
use crate::ipc::auth::{
    PipeClientAuthSession, expand_query_env_for_client, is_path_allowed_for_client,
    is_sensitive_credential_path_external,
};
use crate::ipc::dispatch::{InFlightQueryGuard, ServiceRuntimeState};
use crate::ipc::folder_handlers::select_active_search_volumes;
use crate::ipc::protocol::{
    DEFAULT_CONTENT_MAX_RESULTS, MAX_DRIVE_ITEMS, MAX_EXCLUDE_ITEMS, MAX_EXCLUDE_UTF8_BYTES,
    MAX_QUERY_UTF8_BYTES, MAX_RESULTS,
};
use crate::ipc::search_content_exec::{
    handle_open_viewport_content_query, parse_content_format_filter, run_content_search_batch,
};
use crate::lifecycle::memory_policy::compute_max_concurrent_heavy_queries;
use crate::query::duplicate::{
    filter_duplicate_viewport_hits, filter_duplicates_with_acl_guard,
};
use crate::query::expression::{
    SearchDuplicateMode, SearchExpression, SearchParseOptions,
};
use crate::query::history::RunHistorySnapshot;
use crate::query::parallel_scan::{
    collect_viewport_hits_parallel, sort_viewport_hits_parallel,
};
use crate::query::viewport::{
    CompactSlotRef64, DEFAULT_PAGE_SIZE, DirectVolumeChunkTable, MAX_PAGE_SIZE, MIN_PAGE_SIZE,
    SearchExcludeOptions, ViewportSortField,
};
use crate::win_utils::normalize_path_key;

pub(crate) fn handle_fetch_viewport_page(
    state: &Arc<ServiceRuntimeState>,
    req: &Value,
    auth: &PipeClientAuthSession,
    is_external: bool,
) -> Value {
    let _in_flight = InFlightQueryGuard::enter(state);
    let t0 = Instant::now();
    state.mark_user_activity();
    let sid = req.get("sessionId").and_then(Value::as_u64).unwrap_or(0);
    let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = req
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_PAGE_SIZE as u64) as usize;

    let slice = state
        .viewport_store
        .fetch_page(sid, offset, limit, &auth.client_sid, Some(auth));
    if !slice.found || slice.stale {
        return json!({
            "success": false,
            "stale": true,
            "sessionId": sid,
            "offset": offset,
            "totalMatched": 0,
            "results": []
        });
    }

    let hist_snap = state
        .history_registry
        .bucket_for(&auth.client_sid)
        .capture_run_snapshot(Some(auth));
    let mut items_json = serialize_result_items(&slice.items, &hist_snap, is_external);
    if auth.is_system_service_boundary() && !auth.is_privileged_admin_or_system() {
        items_json.retain(|item| {
            item.get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| is_path_allowed_for_client(p, auth))
        });
    }

    json!({
        "success": true,
        "stale": false,
        "sessionId": slice.session_id,
        "offset": slice.offset,
        "totalMatched": slice.total_matched,
        "elapsedMs": t0.elapsed().as_millis() as u64,
        "results": items_json
    })
}

pub(crate) fn handle_open_viewport(
    state: &Arc<ServiceRuntimeState>,
    req: &Value,
    auth: &PipeClientAuthSession,
    is_external: bool,
) -> Value {
    let _in_flight = InFlightQueryGuard::enter(state);
    let t0 = Instant::now();
    state.mark_user_activity();
    let client_sid = auth.client_sid.as_str();

    let vp_query = match req.get("query") {
        None => String::new(),
        Some(v) => {
            let Some(q) = v.as_str() else {
                return json!({ "success": false, "results": [], "error": "query must be a string" });
            };
            if q.len() > MAX_QUERY_UTF8_BYTES {
                return json!({ "success": false, "results": [], "error": "query exceeds 1024-byte limit" });
            }
            expand_query_env_for_client(q, auth)
        }
    };

    let query_id = req.get("queryId").and_then(Value::as_u64).unwrap_or(0);
    let requested_drives = req
        .get("drives")
        .map(normalize_drive_json)
        .unwrap_or_default();
    let exclude_opts = parse_exclude_options(req, auth);
    let parse_opts = SearchParseOptions {
        pinyin_enabled: req
            .get("pinyinEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        match_path: req.get("matchPath").and_then(Value::as_bool).unwrap_or(false),
        case_sensitive: req
            .get("caseSensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let max_results = req.get("maxResults").and_then(Value::as_u64).unwrap_or(0) as usize;
    let sort_field = ViewportSortField::parse(
        req.get("sortField")
            .and_then(Value::as_str)
            .unwrap_or("relevance"),
    );
    let sort_asc = req
        .get("sortDirection")
        .and_then(Value::as_str)
        .unwrap_or("asc")
        != "desc";
    let page_size = (req
        .get("pageSize")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_PAGE_SIZE as u64) as usize)
        .clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE);

    let tracker = state.epoch_registry.tracker_for(client_sid);
    let server_epoch = tracker.issue_server_epoch(query_id > 0);
    state.concurrency_gate.notify_all();
    let is_cancelled = || {
        !state.is_running.load(Ordering::Acquire) || tracker.is_server_epoch_stale(server_epoch)
    };

    let max_heavy = compute_max_concurrent_heavy_queries(
        state.main_pipe_worker_count.load(Ordering::Acquire),
        state.db_on_rotational_hdd.load(Ordering::Acquire),
    );
    let Some(_lease) = state
        .concurrency_gate
        .acquire_or_cancel(max_heavy, is_cancelled)
    else {
        return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
    };

    state.set_all_cold_usn_batching(false);
    state.flush_all_pending_usn();

    let all_vols = state.snapshot_volumes();
    let (active_vols, indexing_drives, total_indexed, combined_gen) =
        select_active_search_volumes(&all_vols, &requested_drives, client_sid);

    if exclude_opts.exclude_folders && exclude_opts.exclude_files && exclude_opts.exclude_shortcuts {
        state.viewport_store.close_session(0, client_sid);
        return json!({
            "success": true,
            "available": true,
            "status": "ready",
            "sessionId": 0,
            "sessionMode": "filtered_empty",
            "totalMatched": 0,
            "totalIndexedFiles": total_indexed,
            "indexGeneration": combined_gen,
            "offset": 0,
            "pageSize": page_size,
            "sortField": sort_field.as_str(),
            "sortDirection": if sort_asc { "asc" } else { "desc" },
            "elapsedMs": t0.elapsed().as_millis() as u64,
            "cancelled": false,
            "results": []
        });
    }

    let is_empty_browse = vp_query.is_empty();
    let use_direct_zero_copy = is_empty_browse && sort_field == ViewportSortField::Relevance;

    let mut dupe_mode = SearchDuplicateMode::None;
    let mut dupe_groups = 0usize;

    let (session_id, session_mode_str, total_matched) = if use_direct_zero_copy {
        let mut tables = Vec::with_capacity(active_vols.len());
        let mut total = 0usize;
        for v in &active_vols {
            let Some(tbl) = DirectVolumeChunkTable::build_for_volume_cancellable(
                v,
                &exclude_opts,
                &is_cancelled,
            ) else {
                return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
            };
            total += tbl.total_live as usize;
            tables.push(tbl);
        }
        if max_results > 0 && total > max_results {
            total = max_results;
        }
        let sid = state.viewport_store.store_direct_chunked_session(
            client_sid,
            auth.is_privileged_admin_or_system(),
            is_external,
            combined_gen,
            active_vols,
            exclude_opts,
            tables,
            max_results,
        );
        (sid, "direct_chunked", total)
    } else {
        let expr = if is_empty_browse {
            SearchExpression::default()
        } else {
            SearchExpression::parse(&vp_query, parse_opts)
        };

        // 显式 `content:` 过滤走内容检索视口通道：绝不允许空 `or_groups` 放行全盘全部文件！
        if !is_empty_browse && expr.has_content_filter() {
            let format_filter = match parse_content_format_filter(req) {
                Ok(f) => f,
                Err(err_resp) => return err_resp,
            };
            let plan = SearchExpression::build_content_plan(&vp_query, false, parse_opts);
            let hist_snap = state
                .history_registry
                .bucket_for(client_sid)
                .capture_run_snapshot(Some(auth));
            return handle_open_viewport_content_query(
                state,
                &active_vols,
                &indexing_drives,
                total_indexed,
                combined_gen,
                &plan,
                &exclude_opts,
                format_filter.as_ref(),
                sort_field,
                sort_asc,
                max_results,
                page_size,
                &hist_snap,
                auth,
                is_external,
                t0,
                &is_cancelled,
            );
        }

        dupe_mode = expr.duplicate_mode();
        let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);

        // 1. 多核并行扫描（含两遍目录位图预筛 + 增量前缀缓存 + 祖先排除 + 零堆分配热循环）
        let Some(mut hits) = collect_viewport_hits_parallel(
            &active_vols,
            &expr,
            is_empty_browse,
            parse_opts,
            &exclude_opts,
            &matcher,
            auth,
            &is_cancelled,
        ) else {
            return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
        };

        if expr.has_duplicate_filter() {
            let outcome =
                filter_duplicate_viewport_hits(&active_vols, dupe_mode, &mut hits, is_cancelled);
            dupe_groups = outcome.total_groups;
            if is_cancelled() {
                return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
            }
        }

        // 2. 16B 定长排序键并行提取 + 零分配纯整型排序（严禁对所有命中项提前物化完整路径！）
        let hist_snap = state
            .history_registry
            .bucket_for(client_sid)
            .capture_run_snapshot(Some(auth));
        if !sort_viewport_hits_parallel(
            &active_vols,
            &mut hits,
            &expr,
            sort_field,
            sort_asc,
            &hist_snap,
            dupe_mode,
            &is_cancelled,
        ) {
            return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
        }

        let refs: Vec<CompactSlotRef64> = hits
            .into_iter()
            .map(|h| CompactSlotRef64 {
                slot_idx: h.slot_idx,
                volume_idx: h.volume_idx,
                flags: 0,
            })
            .collect();
        let total = if max_results > 0 {
            refs.len().min(max_results)
        } else {
            refs.len()
        };
        let (sid, mode) = state.viewport_store.store_sorted_session(
            client_sid,
            auth.is_privileged_admin_or_system(),
            is_external,
            combined_gen,
            sort_field,
            sort_asc,
            active_vols,
            refs,
            max_results,
        );
        (sid, mode.as_str(), total)
    };

    // 3. 仅对第 0 页（<= 256 行）按需物化完整路径与元数据
    let first_page = state
        .viewport_store
        .fetch_page(session_id, 0, page_size, client_sid, Some(auth));
    let hist_snap = state
        .history_registry
        .bucket_for(client_sid)
        .capture_run_snapshot(Some(auth));
    let mut items_json = serialize_result_items(&first_page.items, &hist_snap, is_external);
    if auth.is_system_service_boundary() && !auth.is_privileged_admin_or_system() {
        items_json.retain(|item| {
            item.get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| is_path_allowed_for_client(p, auth))
        });
    }

    let mut resp = json!({
        "success": true,
        "available": true,
        "status": "ready",
        "sessionId": session_id,
        "sessionMode": session_mode_str,
        "totalMatched": total_matched,
        "totalIndexedFiles": total_indexed,
        "indexGeneration": combined_gen,
        "offset": 0,
        "pageSize": page_size,
        "sortField": sort_field.as_str(),
        "sortDirection": if sort_asc { "asc" } else { "desc" },
        "elapsedMs": t0.elapsed().as_millis() as u64,
        "cancelled": false,
        "results": items_json
    });
    if dupe_mode != SearchDuplicateMode::None {
        resp["duplicateMode"] = Value::String(
            if dupe_mode == SearchDuplicateMode::FileSize {
                "size"
            } else {
                "name"
            }
            .to_string(),
        );
        resp["duplicateGroups"] = Value::from(dupe_groups);
    }
    if !indexing_drives.is_empty() {
        resp["partialIndex"] = Value::Bool(true);
        resp["indexingDrives"] = Value::Array(
            indexing_drives
                .iter()
                .map(|c| Value::String(c.to_string()))
                .collect(),
        );
    }
    resp
}

pub(crate) fn handle_default_search(
    state: &Arc<ServiceRuntimeState>,
    req_opt: Option<&Value>,
    raw_input: &str,
    auth: &PipeClientAuthSession,
    is_external: bool,
) -> Value {
    let _in_flight = InFlightQueryGuard::enter(state);
    let t0 = Instant::now();
    state.mark_user_activity();
    let client_sid = auth.client_sid.as_str();

    let mut query_str = String::new();
    let mut search_mode = "name".to_string();
    let mut enabled_drives = Vec::new();
    let mut exclude_opts = SearchExcludeOptions::default();
    let mut parse_opts = SearchParseOptions::default();
    let mut requested_limit = 100usize;
    let mut limit_was_auto_zero = false;
    let mut progressive = false;
    let mut request_cursor = 0usize;
    let mut requested_plan_id = 0u64;
    let mut query_id = 0u64;
    let mut format_filter: Option<ContentFormatFilter> = None;

    if let Some(req) = req_opt {
        if let Some(qv) = req.get("query") {
            let Some(q) = qv.as_str() else {
                return json!({ "results": [], "error": "query must be a string" });
            };
            if q.len() > MAX_QUERY_UTF8_BYTES {
                return json!({ "results": [], "error": "query exceeds 1024-byte limit" });
            }
            query_str = expand_query_env_for_client(q, auth);
        }
        if let Some(m) = req.get("searchMode").and_then(Value::as_str) {
            if !matches!(m, "name" | "both" | "content") {
                return json!({ "results": [], "error": "invalid search mode" });
            }
            search_mode = m.to_string();
        }
        if let Some(d) = req.get("drives") {
            if let Some(arr) = d.as_array() {
                if arr.len() > MAX_DRIVE_ITEMS {
                    return json!({ "results": [], "error": "too many drives" });
                }
                enabled_drives = normalize_drive_json(d);
            } else if !d.is_null() {
                return json!({ "results": [], "error": "drives must be an array" });
            }
        }
        exclude_opts = parse_exclude_options(req, auth);
        parse_opts.pinyin_enabled = req
            .get("pinyinEnabled")
            .or_else(|| req.get("pinyin"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        parse_opts.match_path = req.get("matchPath").and_then(Value::as_bool).unwrap_or(false);
        parse_opts.case_sensitive = req
            .get("caseSensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        progressive = req
            .get("progressive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        request_cursor = req.get("cursor").and_then(Value::as_u64).unwrap_or(0) as usize;
        requested_plan_id = req.get("planId").and_then(Value::as_u64).unwrap_or(0);
        query_id = req.get("queryId").and_then(Value::as_u64).unwrap_or(0);

        if let Some(lim) = req.get("limit") {
            if let Some(u) = lim.as_u64() {
                if u == 0 {
                    limit_was_auto_zero = true;
                    requested_limit = MAX_RESULTS;
                } else {
                    requested_limit = (u as usize).min(MAX_RESULTS);
                }
            } else if let Some(i) = lim.as_i64() {
                if i <= 0 {
                    limit_was_auto_zero = true;
                    requested_limit = MAX_RESULTS;
                } else {
                    requested_limit = (i as usize).min(MAX_RESULTS);
                }
            } else {
                return json!({ "results": [], "error": "limit must be an integer" });
            }
        }

        format_filter = match parse_content_format_filter(req) {
            Ok(f) => f,
            Err(err_resp) => return err_resp,
        };
    } else {
        if raw_input.len() > MAX_QUERY_UTF8_BYTES {
            return json!({ "results": [], "error": "query exceeds 1024-byte limit" });
        }
        query_str = expand_query_env_for_client(raw_input, auth);
    }

    let tracker = state.epoch_registry.tracker_for(client_sid);
    let server_epoch = tracker.issue_server_epoch(query_id > 0);
    state.concurrency_gate.notify_all();
    let is_cancelled = || {
        !state.is_running.load(Ordering::Acquire) || tracker.is_server_epoch_stale(server_epoch)
    };

    let max_heavy = compute_max_concurrent_heavy_queries(
        state.main_pipe_worker_count.load(Ordering::Acquire),
        state.db_on_rotational_hdd.load(Ordering::Acquire),
    );
    let Some(_lease) = state
        .concurrency_gate
        .acquire_or_cancel(max_heavy, is_cancelled)
    else {
        return json!({ "results": [], "cancelled": true, "elapsedMs": 0 });
    };

    state.set_all_cold_usn_batching(false);
    state.flush_all_pending_usn();

    let all_vols = state.snapshot_volumes();
    let (active_vols, indexing_drives, total_indexed, _) =
        select_active_search_volumes(&all_vols, &enabled_drives, client_sid);

    if query_str.is_empty() {
        let mut resp = json!({
            "results": [],
            "totalIndexedFiles": total_indexed,
            "elapsedMs": 0
        });
        if !indexing_drives.is_empty() {
            resp["partialIndex"] = Value::Bool(true);
            resp["indexingDrives"] = Value::Array(
                indexing_drives
                    .iter()
                    .map(|c| Value::String(c.to_string()))
                    .collect(),
            );
        }
        return resp;
    }

    let expr = SearchExpression::parse(&query_str, parse_opts);
    let is_explicit_content = expr.has_content_filter();
    let is_content_req = is_explicit_content || search_mode == "content" || search_mode == "both";
    if limit_was_auto_zero && is_content_req {
        requested_limit = DEFAULT_CONTENT_MAX_RESULTS;
    }

    let hist_snap = state
        .history_registry
        .bucket_for(client_sid)
        .capture_run_snapshot(Some(auth));

    let mut out_results: Vec<Value> = Vec::new();
    let mut prog_meta: Option<(bool, usize, u64, usize)> = None;

    if is_explicit_content || search_mode == "content" {
        let plan =
            SearchExpression::build_content_plan(&query_str, !is_explicit_content, parse_opts);
        let (items, has_more, next_cursor, plan_id, total_cands) = run_content_search_batch(
            state,
            &active_vols,
            &plan,
            &search_mode,
            &enabled_drives,
            parse_opts,
            &exclude_opts,
            format_filter.as_ref(),
            requested_limit,
            progressive,
            request_cursor,
            requested_plan_id,
            &hist_snap,
            auth,
            &is_cancelled,
        );
        out_results = items;
        if progressive {
            prog_meta = Some((has_more, next_cursor, plan_id, total_cands));
        }
    } else if search_mode == "both" {
        let mut seen = HashSet::new();
        let is_first_slice = request_cursor == 0;
        let first_slice_name_cap = if is_first_slice && requested_limit > 1 {
            ((requested_limit * 3) / 4).max(1)
        } else {
            0
        };

        let mut extra_name_hits: Vec<crate::index::store::SearchResultItem> = Vec::new();
        if is_first_slice {
            let probe_name_cap = requested_limit.saturating_add(1);
            let name_hits = run_name_search(
                &active_vols,
                &expr,
                parse_opts,
                &exclude_opts,
                &hist_snap,
                probe_name_cap,
                auth,
                &is_cancelled,
            );
            for r in name_hits {
                let key = normalize_path_key(&r.full_path);
                if out_results.len() < first_slice_name_cap {
                    if seen.insert(key) {
                        out_results.push(serialize_single_item(&r, &hist_snap));
                    }
                } else {
                    extra_name_hits.push(r);
                }
            }
        }

        let content_budget = requested_limit.saturating_sub(out_results.len());
        let mut content_has_more = false;
        let mut next_cursor = request_cursor;
        let mut plan_id = requested_plan_id;
        let mut total_cands = 0usize;

        if content_budget > 0 {
            let plan = SearchExpression::build_content_plan(&query_str, true, parse_opts);
            let (content_items, c_has_more, c_next_cursor, c_plan_id, c_total_cands) =
                run_content_search_batch(
                    state,
                    &active_vols,
                    &plan,
                    &search_mode,
                    &enabled_drives,
                    parse_opts,
                    &exclude_opts,
                    format_filter.as_ref(),
                    content_budget,
                    progressive,
                    request_cursor,
                    requested_plan_id,
                    &hist_snap,
                    auth,
                    &is_cancelled,
                );
            content_has_more = c_has_more;
            next_cursor = c_next_cursor;
            plan_id = c_plan_id;
            total_cands = c_total_cands;
            for item in content_items {
                if let Some(p) = item.get("path").and_then(Value::as_str)
                    && seen.insert(normalize_path_key(p))
                {
                    out_results.push(item);
                }
            }
        }

        // 若正文扫描已结束且首片未填满 limit，用剩余文件名命中补齐；其余保留以计算 file_name_has_more
        let mut file_name_has_more = false;
        for r in extra_name_hits {
            let key = normalize_path_key(&r.full_path);
            if seen.contains(&key) {
                continue;
            }
            if !content_has_more && out_results.len() < requested_limit {
                seen.insert(key);
                out_results.push(serialize_single_item(&r, &hist_snap));
            } else {
                file_name_has_more = true;
                break;
            }
        }

        if progressive {
            let overall_has_more = file_name_has_more || content_has_more;
            prog_meta = Some((overall_has_more, next_cursor, plan_id, total_cands));
        }
    } else {
        let name_hits = run_name_search(
            &active_vols,
            &expr,
            parse_opts,
            &exclude_opts,
            &hist_snap,
            requested_limit,
            auth,
            &is_cancelled,
        );
        out_results = serialize_result_items(&name_hits, &hist_snap, false);
    }

    if is_external {
        out_results.retain(|item| {
            item.get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| !is_sensitive_credential_path_external(p))
        });
    }
    if auth.is_system_service_boundary() && !auth.is_privileged_admin_or_system() {
        out_results.retain(|item| {
            item.get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| is_path_allowed_for_client(p, auth))
        });
    }

    let mut resp = json!({
        "results": out_results,
        "totalIndexedFiles": total_indexed,
        "elapsedMs": t0.elapsed().as_millis() as u64,
        "queryId": query_id,
        "cancelled": is_cancelled()
    });
    if let Some((has_more, next_cursor, plan_id, total_cands)) = prog_meta {
        resp["hasMore"] = Value::Bool(has_more);
        resp["nextCursor"] = Value::from(next_cursor);
        resp["planId"] = Value::from(plan_id);
        resp["totalCandidates"] = Value::from(total_cands);
    }
    if !indexing_drives.is_empty() {
        resp["partialIndex"] = Value::Bool(true);
        resp["indexingDrives"] = Value::Array(
            indexing_drives
                .iter()
                .map(|c| Value::String(c.to_string()))
                .collect(),
        );
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn run_name_search<F>(
    active_vols: &[Arc<VolumeIndex>],
    expr: &SearchExpression,
    parse_opts: SearchParseOptions,
    exclude_opts: &SearchExcludeOptions,
    hist_snap: &RunHistorySnapshot,
    max_count: usize,
    auth: &PipeClientAuthSession,
    is_cancelled: &F,
) -> Vec<SearchResultItem>
where
    F: Fn() -> bool + Sync,
{
    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let Some(mut hits) = collect_viewport_hits_parallel(
        active_vols,
        expr,
        false,
        parse_opts,
        exclude_opts,
        &matcher,
        auth,
        is_cancelled,
    ) else {
        return Vec::new();
    };

    if expr.has_duplicate_filter() {
        let dupe_mode = expr.duplicate_mode();
        let _ = filter_duplicate_viewport_hits(active_vols, dupe_mode, &mut hits, is_cancelled);
        if is_cancelled() {
            return Vec::new();
        }
        let mut results = Vec::with_capacity(hits.len());
        let mut seen_paths = HashSet::with_capacity(hits.len());
        for h in hits {
            if is_cancelled() {
                return Vec::new();
            }
            let Some(vol) = active_vols.get(h.volume_idx as usize) else {
                continue;
            };
            let Some(mut item) = vol.with_store_read(|s| s.materialize_slot(h.slot_idx as usize))
            else {
                continue;
            };
            if seen_paths.insert(normalize_path_key(&item.full_path)) {
                item.match_rank = expr.calculate_rank(&item.file_name);
                results.push(item);
            }
        }
        if dupe_mode == SearchDuplicateMode::FileSize && results.len() <= 4096 {
            let started = Instant::now();
            for (idx, item) in results.iter_mut().enumerate() {
                if is_cancelled() {
                    break;
                }
                if (idx & 0x03) == 0 && started.elapsed().as_millis() >= 150 {
                    break;
                }
                if !item.is_directory
                    && item.file_size == 0
                    && let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&item.full_path)
                {
                    item.file_size = sz;
                    if item.creation_time == 0 {
                        item.creation_time = ct;
                    }
                    if item.last_write_time == 0 {
                        item.last_write_time = mt;
                    }
                }
            }
        }
        let _ = filter_duplicates_with_acl_guard(
            &mut results,
            dupe_mode,
            auth.is_privileged_admin_or_system(),
            |p| is_path_allowed_for_client(p, auth),
        );
        if results.len() > max_count {
            results.truncate(max_count);
        }
        return results;
    }

    // 常规名称搜索：16B 定长排序键并行排序后，仅对最终 `max_count` 条物化完整路径！
    if !sort_viewport_hits_parallel(
        active_vols,
        &mut hits,
        expr,
        ViewportSortField::Relevance,
        true,
        hist_snap,
        SearchDuplicateMode::None,
        is_cancelled,
    ) {
        return Vec::new();
    }

    let mut results = Vec::with_capacity(max_count.min(hits.len()));
    let mut seen_paths = HashSet::with_capacity(max_count.min(hits.len()));
    for h in hits {
        if results.len() >= max_count || is_cancelled() {
            break;
        }
        let Some(vol) = active_vols.get(h.volume_idx as usize) else {
            continue;
        };
        let Some(mut item) = vol.with_store_read(|s| s.materialize_slot(h.slot_idx as usize))
        else {
            continue;
        };
        if !is_path_allowed_for_client(&item.full_path, auth) {
            continue;
        }
        if seen_paths.insert(normalize_path_key(&item.full_path)) {
            item.match_rank = expr.calculate_rank(&item.file_name);
            results.push(item);
        }
    }
    // 常规名称搜索同样按需回填前 256 条缺失实盘大小/时间的条目（50ms 预算护栏，消除 MFT 冷库 0 B 展示）
    let hydrate_started = Instant::now();
    for (idx, item) in results.iter_mut().take(256).enumerate() {
        if is_cancelled() {
            break;
        }
        if (idx & 0x07) == 0 && hydrate_started.elapsed().as_millis() >= 50 {
            break;
        }
        if !item.is_directory
            && (item.file_size == 0 || item.last_write_time == 0)
            && let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&item.full_path)
        {
            if item.file_size == 0 {
                item.file_size = sz;
            }
            if item.creation_time == 0 {
                item.creation_time = ct;
            }
            if item.last_write_time == 0 {
                item.last_write_time = mt;
            }
        }
    }
    results
}

fn parse_exclude_options(req: &Value, auth: &PipeClientAuthSession) -> SearchExcludeOptions {
    let mut opts = SearchExcludeOptions::default();
    if let Some(arr) = req.get("excludes").and_then(Value::as_array) {
        for ex in arr.iter().take(MAX_EXCLUDE_ITEMS) {
            if let Some(s) = ex.as_str()
                && !s.is_empty()
                && s.len() <= MAX_EXCLUDE_UTF8_BYTES
            {
                opts.patterns.push(expand_query_env_for_client(s, auth));
            }
        }
    }
    opts.exclude_hidden = req
        .get("excludeHidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    opts.exclude_system = req
        .get("excludeSystem")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    opts.exclude_folders = req
        .get("excludeFolders")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    opts.exclude_files = req
        .get("excludeFiles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    opts.exclude_shortcuts = req
        .get("excludeShortcuts")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    opts
}

fn serialize_single_item(r: &SearchResultItem, hist_snap: &RunHistorySnapshot) -> Value {
    let hist = hist_snap.lookup(&r.full_path);
    json!({
        "name": r.file_name,
        "path": r.full_path,
        "isDirectory": r.is_directory,
        "size": r.file_size,
        "creationTime": r.creation_time,
        "lastWriteTime": r.last_write_time,
        "lastAccessTime": r.last_access_time,
        "attributes": r.file_attributes,
        "matchRank": r.match_rank,
        "runCount": hist.run_count,
        "frecencyScore": hist.frecency_score
    })
}

fn serialize_result_items(
    items: &[SearchResultItem],
    hist_snap: &RunHistorySnapshot,
    filter_external_sensitive: bool,
) -> Vec<Value> {
    items
        .iter()
        .filter(|r| {
            !filter_external_sensitive || !is_sensitive_credential_path_external(&r.full_path)
        })
        .map(|r| serialize_single_item(r, hist_snap))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::store::FileRecordInit;
    use crate::index::volume_mount::VolumeDescriptor;

    #[test]
    fn both_mode_reserves_25_percent_content_quota_and_emits_has_more() {
        let dir = std::env::temp_dir().join(format!("t3k_both_mode_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mount_root = format!("{}\\", dir.to_string_lossy().trim_end_matches('\\'));
        let vol = Arc::new(VolumeIndex::new_local(VolumeDescriptor {
            volume_key: "T".to_string(),
            drive_letter: Some('T'),
            host_drive_letter: Some('T'),
            mount_root,
            drive_type: 3,
            ..Default::default()
        }));

        // 1) 创建 10 个文件名包含 "needle" 的空内容文件（远超 limit=4）
        for i in 0..10 {
            let fname = format!("needle_name_{i:02}.txt");
            std::fs::write(dir.join(&fname), b"no match in body").unwrap();
            vol.with_store_write(|s| {
                s.upsert(
                    &FileRecordInit {
                        frn: 100 + i as u64,
                        parent_frn: 5,
                        file_name: fname,
                        is_directory: false,
                        file_attributes: 0x20,
                        file_size: 16,
                        ..Default::default()
                    },
                    true,
                    false,
                );
            });
        }
        // 2) 创建 3 个文件名不含 "needle" 但正文包含 "needle" 的文件
        for i in 0..3 {
            let fname = format!("body_only_{i:02}.txt");
            std::fs::write(dir.join(&fname), b"this file mentions needle inside").unwrap();
            vol.with_store_write(|s| {
                s.upsert(
                    &FileRecordInit {
                        frn: 200 + i as u64,
                        parent_frn: 5,
                        file_name: fname,
                        is_directory: false,
                        file_attributes: 0x20,
                        file_size: 32,
                        ..Default::default()
                    },
                    true,
                    false,
                );
            });
        }
        vol.set_ready_for_query(true);

        let state = Arc::new(ServiceRuntimeState::new_ready_for_test(dir.clone()));
        state.add_volume(vol);
        let auth = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1000-2000-3000-1001",
            true,
            r"c:\users\",
            r"c:\users\tester\",
        );

        let req = json!({
            "action": "search",
            "query": "needle",
            "searchMode": "both",
            "limit": 4,
            "progressive": true,
            "cursor": 0
        });
        let resp = handle_default_search(&state, Some(&req), "", &auth, false);
        let results = resp["results"].as_array().expect("results array");
        assert_eq!(results.len(), 4);

        let content_hits = results
            .iter()
            .filter(|r| r.get("snippets").and_then(Value::as_array).is_some_and(|a| !a.is_empty()))
            .count();
        assert!(
            content_hits >= 1,
            "both mode must reserve >=25% slots for content search even when name hits exceed limit, got: {resp}"
        );
        assert_eq!(resp.get("hasMore").and_then(Value::as_bool), Some(true));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
