//! 双模服务端虚拟视口引擎（`DirectChunked` + `CompactSorted4B/8B`），**按 `client_sid` 分桶彻底根治多用户串台与并发 UAF！**
//!
//! 关键架构突破（相比 C++ 旧版）：
//! 1. **按 `client_sid` 独立分桶**：每个 RDP 用户持有独立 `Arc<ViewportSession>`，绝不互相踢掉对方视口；
//! 2. **Rust 所有权根治 UAF**：`fetch_page` 仅克隆 `Arc<ViewportSession>`，即便并发触发 `close_session` 或新 `openViewport` 替换，
//!    在途分页读取依然安全持有不可变会话快照直至完成；
//! 3. **双模极限省内存**：空查询默认浏览走 `DirectChunked`（每 4,096 槽位 1 个 `u32` 分块前缀和），有词/列排序自动压缩为 `CompactSorted4B` (4B/行，超 `u32::MAX` 自动升 8B)。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::index::exclude_store::PathExclusionMatcher;
use crate::index::mft_usn::VolumeIndex;
use crate::index::store::{ScanScratch, SearchResultItem};
use crate::ipc::auth::{PipeClientAuthSession, is_path_allowed_for_client};
use crate::query::parallel_scan::{
    FlatBoolSlot, is_ancestor_excluded_cached, prefilter_exclude_raw_name,
};
use crate::query::thread_pool::QueryThreadPool;
use crate::win_utils::{monotonic_tick_ms, normalize_sid_key};

pub const DEFAULT_PAGE_SIZE: usize = 128;
pub const MIN_PAGE_SIZE: usize = 16;
pub const MAX_PAGE_SIZE: usize = 256;
pub const DIRECT_CHUNK_SLOTS: usize = 4_096;

/// 排序字段枚举（100% 对齐 `ViewportSession.h`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewportSortField {
    #[default]
    Relevance,
    Name,
    Path,
    Size,
    Modified,
    Created,
    Accessed,
    Ext,
    Type,
    Attributes,
    RunCount,
}

impl ViewportSortField {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "name" => Self::Name,
            "path" => Self::Path,
            "size" => Self::Size,
            "modified" | "dateModified" | "date_modified" => Self::Modified,
            "created" | "dateCreated" | "date_created" => Self::Created,
            "accessed" | "dateAccessed" | "date_accessed" => Self::Accessed,
            "ext" | "extension" => Self::Ext,
            "type" => Self::Type,
            "attributes" | "attr" => Self::Attributes,
            "runCount" | "run_count" | "openCount" => Self::RunCount,
            _ => Self::Relevance,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Name => "name",
            Self::Path => "path",
            Self::Size => "size",
            Self::Modified => "modified",
            Self::Created => "created",
            Self::Accessed => "accessed",
            Self::Ext => "ext",
            Self::Type => "type",
            Self::Attributes => "attributes",
            Self::RunCount => "runCount",
        }
    }
}

/// 视口底层存储模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportSessionMode {
    DirectChunked,
    CompactSorted4B,
    CompactSorted8B,
}

impl ViewportSessionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectChunked => "direct_chunked",
            Self::CompactSorted4B => "sorted_4b",
            Self::CompactSorted8B => "sorted_8b",
        }
    }
}

/// 8 字节全局槽位引用（超 42.9 亿槽位兜底编码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct CompactSlotRef64 {
    pub slot_idx: u32,
    pub volume_idx: u16,
    pub flags: u16,
}

const _: () = assert!(std::mem::size_of::<CompactSlotRef64>() == 8);

/// 视口排除过滤选项。
#[derive(Debug, Clone, Default)]
pub struct SearchExcludeOptions {
    pub patterns: Vec<String>,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    pub exclude_folders: bool,
    pub exclude_files: bool,
    pub exclude_shortcuts: bool,
}

impl SearchExcludeOptions {
    pub fn record_allowed(&self, matcher: &PathExclusionMatcher, name: &str, full_path: &str, is_dir: bool, attrs: u32) -> bool {
        const ATTR_HIDDEN: u32 = 0x2;
        const ATTR_SYSTEM: u32 = 0x4;
        if self.exclude_hidden && (attrs & ATTR_HIDDEN) != 0 {
            return false;
        }
        if self.exclude_system && (attrs & ATTR_SYSTEM) != 0 {
            return false;
        }
        if self.exclude_folders && is_dir {
            return false;
        }
        if self.exclude_files && !is_dir {
            return false;
        }
        if self.exclude_shortcuts && !is_dir {
            let lower = name.to_lowercase();
            if lower.ends_with(".lnk") || lower.ends_with(".url") || lower.ends_with(".appref-ms") {
                return false;
            }
        }
        if !matcher.is_empty() {
            if matcher.matches_single_segment_name(name, is_dir) {
                return false;
            }
            if !matcher.has_only_single_segment_patterns() {
                let norm = PathExclusionMatcher::normalize_path_for_match(full_path);
                if matcher.matches_normalized_full_path(&norm, false, is_dir) {
                    return false;
                }
            }
        }
        true
    }
}

/// 单卷 `DirectChunked` 分块前缀和表（每 4,096 槽位仅 4B）。
#[derive(Debug, Clone, Default)]
pub struct DirectVolumeChunkTable {
    pub chunk_prefix_sums: Vec<u32>,
    pub total_live: u64,
}

impl DirectVolumeChunkTable {
    /// 兼容旧调用的同步构建入口（多核并行零堆分配分块构建）。
    pub fn build_for_volume(volume: &VolumeIndex, exclude_opts: &SearchExcludeOptions) -> Self {
        Self::build_for_volume_cancellable(volume, exclude_opts, &|| false).unwrap_or_default()
    }

    /// 可随时中断的多核并行零堆分配分块构建（每 4,096 槽位计算存活计数，高频检查取消令牌，支持祖先排除缓存）。
    pub fn build_for_volume_cancellable<F>(
        volume: &VolumeIndex,
        exclude_opts: &SearchExcludeOptions,
        is_cancelled: &F,
    ) -> Option<Self>
    where
        F: Fn() -> bool + Sync,
    {
        let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
        let need_full_exclude = !matcher.is_empty() && !matcher.has_only_single_segment_patterns();
        volume.with_store_read(|store| {
            let total_slots = store.slot_count();
            let chunk_count = total_slots.div_ceil(DIRECT_CHUNK_SLOTS);
            if chunk_count == 0 {
                return Some(Self::default());
            }

            let mut chunk_counts = vec![0u32; chunk_count];
            let pool = QueryThreadPool::global();
            let num_threads = if chunk_count < 4 {
                1usize
            } else {
                pool.worker_count().min(chunk_count).max(1)
            };
            let chunks_per_thread = chunk_count.div_ceil(num_threads);
            let counts_ptr = chunk_counts.as_mut_ptr() as usize;

            pool.parallel_for(num_threads, |t| {
                let c_lo = t * chunks_per_thread;
                let c_hi = (c_lo + chunks_per_thread).min(chunk_count);
                if c_lo >= c_hi {
                    return;
                }
                let mut scratch = ScanScratch::with_default_cap();
                let mut ex_cache: Vec<FlatBoolSlot> = Vec::new();
                let mut last_ex_parent = u64::MAX;
                let mut last_ex_res = false;
                // SAFETY: 每个工作线程独占 `c_lo..c_hi` 互不重叠的 `u32` 写入槽位。
                let out = unsafe {
                    std::slice::from_raw_parts_mut(
                        (counts_ptr as *mut u32).add(c_lo),
                        c_hi - c_lo,
                    )
                };

                for (local_i, chunk_idx) in (c_lo..c_hi).enumerate() {
                    if is_cancelled() {
                        return;
                    }
                    let lo = chunk_idx * DIRECT_CHUNK_SLOTS;
                    let hi = (lo + DIRECT_CHUNK_SLOTS).min(total_slots);
                    let mut live: u32 = 0;
                    for slot in lo..hi {
                        if (slot & 0xFF) == 0 && is_cancelled() {
                            return;
                        }
                        let Some((rec, is_base)) = store.at(slot) else {
                            continue;
                        };
                        let raw_name = store.record_raw_name(rec, is_base);
                        let is_dir = rec.is_directory();
                        let attrs = rec.unpack_attributes();
                        if !prefilter_exclude_raw_name(
                            exclude_opts,
                            &matcher,
                            raw_name,
                            is_dir,
                            attrs,
                            &mut scratch,
                        ) {
                            continue;
                        }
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
                        if need_full_exclude {
                            store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                            let norm = PathExclusionMatcher::normalize_path_for_match(&scratch.path_buf);
                            if matcher.matches_normalized_full_path(&norm, false, is_dir) {
                                continue;
                            }
                        }
                        live = live.saturating_add(1);
                    }
                    out[local_i] = live;
                }
            });

            if is_cancelled() {
                return None;
            }

            let mut prefix_sums = Vec::with_capacity(chunk_count);
            let mut acc: u32 = 0;
            for c in chunk_counts {
                acc = acc.saturating_add(c);
                prefix_sums.push(acc);
            }
            Some(Self {
                chunk_prefix_sums: prefix_sums,
                total_live: acc as u64,
            })
        })
    }

    pub fn resolve_range(
        &self,
        volume: &VolumeIndex,
        local_offset: usize,
        take: usize,
        exclude_opts: &SearchExcludeOptions,
    ) -> Vec<u32> {
        if take == 0 || local_offset as u64 >= self.total_live {
            return Vec::new();
        }
        let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
        let need_full_exclude = !matcher.is_empty() && !matcher.has_only_single_segment_patterns();
        let target_lo = local_offset as u32;
        let chunk_idx = self
            .chunk_prefix_sums
            .partition_point(|&ps| ps <= target_lo);
        let mut seen = if chunk_idx == 0 {
            0usize
        } else {
            self.chunk_prefix_sums[chunk_idx - 1] as usize
        };
        let mut out = Vec::with_capacity(take);

        volume.with_store_read(|store| {
            let total_slots = store.slot_count();
            let start_slot = chunk_idx * DIRECT_CHUNK_SLOTS;
            let mut scratch = ScanScratch::with_default_cap();
            let mut ex_cache: Vec<FlatBoolSlot> = Vec::new();
            let mut last_ex_parent = u64::MAX;
            let mut last_ex_res = false;
            for slot in start_slot..total_slots {
                if out.len() >= take {
                    break;
                }
                let Some((rec, is_base)) = store.at(slot) else {
                    continue;
                };
                let raw_name = store.record_raw_name(rec, is_base);
                let is_dir = rec.is_directory();
                let attrs = rec.unpack_attributes();
                if !prefilter_exclude_raw_name(
                    exclude_opts,
                    &matcher,
                    raw_name,
                    is_dir,
                    attrs,
                    &mut scratch,
                ) {
                    continue;
                }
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
                if need_full_exclude {
                    store.build_full_path_into(rec.frn, &mut scratch.path_buf);
                    let norm = PathExclusionMatcher::normalize_path_for_match(&scratch.path_buf);
                    if matcher.matches_normalized_full_path(&norm, false, is_dir) {
                        continue;
                    }
                }
                if seen >= local_offset {
                    out.push(slot as u32);
                }
                seen += 1;
            }
        });
        out
    }
}

/// 不可变视口会话体（借 `Arc` 跨线程零 UAF 共享，仅 `last_accessed_tick_ms` 为原子刷新）。
pub struct ViewportSession {
    pub session_id: u64,
    pub index_generation: u64,
    pub mode: ViewportSessionMode,
    pub client_sid_norm: String,
    pub client_is_admin: bool,
    pub is_external_client: bool,
    pub sort_field: ViewportSortField,
    pub ascending: bool,
    pub total_matched: usize,
    pub volumes: Vec<Arc<VolumeIndex>>,

    // DirectChunked 模式字段
    pub direct_exclude_opts: SearchExcludeOptions,
    pub direct_tables: Vec<DirectVolumeChunkTable>,
    pub direct_volume_prefix_sums: Vec<u64>,

    // CompactSorted4B 模式字段
    pub volume_slot_bases: Vec<u64>,
    pub entries32: Vec<u32>,

    // CompactSorted8B 兜底字段
    pub entries64: Vec<CompactSlotRef64>,

    last_accessed_tick_ms: AtomicU64,
}

impl ViewportSession {
    pub fn touch_access_tick(&self) {
        self.last_accessed_tick_ms
            .store(monotonic_tick_ms(), Ordering::Release);
    }

    pub fn idle_elapsed_ms(&self, now_tick: u64) -> u64 {
        let last = self.last_accessed_tick_ms.load(Ordering::Acquire);
        if last > 0 && now_tick >= last {
            now_tick - last
        } else {
            0
        }
    }

    fn resolve_slot_batch(&self, start_offset: usize, count: usize) -> (usize, Vec<CompactSlotRef64>) {
        if start_offset >= self.total_matched || count == 0 {
            return (0, Vec::new());
        }
        let want = count.min(self.total_matched - start_offset);
        let mut out = Vec::with_capacity(want);

        match self.mode {
            ViewportSessionMode::DirectChunked => {
                let mut cur_global = start_offset as u64;
                let mut remaining = want;
                let mut consumed = 0usize;
                let mut vi = self
                    .direct_volume_prefix_sums
                    .partition_point(|&ps| ps <= cur_global);
                while remaining > 0 && vi < self.volumes.len() && vi < self.direct_tables.len() {
                    let vol_prev = if vi == 0 {
                        0
                    } else {
                        self.direct_volume_prefix_sums[vi - 1]
                    };
                    let vol_live = self.direct_tables[vi].total_live;
                    if vol_live > 0 && cur_global >= vol_prev && cur_global < vol_prev + vol_live {
                        let local_off = (cur_global - vol_prev) as usize;
                        let take = remaining.min((vol_live as usize) - local_off);
                        let local_slots = self.direct_tables[vi].resolve_range(
                            &self.volumes[vi],
                            local_off,
                            take,
                            &self.direct_exclude_opts,
                        );
                        for s in local_slots {
                            out.push(CompactSlotRef64 {
                                slot_idx: s,
                                volume_idx: vi as u16,
                                flags: 0,
                            });
                        }
                        cur_global += take as u64;
                        consumed += take;
                        remaining -= take;
                    }
                    vi += 1;
                }
                (consumed, out)
            }
            ViewportSessionMode::CompactSorted4B => {
                if start_offset >= self.entries32.len() {
                    return (0, Vec::new());
                }
                let end = (start_offset + want).min(self.entries32.len());
                let vol_count = self.volumes.len();
                for &g32 in &self.entries32[start_offset..end] {
                    let g = g32 as u64;
                    let mut vi = 0usize;
                    while vi + 1 < vol_count && g >= self.volume_slot_bases[vi + 1] {
                        vi += 1;
                    }
                    let local_slot = (g - self.volume_slot_bases[vi]) as u32;
                    out.push(CompactSlotRef64 {
                        slot_idx: local_slot,
                        volume_idx: vi as u16,
                        flags: 0,
                    });
                }
                (end - start_offset, out)
            }
            ViewportSessionMode::CompactSorted8B => {
                if start_offset >= self.entries64.len() {
                    return (0, Vec::new());
                }
                let end = (start_offset + want).min(self.entries64.len());
                out.extend_from_slice(&self.entries64[start_offset..end]);
                (end - start_offset, out)
            }
        }
    }
}

/// 分页查询输出切片。
#[derive(Debug, Clone, Default)]
pub struct ViewportPageSlice {
    pub found: bool,
    pub stale: bool,
    pub session_id: u64,
    pub offset: usize,
    pub total_matched: usize,
    pub items: Vec<SearchResultItem>,
}

/// 按 `client_sid` 独立分桶的虚拟视口会话仓储（多用户并发零串台、零 UAF）。
#[derive(Default)]
pub struct ViewportSessionStore {
    sessions_by_sid: RwLock<HashMap<String, Arc<ViewportSession>>>,
    next_session_id: AtomicU64,
}

impl ViewportSessionStore {
    pub fn new() -> Self {
        Self {
            sessions_by_sid: RwLock::new(HashMap::new()),
            next_session_id: AtomicU64::new(1),
        }
    }

    fn bucket_key(client_sid: &str) -> String {
        let norm = normalize_sid_key(client_sid);
        if norm.is_empty() {
            "__DEFAULT__".to_string()
        } else {
            norm
        }
    }

    /// 登记 `DirectChunked` 零拷贝会话（仅替换该 `client_sid` 桶）。
    #[allow(clippy::too_many_arguments)]
    pub fn store_direct_chunked_session(
        &self,
        client_sid: &str,
        client_is_admin: bool,
        is_external_client: bool,
        index_generation: u64,
        volumes: Vec<Arc<VolumeIndex>>,
        exclude_opts: SearchExcludeOptions,
        tables: Vec<DirectVolumeChunkTable>,
        max_results: usize,
    ) -> u64 {
        let sid_key = Self::bucket_key(client_sid);
        let session_id = self.next_session_id.fetch_add(1, Ordering::Relaxed);
        let mut prefix_sums = Vec::with_capacity(tables.len());
        let mut total = 0u64;
        for t in &tables {
            total += t.total_live;
            prefix_sums.push(total);
        }
        let mut effective_total = total as usize;
        if max_results > 0 && effective_total > max_results {
            effective_total = max_results;
        }
        let sess = Arc::new(ViewportSession {
            session_id,
            index_generation,
            mode: ViewportSessionMode::DirectChunked,
            client_sid_norm: sid_key.clone(),
            client_is_admin,
            is_external_client,
            sort_field: ViewportSortField::Relevance,
            ascending: true,
            total_matched: effective_total,
            volumes,
            direct_exclude_opts: exclude_opts,
            direct_tables: tables,
            direct_volume_prefix_sums: prefix_sums,
            volume_slot_bases: Vec::new(),
            entries32: Vec::new(),
            entries64: Vec::new(),
            last_accessed_tick_ms: AtomicU64::new(monotonic_tick_ms()),
        });
        self.install_for_sid(sid_key, sess)
    }

    /// 登记全局排序后的紧凑会话（优先 4B 编码，超 `u32::MAX` 自动升级 8B）。
    #[allow(clippy::too_many_arguments)]
    pub fn store_sorted_session(
        &self,
        client_sid: &str,
        client_is_admin: bool,
        is_external_client: bool,
        index_generation: u64,
        sort_field: ViewportSortField,
        ascending: bool,
        volumes: Vec<Arc<VolumeIndex>>,
        mut refs: Vec<CompactSlotRef64>,
        max_results: usize,
    ) -> (u64, ViewportSessionMode) {
        if max_results > 0 && refs.len() > max_results {
            refs.truncate(max_results);
        }
        let sid_key = Self::bucket_key(client_sid);
        let session_id = self.next_session_id.fetch_add(1, Ordering::Relaxed);

        let mut bases = Vec::with_capacity(volumes.len() + 1);
        let mut base_acc: u64 = 0;
        bases.push(0);
        for v in &volumes {
            base_acc += v.slot_count() as u64;
            bases.push(base_acc);
        }

        let (mode, entries32, entries64) = if base_acc <= u32::MAX as u64 {
            let mut e32 = Vec::with_capacity(refs.len());
            for r in &refs {
                let vi = r.volume_idx as usize;
                let global = bases.get(vi).copied().unwrap_or(0) + (r.slot_idx as u64);
                e32.push(global as u32);
            }
            (ViewportSessionMode::CompactSorted4B, e32, Vec::new())
        } else {
            (ViewportSessionMode::CompactSorted8B, Vec::new(), refs)
        };

        let total_matched = if mode == ViewportSessionMode::CompactSorted4B {
            entries32.len()
        } else {
            entries64.len()
        };

        let sess = Arc::new(ViewportSession {
            session_id,
            index_generation,
            mode,
            client_sid_norm: sid_key.clone(),
            client_is_admin,
            is_external_client,
            sort_field,
            ascending,
            total_matched,
            volumes,
            direct_exclude_opts: SearchExcludeOptions::default(),
            direct_tables: Vec::new(),
            direct_volume_prefix_sums: Vec::new(),
            volume_slot_bases: bases,
            entries32,
            entries64,
            last_accessed_tick_ms: AtomicU64::new(monotonic_tick_ms()),
        });
        let id = self.install_for_sid(sid_key, sess);
        (id, mode)
    }

    /// 毫秒级安全分页物化（按 `client_sid` 隔离校验，克隆 `Arc` 零 UAF）。
    pub fn fetch_page(
        &self,
        session_id: u64,
        offset: usize,
        limit: usize,
        client_sid: &str,
        auth: Option<&PipeClientAuthSession>,
    ) -> ViewportPageSlice {
        let mut slice = ViewportPageSlice {
            found: false,
            stale: true,
            session_id,
            offset,
            total_matched: 0,
            items: Vec::new(),
        };
        let clamped_limit = limit.clamp(1, MAX_PAGE_SIZE);
        let sid_key = Self::bucket_key(client_sid);

        let sess = {
            let guard = self
                .sessions_by_sid
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let Some(s) = guard.get(&sid_key) else {
                return slice;
            };
            if s.session_id != session_id {
                return slice;
            }
            Arc::clone(s)
        };

        slice.found = true;
        slice.stale = false;
        slice.total_matched = sess.total_matched;
        sess.touch_access_tick();

        if offset >= sess.total_matched {
            return slice;
        }

        let want_count = clamped_limit.min(sess.total_matched - offset);
        slice.items.reserve(want_count);

        let mut cursor = offset;
        let mut scanned_total = 0usize;
        let mut reached_eof = false;
        const MAX_BACKFILL_BATCHES: usize = 16;
        const MAX_BACKFILL_SCANNED: usize = 4_096;

        for batch_idx in 0..MAX_BACKFILL_BATCHES {
            if slice.items.len() >= want_count || scanned_total >= MAX_BACKFILL_SCANNED {
                break;
            }
            if cursor >= sess.total_matched {
                reached_eof = true;
                break;
            }
            let still_need = want_count - slice.items.len();
            let batch_req = if batch_idx == 0 {
                still_need
            } else {
                still_need.clamp(32, MAX_PAGE_SIZE)
            };

            let (consumed, page_refs) = sess.resolve_slot_batch(cursor, batch_req);
            if consumed == 0 {
                reached_eof = true;
                break;
            }
            cursor += consumed;
            scanned_total += consumed;
            if cursor >= sess.total_matched {
                reached_eof = true;
            }

            for r in page_refs {
                if slice.items.len() >= want_count {
                    break;
                }
                let Some(vol) = sess.volumes.get(r.volume_idx as usize) else {
                    continue;
                };
                let item_opt = vol.with_store_read(|store| store.materialize_slot(r.slot_idx as usize));
                let Some(item) = item_opt else {
                    continue;
                };
                if let Some(auth_sess) = auth
                    && !auth_sess.is_admin
                    && !is_path_allowed_for_client(&item.full_path, auth_sess)
                {
                    continue;
                }
                slice.items.push(item);
            }
        }

        if reached_eof && slice.items.len() < want_count {
            slice.total_matched = offset + slice.items.len();
        }
        slice
    }

    /// 仅关闭该 `client_sid` 用户的视口会话（绝不干扰其他用户）。
    pub fn close_session(&self, session_id: u64, client_sid: &str) -> bool {
        let sid_key = Self::bucket_key(client_sid);
        let mut guard = self
            .sessions_by_sid
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let Some(existing) = guard.get(&sid_key) else {
            return true;
        };
        if session_id != 0 && existing.session_id != session_id {
            return false;
        }
        guard.remove(&sid_key);
        true
    }

    /// 清理所有闲置超过 `min_idle_ms` 的用户视口（保留仍在活跃翻页的用户）。
    pub fn clear_if_idle(&self, min_idle_ms: u64) -> usize {
        let now = monotonic_tick_ms();
        let mut guard = self
            .sessions_by_sid
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let before = guard.len();
        guard.retain(|_, sess| sess.idle_elapsed_ms(now) < min_idle_ms);
        before - guard.len()
    }

    pub fn clear_all(&self) {
        self.sessions_by_sid
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions_by_sid
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    fn install_for_sid(&self, sid_key: String, sess: Arc<ViewportSession>) -> u64 {
        let id = sess.session_id;
        let mut guard = self
            .sessions_by_sid
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.insert(sid_key, sess);
        id
    }
}
