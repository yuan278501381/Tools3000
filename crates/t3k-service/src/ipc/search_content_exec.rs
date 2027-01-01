//! 文档内容与混合检索执行引擎（12 核并行候选剪枝 + 三层快慢车道 + 重型舱壁隔离 + 毒丸熔断）。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use crate::content::extractors::ContentFormatFilter;
use crate::content::policy::{
    ContentCandidate, ContentCandidateLane, DEFAULT_COM_HEAVY_DEFER_HORIZON,
    DEFAULT_COM_HEAVY_STRIDE, DEFAULT_FAST_LANE_STRICT_LEAD_COUNT,
    DEFAULT_STRUCTURED_HEAVY_STRIDE, DeferredHeavyIndexQueue, HeavyFormatBulkhead,
    SLOW_FILE_TRIP_THRESHOLD_MS, assess_content_relevance, classify_content_candidate_lane,
    compute_heavy_bulkhead_limit, extract_extension_lower, query_explicitly_targets_heavy_format,
};
use crate::index::mft_usn::{VolumeIndex, query_disk_file_metadata_no_open};
use crate::ipc::auth::{PipeClientAuthSession, ScopedImpersonationGuard};
use crate::ipc::dispatch::ServiceRuntimeState;
use crate::ipc::protocol::{
    DEFAULT_CONTENT_MAX_RESULTS, MAX_FORMAT_ITEMS, MAX_FORMAT_UTF8_BYTES,
    PER_FILE_CONTENT_EXTRACT_BUDGET_MS, PROGRESSIVE_FIRST_SLICE_EMPTY_BUDGET_MS,
    PROGRESSIVE_FIRST_SLICE_MAX_HITS, PROGRESSIVE_FIRST_SLICE_WITH_HITS_MS,
    PROGRESSIVE_FOLLOWUP_MAX_BATCH_HITS, PROGRESSIVE_NEXT_SLICE_BUDGET_MS,
};
use crate::lifecycle::memory_policy::compute_max_concurrent_heavy_queries;
use crate::query::duplicate::ViewportSlotHit;
use crate::query::expression::{ContentSearchPlan, SearchParseOptions};
use crate::query::history::RunHistorySnapshot;
use crate::query::parallel_scan::collect_content_candidates_parallel;
use crate::query::viewport::{CompactSlotRef64, SearchExcludeOptions, ViewportSortField};
use crate::win_utils::monotonic_tick_ms;

const HEAVY_PER_FILE_EXTRACT_BUDGET_MS: u64 = 1_200;
const MAX_DEFERRED_HEAVY_QUEUE_BACKPRESSURE: usize = 32;

pub(crate) fn parse_content_format_filter(req: &Value) -> Result<Option<ContentFormatFilter>, Value> {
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

    for _ in 0..DEFAULT_FAST_LANE_STRICT_LEAD_COUNT {
        if let Some(f) = fi.next() {
            out.push(f);
        } else {
            break;
        }
    }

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
    // MFT 冷索引初始 file_size / 时间戳可能为 0：文件刚刚被本函数读入 OS Page Cache，
    // 微秒级按需补齐实盘 size / creationTime / lastWriteTime，杜绝内容命中结果全部显示 "0 B"。
    let (mut eff_size, mut eff_create, mut eff_write) =
        (cand.file_size, cand.creation_time, cand.last_write_time);
    if (eff_size == 0 || eff_write == 0 || eff_create == 0)
        && let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&cand.full_path)
    {
        if eff_size == 0 {
            eff_size = sz;
        }
        if eff_create == 0 {
            eff_create = ct;
        }
        if eff_write == 0 {
            eff_write = mt;
        }
    }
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
        "size": eff_size,
        "creationTime": eff_create,
        "lastWriteTime": eff_write,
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
pub(crate) fn handle_open_viewport_content_query<F>(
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

    let raw_cands = collect_content_candidates_parallel(
        active_vols,
        plan,
        exclude_opts,
        format_filter,
        hist_snap,
        auth,
        is_external,
        is_cancelled,
    );
    if is_cancelled() {
        return json!({ "success": false, "cancelled": true, "results": [], "elapsedMs": 0 });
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
pub(crate) fn run_content_search_batch<F>(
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

    let collect_fresh = || {
        let raw = collect_content_candidates_parallel(
            active_vols,
            plan,
            exclude_opts,
            format_filter,
            hist_snap,
            auth,
            false,
            is_cancelled,
        );
        let cands: Vec<ContentCandidate> = raw.into_iter().map(|(_, c)| c).collect();
        let explicit_heavy = query_explicitly_targets_heavy_format(&plan.file_filter_expr);
        order_candidates_by_lane(cands, explicit_heavy, |c| c)
    };

    let (candidates, active_plan_id) = if progressive && request_cursor > 0 && requested_plan_id > 0 {
        if let Some(cached) = state.content_plan_cache.lookup(requested_plan_id, &sig) {
            (cached, requested_plan_id)
        } else {
            let arc = Arc::new(collect_fresh());
            let pid = state.content_plan_cache.store(sig, Arc::clone(&arc));
            (arc, pid)
        }
    } else {
        let arc = Arc::new(collect_fresh());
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
    let has_more =
        progressive && !is_cancelled() && (final_cursor < total_cands || pending_deferred > 0);
    (items, has_more, final_cursor, active_plan_id, total_cands)
}
