//! 355 万项多核并行分片扫描、两遍乐观目录位图预筛、16B 定长排序键与内容目录祖先剪枝引擎。
//!
//! 1:1 对齐并超越 `main:src/service/MftParserQuery.cpp`：
//! 1. 常驻 `QueryThreadPool`（最多 16 核）并行分片扫描 + 高频取消检查；
//! 2. `RawNameRef` 零堆分配热路径 + 4096 槽定长 `FlatBoolSlot` 祖先单段排除缓存；
//! 3. `matchPath=true` 两遍乐观目录位图预筛（Pass 1 并行扫目录计算 `dir_mask_union`，Pass 2 4096 槽 `FlatMaskSlot` 零路径拼接裁决）；
//! 4. 卷级增量前缀候选缓存（连续击键如 `建邦` -> `建邦 账号密码` 实现 `< 1ms` 二次缩窄）；
//! 5. 16 字节定长 `ViewportSortKey` 并行提取与纯整型排序（仅首页 `<= 256` 行物化完整路径）；
//! 6. 内容搜索 12 核并行 + 90%+ 系统/开发/缓存目录祖先剪枝。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::content::extractors::{ContentFormatFilter, ContentSearchEngine};
use crate::content::policy::{ContentCandidate, is_heavy_content_extension};
use crate::index::exclude_store::PathExclusionMatcher;
use crate::index::mft_usn::{VolumeIndex, query_disk_file_metadata_no_open};
use crate::index::sensitive_guard::should_skip_metadata_handle_touch;
use crate::index::store::{
    FileIndexStore, RawNameRef, ScanScratch, StoredFileRecord, fast_lower_u16,
};
use crate::ipc::auth::{
    PipeClientAuthSession, is_path_allowed_for_client, is_sensitive_credential_path_external,
};
use crate::query::duplicate::ViewportSlotHit;
use crate::query::expression::{
    ContentSearchPlan, SearchDuplicateMode, SearchExpression, SearchParseOptions,
};
use crate::query::history::RunHistorySnapshot;
use crate::query::thread_pool::QueryThreadPool;
use crate::query::viewport::{SearchExcludeOptions, ViewportSortField};

const FLAT_CACHE_SIZE: usize = 4_096;
const FLAT_CACHE_MASK: usize = FLAT_CACHE_SIZE - 1;
const MAX_ANCESTOR_DEPTH: usize = 512;

/// 4096 槽定长目录位图缓存槽（零堆哈希表，对齐 `main:FlatMaskSlot`）。
#[derive(Clone, Copy)]
struct FlatMaskSlot {
    frn: u64,
    mask: u64,
}

impl Default for FlatMaskSlot {
    fn default() -> Self {
        Self {
            frn: u64::MAX,
            mask: 0,
        }
    }
}

/// 4096 槽定长布尔祖先判定缓存槽（`0=空, 1=false, 2=true`）。
#[derive(Clone, Copy)]
pub(crate) struct FlatBoolSlot {
    frn: u64,
    state: u8,
}

impl Default for FlatBoolSlot {
    fn default() -> Self {
        Self {
            frn: u64::MAX,
            state: 0,
        }
    }
}

#[inline(always)]
fn hash_frn_slot(mut frn: u64) -> usize {
    frn ^= frn >> 33;
    frn = frn.wrapping_mul(0xff51_afd7_ed55_8ccd);
    frn ^= frn >> 33;
    (frn as usize) & FLAT_CACHE_MASK
}

/// 零路径拼装检测单条记录属性、快捷方式后缀与单段名称排除（全程 0 堆分配）。
#[inline]
pub(crate) fn prefilter_exclude_raw_name(
    opts: &SearchExcludeOptions,
    matcher: &PathExclusionMatcher,
    raw_name: RawNameRef<'_>,
    is_dir: bool,
    attrs: u32,
    scratch: &mut ScanScratch,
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
        && (raw_name.ends_with_ascii_ignore_case(b".lnk")
            || raw_name.ends_with_ascii_ignore_case(b".url")
            || raw_name.ends_with_ascii_ignore_case(b".appref-ms"))
    {
        return false;
    }
    if !matcher.is_empty() && matcher.matches_raw_single_segment(raw_name, is_dir, &mut scratch.utf8_buf)
    {
        return false;
    }
    true
}

/// 4096 槽定长缓存检测任意祖先目录是否命中单段排除模式（彻底将 `node_modules`/`.git`/`$Recycle.Bin` 子孙零路径拼装排除）。
pub(crate) fn is_ancestor_excluded_cached(
    store: &FileIndexStore,
    matcher: &PathExclusionMatcher,
    parent_frn: u64,
    last_parent: &mut u64,
    last_result: &mut bool,
    cache: &mut Vec<FlatBoolSlot>,
) -> bool {
    if !matcher.has_single_segment_patterns() || parent_frn == 0 || parent_frn == 5 {
        return false;
    }
    if parent_frn == *last_parent {
        return *last_result;
    }
    if cache.is_empty() {
        cache.resize(FLAT_CACHE_SIZE, FlatBoolSlot::default());
    }
    let top_slot = hash_frn_slot(parent_frn);
    if cache[top_slot].frn == parent_frn && cache[top_slot].state != 0 {
        let excluded = cache[top_slot].state == 2;
        *last_parent = parent_frn;
        *last_result = excluded;
        return excluded;
    }

    let mut chain = [0u64; MAX_ANCESTOR_DEPTH];
    let mut chain_len = 0usize;
    let mut cur = parent_frn;
    let mut excluded = false;

    while cur != 0 && cur != 5 && chain_len < MAX_ANCESTOR_DEPTH {
        let s = hash_frn_slot(cur);
        if cache[s].frn == cur && cache[s].state != 0 {
            excluded = cache[s].state == 2;
            break;
        }
        if chain[..chain_len].contains(&cur) {
            break;
        }
        let Some((rec, is_base)) = store.find(cur) else {
            break;
        };
        let raw_name = store.record_raw_name(rec, is_base);
        if !raw_name.is_empty()
            && !raw_name.is_dot_only()
            && matcher.matches_raw_directory_segment(raw_name)
        {
            excluded = true;
            cache[s] = FlatBoolSlot { frn: cur, state: 2 };
            break;
        }
        chain[chain_len] = cur;
        chain_len += 1;
        let next_parent = rec.parent_frn;
        if next_parent == 0 || next_parent == cur || next_parent == 5 {
            break;
        }
        cur = next_parent;
    }

    let final_state = if excluded { 2u8 } else { 1u8 };
    for &step_frn in &chain[..chain_len] {
        cache[hash_frn_slot(step_frn)] = FlatBoolSlot {
            frn: step_frn,
            state: final_state,
        };
    }
    *last_parent = parent_frn;
    *last_result = excluded;
    excluded
}

/// 4096 槽定长缓存计算祖先目录累计命中的可分离路径子句位掩码（0 次 `build_full_path`）。
fn get_fast_dir_clause_mask(
    store: &FileIndexStore,
    expr: &SearchExpression,
    root_mask: u64,
    parent_frn: u64,
    last_parent: &mut u64,
    last_mask: &mut u64,
    cache: &mut Vec<FlatMaskSlot>,
) -> u64 {
    if parent_frn == 0 || parent_frn == 5 {
        return root_mask;
    }
    if parent_frn == *last_parent {
        return *last_mask;
    }
    if cache.is_empty() {
        cache.resize(FLAT_CACHE_SIZE, FlatMaskSlot::default());
    }
    let top_slot = hash_frn_slot(parent_frn);
    if cache[top_slot].frn == parent_frn {
        let m = cache[top_slot].mask;
        *last_parent = parent_frn;
        *last_mask = m;
        return m;
    }

    let mut chain = [0u64; MAX_ANCESTOR_DEPTH];
    let mut chain_len = 0usize;
    let mut cur = parent_frn;
    let mut base_mask = root_mask;

    while cur != 0 && cur != 5 && chain_len < MAX_ANCESTOR_DEPTH {
        let s = hash_frn_slot(cur);
        if cache[s].frn == cur {
            base_mask = cache[s].mask;
            break;
        }
        if chain[..chain_len].contains(&cur) {
            break;
        }
        let Some((rec, is_base)) = store.find(cur) else {
            break;
        };
        let raw_name = store.record_raw_name(rec, is_base);
        if !raw_name.is_empty() && !raw_name.is_dot_only() {
            chain[chain_len] = cur;
            chain_len += 1;
        }
        let next_parent = rec.parent_frn;
        if next_parent == 0 || next_parent == cur || next_parent == 5 {
            break;
        }
        cur = next_parent;
    }

    for i in (0..chain_len).rev() {
        let step_frn = chain[i];
        if let Some((rec, is_base)) = store.find(step_frn) {
            let raw_name = store.record_raw_name(rec, is_base);
            if !raw_name.is_empty() && !raw_name.is_dot_only() {
                base_mask |= expr.compute_segment_clause_mask(raw_name);
            }
        }
        cache[hash_frn_slot(step_frn)] = FlatMaskSlot {
            frn: step_frn,
            mask: base_mask,
        };
    }
    *last_parent = parent_frn;
    *last_mask = base_mask;
    base_mask
}

/// 计算扫描选项指纹（供卷级增量前缀候选缓存精确一致性校验）。
pub fn compute_scan_options_fingerprint(
    parse_opts: SearchParseOptions,
    exclude_opts: &SearchExcludeOptions,
    auth: &PipeClientAuthSession,
) -> u64 {
    let mut h: u64 = 14_695_981_039_346_656_037;
    let mut mix = |byte: u8| {
        h ^= byte as u64;
        h = h.wrapping_mul(1_099_511_628_211);
    };
    mix(u8::from(parse_opts.pinyin_enabled));
    mix(u8::from(parse_opts.match_path));
    mix(u8::from(parse_opts.case_sensitive));
    mix(u8::from(exclude_opts.exclude_hidden));
    mix(u8::from(exclude_opts.exclude_system));
    mix(u8::from(exclude_opts.exclude_folders));
    mix(u8::from(exclude_opts.exclude_files));
    mix(u8::from(exclude_opts.exclude_shortcuts));
    mix(u8::from(auth.is_admin));
    for b in auth.client_sid.as_bytes() {
        mix(*b);
    }
    mix(0xFF);
    for pat in &exclude_opts.patterns {
        for b in pat.as_bytes() {
            mix(*b);
        }
        mix(0x1F);
    }
    h
}

/// 判定查询是否具备 100% 严格的纯增量前缀缩窄安全性（仅单 AND 组纯普通子串词，无运算符/冒号/通配符/否定/OR）。
pub fn is_strictly_prefix_cacheable_query(raw_query: &str, expr: &SearchExpression) -> bool {
    if !expr.can_use_incremental_prefix_cache() {
        return false;
    }
    let trimmed = raw_query.trim();
    if trimmed.is_empty()
        || trimmed.contains([':', '\u{FF1A}', '|', '!', '*', '?', '<', '>', '"'])
    {
        return false;
    }
    expr.or_groups()
        .first()
        .is_some_and(|g| {
            !g.clauses.is_empty()
                && g.clauses
                    .iter()
                    .all(|c| c.filter_type == crate::query::expression::SearchFilterType::None)
        })
}

/// 多核并行收集全部活跃卷的视口命中槽位（集成两遍乐观目录位图预筛 + 增量前缀缓存 + 祖先排除缓存 + 高频取消）。
///
/// 返回 `None` 表示被新查询代次或 `search.cancel` 抢占中止。
#[allow(clippy::too_many_arguments)]
pub fn collect_viewport_hits_parallel<F>(
    active_vols: &[Arc<VolumeIndex>],
    expr: &SearchExpression,
    is_empty_browse: bool,
    parse_opts: SearchParseOptions,
    exclude_opts: &SearchExcludeOptions,
    matcher: &PathExclusionMatcher,
    auth: &PipeClientAuthSession,
    is_cancelled: &F,
) -> Option<Vec<ViewportSlotHit>>
where
    F: Fn() -> bool + Sync,
{
    let needs_meta_filter = !is_empty_browse && expr.needs_metadata();
    let use_prefix_cache = !is_empty_browse
        && is_strictly_prefix_cacheable_query(expr.raw_query(), expr);
    let options_fp = if use_prefix_cache {
        compute_scan_options_fingerprint(parse_opts, exclude_opts, auth)
    } else {
        0
    };
    let cancel_mask = if expr.has_regex_clause() { 0x3Fusize } else { 0xFFusize };
    let hydrated_counter = AtomicUsize::new(0);
    let hydrate_started = Instant::now();
    let pool = QueryThreadPool::global();

    let mut all_hits: Vec<ViewportSlotHit> = Vec::new();

    for (vi, vol) in active_vols.iter().enumerate() {
        if is_cancelled() {
            return None;
        }
        let cached_candidates = if use_prefix_cache {
            vol.lookup_prefix_cache(expr.normalized_query(), options_fp)
        } else {
            None
        };

        let vol_hits_opt: Option<Vec<ViewportSlotHit>> = vol.with_store_read(|store| {
            let total_slots = store.slot_count();
            if total_slots == 0 {
                return Some(Vec::new());
            }

            let has_sep = !is_empty_browse && expr.has_separable_path_clauses();
            let root_mask = if has_sep {
                expr.compute_root_clause_mask(store.mount_root(), vol.desc.drive_letter)
            } else {
                0
            };
            let neg_sep_mask = expr.negated_separable_mask();

            // ── 路径 1：命中卷级增量前缀候选缓存，仅对上次少量候选槽位二次缩窄（< 1ms）──
            if let Some(ref cand_slots) = cached_candidates {
                let mut scratch = ScanScratch::with_default_cap();
                let mut mask_cache = Vec::new();
                let mut ex_cache = Vec::new();
                let mut last_mask_parent = u64::MAX;
                let mut last_dir_mask = root_mask;
                let mut last_ex_parent = u64::MAX;
                let mut last_ex_res = false;
                let mut hits = Vec::with_capacity(cand_slots.len().min(4096));

                for (idx, &slot_u32) in cand_slots.iter().enumerate() {
                    if (idx & cancel_mask) == 0 && is_cancelled() {
                        return None;
                    }
                    let slot = slot_u32 as usize;
                    let Some((rec, is_base)) = store.at(slot) else {
                        continue;
                    };
                    if let Some(hit) = eval_single_slot(
                        store,
                        vol.desc.drive_letter,
                        vi as u16,
                        slot,
                        rec,
                        is_base,
                        expr,
                        false,
                        has_sep,
                        u64::MAX,
                        root_mask,
                        exclude_opts,
                        matcher,
                        auth,
                        needs_meta_filter,
                        &hydrated_counter,
                        hydrate_started,
                        &mut last_mask_parent,
                        &mut last_dir_mask,
                        &mut mask_cache,
                        &mut last_ex_parent,
                        &mut last_ex_res,
                        &mut ex_cache,
                        &mut scratch,
                    ) {
                        hits.push(hit);
                    }
                }
                return Some(hits);
            }

            // 决定本卷并发线程数（小卷单线程零调度开销，大卷满血多核并行）
            let num_threads = if total_slots < 8_192 {
                1usize
            } else {
                pool.worker_count().min(total_slots.div_ceil(4_096)).max(1)
            };
            let chunk_size = total_slots.div_ceil(num_threads);

            // ── Pass 1（`matchPath=true` 两遍目录位图预筛）：多核仅扫目录记录构建 `dir_mask_union` ──
            let dir_mask_union = if has_sep {
                let mut thread_unions = vec![root_mask; num_threads];
                {
                    let unions_ref: &[std::sync::atomic::AtomicU64] = &(0..num_threads)
                        .map(|_| std::sync::atomic::AtomicU64::new(root_mask))
                        .collect::<Vec<_>>();
                    pool.parallel_for(num_threads, |t| {
                        let lo = t * chunk_size;
                        let hi = (lo + chunk_size).min(total_slots);
                        if lo >= hi {
                            return;
                        }
                        let mut local_union = root_mask;
                        let mut mask_cache = Vec::new();
                        let mut last_parent = u64::MAX;
                        let mut last_mask = root_mask;
                        for slot in lo..hi {
                            if ((slot - lo) & cancel_mask) == 0 && is_cancelled() {
                                return;
                            }
                            let Some((rec, is_base)) = store.at(slot) else {
                                continue;
                            };
                            if !rec.is_directory() {
                                continue;
                            }
                            let raw_name = store.record_raw_name(rec, is_base);
                            if raw_name.is_empty() || raw_name.is_dot_only() {
                                continue;
                            }
                            let seg_mask = expr.compute_segment_clause_mask(raw_name);
                            if seg_mask != 0 {
                                let parent_mask = get_fast_dir_clause_mask(
                                    store,
                                    expr,
                                    root_mask,
                                    rec.parent_frn,
                                    &mut last_parent,
                                    &mut last_mask,
                                    &mut mask_cache,
                                );
                                let full_mask = parent_mask | seg_mask;
                                if (full_mask & neg_sep_mask) == 0 {
                                    local_union |= full_mask;
                                }
                            }
                        }
                        unions_ref[t].store(local_union, Ordering::Release);
                    });
                    if is_cancelled() {
                        return None;
                    }
                    for (t, cell) in unions_ref.iter().enumerate() {
                        thread_unions[t] = cell.load(Ordering::Acquire);
                    }
                }
                let mut combined = root_mask;
                for u in thread_unions {
                    combined |= u;
                }
                combined
            } else {
                0u64
            };

            // ── Pass 2：多核分片零堆分配扫描 ──
            let thread_hits: Vec<std::sync::Mutex<Vec<ViewportSlotHit>>> = (0..num_threads)
                .map(|_| std::sync::Mutex::new(Vec::new()))
                .collect();

            pool.parallel_for(num_threads, |t| {
                let lo = t * chunk_size;
                let hi = (lo + chunk_size).min(total_slots);
                if lo >= hi {
                    return;
                }
                let mut local = Vec::new();
                let mut scratch = ScanScratch::with_default_cap();
                let mut mask_cache = Vec::new();
                let mut ex_cache = Vec::new();
                let mut last_mask_parent = u64::MAX;
                let mut last_dir_mask = root_mask;
                let mut last_ex_parent = u64::MAX;
                let mut last_ex_res = false;

                for slot in lo..hi {
                    if ((slot - lo) & cancel_mask) == 0 && is_cancelled() {
                        return;
                    }
                    let Some((rec, is_base)) = store.at(slot) else {
                        continue;
                    };
                    if let Some(hit) = eval_single_slot(
                        store,
                        vol.desc.drive_letter,
                        vi as u16,
                        slot,
                        rec,
                        is_base,
                        expr,
                        is_empty_browse,
                        has_sep,
                        dir_mask_union,
                        root_mask,
                        exclude_opts,
                        matcher,
                        auth,
                        needs_meta_filter,
                        &hydrated_counter,
                        hydrate_started,
                        &mut last_mask_parent,
                        &mut last_dir_mask,
                        &mut mask_cache,
                        &mut last_ex_parent,
                        &mut last_ex_res,
                        &mut ex_cache,
                        &mut scratch,
                    ) {
                        local.push(hit);
                    }
                }

                if !local.is_empty() {
                    *thread_hits[t].lock().unwrap_or_else(|e| e.into_inner()) = local;
                }
            });

            if is_cancelled() {
                return None;
            }

            let total_vol_hits: usize = thread_hits
                .iter()
                .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).len())
                .sum();
            let mut merged = Vec::with_capacity(total_vol_hits);
            for m in thread_hits {
                let mut part = m.into_inner().unwrap_or_else(|e| e.into_inner());
                merged.append(&mut part);
            }
            Some(merged)
        });

        let vol_hits = vol_hits_opt?;

        if use_prefix_cache && !is_cancelled() {
            let slots: Vec<u32> = vol_hits.iter().map(|h| h.slot_idx).collect();
            vol.store_prefix_cache(expr.normalized_query().to_string(), options_fp, slots);
        }

        all_hits.extend(vol_hits);
    }

    if is_cancelled() {
        return None;
    }
    Some(all_hits)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn eval_single_slot(
    store: &FileIndexStore,
    drive_letter: Option<char>,
    volume_idx: u16,
    slot: usize,
    rec: &StoredFileRecord,
    is_base: bool,
    expr: &SearchExpression,
    is_empty_browse: bool,
    has_sep: bool,
    dir_mask_union: u64,
    root_mask: u64,
    exclude_opts: &SearchExcludeOptions,
    matcher: &PathExclusionMatcher,
    auth: &PipeClientAuthSession,
    needs_meta_filter: bool,
    hydrated_counter: &AtomicUsize,
    hydrate_started: Instant,
    last_mask_parent: &mut u64,
    last_dir_mask: &mut u64,
    mask_cache: &mut Vec<FlatMaskSlot>,
    last_ex_parent: &mut u64,
    last_ex_res: &mut bool,
    ex_cache: &mut Vec<FlatBoolSlot>,
    scratch: &mut ScanScratch,
) -> Option<ViewportSlotHit> {
    let raw_name = store.record_raw_name(rec, is_base);
    let is_dir = rec.is_directory();
    let attrs = rec.unpack_attributes();

    // 1. 零路径拼装属性与单段排除预筛
    if !prefilter_exclude_raw_name(exclude_opts, matcher, raw_name, is_dir, attrs, scratch) {
        return None;
    }

    // 2. 核心表达式零堆分配快速评估（含 `matchPath=true` 两遍目录位图剪枝）
    let mut needs_slow_expr = false;
    if !is_empty_browse {
        let fsize = if is_dir {
            0
        } else {
            store.file_size_of(rec, is_base)
        };
        let ctime = store.creation_time_of(rec);
        let mtime = store.last_write_time_of(rec);
        let pinyin = store.raw_pinyin_ascii(rec, is_base);

        let dir_mask_opt = if has_sep {
            let self_mask = expr.compute_segment_clause_mask(raw_name);
            // O(1) 位运算总闸：若全卷目录并集 + 自身文件名仍无法凑齐任意 OR 组，直接 0 哈希探针淘汰！
            if !expr.is_separable_mask_potentially_satisfiable(self_mask, dir_mask_union) {
                return None;
            }
            let dir_mask = if expr.is_self_mask_sufficient_without_dir(self_mask) {
                root_mask
            } else {
                get_fast_dir_clause_mask(
                    store,
                    expr,
                    root_mask,
                    rec.parent_frn,
                    last_mask_parent,
                    last_dir_mask,
                    mask_cache,
                )
            };
            match expr.evaluate_raw_slot(
                raw_name,
                is_dir,
                fsize,
                ctime,
                mtime,
                drive_letter,
                pinyin,
                Some(dir_mask),
                Some(self_mask),
                scratch,
            ) {
                Some(false) => return None,
                Some(true) => Some(dir_mask),
                None => {
                    needs_slow_expr = true;
                    Some(dir_mask)
                }
            }
        } else {
            match expr.evaluate_raw_slot(
                raw_name,
                is_dir,
                fsize,
                ctime,
                mtime,
                drive_letter,
                pinyin,
                None,
                None,
                scratch,
            ) {
                Some(false) => return None,
                Some(true) => None,
                None => {
                    needs_slow_expr = true;
                    None
                }
            }
        };
        let _ = dir_mask_opt;
    }

    // 3. 4096 槽缓存祖先目录单段排除（剔除 node_modules / .git / $Recycle.Bin 内部全部子孙）
    if !matcher.is_empty()
        && is_ancestor_excluded_cached(
            store,
            matcher,
            rec.parent_frn,
            last_ex_parent,
            last_ex_res,
            ex_cache,
        )
    {
        return None;
    }

    // 4. 仅在必要时（存在多段路径排除、非可分离路径表达式、需磁盘水合或非管理员 ACL 检验）才物化路径
    let need_full_path_exclude = !matcher.is_empty() && !matcher.has_only_single_segment_patterns();
    let need_acl_check = !auth.is_admin && !auth.users_root_prefix.is_empty();

    if needs_slow_expr || need_full_path_exclude || need_acl_check {
        if !needs_slow_expr {
            // 仅需检查多段排除与非管理员 ACL：复用 `scratch.path_buf`，0 额外 `SearchResultItem` 分配！
            store.build_full_path_into(rec.frn, &mut scratch.path_buf);
            if scratch.path_buf.is_empty() {
                return None;
            }
            if need_full_path_exclude {
                let norm = PathExclusionMatcher::normalize_path_for_match(&scratch.path_buf);
                if matcher.matches_normalized_full_path(&norm, false, is_dir) {
                    return None;
                }
            }
            if need_acl_check && !is_path_allowed_for_client(&scratch.path_buf, auth) {
                return None;
            }
        } else {
            let mut item = store.materialize_slot(slot)?;
            if need_full_path_exclude
                && !exclude_opts.record_allowed(
                    matcher,
                    &item.file_name,
                    &item.full_path,
                    item.is_directory,
                    item.file_attributes,
                )
            {
                return None;
            }
            if needs_meta_filter
                && !item.is_directory
                && item.file_size == 0
                && item.last_write_time == 0
                && hydrated_counter.load(Ordering::Relaxed) < 4096
                && hydrate_started.elapsed().as_millis() < 250
                && !should_skip_metadata_handle_touch(&item.file_name, &item.full_path)
            {
                hydrated_counter.fetch_add(1, Ordering::Relaxed);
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
            if !is_empty_browse && !expr.matches_item(&item, drive_letter) {
                return None;
            }
            if need_acl_check && !is_path_allowed_for_client(&item.full_path, auth) {
                return None;
            }
        }
    }

    Some(ViewportSlotHit {
        volume_idx,
        slot_idx: slot as u32,
        flags: u16::from(is_dir),
    })
}

// ── 16 字节定长排序键提取与并行零分配排序（对齐 main:ExtractViewportSortKeys）──

/// 16 字节定长视口排序键（零堆分配纯整型比较，彻底消灭 `sort_by` 内千万次 `to_lowercase()` 分配）。
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct ViewportSortKey {
    pub primary_key: u64,
    pub secondary_key: u32,
    pub hit_index: u32,
}

const _: () = assert!(std::mem::size_of::<ViewportSortKey>() == 16);

#[inline]
fn pack_u16_iter_prefix6(mut iter: impl Iterator<Item = u16>) -> (u64, u32) {
    let mut primary = 0u64;
    let mut secondary = 0u32;
    for shift in [48u32, 32, 16, 0] {
        if let Some(u) = iter.next() {
            primary |= (u as u64) << shift;
        } else {
            return (primary, secondary);
        }
    }
    if let Some(u4) = iter.next() {
        secondary |= (u4 as u32) << 16;
    }
    if let Some(u5) = iter.next() {
        secondary |= u5 as u32;
    }
    (primary, secondary)
}

#[inline]
fn pack_name_prefix_key(raw_name: RawNameRef<'_>) -> (u64, u32) {
    match raw_name {
        RawNameRef::Ascii(b) => {
            pack_u16_iter_prefix6(b.iter().take(6).map(|&c| c.to_ascii_lowercase() as u16))
        }
        RawNameRef::Wide(w) => {
            pack_u16_iter_prefix6(w.iter().take(6).map(|&u| fast_lower_u16(u)))
        }
    }
}

#[inline]
fn pack_ext_prefix_key(raw_name: RawNameRef<'_>, is_dir: bool) -> (u64, u32) {
    if is_dir {
        return (0, 0);
    }
    match raw_name {
        RawNameRef::Ascii(b) => {
            let Some(dot) = b.iter().rposition(|&c| c == b'.') else {
                return (0, 1);
            };
            pack_u16_iter_prefix6(
                b[dot + 1..]
                    .iter()
                    .take(6)
                    .map(|&c| c.to_ascii_lowercase() as u16),
            )
        }
        RawNameRef::Wide(w) => {
            let Some(dot) = w.iter().rposition(|&u| u == b'.' as u16) else {
                return (0, 1);
            };
            pack_u16_iter_prefix6(w[dot + 1..].iter().take(6).map(|&u| fast_lower_u16(u)))
        }
    }
}

#[inline]
fn pack_path_prefix_key(path: &str) -> (u64, u32) {
    pack_u16_iter_prefix6(path.encode_utf16().take(6).map(fast_lower_u16))
}

#[inline]
fn pack_relevance_primary(
    rank: i32,
    path_tier: u8,
    folder_priority: i32,
    frecency_bonus: u16,
    name_head_u16: u16,
) -> u64 {
    let r = (rank.clamp(0, 255) as u64) << 56;
    let t = ((path_tier & 0x0F) as u64) << 52;
    let f = ((u16::MAX - frecency_bonus) as u64) << 36;
    let p = ((u16::MAX - folder_priority.clamp(0, u16::MAX as i32) as u16) as u64) << 20;
    let n = (name_head_u16 as u64) << 4;
    r | t | f | p | n
}

/// 多核并行提取 16B 定长排序键并零分配排序 `hits`（绝不提前物化全部命中项完整路径！）。
#[allow(clippy::too_many_arguments)]
pub fn sort_viewport_hits_parallel<F>(
    active_vols: &[Arc<VolumeIndex>],
    hits: &mut Vec<ViewportSlotHit>,
    expr: &SearchExpression,
    sort_field: ViewportSortField,
    asc: bool,
    hist_snap: &RunHistorySnapshot,
    dupe_mode: SearchDuplicateMode,
    is_cancelled: &F,
) -> bool
where
    F: Fn() -> bool + Sync,
{
    let n = hits.len();
    if n <= 1 {
        return !is_cancelled();
    }

    let pool = QueryThreadPool::global();
    let num_threads = if n < 16_384 {
        1usize
    } else {
        pool.worker_count().min(12).min(n.div_ceil(4_096)).max(1)
    };
    let chunk = n.div_ceil(num_threads);
    let has_hist = !hist_snap.is_empty();
    let is_dupe_default = dupe_mode != SearchDuplicateMode::None && sort_field == ViewportSortField::Relevance;

    // 仅小规模尺寸/日期排序时允许有界磁盘水合（防止对百万条同步 stat）
    let needs_meta_sort = matches!(
        sort_field,
        ViewportSortField::Size | ViewportSortField::Modified | ViewportSortField::Created
    ) && n <= 4_096;
    let hydrate_counter = AtomicUsize::new(0);
    let hydrate_started = Instant::now();

    let mut keys = vec![ViewportSortKey::default(); n];
    {
        let keys_ptr = keys.as_mut_ptr() as usize;
        let hits_slice: &[ViewportSlotHit] = hits.as_slice();
        pool.parallel_for(num_threads, |t| {
            let lo = t * chunk;
            let hi = (lo + chunk).min(n);
            if lo >= hi {
                return;
            }
            let mut scratch = ScanScratch::with_default_cap();
            // SAFETY: 每个分片独占互不重叠的 `lo..hi` 切片写入 `keys`。
            let out_slice =
                unsafe { std::slice::from_raw_parts_mut((keys_ptr as *mut ViewportSortKey).add(lo), hi - lo) };

            for (offset, h) in hits_slice[lo..hi].iter().enumerate() {
                if (offset & 0x7FF) == 0 && is_cancelled() {
                    return;
                }
                let idx = lo + offset;
                let Some(vol) = active_vols.get(h.volume_idx as usize) else {
                    out_slice[offset] = ViewportSortKey {
                        primary_key: u64::MAX,
                        secondary_key: u32::MAX,
                        hit_index: idx as u32,
                    };
                    continue;
                };

                let entry = vol.with_store_read(|store| {
                    let Some((rec, is_base)) = store.at(h.slot_idx as usize) else {
                        return ViewportSortKey {
                            primary_key: u64::MAX,
                            secondary_key: u32::MAX,
                            hit_index: idx as u32,
                        };
                    };
                    let raw_name = store.record_raw_name(rec, is_base);
                    let is_dir = rec.is_directory();

                    if is_dupe_default {
                        return match dupe_mode {
                            SearchDuplicateMode::FileSize => {
                                let sz = if is_dir { 0 } else { store.file_size_of(rec, is_base) };
                                let (p_name, _) = pack_name_prefix_key(raw_name);
                                ViewportSortKey {
                                    primary_key: u64::MAX - sz,
                                    secondary_key: (p_name >> 32) as u32,
                                    hit_index: idx as u32,
                                }
                            }
                            SearchDuplicateMode::FileName => {
                                let (p, _) = pack_name_prefix_key(raw_name);
                                let sz = if is_dir { 0 } else { store.file_size_of(rec, is_base) };
                                ViewportSortKey {
                                    primary_key: p,
                                    secondary_key: u32::MAX - (sz.min(u32::MAX as u64) as u32),
                                    hit_index: idx as u32,
                                }
                            }
                            SearchDuplicateMode::None => unreachable!(),
                        };
                    }

                    let (primary_key, secondary_key) = match sort_field {
                        ViewportSortField::Relevance => {
                            let rank = expr.calculate_rank_raw(raw_name);
                            let mut frec_bonus = 0u16;
                            if has_hist && hist_snap.may_contain_raw_name(raw_name, &mut scratch.lower_utf8_buf) {
                                store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                                let frec = hist_snap.lookup(&scratch.path_buf).frecency_score;
                                if frec > 0.0 {
                                    frec_bonus = (frec * 10.0).min(u16::MAX as f64) as u16;
                                }
                            }
                            let (name_p, name_s) = pack_name_prefix_key(raw_name);
                            let head16 = (name_p >> 48) as u16;
                            (
                                pack_relevance_primary(
                                    rank,
                                    rec.path_tier(),
                                    rec.folder_priority(),
                                    frec_bonus,
                                    head16,
                                ),
                                ((name_p >> 16) as u32) ^ (name_s >> 16),
                            )
                        }
                        ViewportSortField::Name => pack_name_prefix_key(raw_name),
                        ViewportSortField::Path => {
                            store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                            pack_path_prefix_key(&scratch.path_buf)
                        }
                        ViewportSortField::Size => {
                            let mut sz = if is_dir { 0 } else { store.file_size_of(rec, is_base) };
                            if needs_meta_sort
                                && !is_dir
                                && sz == 0
                                && rec.last_write_sec == 0
                                && hydrate_counter.load(Ordering::Relaxed) < 4096
                                && hydrate_started.elapsed().as_millis() < 250
                            {
                                store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                                let name_s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                                if !should_skip_metadata_handle_touch(name_s, &scratch.path_buf) {
                                    hydrate_counter.fetch_add(1, Ordering::Relaxed);
                                    if let Some((dsz, _, _)) =
                                        query_disk_file_metadata_no_open(&scratch.path_buf)
                                    {
                                        sz = dsz;
                                    }
                                }
                            }
                            (sz, u32::from(!is_dir))
                        }
                        ViewportSortField::Modified => {
                            let mut mt = store.last_write_time_of(rec);
                            if needs_meta_sort
                                && !is_dir
                                && mt == 0
                                && hydrate_counter.load(Ordering::Relaxed) < 4096
                                && hydrate_started.elapsed().as_millis() < 250
                            {
                                store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                                let name_s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                                if !should_skip_metadata_handle_touch(name_s, &scratch.path_buf) {
                                    hydrate_counter.fetch_add(1, Ordering::Relaxed);
                                    if let Some((_, _, dmt)) =
                                        query_disk_file_metadata_no_open(&scratch.path_buf)
                                    {
                                        mt = dmt;
                                    }
                                }
                            }
                            (mt, u32::from(is_dir))
                        }
                        ViewportSortField::Created => {
                            let mut ct = store.creation_time_of(rec);
                            if needs_meta_sort
                                && !is_dir
                                && ct == 0
                                && rec.last_write_sec == 0
                                && hydrate_counter.load(Ordering::Relaxed) < 4096
                                && hydrate_started.elapsed().as_millis() < 250
                            {
                                store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                                let name_s = raw_name.as_str_with_buf(&mut scratch.utf8_buf);
                                if !should_skip_metadata_handle_touch(name_s, &scratch.path_buf) {
                                    hydrate_counter.fetch_add(1, Ordering::Relaxed);
                                    if let Some((_, dct, _)) =
                                        query_disk_file_metadata_no_open(&scratch.path_buf)
                                    {
                                        ct = dct;
                                    }
                                }
                            }
                            (ct, u32::from(is_dir))
                        }
                        ViewportSortField::Accessed => {
                            (store.last_write_time_of(rec), u32::from(is_dir))
                        }
                        ViewportSortField::Ext => pack_ext_prefix_key(raw_name, is_dir),
                        ViewportSortField::Type => (u64::from(is_dir), 0),
                        ViewportSortField::Attributes => {
                            (rec.unpack_attributes() as u64, u32::from(is_dir))
                        }
                        ViewportSortField::RunCount => {
                            let rc = if has_hist
                                && hist_snap.may_contain_raw_name(raw_name, &mut scratch.lower_utf8_buf)
                            {
                                store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                                hist_snap.lookup(&scratch.path_buf).run_count as u64
                            } else {
                                0
                            };
                            (rc, 0)
                        }
                    };

                    ViewportSortKey {
                        primary_key,
                        secondary_key,
                        hit_index: idx as u32,
                    }
                });
                out_slice[offset] = entry;
            }
        });
    }

    if is_cancelled() {
        return false;
    }

    let natural_asc = sort_field == ViewportSortField::Relevance || is_dupe_default || asc;
    if natural_asc {
        keys.sort_unstable_by(|a, b| {
            a.primary_key
                .cmp(&b.primary_key)
                .then_with(|| a.secondary_key.cmp(&b.secondary_key))
        });
    } else {
        keys.sort_unstable_by(|a, b| {
            b.primary_key
                .cmp(&a.primary_key)
                .then_with(|| b.secondary_key.cmp(&a.secondary_key))
        });
    }

    if is_cancelled() {
        return false;
    }

    let mut reordered = Vec::with_capacity(n);
    for k in keys {
        reordered.push(hits[k.hit_index as usize]);
    }
    *hits = reordered;
    true
}

// ── 内容/混合搜索 12 核并行 + 90%+ 系统/开发/缓存目录祖先剪枝（对齐 main:MftParserQuery.cpp:1220-1695）──

#[derive(Clone, Copy)]
struct ContentPruneRules {
    skip_recycle: bool,
    skip_system_dirs: bool,
    skip_node_modules: bool,
    skip_vcs: bool,
    skip_cache: bool,
    skip_deps: bool,
    skip_build: bool,
}

impl ContentPruneRules {
    fn from_normalized_query(norm_q: &str) -> Self {
        let has = |kw: &str| norm_q.contains(kw);
        Self {
            skip_recycle: !has("recycle"),
            skip_system_dirs: !(has("windows")
                || has("winsxs")
                || has("system32")
                || has("appdata")
                || has("programdata")
                || has("program files")
                || has("program")),
            skip_node_modules: !(has("node_modules") || has("bower_components")),
            skip_vcs: !(has(".git") || has(".svn") || has(".hg")),
            skip_cache: !(has("cache")
                || has("pycache")
                || has("gradle")
                || has("webview")
                || has("gemini")
                || has("cursor")
                || has("codex")
                || has("claude")
                || has("copilot")
                || has("windsurf")
                || has(".tmp")
                || has("temp")
                || has("vscode")),
            skip_deps: !(has("venv")
                || has("site-packages")
                || has("cargo")
                || has("rustup")
                || has("nuget")
                || has("vcpkg")
                || has("m2")
                || has("pub-cache")
                || has("packages")),
            skip_build: !(has("target")
                || has("cmakefiles")
                || has("build")
                || has("dist")
                || has("coverage")
                || has("obj")),
        }
    }

    #[inline]
    fn should_prune_dir_name(&self, raw_name: RawNameRef<'_>) -> bool {
        if !raw_name.is_ascii() {
            return false;
        }
        if self.skip_recycle
            && (raw_name.eq_ascii_ignore_case(b"$recycle.bin")
                || raw_name.eq_ascii_ignore_case(b"system volume information"))
        {
            return true;
        }
        if self.skip_system_dirs
            && (raw_name.eq_ascii_ignore_case(b"windows")
                || raw_name.eq_ascii_ignore_case(b"winsxs")
                || raw_name.eq_ascii_ignore_case(b"system32")
                || raw_name.eq_ascii_ignore_case(b"syswow64")
                || raw_name.eq_ascii_ignore_case(b"program files")
                || raw_name.eq_ascii_ignore_case(b"program files (x86)")
                || raw_name.eq_ascii_ignore_case(b"programdata")
                || raw_name.eq_ascii_ignore_case(b"appdata")
                || raw_name.eq_ascii_ignore_case(b"recovery")
                || raw_name.eq_ascii_ignore_case(b"perflogs"))
        {
            return true;
        }
        if self.skip_node_modules
            && (raw_name.eq_ascii_ignore_case(b"node_modules")
                || raw_name.eq_ascii_ignore_case(b"bower_components")
                || raw_name.eq_ascii_ignore_case(b".pnpm-store"))
        {
            return true;
        }
        if self.skip_vcs
            && (raw_name.eq_ascii_ignore_case(b".git")
                || raw_name.eq_ascii_ignore_case(b".svn")
                || raw_name.eq_ascii_ignore_case(b".hg"))
        {
            return true;
        }
        if self.skip_cache
            && (raw_name.eq_ascii_ignore_case(b"__pycache__")
                || raw_name.eq_ascii_ignore_case(b".cache")
                || raw_name.eq_ascii_ignore_case(b"cache")
                || raw_name.eq_ascii_ignore_case(b"caches")
                || raw_name.eq_ascii_ignore_case(b"code cache")
                || raw_name.eq_ascii_ignore_case(b"gpucache")
                || raw_name.eq_ascii_ignore_case(b"shadercache")
                || raw_name.eq_ascii_ignore_case(b"ebwebview")
                || raw_name.eq_ascii_ignore_case(b".gradle")
                || raw_name.eq_ascii_ignore_case(b".vscode")
                || raw_name.eq_ascii_ignore_case(b".cursor")
                || raw_name.eq_ascii_ignore_case(b".gemini")
                || raw_name.eq_ascii_ignore_case(b".codex")
                || raw_name.eq_ascii_ignore_case(b".claude")
                || raw_name.eq_ascii_ignore_case(b"temp")
                || raw_name.eq_ascii_ignore_case(b"tmp"))
        {
            return true;
        }
        if self.skip_deps
            && (raw_name.eq_ascii_ignore_case(b".venv")
                || raw_name.eq_ascii_ignore_case(b"venv")
                || raw_name.eq_ascii_ignore_case(b"site-packages")
                || raw_name.eq_ascii_ignore_case(b".cargo")
                || raw_name.eq_ascii_ignore_case(b".rustup")
                || raw_name.eq_ascii_ignore_case(b".nuget")
                || raw_name.eq_ascii_ignore_case(b".m2")
                || raw_name.eq_ascii_ignore_case(b"pub-cache"))
        {
            return true;
        }
        if self.skip_build
            && (raw_name.eq_ascii_ignore_case(b"target")
                || raw_name.eq_ascii_ignore_case(b"cmakefiles")
                || raw_name.eq_ascii_ignore_case(b"dist")
                || raw_name.eq_ascii_ignore_case(b"obj")
                || raw_name.eq_ascii_ignore_case(b"coverage")
                || raw_name.eq_ascii_ignore_case(b".next")
                || raw_name.eq_ascii_ignore_case(b".nuxt"))
        {
            return true;
        }
        false
    }
}

fn is_ancestor_pruned_for_content_cached(
    store: &FileIndexStore,
    rules: &ContentPruneRules,
    parent_frn: u64,
    last_parent: &mut u64,
    last_result: &mut bool,
    cache: &mut Vec<FlatBoolSlot>,
) -> bool {
    if parent_frn == 0 || parent_frn == 5 {
        return false;
    }
    if parent_frn == *last_parent {
        return *last_result;
    }
    if cache.is_empty() {
        cache.resize(FLAT_CACHE_SIZE, FlatBoolSlot::default());
    }
    let top_slot = hash_frn_slot(parent_frn);
    if cache[top_slot].frn == parent_frn && cache[top_slot].state != 0 {
        let pruned = cache[top_slot].state == 2;
        *last_parent = parent_frn;
        *last_result = pruned;
        return pruned;
    }

    let mut chain = [0u64; MAX_ANCESTOR_DEPTH];
    let mut chain_len = 0usize;
    let mut cur = parent_frn;
    let mut pruned = false;

    while cur != 0 && cur != 5 && chain_len < MAX_ANCESTOR_DEPTH {
        let s = hash_frn_slot(cur);
        if cache[s].frn == cur && cache[s].state != 0 {
            pruned = cache[s].state == 2;
            break;
        }
        if chain[..chain_len].contains(&cur) {
            break;
        }
        let Some((rec, is_base)) = store.find(cur) else {
            break;
        };
        let raw_name = store.record_raw_name(rec, is_base);
        if rules.should_prune_dir_name(raw_name) {
            pruned = true;
            cache[s] = FlatBoolSlot { frn: cur, state: 2 };
            break;
        }
        chain[chain_len] = cur;
        chain_len += 1;
        let next_parent = rec.parent_frn;
        if next_parent == 0 || next_parent == cur || next_parent == 5 {
            break;
        }
        cur = next_parent;
    }

    let state = if pruned { 2u8 } else { 1u8 };
    for &step_frn in &chain[..chain_len] {
        cache[hash_frn_slot(step_frn)] = FlatBoolSlot {
            frn: step_frn,
            state,
        };
    }
    *last_parent = parent_frn;
    *last_result = pruned;
    pruned
}

/// 12 核并行收集内容检索候选（恢复 `main` 的 90%+ 系统/开发/缓存目录祖先剪枝，零路径物化淘汰海量噪音文件）。
#[allow(clippy::too_many_arguments)]
pub fn collect_content_candidates_parallel<F>(
    active_vols: &[Arc<VolumeIndex>],
    plan: &ContentSearchPlan,
    exclude_opts: &SearchExcludeOptions,
    format_filter: Option<&ContentFormatFilter>,
    hist_snap: &RunHistorySnapshot,
    auth: &PipeClientAuthSession,
    filter_external_sensitive: bool,
    is_cancelled: &F,
) -> Vec<(ViewportSlotHit, ContentCandidate)>
where
    F: Fn() -> bool + Sync,
{
    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let prune_rules = ContentPruneRules::from_normalized_query(plan.file_filter_expr.normalized_query());
    let pool = QueryThreadPool::global();
    let has_filter_expr = !plan.file_filter_expr.is_empty();
    let need_full_exclude = !matcher.is_empty() && !matcher.has_only_single_segment_patterns();
    let mut all_out = Vec::new();

    for (vi, vol) in active_vols.iter().enumerate() {
        if is_cancelled() {
            break;
        }
        let vol_cands: Vec<(ViewportSlotHit, ContentCandidate)> = vol.with_store_read(|store| {
            let total_slots = store.slot_count();
            if total_slots == 0 {
                return Vec::new();
            }
            let num_threads = if total_slots < 8_192 {
                1usize
            } else {
                pool.worker_count().min(12).min(total_slots.div_ceil(4_096)).max(1)
            };
            let chunk_size = total_slots.div_ceil(num_threads);
            let thread_outs: Vec<std::sync::Mutex<Vec<(ViewportSlotHit, ContentCandidate)>>> =
                (0..num_threads)
                    .map(|_| std::sync::Mutex::new(Vec::new()))
                    .collect();

            pool.parallel_for(num_threads, |t| {
                let lo = t * chunk_size;
                let hi = (lo + chunk_size).min(total_slots);
                if lo >= hi {
                    return;
                }
                let mut local = Vec::new();
                let mut scratch = ScanScratch::with_default_cap();
                let mut prune_cache = Vec::new();
                let mut last_prune_parent = u64::MAX;
                let mut last_prune_res = false;
                let mut ex_cache = Vec::new();
                let mut last_ex_parent = u64::MAX;
                let mut last_ex_res = false;
                let mut ext_buf = [0u8; 32];

                for slot in lo..hi {
                    if ((slot - lo) & 0xFF) == 0 && is_cancelled() {
                        return;
                    }
                    let Some((rec, is_base)) = store.at(slot) else {
                        continue;
                    };
                    if rec.is_directory() {
                        continue;
                    }
                    let raw_name = store.record_raw_name(rec, is_base);
                    // 1. 零分配扩展名过滤（立刻淘汰 85%+ 非文档/代码文件）
                    let Some(ext_len) = raw_name.extract_ascii_ext_lower(&mut ext_buf) else {
                        continue;
                    };
                    let Ok(ext_str) = std::str::from_utf8(&ext_buf[..ext_len]) else {
                        continue;
                    };
                    if !ContentSearchEngine::can_search_extension(ext_str, format_filter) {
                        continue;
                    }
                    // 2. 零路径拼装属性与单段排除
                    let attrs = rec.unpack_attributes();
                    if !prefilter_exclude_raw_name(exclude_opts, &matcher, raw_name, false, attrs, &mut scratch)
                    {
                        continue;
                    }
                    // 3. 90%+ 系统/开发/缓存目录祖先剪枝（4096 槽缓存，0 次路径拼装）
                    if is_ancestor_pruned_for_content_cached(
                        store,
                        &prune_rules,
                        rec.parent_frn,
                        &mut last_prune_parent,
                        &mut last_prune_res,
                        &mut prune_cache,
                    ) {
                        continue;
                    }
                    // 4. 用户单段排除祖先目录检查
                    if !matcher.is_empty()
                        && is_ancestor_excluded_cached(
                            store,
                            &matcher,
                            rec.parent_frn,
                            &mut last_ex_parent,
                            &mut last_ex_res,
                            &mut ex_cache,
                        )
                    {
                        continue;
                    }
                    // 5. 零分配文件名/元数据过滤器预筛
                    let fsize = store.file_size_of(rec, is_base);
                    if fsize > 100 * 1024 * 1024 {
                        continue;
                    }
                    if has_filter_expr {
                        let ctime = store.creation_time_of(rec);
                        let mtime = store.last_write_time_of(rec);
                        let py = store.raw_pinyin_ascii(rec, is_base);
                        if matches!(
                            plan.file_filter_expr.evaluate_raw_slot(
                                raw_name,
                                false,
                                fsize,
                                ctime,
                                mtime,
                                vol.desc.drive_letter,
                                py,
                                None,
                                None,
                                &mut scratch,
                            ),
                            Some(false)
                        ) {
                            continue;
                        }
                    }

                    // 6. 仅对真正需要送磁盘读取的少量候选物化完整路径
                    let Some(item) = store.materialize_slot(slot) else {
                        continue;
                    };
                    if need_full_exclude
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
                    if has_filter_expr
                        && !plan
                            .file_filter_expr
                            .matches_item(&item, vol.desc.drive_letter)
                    {
                        continue;
                    }
                    if !is_path_allowed_for_client(&item.full_path, auth) {
                        continue;
                    }
                    if filter_external_sensitive
                        && is_sensitive_credential_path_external(&item.full_path)
                    {
                        continue;
                    }
                    let frecency = if hist_snap.is_empty() {
                        0.0
                    } else {
                        hist_snap.lookup(&item.full_path).frecency_score
                    };
                    local.push((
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
                            is_heavy_format: is_heavy_content_extension(ext_str),
                            priority_score: (item.folder_priority as f64) + frecency * 100.0,
                        },
                    ));
                }

                if !local.is_empty() {
                    *thread_outs[t].lock().unwrap_or_else(|e| e.into_inner()) = local;
                }
            });

            let total: usize = thread_outs
                .iter()
                .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).len())
                .sum();
            let mut merged = Vec::with_capacity(total);
            for m in thread_outs {
                let mut part = m.into_inner().unwrap_or_else(|e| e.into_inner());
                merged.append(&mut part);
            }
            merged
        });
        all_out.extend(vol_cands);
    }
    all_out
}
