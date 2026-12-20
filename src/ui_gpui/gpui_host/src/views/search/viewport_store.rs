// ─────────────────────────────────────────────────────────────────────────────
// search/viewport_store.rs — 全规模自适应前端虚拟分页缓存 (VirtualViewportStore)
//
// 0 硬编码行数上限、恒定 O(1) 内存、置顶与服务端分页路径归一化去重、尾页自动防骨架。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

use super::SearchHit;

/// 服务端虚拟视口每页行数（单页 <= 128 行，< 1~3 ms 管道传输）
pub const VIEWPORT_PAGE_SIZE: usize = 128;
/// 前端 LRU 页缓存上限（24 页 × 128 行 = 3,072 行，恒定 < 2 MB RAM，适配任意文件规模无上限）
pub const VIEWPORT_MAX_CACHED_PAGES: usize = 24;
/// 单页在途请求超时保护（超时自动回收允许重拉，杜绝单次丢包导致永久空白骨架）
pub const VIEWPORT_PAGE_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(4);
/// 会话失效自动重开冷却时间（防止死循环风暴，同时在取消/失败后可自愈重试）
pub const VIEWPORT_STALE_REOPEN_COOLDOWN: Duration = Duration::from_millis(1200);

#[derive(Debug, Clone, Default)]
pub struct VirtualViewportStore {
    // Server pages keep their original offsets until the index catches up.
    recycled_paths: HashMap<String, Instant>,
    pinned_dedup_paths: HashSet<String>,
    hidden_rows: Vec<usize>,
    pub active: bool,
    pub session_id: u64,
    pub session_mode: String,
    pub service_total: usize,
    pub pinned_prefix: Vec<SearchHit>,
    pub pages: HashMap<usize, Vec<SearchHit>>,
    page_lru: VecDeque<usize>,
    pub pages_in_flight: HashMap<usize, Instant>,
    pub stale_reopen_at: Option<Instant>,
}

fn normalize_viewport_dedup_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

/// 插入分页结果后的健康状态反馈
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportPageInsertOutcome {
    /// 正常写入分页缓存
    Cached,
    /// 非尾页却收到空切片（通常说明服务端会话异常或索引被清空），需触发会话自愈重开
    UnexpectedEmptyNonTail,
}

impl VirtualViewportStore {
    fn rebuild_pinned_dedup_paths(&mut self) {
        self.pinned_dedup_paths.clear();
        for hit in &self.pinned_prefix {
            let norm = normalize_viewport_dedup_path(&hit.path);
            if !norm.is_empty() {
                self.pinned_dedup_paths.insert(norm);
            }
        }
    }

    pub fn hide_recycled(&mut self, paths: &HashSet<String>) {
        let now = Instant::now();
        self.recycled_paths
            .retain(|_, t| t.elapsed() < Duration::from_secs(30));
        self.recycled_paths
            .extend(paths.iter().map(|path| (path.clone(), now)));
        self.pinned_prefix.retain(|hit| !paths.contains(&hit.path));
        self.rebuild_pinned_dedup_paths();
        for (&page, hits) in &self.pages {
            for (offset, hit) in hits.iter().enumerate() {
                if paths.contains(&hit.path) {
                    self.hidden_rows.push(page * VIEWPORT_PAGE_SIZE + offset);
                }
            }
        }
        self.hidden_rows.sort_unstable();
        self.hidden_rows.dedup();
    }

    fn filter_stale_page(&mut self, page: usize, hits: &[SearchHit]) {
        if self.recycled_paths.is_empty() && self.pinned_dedup_paths.is_empty() {
            return;
        }
        let start = page * VIEWPORT_PAGE_SIZE;
        self.hidden_rows
            .retain(|&n| n < start || n >= start + VIEWPORT_PAGE_SIZE);
        for (offset, hit) in hits.iter().enumerate() {
            let duplicated_in_pinned = !self.pinned_dedup_paths.is_empty()
                && self
                    .pinned_dedup_paths
                    .contains(&normalize_viewport_dedup_path(&hit.path));
            let stale_recycled = self.recycled_paths.contains_key(&hit.path)
                && matches!(std::path::Path::new(&hit.path).try_exists(), Ok(false));
            if duplicated_in_pinned || stale_recycled {
                self.hidden_rows.push(start + offset);
            }
        }
        self.hidden_rows.sort_unstable();
        self.hidden_rows.dedup();
    }

    fn service_offset(&self, visible: usize) -> usize {
        let mut physical = visible;
        for &hidden in &self.hidden_rows {
            if hidden > physical {
                break;
            }
            physical = physical.saturating_add(1);
        }
        physical
    }

    pub fn reset(&mut self) {
        self.hidden_rows.clear();
        self.pinned_dedup_paths.clear();
        self.active = false;
        self.session_id = 0;
        self.session_mode.clear();
        self.service_total = 0;
        self.pinned_prefix.clear();
        self.pinned_prefix.shrink_to_fit();
        self.pages.clear();
        self.pages.shrink_to_fit();
        self.page_lru.clear();
        self.page_lru.shrink_to_fit();
        self.pages_in_flight.clear();
        self.stale_reopen_at = None;
    }

    pub fn install_open(
        &mut self,
        session_id: u64,
        session_mode: String,
        total_matched: usize,
        pinned: Vec<SearchHit>,
        first_page: Vec<SearchHit>,
    ) {
        self.active = true;
        self.session_id = session_id;
        self.session_mode = session_mode;
        self.service_total = if session_id == 0 {
            first_page.len()
        } else {
            total_matched.max(first_page.len())
        };
        self.pinned_prefix = pinned;
        self.hidden_rows.clear();
        self.recycled_paths
            .retain(|_, t| t.elapsed() < Duration::from_secs(30));
        self.pinned_prefix.retain(|hit| {
            !self.recycled_paths.contains_key(&hit.path)
                || !matches!(std::path::Path::new(&hit.path).try_exists(), Ok(false))
        });
        self.rebuild_pinned_dedup_paths();
        self.pages.clear();
        self.page_lru.clear();
        self.pages_in_flight.clear();
        self.stale_reopen_at = None;
        if !first_page.is_empty() {
            if first_page.len() <= VIEWPORT_PAGE_SIZE {
                let _ = self.insert_page(0, first_page);
            } else {
                let mut iter = first_page.into_iter();
                let mut page_idx = 0usize;
                loop {
                    let chunk: Vec<SearchHit> = iter.by_ref().take(VIEWPORT_PAGE_SIZE).collect();
                    if chunk.is_empty() {
                        break;
                    }
                    self.filter_stale_page(page_idx, &chunk);
                    self.pages.insert(page_idx, chunk);
                    self.page_lru.push_back(page_idx);
                    page_idx += 1;
                }
            }
        }
    }

    #[inline]
    pub fn total_len(&self) -> usize {
        self.pinned_prefix
            .len()
            .saturating_add(self.service_total.saturating_sub(self.hidden_rows.len()))
    }

    pub fn get(&self, row_idx: usize) -> Option<&SearchHit> {
        let p_len = self.pinned_prefix.len();
        if row_idx < p_len {
            return self.pinned_prefix.get(row_idx);
        }
        let svc_idx = self.service_offset(row_idx - p_len);
        if svc_idx >= self.service_total {
            return None;
        }
        let page_idx = svc_idx / VIEWPORT_PAGE_SIZE;
        let in_page = svc_idx % VIEWPORT_PAGE_SIZE;
        self.pages.get(&page_idx)?.get(in_page)
    }

    pub fn prune_expired_in_flight(&mut self, now: Instant) {
        self.pages_in_flight.retain(|_, started| {
            now.saturating_duration_since(*started) < VIEWPORT_PAGE_INFLIGHT_TIMEOUT
        });
    }

    pub fn try_claim_stale_reopen(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.stale_reopen_at {
            if now.saturating_duration_since(prev) < VIEWPORT_STALE_REOPEN_COOLDOWN {
                return false;
            }
        }
        self.stale_reopen_at = Some(now);
        true
    }

    pub fn insert_page(
        &mut self,
        page_idx: usize,
        items: Vec<SearchHit>,
    ) -> ViewportPageInsertOutcome {
        self.pages_in_flight.remove(&page_idx);
        let page_start = page_idx.saturating_mul(VIEWPORT_PAGE_SIZE);
        let is_tail_page = page_start.saturating_add(VIEWPORT_PAGE_SIZE) >= self.service_total;
        let expected_len = self
            .service_total
            .saturating_sub(page_start)
            .min(VIEWPORT_PAGE_SIZE);

        if items.is_empty() && !is_tail_page && page_start < self.service_total {
            self.pages.remove(&page_idx);
            self.page_lru.retain(|&p| p != page_idx);
            return ViewportPageInsertOutcome::UnexpectedEmptyNonTail;
        }

        if is_tail_page && items.len() < expected_len {
            let tightened = page_start.saturating_add(items.len());
            self.tighten_service_total(tightened);
        }
        if page_start < self.service_total && !items.is_empty() {
            self.filter_stale_page(page_idx, &items);
            self.pages.insert(page_idx, items);
            if let Some(pos) = self.page_lru.iter().position(|&p| p == page_idx) {
                self.page_lru.remove(pos);
            }
            self.page_lru.push_back(page_idx);
            if self.session_id != 0 {
                while self.page_lru.len() > VIEWPORT_MAX_CACHED_PAGES {
                    if let Some(evict) = self.page_lru.pop_front() {
                        if evict != page_idx {
                            self.pages.remove(&evict);
                        }
                    }
                }
            }
        }
        ViewportPageInsertOutcome::Cached
    }

    pub fn tighten_service_total(&mut self, next_total: usize) {
        self.service_total = next_total;
        self.hidden_rows.retain(|&n| n < next_total);
        if next_total == 0 {
            self.pages.clear();
            self.page_lru.clear();
            self.pages_in_flight.clear();
            return;
        }
        let max_valid_page = (next_total - 1) / VIEWPORT_PAGE_SIZE;
        self.pages.retain(|&p, _| p <= max_valid_page);
        self.page_lru.retain(|&p| p <= max_valid_page);
        self.pages_in_flight.retain(|&p, _| p <= max_valid_page);
    }

    pub fn missing_pages_for_range(&self, row_range: Range<usize>) -> Vec<usize> {
        if !self.active || self.session_id == 0 || self.service_total == 0 {
            return Vec::new();
        }
        let p_len = self.pinned_prefix.len();
        if row_range.end <= p_len {
            return Vec::new();
        }
        let svc_start = self.service_offset(row_range.start.saturating_sub(p_len));
        let svc_end = self
            .service_offset(row_range.end.saturating_sub(p_len))
            .min(self.service_total);
        if svc_start >= svc_end {
            return Vec::new();
        }
        let max_page = (self.service_total - 1) / VIEWPORT_PAGE_SIZE;
        let vis_first_p = (svc_start / VIEWPORT_PAGE_SIZE).min(max_page);
        let vis_last_p = ((svc_end - 1) / VIEWPORT_PAGE_SIZE).min(max_page);

        let mut candidates = Vec::with_capacity((vis_last_p - vis_first_p) + 3);
        for p in vis_first_p..=vis_last_p {
            candidates.push(p);
        }
        if vis_last_p < max_page {
            candidates.push(vis_last_p + 1);
        }
        if vis_first_p > 0 {
            candidates.push(vis_first_p - 1);
        }

        let mut missing = Vec::with_capacity(candidates.len());
        for p in candidates {
            if !self.pages.contains_key(&p) && !self.pages_in_flight.contains_key(&p) {
                missing.push(p);
            }
        }
        missing
    }

    pub fn update_path_in_cache(&mut self, target_path: &str, mut f: impl FnMut(&mut SearchHit)) {
        for h in &mut self.pinned_prefix {
            if h.path == target_path {
                f(h);
            }
        }
        for page in self.pages.values_mut() {
            for h in page.iter_mut() {
                if h.path == target_path {
                    f(h);
                }
            }
        }
    }

    pub fn collect_sample_hits(&self, max_items: usize) -> Vec<SearchHit> {
        let mut out = Vec::with_capacity(max_items.min(256));
        for h in &self.pinned_prefix {
            if out.len() >= max_items {
                return out;
            }
            out.push(h.clone());
        }
        let mut page_keys: Vec<usize> = self.pages.keys().copied().collect();
        page_keys.sort_unstable();
        for pk in page_keys {
            if let Some(items) = self.pages.get(&pk) {
                for (offset, h) in items.iter().enumerate() {
                    if self
                        .hidden_rows
                        .binary_search(&(pk * VIEWPORT_PAGE_SIZE + offset))
                        .is_ok()
                    {
                        continue;
                    }
                    if out.len() >= max_items {
                        return out;
                    }
                    out.push(h.clone());
                }
            }
        }
        out
    }
}
