// ─────────────────────────────────────────────────────────────────────────────
// viewport_cache.rs — 剪贴板百万级有界 LRU 视口分页缓存 (ClipboardViewportCache)
//
// 设计原则（对齐全局搜索 `VirtualViewportStore` 架构）:
//   1. 支持 100 万+ 匹配条数，前端仅保留最近访问的 24 页（每页 160 条 = 最多 3,840 条），
//      内存恒定 < 4 MB，杜绝整表克隆与 32 MiB 管道爆帧；
//   2. 任意逻辑行号 O(1) 索引读取 (`get(row)`)，未命中行返回 `None` 供渲染轻骨架并自动按页拉取；
//   3. 在途分页请求带 4 秒超时自动回收，杜绝偶发丢帧导致永久空白占位；
//   4. 零 UI 框架耦合，100% 纯 Rust 单元测试守护。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::protocol::ClipboardItemDto;

/// 服务端单页拉取条数（160 条 ≈ 40~60 KB JSON，命名管道 < 2ms 送达）。
pub const CLIPBOARD_VIEWPORT_PAGE_SIZE: usize = 160;
/// 前端常驻 LRU 最大缓存页数（24 × 160 = 3,840 条，恒定 < 4 MB 内存）。
pub const CLIPBOARD_VIEWPORT_MAX_CACHED_PAGES: usize = 24;
/// 单页在途请求超时保护（超时后允许重拉自愈）。
pub const CLIPBOARD_VIEWPORT_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(4);
/// 单次「全选」在百万级列表下的安全批量操作上限（防误把百万条合并粘贴卡死目标程序）。
pub const CLIPBOARD_SAFE_SELECT_ALL_CAP: usize = 200;

#[derive(Debug, Clone)]
pub struct ClipboardViewportCache {
    pub page_size: usize,
    pub total_rows: usize,
    pages: HashMap<usize, Vec<ClipboardItemDto>>,
    page_lru: VecDeque<usize>,
    in_flight: HashMap<usize, Instant>,
    /// 第 0 页紧凑快照缓存（供首屏选择态 diff 与前 160 条零哈希热路径直读）。
    first_page_len: usize,
}

impl Default for ClipboardViewportCache {
    fn default() -> Self {
        Self::new(CLIPBOARD_VIEWPORT_PAGE_SIZE)
    }
}

impl ClipboardViewportCache {
    pub fn new(page_size: usize) -> Self {
        Self {
            page_size: page_size.max(16),
            total_rows: 0,
            pages: HashMap::new(),
            page_lru: VecDeque::new(),
            in_flight: HashMap::new(),
            first_page_len: 0,
        }
    }

    #[inline]
    pub fn total_rows(&self) -> usize {
        self.total_rows
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.total_rows == 0
    }

    #[inline]
    pub fn cached_page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn clear(&mut self) {
        self.total_rows = 0;
        self.pages.clear();
        self.page_lru.clear();
        self.in_flight.clear();
        self.first_page_len = 0;
    }

    /// 安装新的根快照（切换搜索词/分类/回收站或数据变更刷新时调用）。
    pub fn install_root_snapshot(
        &mut self,
        total_matched: usize,
        offset: usize,
        items: Vec<ClipboardItemDto>,
    ) {
        self.pages.clear();
        self.page_lru.clear();
        self.in_flight.clear();
        self.first_page_len = 0;
        self.total_rows = total_matched.max(offset.saturating_add(items.len()));
        if !items.is_empty() {
            self.insert_contiguous_slice(offset, items);
        }
    }

    /// 合并后台按需返回的一页数据，保留其他缓存页与滚动位置。
    pub fn merge_page(
        &mut self,
        total_matched: usize,
        offset: usize,
        items: Vec<ClipboardItemDto>,
    ) {
        let start_page = offset / self.page_size;
        self.in_flight.remove(&start_page);
        if total_matched > 0 || self.total_rows == 0 {
            self.total_rows = total_matched.max(offset.saturating_add(items.len()));
        }
        if !items.is_empty() {
            self.insert_contiguous_slice(offset, items);
        }
    }

    fn insert_contiguous_slice(&mut self, offset: usize, items: Vec<ClipboardItemDto>) {
        // 对齐到页边界切片写入（兼容首屏 48/160 或全量 5000 历史切片）
        if offset.is_multiple_of(self.page_size) {
            let mut iter = items.into_iter();
            let mut page_idx = offset / self.page_size;
            loop {
                let chunk: Vec<ClipboardItemDto> = iter.by_ref().take(self.page_size).collect();
                if chunk.is_empty() {
                    break;
                }
                if page_idx == 0 {
                    self.first_page_len = chunk.len();
                }
                self.in_flight.remove(&page_idx);
                self.pages.insert(page_idx, chunk);
                self.touch_lru(page_idx);
                page_idx += 1;
            }
            self.evict_excess_pages(None);
            return;
        }
        // 非对齐偏移（兜底兼容）
        let page_idx = offset / self.page_size;
        self.in_flight.remove(&page_idx);
        self.pages.insert(page_idx, items);
        self.touch_lru(page_idx);
        self.evict_excess_pages(None);
    }

    fn touch_lru(&mut self, page_idx: usize) {
        if let Some(pos) = self.page_lru.iter().position(|&p| p == page_idx) {
            self.page_lru.remove(pos);
        }
        self.page_lru.push_back(page_idx);
    }

    fn evict_excess_pages(&mut self, keep_around_page: Option<usize>) {
        while self.pages.len() > CLIPBOARD_VIEWPORT_MAX_CACHED_PAGES {
            let victim = self
                .page_lru
                .iter()
                .position(|&p| {
                    // 永远优先保留第 0 页（置顶区 + Alt+1..9 快捷槽位）和当前可视页附近
                    if p == 0 {
                        return false;
                    }
                    if let Some(center) = keep_around_page {
                        p.abs_diff(center) > 2
                    } else {
                        true
                    }
                })
                .and_then(|pos| self.page_lru.remove(pos));
            match victim {
                Some(p) => {
                    self.pages.remove(&p);
                }
                None => break,
            }
        }
    }

    /// O(1) 读取指定逻辑行条目（未命中返回 `None`）。
    #[inline]
    pub fn get(&self, row: usize) -> Option<&ClipboardItemDto> {
        if row >= self.total_rows {
            return None;
        }
        let page_idx = row / self.page_size;
        let in_page = row % self.page_size;
        self.pages.get(&page_idx)?.get(in_page)
    }

    #[inline]
    pub fn get_mut(&mut self, row: usize) -> Option<&mut ClipboardItemDto> {
        if row >= self.total_rows {
            return None;
        }
        let page_idx = row / self.page_size;
        let in_page = row % self.page_size;
        self.pages.get_mut(&page_idx)?.get_mut(in_page)
    }

    /// 获取第 0 页连续切片（用于 `plan_items_snapshot_update` 及置顶区快速操作）。
    #[inline]
    pub fn first_page_slice(&self) -> &[ClipboardItemDto] {
        self.pages.get(&0).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn find_by_id(&self, id: u64) -> Option<&ClipboardItemDto> {
        if id == 0 {
            return None;
        }
        if let Some(p0) = self.pages.get(&0)
            && let Some(hit) = p0.iter().find(|it| it.id == id)
        {
            return Some(hit);
        }
        for (&p_idx, items) in &self.pages {
            if p_idx == 0 {
                continue;
            }
            if let Some(hit) = items.iter().find(|it| it.id == id) {
                return Some(hit);
            }
        }
        None
    }

    pub fn find_by_id_mut(&mut self, id: u64) -> Option<&mut ClipboardItemDto> {
        if id == 0 {
            return None;
        }
        for items in self.pages.values_mut() {
            if let Some(hit) = items.iter_mut().find(|it| it.id == id) {
                return Some(hit);
            }
        }
        None
    }

    pub fn find_row_by_id(&self, id: u64) -> Option<usize> {
        if id == 0 {
            return None;
        }
        if let Some(p0) = self.pages.get(&0)
            && let Some(idx) = p0.iter().position(|it| it.id == id)
        {
            return Some(idx);
        }
        let mut keys: Vec<usize> = self.pages.keys().copied().filter(|&k| k != 0).collect();
        keys.sort_unstable();
        for p_idx in keys {
            if let Some(items) = self.pages.get(&p_idx)
                && let Some(in_page) = items.iter().position(|it| it.id == id)
            {
                return Some(p_idx * self.page_size + in_page);
            }
        }
        None
    }

    /// 收集当前已缓存页面中按逻辑行号有序排列的前 `max_count` 条条目 ID（供安全多选 / Shift 范围选）。
    pub fn collect_loaded_ids_in_range(&self, start_row: usize, end_row_inclusive: usize, cap: usize) -> Vec<u64> {
        if self.total_rows == 0 || cap == 0 || start_row > end_row_inclusive {
            return Vec::new();
        }
        let end = end_row_inclusive.min(self.total_rows - 1);
        let mut out = Vec::with_capacity((end - start_row + 1).min(cap));
        for row in start_row..=end {
            if let Some(item) = self.get(row) {
                out.push(item.id);
                if out.len() >= cap {
                    break;
                }
            }
        }
        out
    }

    /// 收集第 0 页及已加载前导页中的可见置顶条目 ID（置顶条目恒排在列表最前）。
    pub fn visible_pinned_ids(&self) -> Vec<u64> {
        let mut out = Vec::new();
        let mut page_idx = 0usize;
        while let Some(items) = self.pages.get(&page_idx) {
            let mut saw_unpinned = false;
            for it in items {
                if it.pinned {
                    out.push(it.id);
                } else {
                    saw_unpinned = true;
                    break;
                }
            }
            if saw_unpinned || items.len() < self.page_size {
                break;
            }
            page_idx += 1;
        }
        out
    }

    #[inline]
    pub fn visible_pinned_count(&self) -> usize {
        self.visible_pinned_ids().len()
    }

    /// 计算 `[row_start .. row_end)`（含前后各 1 页预取）中尚未缓存且未在途的分页 `(offset, limit)` 列表，
    /// 并登记为在途防重复请求。
    pub fn plan_missing_page_requests(
        &mut self,
        row_start: usize,
        row_end: usize,
        now: Instant,
    ) -> Vec<(usize, usize)> {
        if self.total_rows == 0 || row_start >= self.total_rows {
            return Vec::new();
        }
        self.in_flight.retain(|_, started| {
            now.saturating_duration_since(*started) < CLIPBOARD_VIEWPORT_INFLIGHT_TIMEOUT
        });

        let last_row = row_end
            .saturating_sub(1)
            .min(self.total_rows.saturating_sub(1))
            .max(row_start);
        let first_page = row_start / self.page_size;
        let last_page = last_row / self.page_size;
        let max_page = (self.total_rows.saturating_sub(1)) / self.page_size;

        // 向前/向后各预取 1 页，保障快速滚轮丝滑无骨架闪烁
        let prefetch_start = first_page.saturating_sub(1);
        let prefetch_end = last_page.saturating_add(1).min(max_page);

        let mut reqs = Vec::new();
        // 优先当前可视页，再预取邻页
        let mut order: Vec<usize> = (first_page..=last_page).collect();
        if prefetch_start < first_page {
            order.push(prefetch_start);
        }
        if prefetch_end > last_page {
            order.push(prefetch_end);
        }

        for p in order {
            if self.pages.contains_key(&p) {
                self.touch_lru(p);
                continue;
            }
            if self.in_flight.contains_key(&p) {
                continue;
            }
            self.in_flight.insert(p, now);
            reqs.push((p * self.page_size, self.page_size));
        }

        self.evict_excess_pages(Some(first_page));
        reqs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_dto(id: u64, pinned: bool) -> ClipboardItemDto {
        ClipboardItemDto {
            id,
            kind: "text".to_string(),
            preview: format!("item #{id}"),
            pinned,
            ..Default::default()
        }
    }

    #[test]
    fn supports_million_row_sparse_paging_with_bounded_lru_and_page0_protection() {
        let mut cache = ClipboardViewportCache::new(160);
        let p0: Vec<ClipboardItemDto> = (1..=160).map(|i| make_dto(i, i <= 3)).collect();
        cache.install_root_snapshot(1_000_000, 0, p0);

        assert_eq!(cache.total_rows(), 1_000_000);
        assert_eq!(cache.visible_pinned_count(), 3);
        assert_eq!(cache.get(0).unwrap().id, 1);
        assert!(cache.get(850_000).is_none());

        let now = Instant::now();
        let reqs = cache.plan_missing_page_requests(850_000, 850_020, now);
        // 应先请求 850000 所在页（5312），再预取前后相邻页
        assert!(!reqs.is_empty());
        assert_eq!(reqs[0], (5312 * 160, 160));
        // 同帧重复规划不会重发在途页
        assert!(cache.plan_missing_page_requests(850_000, 850_020, now).is_empty());

        // 灌入超过 24 页，验证 LRU 上界生效且第 0 页永不被淘汰
        for p in 1..=35usize {
            let offset = p * 160;
            let items: Vec<ClipboardItemDto> = (0..160)
                .map(|j| make_dto((offset + j + 1) as u64, false))
                .collect();
            cache.merge_page(1_000_000, offset, items);
        }
        assert!(cache.cached_page_count() <= CLIPBOARD_VIEWPORT_MAX_CACHED_PAGES);
        assert_eq!(cache.get(0).unwrap().id, 1, "page 0 must remain pinned in LRU");
    }
}
