//! 搜索查询与虚拟视口执行引擎（名称检索、内容渐进检索、重复文件判重、视口分页与排序）。
//!
//! 由 `ipc::dispatch` 路由调用，全面按 `client_sid` 隔离会话、取消世代与历史快照。

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use crate::content::extractors::{ContentFormatFilter, ContentSearchEngine};
use crate::content::policy::{
    ContentCandidate, ContentCandidateLane, DEFAULT_COM_HEAVY_DEFER_HORIZON,
    DEFAULT_COM_HEAVY_STRIDE, DEFAULT_FAST_LANE_STRICT_LEAD_COUNT,
    DEFAULT_STRUCTURED_HEAVY_STRIDE, DeferredHeavyIndexQueue, HeavyFormatBulkhead,
    SLOW_FILE_TRIP_THRESHOLD_MS, assess_content_relevance, classify_content_candidate_lane,
    compute_heavy_bulkhead_limit, extract_extension_lower, is_heavy_content_extension,
    query_explicitly_targets_heavy_format,
};
use crate::index::exclude_store::{PathExclusionMatcher, normalize_drive_json};
use crate::index::mft_usn::{VolumeIndex, query_disk_file_metadata_no_open};
use crate::index::sensitive_guard::should_skip_metadata_handle_touch;
use crate::index::store::SearchResultItem;
use crate::ipc::auth::{
    PipeClientAuthSession, ScopedImpersonationGuard, expand_query_env_for_client,
    is_path_allowed_for_client, is_sensitive_credential_path_external,
};
use crate::ipc::dispatch::{InFlightQueryGuard, ServiceRuntimeState};
use crate::ipc::folder_handlers::select_active_search_volumes;
use crate::ipc::protocol::{
    DEFAULT_CONTENT_MAX_RESULTS, MAX_DRIVE_ITEMS, MAX_EXCLUDE_ITEMS, MAX_EXCLUDE_UTF8_BYTES,
    MAX_FORMAT_ITEMS, MAX_FORMAT_UTF8_BYTES, MAX_QUERY_UTF8_BYTES, MAX_RESULTS,
    PER_FILE_CONTENT_EXTRACT_BUDGET_MS, PROGRESSIVE_FIRST_SLICE_EMPTY_BUDGET_MS,
    PROGRESSIVE_FIRST_SLICE_MAX_HITS, PROGRESSIVE_FIRST_SLICE_WITH_HITS_MS,
    PROGRESSIVE_FOLLOWUP_MAX_BATCH_HITS, PROGRESSIVE_NEXT_SLICE_BUDGET_MS,
};
use crate::lifecycle::memory_policy::compute_max_concurrent_heavy_queries;
use crate::query::duplicate::{
    ViewportSlotHit, filter_duplicate_viewport_hits, filter_duplicates_with_acl_guard,
};
use crate::query::expression::{
    ContentSearchPlan, SearchDuplicateMode, SearchExpression, SearchParseOptions,
};
use crate::query::history::RunHistorySnapshot;
use crate::query::viewport::{
    CompactSlotRef64, DEFAULT_PAGE_SIZE, DirectVolumeChunkTable, MAX_PAGE_SIZE, MIN_PAGE_SIZE,
    SearchExcludeOptions, ViewportSortField,
};
use crate::win_utils::{monotonic_tick_ms, normalize_path_key};

const HEAVY_PER_FILE_EXTRACT_BUDGET_MS: u64 = 1_200;
const MAX_DEFERRED_HEAVY_QUEUE_BACKPRESSURE: usize = 32;

#[inline]
fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.is_char_boundary(s.len() - suffix.len())
        && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// 零完整路径拼接快速排除预筛（仅检验属性标志、快捷方式后缀与单段排除模式）。
#[inline]
fn prefilter_exclude_without_full_path(
    opts: &SearchExcludeOptions,
    matcher: &PathExclusionMatcher,
    name: &str,
    is_dir: bool,
    attrs: u32,
) -> bool {
    const ATTR_HIDDEN: u32 = 0x2;
    const ATTR_SYSTEM: u32 = 0x4;
    if opts.exclude_hidden && (attrs & ATTR_HIDDEN) != 0 {
        return false;
    }
    if opts.exclude_system && (attrs & ATTR_SYSTEM) != 0 {
        return false;
    }
    if opts.exclude_folders && is_dir {
        return false;
    }
    if opts.exclude_files && !is_dir {
        return false;
    }
    if opts.exclude_shortcuts
        && !is_dir
        && (ends_with_ignore_ascii_case(name, ".lnk")
            || ends_with_ignore_ascii_case(name, ".url")
            || ends_with_ignore_ascii_case(name, ".appref-ms"))
    {
        return false;
    }
    if !matcher.is_empty() && matcher.matches_single_segment_name(name, is_dir) {
        return false;
    }
    true
}

fn parse_content_format_filter(req: &Value) -> Result<Option<ContentFormatFilter>, Value> {
    if req.get("contentCustomExts").is_none() && req.get("contentDisabledExts").is_none() {
        return Ok(None);
    }
    let mut custom = Vec::new();
    let mut disabled = Vec::new();
    for (key, dst) in [
        ("contentCustomExts", &mut custom),
        ("contentDisabledExts", &mut disabled),
    ] {
        if let Some(v) = req.get(key)
            && !v.is_null()
        {
            let Some(arr) = v.as_array() else {
                return Err(json!({ "results": [], "error": "invalid content format list" }));
            };
            if arr.len() > MAX_FORMAT_ITEMS {
                return Err(json!({ "results": [], "error": "invalid content format list" }));
            }
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(json!({ "results": [], "error": "invalid content format list" }));
                };
                if s.is_empty() || s.len() > MAX_FORMAT_UTF8_BYTES {
                    return Err(json!({ "results": [], "error": "invalid content format list" }));
                }
                dst.push(s.to_string());
            }
        }
    }
    Ok(Some(ContentFormatFilter::from_lists(&custom, &disabled)))
}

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
    let items_json = serialize_result_items(&slice.items, &hist_snap, is_external);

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
        select_active_search_volumes(&all_vols, &requested_drives);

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
            if is_cancelled() {
                return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
            }
            let tbl = DirectVolumeChunkTable::build_for_volume(v, &exclude_opts);
            total += tbl.total_live as usize;
            tables.push(tbl);
        }
        if max_results > 0 && total > max_results {
            total = max_results;
        }
        let sid = state.viewport_store.store_direct_chunked_session(
            client_sid,
            auth.is_admin,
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
        let needs_meta_filter = !is_empty_browse && expr.needs_metadata();
        let needs_meta_sort = matches!(
            sort_field,
            ViewportSortField::Size | ViewportSortField::Modified | ViewportSortField::Created
        );
        let hydrate_started = Instant::now();
        let mut hydrated_count = 0usize;

        let mut hits: Vec<ViewportSlotHit> = Vec::new();
        for (vi, vol) in active_vols.iter().enumerate() {
            if is_cancelled() {
                return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
            }
            vol.with_store_read(|store| {
                let total_slots = store.slot_count();
                for slot in 0..total_slots {
                    if (slot & 0xFFF) == 0 && is_cancelled() {
                        return;
                    }
                    // 阶段 1：零路径拼接预筛（ASCII 文件名零堆分配），过滤 95%+ 不匹配槽位后再物化完整路径
                    let Some((raw_name, is_dir, fsize, ctime, mtime, attrs)) =
                        store.slot_raw_name_and_meta(slot)
                    else {
                        continue;
                    };
                    if !prefilter_exclude_without_full_path(
                        &exclude_opts,
                        &matcher,
                        &raw_name,
                        is_dir,
                        attrs,
                    ) {
                        continue;
                    }
                    if !is_empty_browse
                        && !expr.quick_prefilter_name_and_meta(
                            &raw_name,
                            is_dir,
                            fsize,
                            ctime,
                            mtime,
                            vol.desc.drive_letter,
                            store.slot_pinyin_ascii(slot),
                        )
                    {
                        continue;
                    }

                    // 阶段 2：仅对通过预筛的候选槽位物化完整路径并执行精确过滤与 ACL 隔离
                    let Some(mut item) = store.materialize_slot(slot) else {
                        continue;
                    };
                    if !matcher.has_only_single_segment_patterns()
                        && !exclude_opts.record_allowed(
                            &matcher,
                            &item.file_name,
                            &item.full_path,
                            item.is_directory,
                            item.file_attributes,
                        )
                    {
                        continue;
                    }
                    if needs_meta_filter
                        && !item.is_directory
                        && item.file_size == 0
                        && item.last_write_time == 0
                        && hydrated_count < 4096
                        && hydrate_started.elapsed().as_millis() < 250
                        && !should_skip_metadata_handle_touch(&item.file_name, &item.full_path)
                    {
                        hydrated_count += 1;
                        if let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&item.full_path) {
                            item.file_size = sz;
                            if item.creation_time == 0 {
                                item.creation_time = ct;
                            }
                            if item.last_write_time == 0 {
                                item.last_write_time = mt;
                            }
                        }
                    }
                    if !is_empty_browse && !expr.matches_item(&item, vol.desc.drive_letter) {
                        continue;
                    }
                    if !auth.is_admin && !is_path_allowed_for_client(&item.full_path, auth) {
                        continue;
                    }
                    hits.push(ViewportSlotHit {
                        volume_idx: vi as u16,
                        slot_idx: slot as u32,
                        flags: u16::from(item.is_directory),
                    });
                }
            });
        }

        if expr.has_duplicate_filter() {
            let outcome =
                filter_duplicate_viewport_hits(&active_vols, dupe_mode, &mut hits, is_cancelled);
            dupe_groups = outcome.total_groups;
        }

        let hist_snap = state
            .history_registry
            .bucket_for(client_sid)
            .capture_run_snapshot(Some(auth));
        let sort_hydrate_started = Instant::now();
        let mut sort_hydrated = 0usize;
        let mut keyed: Vec<(ViewportSlotHit, SearchResultItem)> = hits
            .into_iter()
            .filter_map(|h| {
                let vol = active_vols.get(h.volume_idx as usize)?;
                let mut item = vol.with_store_read(|s| s.materialize_slot(h.slot_idx as usize))?;
                if needs_meta_sort
                    && !item.is_directory
                    && item.file_size == 0
                    && item.last_write_time == 0
                    && sort_hydrated < 4096
                    && sort_hydrate_started.elapsed().as_millis() < 250
                    && !is_cancelled()
                    && !should_skip_metadata_handle_touch(&item.file_name, &item.full_path)
                {
                    sort_hydrated += 1;
                    if let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&item.full_path) {
                        item.file_size = sz;
                        if item.creation_time == 0 {
                            item.creation_time = ct;
                        }
                        if item.last_write_time == 0 {
                            item.last_write_time = mt;
                        }
                    }
                }
                item.match_rank = expr.calculate_rank(&item.file_name);
                Some((h, item))
            })
            .collect();

        sort_viewport_items(&mut keyed, sort_field, sort_asc, &hist_snap, dupe_mode);
        let refs: Vec<CompactSlotRef64> = keyed
            .into_iter()
            .map(|(h, _)| CompactSlotRef64 {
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
            auth.is_admin,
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

    let first_page = state
        .viewport_store
        .fetch_page(session_id, 0, page_size, client_sid, Some(auth));
    let hist_snap = state
        .history_registry
        .bucket_for(client_sid)
        .capture_run_snapshot(Some(auth));
    let items_json = serialize_result_items(&first_page.items, &hist_snap, is_external);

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
        select_active_search_volumes(&all_vols, &enabled_drives);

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
        let plan = SearchExpression::build_content_plan(&query_str, !is_explicit_content, parse_opts);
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
        let name_hits = run_name_search(
            &active_vols,
            &expr,
            &exclude_opts,
            &hist_snap,
            requested_limit,
            auth,
            &is_cancelled,
        );
        for r in &name_hits {
            if seen.insert(normalize_path_key(&r.full_path)) {
                out_results.push(serialize_single_item(r, &hist_snap));
            }
        }
        let remain = requested_limit.saturating_sub(out_results.len());
        if remain > 0 {
            let plan = SearchExpression::build_content_plan(&query_str, true, parse_opts);
            let (content_items, has_more, next_cursor, plan_id, total_cands) =
                run_content_search_batch(
                    state,
                    &active_vols,
                    &plan,
                    &search_mode,
                    &enabled_drives,
                    parse_opts,
                    &exclude_opts,
                    format_filter.as_ref(),
                    remain,
                    progressive,
                    request_cursor,
                    requested_plan_id,
                    &hist_snap,
                    auth,
                    &is_cancelled,
                );
            for item in content_items {
                if let Some(p) = item.get("path").and_then(Value::as_str)
                    && seen.insert(normalize_path_key(p))
                {
                    out_results.push(item);
                }
            }
            if progressive {
                prog_meta = Some((has_more, next_cursor, plan_id, total_cands));
            }
        }
    } else {
        let name_hits = run_name_search(
            &active_vols,
            &expr,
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

fn run_name_search<F>(
    active_vols: &[Arc<VolumeIndex>],
    expr: &SearchExpression,
    exclude_opts: &SearchExcludeOptions,
    hist_snap: &RunHistorySnapshot,
    max_count: usize,
    auth: &PipeClientAuthSession,
    is_cancelled: &F,
) -> Vec<SearchResultItem>
where
    F: Fn() -> bool,
{
    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let needs_meta = expr.needs_metadata();
    let hydrate_started = Instant::now();
    let mut hydrated_count = 0usize;
    let mut results = Vec::new();
    let mut seen_paths = HashSet::new();

    for vol in active_vols {
        if is_cancelled() {
            break;
        }
        vol.with_store_read(|store| {
            let total_slots = store.slot_count();
            for slot in 0..total_slots {
                if (slot & 0xFFF) == 0 && is_cancelled() {
                    return;
                }
                // 阶段 1：零路径拼接文件名/属性预筛（ASCII 零堆分配）
                let Some((raw_name, is_dir, fsize, ctime, mtime, attrs)) =
                    store.slot_raw_name_and_meta(slot)
                else {
                    continue;
                };
                if !prefilter_exclude_without_full_path(
                    exclude_opts,
                    &matcher,
                    &raw_name,
                    is_dir,
                    attrs,
                ) {
                    continue;
                }
                if !expr.quick_prefilter_name_and_meta(
                    &raw_name,
                    is_dir,
                    fsize,
                    ctime,
                    mtime,
                    vol.desc.drive_letter,
                    store.slot_pinyin_ascii(slot),
                ) {
                    continue;
                }

                // 阶段 2：命中预筛后再物化完整路径做精确全路径与 ACL 校验
                let Some(mut item) = store.materialize_slot(slot) else {
                    continue;
                };
                if !matcher.has_only_single_segment_patterns()
                    && !exclude_opts.record_allowed(
                        &matcher,
                        &item.file_name,
                        &item.full_path,
                        item.is_directory,
                        item.file_attributes,
                    )
                {
                    continue;
                }
                if needs_meta
                    && !item.is_directory
                    && item.file_size == 0
                    && item.last_write_time == 0
                    && hydrated_count < 4096
                    && hydrate_started.elapsed().as_millis() < 250
                    && !should_skip_metadata_handle_touch(&item.file_name, &item.full_path)
                {
                    hydrated_count += 1;
                    if let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&item.full_path) {
                        item.file_size = sz;
                        if item.creation_time == 0 {
                            item.creation_time = ct;
                        }
                        if item.last_write_time == 0 {
                            item.last_write_time = mt;
                        }
                    }
                }
                if !expr.matches_item(&item, vol.desc.drive_letter) {
                    continue;
                }
                if !is_path_allowed_for_client(&item.full_path, auth) {
                    continue;
                }
                if !seen_paths.insert(normalize_path_key(&item.full_path)) {
                    continue;
                }
                item.match_rank = expr.calculate_rank(&item.file_name);
                results.push(item);
            }
        });
    }

    if expr.has_duplicate_filter() {
        if expr.duplicate_mode() == SearchDuplicateMode::FileSize && results.len() <= 4096 {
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
            expr.duplicate_mode(),
            auth.is_admin,
            |p| is_path_allowed_for_client(p, auth),
        );
    } else {
        results.sort_by(|a, b| {
            let fa = hist_snap.lookup(&a.full_path).frecency_score;
            let fb = hist_snap.lookup(&b.full_path).frecency_score;
            a.match_rank
                .cmp(&b.match_rank)
                .then_with(|| a.path_tier.cmp(&b.path_tier))
                .then_with(|| fb.total_cmp(&fa))
                .then_with(|| b.folder_priority.cmp(&a.folder_priority))
                .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
        });
    }

    if results.len() > max_count {
        results.truncate(max_count);
    }
    results
}

/// 构造完备的 `ContentPlanCache` 签名（覆盖 SID/管理员、模式、内容词、大小写、过滤表达式、盘符、排除选项与格式过滤）。
#[allow(clippy::too_many_arguments)]
fn build_content_plan_signature(
    auth: &PipeClientAuthSession,
    search_mode: &str,
    plan: &ContentSearchPlan,
    parse_opts: SearchParseOptions,
    enabled_drives: &[char],
    exclude_opts: &SearchExcludeOptions,
    format_filter: Option<&ContentFormatFilter>,
) -> String {
    let mut sig = String::with_capacity(256);
    sig.push_str(&auth.client_sid);
    sig.push(':');
    sig.push(if auth.is_admin { '1' } else { '0' });
    sig.push('\x1f');
    sig.push_str(search_mode);
    sig.push('\x1f');
    for (i, t) in plan.content_terms.iter().enumerate() {
        if i > 0 {
            sig.push('\x1e');
        }
        if plan.case_sensitive {
            sig.push_str(t);
        } else {
            sig.push_str(&t.to_lowercase());
        }
    }
    sig.push('\x1f');
    sig.push(if plan.case_sensitive { '1' } else { '0' });
    sig.push(if parse_opts.pinyin_enabled { '1' } else { '0' });
    sig.push(if parse_opts.match_path { '1' } else { '0' });
    sig.push(if parse_opts.case_sensitive { '1' } else { '0' });
    sig.push('\x1f');
    sig.push_str(plan.file_filter_expr.raw_query());
    sig.push('\x1f');
    let mut sorted_drives: Vec<char> = enabled_drives
        .iter()
        .map(|c| c.to_ascii_uppercase())
        .collect();
    sorted_drives.sort_unstable();
    sorted_drives.dedup();
    for d in sorted_drives {
        sig.push(d);
    }
    sig.push('\x1f');
    sig.push(if exclude_opts.exclude_hidden { '1' } else { '0' });
    sig.push(if exclude_opts.exclude_system { '1' } else { '0' });
    sig.push(if exclude_opts.exclude_folders { '1' } else { '0' });
    sig.push(if exclude_opts.exclude_files { '1' } else { '0' });
    sig.push(if exclude_opts.exclude_shortcuts { '1' } else { '0' });
    sig.push('\x1f');
    for pat in &exclude_opts.patterns {
        sig.push_str(pat);
        sig.push(';');
    }
    sig.push('\x1f');
    if let Some(ff) = format_filter {
        let mut custom: Vec<&str> = ff.custom_exts.iter().map(String::as_str).collect();
        custom.sort_unstable();
        for ext in custom {
            sig.push('+');
            sig.push_str(ext);
            sig.push(',');
        }
        sig.push('|');
        let mut disabled: Vec<&str> = ff.disabled_exts.iter().map(String::as_str).collect();
        disabled.sort_unstable();
        for ext in disabled {
            sig.push('-');
            sig.push_str(ext);
            sig.push(',');
        }
    }
    sig
}

/// 三层快慢车道交错排序（FastText 严格前置 + StructuredDoc / HeavyComOrPdf 步进穿插，显式重格式查询自动豁免，100% 零丢弃）。
fn order_candidates_by_lane<T>(
    mut items: Vec<T>,
    explicit_heavy_target: bool,
    candidate_ref: impl Fn(&T) -> &ContentCandidate,
) -> Vec<T> {
    if items.len() <= 1 {
        return items;
    }
    let cmp_prio = |a: &T, b: &T| {
        let ca = candidate_ref(a);
        let cb = candidate_ref(b);
        cb.priority_score
            .total_cmp(&ca.priority_score)
            .then_with(|| cb.last_write_time.cmp(&ca.last_write_time))
    };

    if explicit_heavy_target {
        items.sort_by(cmp_prio);
        return items;
    }

    let mut fast = Vec::new();
    let mut structured = Vec::new();
    let mut heavy = Vec::new();
    for item in items {
        let c = candidate_ref(&item);
        match classify_content_candidate_lane(&c.file_name, c.file_size, c.is_heavy_format) {
            ContentCandidateLane::FastText => fast.push(item),
            ContentCandidateLane::StructuredDoc => structured.push(item),
            ContentCandidateLane::HeavyComOrPdf => heavy.push(item),
        }
    }
    fast.sort_by(&cmp_prio);
    structured.sort_by(&cmp_prio);
    heavy.sort_by(&cmp_prio);

    let total = fast.len() + structured.len() + heavy.len();
    let mut out = Vec::with_capacity(total);
    let mut fi = fast.into_iter();
    let mut si = structured.into_iter();
    let mut hi = heavy.into_iter();

    // 1. 先放入严格快车道领跑段（确保普通文本/代码毫秒级首屏响应）
    for _ in 0..DEFAULT_FAST_LANE_STRICT_LEAD_COUNT {
        if let Some(f) = fi.next() {
            out.push(f);
        } else {
            break;
        }
    }

    // 2. 中段按固定步长穿插 StructuredDoc 与 HeavyComOrPdf
    let mut fast_since_struct = 0usize;
    let mut emitted_since_com = 0usize;
    for f in fi {
        out.push(f);
        fast_since_struct += 1;
        emitted_since_com += 1;
        if fast_since_struct >= DEFAULT_STRUCTURED_HEAVY_STRIDE {
            fast_since_struct = 0;
            if let Some(s) = si.next() {
                out.push(s);
                emitted_since_com += 1;
            }
        }
        if out.len() >= DEFAULT_COM_HEAVY_DEFER_HORIZON
            && emitted_since_com >= DEFAULT_COM_HEAVY_STRIDE
        {
            emitted_since_com = 0;
            if let Some(h) = hi.next() {
                out.push(h);
            }
        }
    }

    // 3. 尾段全部无损追加（100% 零漏扫）
    out.extend(si);
    out.extend(hi);
    out
}

fn scan_single_content_candidate<F>(
    state: &Arc<ServiceRuntimeState>,
    cand: &ContentCandidate,
    plan: &ContentSearchPlan,
    format_filter: Option<&ContentFormatFilter>,
    hist_snap: &RunHistorySnapshot,
    is_cancelled: &F,
) -> Option<(i32, i32, Value)>
where
    F: Fn() -> bool,
{
    if state
        .content_engine
        .slow_breaker
        .has_candidate_entry(&cand.full_path)
    {
        let (check_sz, check_mt) = match query_disk_file_metadata_no_open(&cand.full_path) {
            Some((sz, _, mt)) => (sz, mt),
            None => (cand.file_size, cand.last_write_time),
        };
        if state.content_engine.slow_breaker.should_skip(
            &cand.full_path,
            check_sz,
            check_mt,
            monotonic_tick_ms(),
        ) {
            return None;
        }
    }

    let per_file_budget_ms = if cand.is_heavy_format {
        PER_FILE_CONTENT_EXTRACT_BUDGET_MS.max(HEAVY_PER_FILE_EXTRACT_BUDGET_MS)
    } else {
        PER_FILE_CONTENT_EXTRACT_BUDGET_MS
    };
    let file_t0 = Instant::now();
    let per_file_cancel = || {
        is_cancelled() || (file_t0.elapsed().as_millis() as u64) >= per_file_budget_ms
    };

    let snippets = state.content_engine.search_file(
        &cand.full_path,
        &plan.content_terms,
        plan.case_sensitive,
        3,
        &per_file_cancel,
        format_filter,
    );

    // 全格式毒丸慢文件熔断（覆盖 PDF / ZipXml / PlainText / PSD / DXF / IFilter 全部提取路径）
    let file_elapsed_ms = file_t0.elapsed().as_millis() as u64;
    if file_elapsed_ms >= SLOW_FILE_TRIP_THRESHOLD_MS {
        let (rec_sz, rec_mt) = match query_disk_file_metadata_no_open(&cand.full_path) {
            Some((sz, _, mt)) => (sz, mt),
            None => (cand.file_size, cand.last_write_time),
        };
        state.content_engine.slow_breaker.record_slow_file(
            &cand.full_path,
            rec_sz,
            rec_mt,
            file_elapsed_ms,
            monotonic_tick_ms(),
        );
    }

    if snippets.is_empty() {
        return None;
    }

    let rel = assess_content_relevance(&snippets, &plan.content_terms, plan.case_sensitive);
    let hist = hist_snap.lookup(&cand.full_path);
    let snips_json: Vec<Value> = snippets
        .iter()
        .map(|s| {
            json!({
                "lineNumber": s.line_number,
                "lineContent": s.line_content,
                "matchOffset": s.match_offset,
                "matchLength": s.match_length
            })
        })
        .collect();

    let item = json!({
        "name": cand.file_name,
        "path": cand.full_path,
        "isDirectory": false,
        "size": cand.file_size,
        "creationTime": cand.creation_time,
        "lastWriteTime": cand.last_write_time,
        "lastAccessTime": 0,
        "attributes": 0,
        "runCount": hist.run_count,
        "frecencyScore": hist.frecency_score,
        "contentRelevanceTier": rel.tier,
        "contentRelevanceScore": rel.score,
        "snippets": snips_json
    });
    Some((rel.tier, rel.score, item))
}

#[allow(clippy::too_many_arguments)]
fn handle_open_viewport_content_query<F>(
    state: &Arc<ServiceRuntimeState>,
    active_vols: &[Arc<VolumeIndex>],
    indexing_drives: &[char],
    total_indexed: usize,
    combined_gen: u64,
    plan: &ContentSearchPlan,
    exclude_opts: &SearchExcludeOptions,
    format_filter: Option<&ContentFormatFilter>,
    sort_field: ViewportSortField,
    sort_asc: bool,
    max_results: usize,
    page_size: usize,
    hist_snap: &RunHistorySnapshot,
    auth: &PipeClientAuthSession,
    is_external: bool,
    t0: Instant,
    is_cancelled: &F,
) -> Value
where
    F: Fn() -> bool + Sync,
{
    let client_sid = auth.client_sid.as_str();
    if plan.content_terms.is_empty() {
        state.viewport_store.close_session(0, client_sid);
        return json!({
            "success": true,
            "available": true,
            "status": "ready",
            "sessionId": 0,
            "sessionMode": "content_filtered",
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

    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let mut raw_cands: Vec<(ViewportSlotHit, ContentCandidate)> = Vec::new();
    for (vi, vol) in active_vols.iter().enumerate() {
        if is_cancelled() {
            return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
        }
        vol.with_store_read(|store| {
            let total_slots = store.slot_count();
            for slot in 0..total_slots {
                if (slot & 0xFFF) == 0 && is_cancelled() {
                    return;
                }
                let Some((raw_name, is_dir, fsize, ctime, mtime, attrs)) =
                    store.slot_raw_name_and_meta(slot)
                else {
                    continue;
                };
                if is_dir {
                    continue;
                }
                let ext = extract_extension_lower(&raw_name);
                if !ContentSearchEngine::can_search_extension(&ext, format_filter) {
                    continue;
                }
                if !prefilter_exclude_without_full_path(
                    exclude_opts,
                    &matcher,
                    &raw_name,
                    false,
                    attrs,
                ) {
                    continue;
                }
                if !plan.file_filter_expr.is_empty()
                    && !plan.file_filter_expr.quick_prefilter_name_and_meta(
                        &raw_name,
                        false,
                        fsize,
                        ctime,
                        mtime,
                        vol.desc.drive_letter,
                        store.slot_pinyin_ascii(slot),
                    )
                {
                    continue;
                }
                let Some(item) = store.materialize_slot(slot) else {
                    continue;
                };
                if !matcher.has_only_single_segment_patterns()
                    && !exclude_opts.record_allowed(
                        &matcher,
                        &item.file_name,
                        &item.full_path,
                        false,
                        item.file_attributes,
                    )
                {
                    continue;
                }
                if !plan.file_filter_expr.is_empty()
                    && !plan.file_filter_expr.matches_item(&item, vol.desc.drive_letter)
                {
                    continue;
                }
                if !is_path_allowed_for_client(&item.full_path, auth) {
                    continue;
                }
                if is_external && is_sensitive_credential_path_external(&item.full_path) {
                    continue;
                }
                let frecency = hist_snap.lookup(&item.full_path).frecency_score;
                raw_cands.push((
                    ViewportSlotHit {
                        volume_idx: vi as u16,
                        slot_idx: slot as u32,
                        flags: 0,
                    },
                    ContentCandidate {
                        file_name: item.file_name,
                        full_path: item.full_path,
                        file_size: item.file_size,
                        creation_time: item.creation_time,
                        last_write_time: item.last_write_time,
                        is_heavy_format: is_heavy_content_extension(&ext),
                        priority_score: (item.folder_priority as f64) + frecency * 100.0,
                    },
                ));
            }
        });
    }

    let explicit_heavy = query_explicitly_targets_heavy_format(&plan.file_filter_expr);
    let ordered = order_candidates_by_lane(raw_cands, explicit_heavy, |(_, c)| c);
    let total_cands = ordered.len();
    let cap_limit = if max_results > 0 {
        max_results
    } else {
        DEFAULT_CONTENT_MAX_RESULTS
    };

    let max_heavy = compute_max_concurrent_heavy_queries(
        state.main_pipe_worker_count.load(Ordering::Acquire),
        state.db_on_rotational_hdd.load(Ordering::Acquire),
    );
    let num_workers = if total_cands >= 8 && max_heavy > 1 {
        max_heavy.min(total_cands).clamp(1, 4)
    } else {
        1
    };
    let bulkhead = HeavyFormatBulkhead::new(compute_heavy_bulkhead_limit(num_workers));
    let deferred_queue = DeferredHeavyIndexQueue::default();
    let next_idx = AtomicUsize::new(0);
    let hit_count = AtomicUsize::new(0);
    type MatchedViewportContentRow = (ViewportSlotHit, ContentCandidate, i32, i32, usize, Value);
    let matched_rows: Mutex<Vec<MatchedViewportContentRow>> = Mutex::new(Vec::new());

    {
        let run_worker = || {
            let Some(_imp) = ScopedImpersonationGuard::enter_for_auth(auth) else {
                return;
            };
            let should_stop = || is_cancelled() || hit_count.load(Ordering::Acquire) >= cap_limit;
            let process_idx = |idx: usize| {
                let (slot_hit, ref cand) = ordered[idx];
                if let Some((tier, score, json_val)) = scan_single_content_candidate(
                    state,
                    cand,
                    plan,
                    format_filter,
                    hist_snap,
                    is_cancelled,
                ) {
                    let prev = hit_count.fetch_add(1, Ordering::AcqRel);
                    if prev < cap_limit {
                        matched_rows.lock().unwrap_or_else(|e| e.into_inner()).push((
                            slot_hit,
                            cand.clone(),
                            tier,
                            score,
                            idx,
                            json_val,
                        ));
                    }
                }
            };

            while !should_stop() {
                if deferred_queue.approx_size() > 0 {
                    if let Some(_permit) = bulkhead.try_acquire() {
                        if let Some(d_idx) = deferred_queue.try_pop() {
                            process_idx(d_idx);
                            continue;
                        }
                    } else if deferred_queue.approx_size() >= MAX_DEFERRED_HEAVY_QUEUE_BACKPRESSURE
                    {
                        let Some(_permit) = bulkhead.acquire_or_stop(should_stop) else {
                            break;
                        };
                        if let Some(d_idx) = deferred_queue.try_pop() {
                            process_idx(d_idx);
                        }
                        continue;
                    }
                }

                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= total_cands {
                    break;
                }
                if !ordered[idx].1.is_heavy_format {
                    process_idx(idx);
                } else if let Some(_permit) = bulkhead.try_acquire() {
                    process_idx(idx);
                } else {
                    deferred_queue.push(idx);
                }
            }

            while !should_stop() && deferred_queue.approx_size() > 0 {
                let Some(_permit) = bulkhead.acquire_or_stop(should_stop) else {
                    break;
                };
                let Some(d_idx) = deferred_queue.try_pop() else {
                    break;
                };
                process_idx(d_idx);
            }
        };

        if num_workers <= 1 {
            run_worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..num_workers {
                    scope.spawn(run_worker);
                }
            });
        }
    }

    if is_cancelled() {
        return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
    }

    let mut rows = matched_rows.into_inner().unwrap_or_else(|e| e.into_inner());
    rows.sort_by(|a, b| {
        let ord = match sort_field {
            ViewportSortField::Relevance => a
                .2
                .cmp(&b.2)
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| a.4.cmp(&b.4)),
            ViewportSortField::Name => a
                .1
                .file_name
                .to_lowercase()
                .cmp(&b.1.file_name.to_lowercase()),
            ViewportSortField::Path => a
                .1
                .full_path
                .to_lowercase()
                .cmp(&b.1.full_path.to_lowercase()),
            ViewportSortField::Size => a.1.file_size.cmp(&b.1.file_size),
            ViewportSortField::Modified => a.1.last_write_time.cmp(&b.1.last_write_time),
            ViewportSortField::Created => a.1.creation_time.cmp(&b.1.creation_time),
            ViewportSortField::Ext => {
                extract_extension_lower(&a.1.file_name).cmp(&extract_extension_lower(&b.1.file_name))
            }
            ViewportSortField::RunCount => hist_snap
                .lookup(&a.1.full_path)
                .run_count
                .cmp(&hist_snap.lookup(&b.1.full_path).run_count),
            _ => a.2.cmp(&b.2).then_with(|| b.3.cmp(&a.3)),
        };
        if sort_field == ViewportSortField::Relevance || sort_asc {
            ord
        } else {
            ord.reverse()
        }
    });
    if rows.len() > cap_limit {
        rows.truncate(cap_limit);
    }

    let total_matched = rows.len();
    let refs: Vec<CompactSlotRef64> = rows
        .iter()
        .map(|(h, _, _, _, _, _)| CompactSlotRef64 {
            slot_idx: h.slot_idx,
            volume_idx: h.volume_idx,
            flags: 0,
        })
        .collect();
    let first_page_json: Vec<Value> = rows
        .into_iter()
        .take(page_size)
        .map(|(_, _, _, _, _, v)| v)
        .collect();

    let (session_id, _) = state.viewport_store.store_sorted_session(
        client_sid,
        auth.is_admin,
        is_external,
        combined_gen,
        sort_field,
        sort_asc,
        active_vols.to_vec(),
        refs,
        max_results,
    );

    let mut resp = json!({
        "success": true,
        "available": true,
        "status": "ready",
        "sessionId": session_id,
        "sessionMode": "content_filtered",
        "totalMatched": total_matched,
        "totalIndexedFiles": total_indexed,
        "indexGeneration": combined_gen,
        "offset": 0,
        "pageSize": page_size,
        "sortField": sort_field.as_str(),
        "sortDirection": if sort_asc { "asc" } else { "desc" },
        "elapsedMs": t0.elapsed().as_millis() as u64,
        "cancelled": false,
        "results": first_page_json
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
    resp
}

#[allow(clippy::too_many_arguments)]
fn run_content_search_batch<F>(
    state: &Arc<ServiceRuntimeState>,
    active_vols: &[Arc<VolumeIndex>],
    plan: &ContentSearchPlan,
    search_mode: &str,
    enabled_drives: &[char],
    parse_opts: SearchParseOptions,
    exclude_opts: &SearchExcludeOptions,
    format_filter: Option<&ContentFormatFilter>,
    max_count: usize,
    progressive: bool,
    request_cursor: usize,
    requested_plan_id: u64,
    hist_snap: &RunHistorySnapshot,
    auth: &PipeClientAuthSession,
    is_cancelled: &F,
) -> (Vec<Value>, bool, usize, u64, usize)
where
    F: Fn() -> bool + Sync,
{
    if plan.content_terms.is_empty() || max_count == 0 || is_cancelled() {
        return (Vec::new(), false, 0, 0, 0);
    }

    let sig = build_content_plan_signature(
        auth,
        search_mode,
        plan,
        parse_opts,
        enabled_drives,
        exclude_opts,
        format_filter,
    );

    let (candidates, active_plan_id) = if progressive && request_cursor > 0 && requested_plan_id > 0 {
        if let Some(cached) = state.content_plan_cache.lookup(requested_plan_id, &sig) {
            (cached, requested_plan_id)
        } else {
            let fresh = collect_content_candidates(
                active_vols,
                plan,
                exclude_opts,
                format_filter,
                hist_snap,
                auth,
                is_cancelled,
            );
            let arc = Arc::new(fresh);
            let pid = state.content_plan_cache.store(sig, Arc::clone(&arc));
            (arc, pid)
        }
    } else {
        let fresh = collect_content_candidates(
            active_vols,
            plan,
            exclude_opts,
            format_filter,
            hist_snap,
            auth,
            is_cancelled,
        );
        let arc = Arc::new(fresh);
        let pid = if progressive {
            state.content_plan_cache.store(sig, Arc::clone(&arc))
        } else {
            0
        };
        (arc, pid)
    };

    let deferred_queue = state.deferred_queue_for_plan(active_plan_id);
    let total_cands = candidates.len();
    let start = if progressive {
        request_cursor.min(total_cands)
    } else {
        0
    };
    if (start >= total_cands && deferred_queue.approx_size() == 0) || is_cancelled() {
        return (Vec::new(), false, total_cands, active_plan_id, total_cands);
    }

    let remaining_cands = total_cands.saturating_sub(start) + deferred_queue.approx_size();
    let max_heavy = compute_max_concurrent_heavy_queries(
        state.main_pipe_worker_count.load(Ordering::Acquire),
        state.db_on_rotational_hdd.load(Ordering::Acquire),
    );
    let num_workers = if remaining_cands >= 8 && max_heavy > 1 {
        max_heavy.min(remaining_cands).clamp(1, 4)
    } else {
        1
    };

    let bulkhead = HeavyFormatBulkhead::new(compute_heavy_bulkhead_limit(num_workers));
    let slice_start = Instant::now();
    let next_cursor = AtomicUsize::new(start);
    let hit_count = AtomicUsize::new(0);
    let matches_mutex: Mutex<Vec<(i32, i32, usize, Value)>> = Mutex::new(Vec::new());

    let check_budget_exceeded = || -> bool {
        if !progressive {
            return false;
        }
        let elapsed = slice_start.elapsed().as_millis() as u64;
        let hit_cnt = hit_count.load(Ordering::Acquire);
        if start == 0 {
            hit_cnt >= PROGRESSIVE_FIRST_SLICE_MAX_HITS
                || (hit_cnt >= 1 && elapsed >= PROGRESSIVE_FIRST_SLICE_WITH_HITS_MS)
                || elapsed >= PROGRESSIVE_FIRST_SLICE_EMPTY_BUDGET_MS
        } else {
            hit_cnt >= PROGRESSIVE_FOLLOWUP_MAX_BATCH_HITS
                || elapsed >= PROGRESSIVE_NEXT_SLICE_BUDGET_MS
        }
    };

    {
        let run_worker = || {
            // 每个工作线程均须进入客户端令牌模拟上下文，严守 LocalSystem 跨账户文件 ACL 隔离！
            let Some(_imp) = ScopedImpersonationGuard::enter_for_auth(auth) else {
                return;
            };
            let should_stop = || {
                is_cancelled()
                    || hit_count.load(Ordering::Acquire) >= max_count
                    || check_budget_exceeded()
            };

            let process_idx = |idx: usize| {
                let cand = &candidates[idx];
                if let Some((tier, score, item)) = scan_single_content_candidate(
                    state,
                    cand,
                    plan,
                    format_filter,
                    hist_snap,
                    is_cancelled,
                ) {
                    let prev = hit_count.fetch_add(1, Ordering::AcqRel);
                    if prev < max_count {
                        matches_mutex
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push((tier, score, idx, item));
                    }
                }
            };

            // 1. 主游标与延后重型队列协同推进：重型舱壁满载绝不阻塞快车道
            while !should_stop() {
                if deferred_queue.approx_size() > 0 {
                    if let Some(_permit) = bulkhead.try_acquire() {
                        if let Some(d_idx) = deferred_queue.try_pop() {
                            process_idx(d_idx);
                            continue;
                        }
                    } else if deferred_queue.approx_size() >= MAX_DEFERRED_HEAVY_QUEUE_BACKPRESSURE
                    {
                        let Some(_permit) = bulkhead.acquire_or_stop(should_stop) else {
                            break;
                        };
                        if let Some(d_idx) = deferred_queue.try_pop() {
                            process_idx(d_idx);
                        }
                        continue;
                    }
                }

                let idx = next_cursor.fetch_add(1, Ordering::Relaxed);
                if idx >= total_cands {
                    break;
                }
                if !candidates[idx].is_heavy_format {
                    process_idx(idx);
                } else if let Some(_permit) = bulkhead.try_acquire() {
                    process_idx(idx);
                } else {
                    deferred_queue.push(idx);
                }
            }

            // 2. 尾段排空：主游标走完后继续受 Bulkhead 限流排空延后重型队列，确保 0 漏扫
            while !should_stop()
                && next_cursor.load(Ordering::Acquire) >= total_cands
                && deferred_queue.approx_size() > 0
            {
                let Some(_permit) = bulkhead.acquire_or_stop(should_stop) else {
                    break;
                };
                let Some(d_idx) = deferred_queue.try_pop() else {
                    break;
                };
                process_idx(d_idx);
            }
        };

        if num_workers <= 1 {
            run_worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..num_workers {
                    scope.spawn(run_worker);
                }
            });
        }
    }

    let mut matches = matches_mutex.into_inner().unwrap_or_else(|e| e.into_inner());
    matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    let items: Vec<Value> = matches.into_iter().map(|(_, _, _, v)| v).collect();
    let final_cursor = next_cursor.load(Ordering::Acquire).min(total_cands);
    let pending_deferred = deferred_queue.approx_size();
    let has_more = progressive && !is_cancelled() && (final_cursor < total_cands || pending_deferred > 0);
    (items, has_more, final_cursor, active_plan_id, total_cands)
}

fn collect_content_candidates<F>(
    active_vols: &[Arc<VolumeIndex>],
    plan: &ContentSearchPlan,
    exclude_opts: &SearchExcludeOptions,
    format_filter: Option<&ContentFormatFilter>,
    hist_snap: &RunHistorySnapshot,
    auth: &PipeClientAuthSession,
    is_cancelled: &F,
) -> Vec<ContentCandidate>
where
    F: Fn() -> bool,
{
    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let mut out = Vec::new();
    for vol in active_vols {
        if is_cancelled() {
            break;
        }
        vol.with_store_read(|store| {
            let total_slots = store.slot_count();
            for slot in 0..total_slots {
                if (slot & 0xFFF) == 0 && is_cancelled() {
                    return;
                }
                // 阶段 1：零路径拼接预筛（跳过目录、不支持的扩展名、排除项与文件名过滤不匹配项）
                let Some((raw_name, is_dir, fsize, ctime, mtime, attrs)) =
                    store.slot_raw_name_and_meta(slot)
                else {
                    continue;
                };
                if is_dir {
                    continue;
                }
                let ext = extract_extension_lower(&raw_name);
                if !ContentSearchEngine::can_search_extension(&ext, format_filter) {
                    continue;
                }
                if !prefilter_exclude_without_full_path(
                    exclude_opts,
                    &matcher,
                    &raw_name,
                    false,
                    attrs,
                ) {
                    continue;
                }
                if !plan.file_filter_expr.is_empty()
                    && !plan.file_filter_expr.quick_prefilter_name_and_meta(
                        &raw_name,
                        false,
                        fsize,
                        ctime,
                        mtime,
                        vol.desc.drive_letter,
                        store.slot_pinyin_ascii(slot),
                    )
                {
                    continue;
                }

                // 阶段 2：通过预筛后再物化完整路径
                let Some(item) = store.materialize_slot(slot) else {
                    continue;
                };
                if !matcher.has_only_single_segment_patterns()
                    && !exclude_opts.record_allowed(
                        &matcher,
                        &item.file_name,
                        &item.full_path,
                        false,
                        item.file_attributes,
                    )
                {
                    continue;
                }
                if !plan.file_filter_expr.is_empty()
                    && !plan.file_filter_expr.matches_item(&item, vol.desc.drive_letter)
                {
                    continue;
                }
                if !is_path_allowed_for_client(&item.full_path, auth) {
                    continue;
                }
                let frecency = hist_snap.lookup(&item.full_path).frecency_score;
                out.push(ContentCandidate {
                    file_name: item.file_name,
                    full_path: item.full_path,
                    file_size: item.file_size,
                    creation_time: item.creation_time,
                    last_write_time: item.last_write_time,
                    is_heavy_format: is_heavy_content_extension(&ext),
                    priority_score: (item.folder_priority as f64) + frecency * 100.0,
                });
            }
        });
    }
    let explicit_heavy = query_explicitly_targets_heavy_format(&plan.file_filter_expr);
    order_candidates_by_lane(out, explicit_heavy, |c| c)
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

fn sort_viewport_items(
    items: &mut [(ViewportSlotHit, SearchResultItem)],
    field: ViewportSortField,
    asc: bool,
    hist_snap: &RunHistorySnapshot,
    dupe_mode: SearchDuplicateMode,
) {
    if dupe_mode != SearchDuplicateMode::None && field == ViewportSortField::Relevance {
        match dupe_mode {
            SearchDuplicateMode::FileSize => {
                items.sort_by(|a, b| {
                    b.1.file_size
                        .cmp(&a.1.file_size)
                        .then_with(|| a.1.full_path.to_lowercase().cmp(&b.1.full_path.to_lowercase()))
                });
            }
            SearchDuplicateMode::FileName => {
                items.sort_by(|a, b| {
                    a.1.file_name
                        .to_lowercase()
                        .cmp(&b.1.file_name.to_lowercase())
                        .then_with(|| b.1.file_size.cmp(&a.1.file_size))
                });
            }
            SearchDuplicateMode::None => {}
        }
        return;
    }

    items.sort_by(|a, b| {
        let ord = match field {
            ViewportSortField::Relevance => a
                .1
                .match_rank
                .cmp(&b.1.match_rank)
                .then_with(|| a.1.path_tier.cmp(&b.1.path_tier))
                .then_with(|| b.1.folder_priority.cmp(&a.1.folder_priority))
                .then_with(|| a.1.file_name.to_lowercase().cmp(&b.1.file_name.to_lowercase())),
            ViewportSortField::Name => a
                .1
                .file_name
                .to_lowercase()
                .cmp(&b.1.file_name.to_lowercase()),
            ViewportSortField::Path => a
                .1
                .full_path
                .to_lowercase()
                .cmp(&b.1.full_path.to_lowercase()),
            ViewportSortField::Size => a.1.file_size.cmp(&b.1.file_size),
            ViewportSortField::Modified => a.1.last_write_time.cmp(&b.1.last_write_time),
            ViewportSortField::Created => a.1.creation_time.cmp(&b.1.creation_time),
            ViewportSortField::Accessed => a.1.last_access_time.cmp(&b.1.last_access_time),
            ViewportSortField::Ext => {
                extract_extension_lower(&a.1.file_name).cmp(&extract_extension_lower(&b.1.file_name))
            }
            ViewportSortField::Type => a.1.is_directory.cmp(&b.1.is_directory),
            ViewportSortField::Attributes => a.1.file_attributes.cmp(&b.1.file_attributes),
            ViewportSortField::RunCount => hist_snap
                .lookup(&a.1.full_path)
                .run_count
                .cmp(&hist_snap.lookup(&b.1.full_path).run_count),
        };
        if field == ViewportSortField::Relevance || asc {
            ord
        } else {
            ord.reverse()
        }
    });
}
