// ─────────────────────────────────────────────────────────────────────────────
// search_table.rs — Tools3000 旗舰级 Everything + Spotlight 虚拟多列表格引擎
//
// 核心架构（高内聚、零硬编码、0 Emoji、世界级美学与双轴物理滚动隔离）：
//   1. 48+ 统一列模型 (`TableColId`)：
//      - 默认 7 列（Schema v3 无损迁移）：名称 / 路径 / 大小 / 打开次数 / 修改日期 / 创建日期 / 扩展名；
//      - 支持全部 11 个 Tier 1 核心列 + 37 个 Tier 2 Shell 扩展属性 + Tier 3 任意 `System.*` 动态属性；
//      - 1:1 跟手列宽拖拽 + 5px 防误触表头拖拽重排 + 3 态点击排序（默认向 -> 反向 -> 恢复相关性）；
//   2. 旧版图 2 级视觉质感（雪白通透画布 + 圆角悬浮行 + 双色高亮 + 独立多行全文代码块卡片）：
//      - 标准 36px / 紧凑 31px / 舒适 42px 三档行高，文件名 13.5px 饱满字重；
//      - 文件名柔蓝底块高亮 + 正文摘要暖琥珀荧光笔高亮 + 全量 1~5 行内嵌代码块（行号点击即复制）；
//   3. 物理双轴滚动彻底隔离（0 `.overflow_x_scroll()` 垂直滚轮劫持）：
//      - 普通鼠标滚轮 100% 锁死纵向滚动并 `stop_propagation()`，滚到顶/底也绝不横向飘移 1px；
//      - 仅 `Shift+滚轮` / 触摸板原生水平分量 / 拖拽底部横滚条才触发受控横向偏移 (`hscroll_px`)；
//   4. 统一纵滚引擎 + 贴窗最右缘 14px 专属槽 4 态自适应微晶胶囊滚动条：
//      - 支持千万级等高 `f64` 虚拟视口 + 多行全文摘要精确变高前缀和滚动；
//      - 0 压字、静默 4px -> 表体悬停 6px -> 滚槽悬停 11px -> 拖拽 12px 主题色 + `#行号/总数` 定位浮标。
// ─────────────────────────────────────────────────────────────────────────────

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::Ordering as AtomicOrdering;
use std::time::{Duration, Instant};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, px, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde::{Deserialize, Serialize};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    auto_tooltip_cell_text, flat_divider, floating_shadows, wrap_truncated_cell_tooltip, R_CHIP,
    R_CONTROL, R_OVERLAY,
};

use super::search_properties::{
    compute_local_extended_property, find_extended_property_spec, ViewportPropertyCache,
};
use super::{
    format_relative_dir_in_scope, format_thousands_u64, render_highlighted_text,
    render_snippet_highlighted_text, visual_for_category, SearchAppView, SearchHit,
};

/// 服务端虚拟视口每页行数（单页 <= 128 行，< 1~3 ms 管道传输）
pub const VIEWPORT_PAGE_SIZE: usize = 128;
/// 前端 LRU 页缓存上限（24 页 × 128 行 = 3,072 行，恒定 < 2 MB RAM，适配任意文件规模无上限）
pub const VIEWPORT_MAX_CACHED_PAGES: usize = 24;
/// 单页在途请求超时保护（超时自动回收允许重拉，杜绝单次丢包导致永久空白骨架）
pub const VIEWPORT_PAGE_INFLIGHT_TIMEOUT: Duration = Duration::from_secs(4);
/// 会话失效自动重开冷却时间（防止死循环风暴，同时在取消/失败后可自愈重试）
pub const VIEWPORT_STALE_REOPEN_COOLDOWN: Duration = Duration::from_millis(1200);

/// 表头固定高度（轻盈通透，对标 Everything / Windows 11 资源管理器）
pub const TABLE_HEADER_HEIGHT: f32 = 32.0;
/// 表头右端列设置按钮宽度
pub const COLUMN_SETTINGS_BTN_W: f32 = 28.0;
/// 贴窗最右缘独立纵向滚动条槽宽（0 压字 + 14px 费茨定律易抓热区）
pub const SCROLLBAR_GUTTER_W: f32 = 14.0;
/// 底部横向滚动条槽高（仅横向溢出时显示）
pub const HSCROLL_GUTTER_H: f32 = 12.0;
/// 表体列表上下内边距（与 `.py(px(TABLE_BODY_PAD_Y))` 单一事实源绑定，消除末行裁断）
pub const TABLE_BODY_PAD_Y: f32 = 4.0;
/// 单行外层圆角卡片边框 (`border_1()` 上下 2px) + 列表 `gap(2px)` 精确增量
pub const TABLE_ROW_CHROME_EXTRA_H: f32 = 4.0;
/// 滚动条轨道两端微呼吸留白（使滑块顶/底与轨道边缘贴齐而绝不悬空或裁切）
pub const VSCROLL_TRACK_EDGE_PAD: f32 = 2.0;

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
    fn GetSystemMetrics(index: i32) -> i32;
}

/// 实时核验物理鼠标主键是否仍处于按下态（兜底防止 Windows WM_CAPTURECHANGED 吞掉 MouseUp 后透明遮罩锁死界面）
pub(super) fn is_primary_mouse_button_physically_down() -> bool {
    #[cfg(windows)]
    unsafe {
        const SM_SWAPBUTTON: i32 = 23;
        const VK_LBUTTON: i32 = 0x01;
        const VK_RBUTTON: i32 = 0x02;
        let vkey = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        (GetAsyncKeyState(vkey) as u16 & 0x8000) != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}

const COLUMNS_CONFIG_SCHEMA_VERSION: u32 = 3;
const COLUMNS_CONFIG_FILE_NAME: &str = "search_columns.json";
const COLUMN_REORDER_DRAG_THRESHOLD_PX: f32 = 5.0;

// ─────────────────────────────────────────────────────────────────────────────
// 全规模自适应前端虚拟分页缓存（0 硬编码行数上限，恒定 O(1) 内存 + 尾页自动防骨架）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct VirtualViewportStore {
    // Server pages keep their original offsets until the index catches up.
    recycled_paths: HashMap<String, Instant>,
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

/// 插入分页结果后的健康状态反馈
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportPageInsertOutcome {
    /// 正常写入分页缓存
    Cached,
    /// 非尾页却收到空切片（通常说明服务端会话异常或索引被清空），需触发会话自愈重开
    UnexpectedEmptyNonTail,
}

impl VirtualViewportStore {
    pub fn hide_recycled(&mut self, paths: &HashSet<String>) {
        let now = Instant::now();
        self.recycled_paths.retain(|_, t| t.elapsed() < Duration::from_secs(30));
        self.recycled_paths.extend(paths.iter().map(|path| (path.clone(), now)));
        self.pinned_prefix.retain(|hit| !paths.contains(&hit.path));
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
        if self.recycled_paths.is_empty() { return; }
        let start = page * VIEWPORT_PAGE_SIZE;
        self.hidden_rows.retain(|&n| n < start || n >= start + VIEWPORT_PAGE_SIZE);
        for (offset, hit) in hits.iter().enumerate() {
            // Only recheck a recently recycled local path if the index still returns it.
            if self.recycled_paths.contains_key(&hit.path) &&
                matches!(std::path::Path::new(&hit.path).try_exists(), Ok(false)) {
                self.hidden_rows.push(start + offset);
            }
        }
        self.hidden_rows.sort_unstable();
    }

    fn service_offset(&self, visible: usize) -> usize {
        let mut physical = visible;
        for &hidden in &self.hidden_rows {
            if hidden > physical { break; }
            physical = physical.saturating_add(1);
        }
        physical
    }

    pub fn reset(&mut self) {
        self.hidden_rows.clear();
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
        // 离线分类（app:/b:/cmd:，session_id == 0）全量一次性返回在 first_page（最多 200 条），
        // 必须按 VIEWPORT_PAGE_SIZE 拆成多个物理页写入，彻底根治第 129 条之后全部空白骨架的缺陷！
        self.service_total = if session_id == 0 {
            first_page.len()
        } else {
            total_matched.max(first_page.len())
        };
        self.pinned_prefix = pinned;
        self.hidden_rows.clear();
        self.recycled_paths.retain(|_, t| t.elapsed() < Duration::from_secs(30));
        self.pinned_prefix.retain(|hit| !self.recycled_paths.contains_key(&hit.path)
            || !matches!(std::path::Path::new(&hit.path).try_exists(), Ok(false)));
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
        self.pinned_prefix.len().saturating_add(self.service_total.saturating_sub(self.hidden_rows.len()))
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

    /// 清理超时滞留的在途页，防止任何单次丢包/RPC 中断导致该页永久卡在空白骨架状态
    pub fn prune_expired_in_flight(&mut self, now: Instant) {
        self.pages_in_flight
            .retain(|_, started| now.saturating_duration_since(*started) < VIEWPORT_PAGE_INFLIGHT_TIMEOUT);
    }

    /// 检查是否允许触发一次会话失效自愈重开（带 1.2s 冷却期，永不永久锁死）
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

        // 严禁将空切片写入非尾页缓存，否则 missing_pages_for_range 会误认为该页已就绪而永久展示空白骨架！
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
            // 离线模式（session_id == 0）数据不可重拉，绝不淘汰；在线模式保留 24 页热缓存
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

    /// 服务端真实 EOF 回缩或末页不足时立即收紧 `service_total` 并剔除越界页，彻底杜绝尾部永久骨架行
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

    /// 返回缺失页列表：严格按「当前可视页优先，再预取后 1 页与前 1 页」排序，确保滚动所见即刻渲染
    pub fn missing_pages_for_range(&self, row_range: Range<usize>) -> Vec<usize> {
        if !self.active || self.session_id == 0 || self.service_total == 0 {
            return Vec::new();
        }
        let p_len = self.pinned_prefix.len();
        if row_range.end <= p_len {
            return Vec::new();
        }
        let svc_start = self.service_offset(row_range.start.saturating_sub(p_len));
        let svc_end = self.service_offset(row_range.end.saturating_sub(p_len)).min(self.service_total);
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
                    if self.hidden_rows.binary_search(&(pk * VIEWPORT_PAGE_SIZE + offset)).is_ok() {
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

// ─────────────────────────────────────────────────────────────────────────────
// 高精度 f64 纵滚（等高千万行 + 变高全文摘要双模）与显式横滚状态机
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct VScrollDrag {
    /// 鼠标按下瞬间相对滑块顶部边缘的像素抓握偏移（绝对位置映射不变量，免疫窗口缩放/分页收紧/扫描增长）
    pub grab_offset: f32,
    pub is_var_height: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct HScrollDrag {
    /// 鼠标按下瞬间相对横向滑块左边缘的像素抓握偏移
    pub grab_offset: f32,
}

/// 世界级绝对坐标滑块比例映射（0.0 = 严格触顶/左，1.0 = 严格触底/右，永远 1:1 咬死鼠标光标且绝不漂移）
pub fn compute_abs_scroll_ratio(
    cursor_pos: f32,
    track_origin: f32,
    track_len: f32,
    thumb_len: f32,
    grab_offset: f32,
) -> f64 {
    let safe_track = track_len.max(1.0);
    let safe_thumb = thumb_len.clamp(1.0, safe_track);
    let travel = (safe_track - safe_thumb).max(0.0);
    if travel <= 0.5 {
        return 0.0;
    }
    let desired_start = (cursor_pos - track_origin - grab_offset).clamp(0.0, travel);
    ((desired_start / travel) as f64).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy)]
pub struct VScrollMetrics {
    #[cfg(test)]
    pub viewport_rows: f64,
    pub max_top_row: f64,
    pub clamped_pos: f64,
    pub first_row: usize,
    pub visible_end: usize,
    pub sub_row_px: f32,
    pub thumb_h: f32,
    pub thumb_top: f32,
    pub scrollable: bool,
}

/// 纯 f64 亚像素等高虚拟视口坐标计算（支持 5,000 万+ 行零抖动精确滚动；
/// `track_h` 为右侧物理轨道与表体容器实测高度，内部自动扣除 `TABLE_BODY_PAD_Y * 2` 计算净可视行数，
/// 并确保滑块在 `0%..100%` 行程中严格贴合轨道顶/底端 0 悬空、末行 100% 完整可见）
pub fn compute_vscroll_metrics(
    total_rows: usize,
    track_h: f32,
    row_h: f32,
    scroll_row_pos: f64,
) -> VScrollMetrics {
    let safe_row_h = row_h.max(16.0);
    let safe_track_h = track_h.max(safe_row_h);
    let content_vp_h = (safe_track_h - TABLE_BODY_PAD_Y * 2.0).max(safe_row_h);
    let viewport_rows = (content_vp_h as f64) / (safe_row_h as f64);
    let max_top_row = ((total_rows as f64) - viewport_rows).max(0.0);
    let clamped_pos = if scroll_row_pos.is_finite() {
        scroll_row_pos.clamp(0.0, max_top_row)
    } else {
        0.0
    };
    let first_row = clamped_pos.floor() as usize;
    let sub_row_px = (clamped_pos.fract() as f32) * safe_row_h;
    let visible_count = (viewport_rows.ceil() as usize).saturating_add(2);
    let visible_end = first_row.saturating_add(visible_count).min(total_rows);
    let scrollable = max_top_row > 0.01;
    let usable_track = (safe_track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
    let thumb_h = if scrollable && total_rows > 0 {
        (((viewport_rows / (total_rows as f64)) * (usable_track as f64)) as f32)
            .clamp(32.0, usable_track.max(32.0))
    } else {
        usable_track
    };
    let travel = (usable_track - thumb_h).max(0.0);
    let thumb_top = VSCROLL_TRACK_EDGE_PAD
        + if scrollable && travel > 0.0 {
            ((clamped_pos / max_top_row) * (travel as f64)) as f32
        } else {
            0.0
        };
    VScrollMetrics {
        #[cfg(test)]
        viewport_rows,
        max_top_row,
        clamped_pos,
        first_row,
        visible_end,
        sub_row_px,
        thumb_h,
        thumb_top,
        scrollable,
    }
}

/// 变高全文摘要行单行额外像素高度（与 `snippets_card` 真实布局 1:1 严格一致：
/// `mt(3) + mb(6) + py(5)*2 + border_1(2) = 21px` + `lines*22` + `gap(3)*(lines-1)`）
pub fn snippet_card_extra_height(snippet_count: usize) -> f32 {
    if snippet_count == 0 {
        return 0.0;
    }
    let lines = snippet_count.min(5) as f32;
    21.0 + lines * 22.0 + (lines - 1.0).max(0.0) * 3.0
}

#[derive(Debug, Clone, Copy)]
pub struct VarVScrollMetrics {
    pub max_scroll_px: f64,
    pub clamped_px: f64,
    pub first_row: usize,
    pub visible_end: usize,
    pub sub_top_px: f32,
    pub thumb_h: f32,
    pub thumb_top: f32,
    pub scrollable: bool,
}

/// 变高前缀和虚拟视口定位（供多行全文代码块卡片使用，O(log N) 二分定位 + 0 裁切 + 贴底 0 悬空）
pub fn compute_var_vscroll_metrics(
    prefix_tops: &[f64],
    track_h: f32,
    scroll_px: f64,
) -> VarVScrollMetrics {
    let n = prefix_tops.len().saturating_sub(1);
    let safe_track_h = track_h.max(40.0);
    let content_vp = (safe_track_h - TABLE_BODY_PAD_Y * 2.0).max(32.0) as f64;
    let total_h = prefix_tops.last().copied().unwrap_or(0.0);
    let max_scroll_px = (total_h - content_vp).max(0.0);
    let clamped_px = if scroll_px.is_finite() {
        scroll_px.clamp(0.0, max_scroll_px)
    } else {
        0.0
    };
    let first_row = if n == 0 {
        0
    } else {
        let pos = prefix_tops.partition_point(|&top| top <= clamped_px);
        pos.saturating_sub(1).min(n - 1)
    };
    let sub_top_px = if n == 0 {
        0.0
    } else {
        (clamped_px - prefix_tops[first_row]).max(0.0) as f32
    };
    let bottom_px = clamped_px + content_vp + 80.0;
    let visible_end = if n == 0 {
        0
    } else {
        let pos = prefix_tops.partition_point(|&top| top < bottom_px);
        pos.clamp(first_row + 1, n)
    };
    let scrollable = max_scroll_px > 0.5;
    let usable_track = (safe_track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
    let thumb_h = if scrollable && total_h > 0.0 {
        (((content_vp / total_h) * (usable_track as f64)) as f32)
            .clamp(32.0, usable_track.max(32.0))
    } else {
        usable_track
    };
    let travel = (usable_track - thumb_h).max(0.0);
    let thumb_top = VSCROLL_TRACK_EDGE_PAD
        + if scrollable && travel > 0.0 {
            ((clamped_px / max_scroll_px) * (travel as f64)) as f32
        } else {
            0.0
        };
    VarVScrollMetrics {
        max_scroll_px,
        clamped_px,
        first_row,
        visible_end,
        sub_top_px,
        thumb_h,
        thumb_top,
        scrollable,
    }
}

/// 按列表密度返回旧版图 2 黄金舒展单行高度（标准 36px / 紧凑 31px / 舒适 42px）
pub fn row_height_for_density(density: &str) -> f32 {
    match density {
        "compact" => 31.0,
        "comfortable" => 42.0,
        _ => 36.0,
    }
}

/// 单行真实总步进（`main_row` 高 + 外层 `border_1()` 2px + 列表 `gap(2px)` 2px，全仓单一事实源）
#[inline]
pub fn table_row_stride(density: &str) -> f32 {
    row_height_for_density(density) + TABLE_ROW_CHROME_EXTRA_H
}

// ─────────────────────────────────────────────────────────────────────────────
// 统一列标识模型（Tier 1 11 列 + Tier 2 37 扩展属性 + Tier 3 任意 System.*）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchColumn {
    Name,
    Path,
    Size,
    RunCount,
    DateModified,
    DateCreated,
    DateAccessed,
    Extension,
    Type,
    Attributes,
    Snippet,
}

#[derive(Debug, Clone, Copy)]
pub struct ColumnSpec {
    pub id: &'static str,
    pub label_key: &'static str,
    pub required: bool,
    pub default_width: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub autofit_max_width: f32,
    pub flex_weight: f32,
    pub align_right: bool,
    pub default_sort_asc: bool,
    pub sort_field: Option<&'static str>,
}

impl ColumnSpec {
    pub fn label(self) -> String {
        i18n::t_str(self.label_key)
    }
}

pub const ALL_COLUMNS: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::RunCount,
    SearchColumn::DateModified,
    SearchColumn::DateCreated,
    SearchColumn::DateAccessed,
    SearchColumn::Extension,
    SearchColumn::Type,
    SearchColumn::Attributes,
    SearchColumn::Snippet,
];

/// 默认显示 7 列（名称 / 路径 / 大小 / 打开次数 / 修改日期 / 创建日期 / 扩展名）
pub const DEFAULT_VISIBLE_BUILTIN: &[SearchColumn] = &[
    SearchColumn::Name,
    SearchColumn::Path,
    SearchColumn::Size,
    SearchColumn::RunCount,
    SearchColumn::DateModified,
    SearchColumn::DateCreated,
    SearchColumn::Extension,
];

impl SearchColumn {
    pub const fn spec(self) -> ColumnSpec {
        match self {
            Self::Name => ColumnSpec {
                id: "name",
                label_key: "search.propColName",
                required: true,
                default_width: 240.0,
                min_width: 120.0,
                max_width: 960.0,
                autofit_max_width: 540.0,
                flex_weight: 1.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("name"),
            },
            Self::Path => ColumnSpec {
                id: "path",
                label_key: "search.colDirectory",
                required: false,
                default_width: 290.0,
                min_width: 110.0,
                max_width: 1600.0,
                autofit_max_width: 640.0,
                flex_weight: 1.45,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("path"),
            },
            Self::Size => ColumnSpec {
                id: "size",
                label_key: "search.colSize",
                required: false,
                default_width: 86.0,
                min_width: 72.0,
                max_width: 240.0,
                autofit_max_width: 160.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("size"),
            },
            Self::RunCount => ColumnSpec {
                id: "runCount",
                label_key: "search.colRunCount",
                required: false,
                default_width: 96.0,
                min_width: 90.0,
                max_width: 180.0,
                autofit_max_width: 132.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("runCount"),
            },
            Self::DateModified => ColumnSpec {
                id: "modified",
                label_key: "search.colModified",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("modified"),
            },
            Self::DateCreated => ColumnSpec {
                id: "created",
                label_key: "search.colCreated",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("created"),
            },
            Self::DateAccessed => ColumnSpec {
                id: "accessed",
                label_key: "search.colAccessed",
                required: false,
                default_width: 142.0,
                min_width: 124.0,
                max_width: 260.0,
                autofit_max_width: 196.0,
                flex_weight: 0.0,
                align_right: true,
                default_sort_asc: false,
                sort_field: Some("accessed"),
            },
            Self::Extension => ColumnSpec {
                id: "ext",
                label_key: "search.colExtension",
                required: false,
                default_width: 78.0,
                min_width: 72.0,
                max_width: 180.0,
                autofit_max_width: 140.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("ext"),
            },
            Self::Type => ColumnSpec {
                id: "type",
                label_key: "search.colFileType",
                required: false,
                default_width: 112.0,
                min_width: 78.0,
                max_width: 260.0,
                autofit_max_width: 200.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("type"),
            },
            Self::Attributes => ColumnSpec {
                id: "attributes",
                label_key: "search.colAttributes",
                required: false,
                default_width: 78.0,
                min_width: 66.0,
                max_width: 180.0,
                autofit_max_width: 120.0,
                flex_weight: 0.0,
                align_right: false,
                default_sort_asc: true,
                sort_field: Some("attributes"),
            },
            Self::Snippet => ColumnSpec {
                id: "snippet",
                label_key: "search.colSnippets",
                required: false,
                default_width: 260.0,
                min_width: 140.0,
                max_width: 900.0,
                autofit_max_width: 520.0,
                flex_weight: 1.2,
                align_right: false,
                default_sort_asc: true,
                sort_field: None,
            },
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "name" => Some(Self::Name),
            "path" => Some(Self::Path),
            "size" => Some(Self::Size),
            "runcount" | "run_count" | "opencount" => Some(Self::RunCount),
            "modified" | "datemodified" | "date_modified" => Some(Self::DateModified),
            "created" | "datecreated" | "date_created" => Some(Self::DateCreated),
            "accessed" | "dateaccessed" | "date_accessed" => Some(Self::DateAccessed),
            "ext" | "extension" => Some(Self::Extension),
            "type" => Some(Self::Type),
            "attributes" | "attr" => Some(Self::Attributes),
            "snippet" => Some(Self::Snippet),
            _ => None,
        }
    }

    #[inline]
    pub const fn id(self) -> &'static str {
        self.spec().id
    }

    #[inline]
    pub fn label_zh(self) -> String {
        self.spec().label()
    }
}

/// 统一动态表格列标识（无缝融合 Tier 1 内置列 + Tier 2/3 Windows Shell 扩展属性列）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableColId {
    Builtin(SearchColumn),
    Extended(String),
}

pub fn default_visible_col_ids() -> Vec<TableColId> {
    DEFAULT_VISIBLE_BUILTIN
        .iter()
        .map(|&c| TableColId::Builtin(c))
        .collect()
}

impl TableColId {
    pub fn from_raw_id(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(b) = SearchColumn::from_id(trimmed) {
            return Some(Self::Builtin(b));
        }
        if let Some(ext) = find_extended_property_spec(trimmed) {
            return Some(Self::Extended(ext.id.to_string()));
        }
        if super::search_properties::is_valid_custom_system_property_id(trimmed) {
            return Some(Self::Extended(trimmed.to_string()));
        }
        None
    }

    pub fn id_str(&self) -> &str {
        match self {
            Self::Builtin(b) => b.id(),
            Self::Extended(s) => s.as_str(),
        }
    }

    pub fn label_zh(&self) -> String {
        match self {
            Self::Builtin(b) => b.label_zh(),
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.label())
                .unwrap_or_else(|| {
                    s.strip_prefix("System.")
                        .unwrap_or(s)
                        .to_string()
                }),
        }
    }

    pub fn is_required(&self) -> bool {
        matches!(self, Self::Builtin(SearchColumn::Name))
    }

    pub fn default_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().default_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.default_width)
                .unwrap_or(136.0),
        }
    }

    pub fn min_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().min_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.min_width)
                .unwrap_or(84.0),
        }
    }

    pub fn max_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().max_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.max_width)
                .unwrap_or(420.0),
        }
    }

    pub fn autofit_max_width(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().autofit_max_width,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.max_width.min(340.0))
                .unwrap_or(280.0),
        }
    }

    pub fn flex_weight(&self) -> f32 {
        match self {
            Self::Builtin(b) => b.spec().flex_weight,
            Self::Extended(_) => 0.0,
        }
    }

    pub fn align_right(&self) -> bool {
        match self {
            Self::Builtin(b) => b.spec().align_right,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.align_right)
                .unwrap_or(false),
        }
    }

    pub fn is_mono(&self) -> bool {
        match self {
            Self::Builtin(b) => matches!(
                b,
                SearchColumn::Size
                    | SearchColumn::RunCount
                    | SearchColumn::DateModified
                    | SearchColumn::DateCreated
                    | SearchColumn::DateAccessed
                    | SearchColumn::Extension
                    | SearchColumn::Attributes
            ),
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.is_mono)
                .unwrap_or(false),
        }
    }

    pub fn requires_backend_prop(&self) -> Option<&str> {
        match self {
            Self::Builtin(SearchColumn::Type) => Some("type"),
            Self::Builtin(_) => None,
            Self::Extended(s) => {
                if let Some(sp) = find_extended_property_spec(s) {
                    if sp.requires_backend {
                        Some(sp.id)
                    } else {
                        None
                    }
                } else {
                    Some(s.as_str())
                }
            }
        }
    }

    pub fn sort_field_id(&self) -> Option<String> {
        match self {
            Self::Builtin(b) => b.spec().sort_field.map(|s| s.to_string()),
            Self::Extended(s) => Some(s.clone()),
        }
    }

    pub fn default_sort_asc(&self) -> bool {
        match self {
            Self::Builtin(b) => b.spec().default_sort_asc,
            Self::Extended(s) => find_extended_property_spec(s)
                .map(|sp| sp.default_sort_asc)
                .unwrap_or(true),
        }
    }

    pub fn clamp_width(&self, raw: f32) -> f32 {
        if !raw.is_finite() {
            return self.default_width();
        }
        raw.clamp(self.min_width(), self.max_width())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 列配置持久化模型 (`%LOCALAPPDATA%\Tools3000\search_columns.json`)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedColumnsPayload {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    visible: Vec<String>,
    #[serde(default)]
    widths: HashMap<String, f32>,
    #[serde(default = "default_auto_fit")]
    auto_fit: bool,
    #[serde(default)]
    recent: Vec<String>,
}

fn default_schema_version() -> u32 {
    1
}

fn default_auto_fit() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchColumnsConfig {
    pub visible: Vec<TableColId>,
    pub widths: HashMap<TableColId, f32>,
    pub auto_fit: bool,
    pub recent: Vec<TableColId>,
}

impl Default for SearchColumnsConfig {
    fn default() -> Self {
        let mut widths = HashMap::with_capacity(ALL_COLUMNS.len());
        let visible = default_visible_col_ids();
        for &col in ALL_COLUMNS {
            widths.insert(TableColId::Builtin(col), col.spec().default_width);
        }
        Self {
            visible,
            widths,
            auto_fit: true,
            recent: Vec::new(),
        }
    }
}

impl SearchColumnsConfig {
    pub fn is_visible(&self, col: SearchColumn) -> bool {
        self.visible.contains(&TableColId::Builtin(col))
    }

    pub fn is_col_visible(&self, col: &TableColId) -> bool {
        self.visible.contains(col)
    }

    pub fn width_for_col(&self, col: &TableColId) -> f32 {
        self.widths
            .get(col)
            .copied()
            .map(|w| col.clamp_width(w))
            .unwrap_or_else(|| col.default_width())
    }

    pub fn set_col_width(&mut self, col: TableColId, width: f32) {
        let clamped = col.clamp_width(width);
        self.widths.insert(col, clamped);
    }

    pub fn record_recent(&mut self, col: &TableColId) {
        if col.is_required() {
            return;
        }
        self.recent.retain(|c| c != col);
        self.recent.insert(0, col.clone());
        if self.recent.len() > 8 {
            self.recent.truncate(8);
        }
    }

    #[cfg(test)]
    pub fn toggle_column(&mut self, col: SearchColumn) -> bool {
        self.toggle_col(&TableColId::Builtin(col))
    }

    pub fn toggle_col(&mut self, col: &TableColId) -> bool {
        if col.is_required() {
            return false;
        }
        if let Some(pos) = self.visible.iter().position(|c| c == col) {
            self.visible.remove(pos);
        } else {
            self.visible.push(col.clone());
        }
        self.record_recent(col);
        self.ensure_invariants();
        true
    }

    pub fn hide_col(&mut self, col: &TableColId) -> bool {
        if col.is_required() {
            return false;
        }
        if let Some(pos) = self.visible.iter().position(|c| c == col) {
            self.visible.remove(pos);
            self.record_recent(col);
            self.ensure_invariants();
            return true;
        }
        false
    }

    pub fn set_visible_order(&mut self, next: Vec<TableColId>) {
        self.visible = next;
        self.ensure_invariants();
    }

    pub fn reorder_col(&mut self, col: &TableColId, insert_slot: usize) -> bool {
        let Some(from_idx) = self.visible.iter().position(|c| c == col) else {
            return false;
        };
        let clamped_slot = insert_slot.min(self.visible.len());
        if clamped_slot == from_idx || clamped_slot == from_idx + 1 {
            return false;
        }
        let item = self.visible.remove(from_idx);
        let target_idx = if clamped_slot > from_idx {
            clamped_slot - 1
        } else {
            clamped_slot
        };
        self.visible.insert(target_idx, item);
        true
    }

    /// 收集当前可见列中需要走 `search.batchGetProperties` 惰性提取的后端属性 ID
    pub fn active_backend_property_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.visible {
            if let Some(pid) = c.requires_backend_prop() {
                if !out.iter().any(|x| x == pid) {
                    out.push(pid.to_string());
                }
            }
        }
        out
    }

    fn sort_visible_by_canonical_order(&mut self) {
        let order_idx = |c: &TableColId| -> usize {
            match c {
                TableColId::Builtin(b) => ALL_COLUMNS
                    .iter()
                    .position(|x| x == b)
                    .unwrap_or(100),
                TableColId::Extended(_) => 200,
            }
        };
        self.visible.sort_by_key(order_idx);
    }

    fn ensure_invariants(&mut self) {
        let mut seen = HashSet::new();
        self.visible.retain(|c| seen.insert(c.clone()));
        let name_col = TableColId::Builtin(SearchColumn::Name);
        if !self.visible.contains(&name_col) {
            self.visible.insert(0, name_col);
        }
        let existing_keys: Vec<TableColId> = self.visible.clone();
        for col in existing_keys {
            let clamped = self.width_for_col(&col);
            self.widths.insert(col, clamped);
        }
    }

    pub fn reset_to_default(&mut self) {
        let keep_recent = self.recent.clone();
        *self = Self::default();
        self.recent = keep_recent;
    }

    pub fn from_json_str(raw: &str) -> Self {
        let Ok(payload) = serde_json::from_str::<PersistedColumnsPayload>(raw) else {
            return Self::default();
        };
        let mut cfg = Self::default();
        let parsed_visible: Vec<TableColId> = payload
            .visible
            .iter()
            .filter_map(|id| TableColId::from_raw_id(id))
            .collect();
        if !parsed_visible.is_empty() {
            cfg.visible = parsed_visible;
        }
        for (id, w) in payload.widths {
            if let Some(col) = TableColId::from_raw_id(&id) {
                cfg.set_col_width(col, w);
            }
        }
        cfg.auto_fit = payload.auto_fit;
        cfg.recent = payload
            .recent
            .iter()
            .filter_map(|id| TableColId::from_raw_id(id))
            .filter(|c| !c.is_required())
            .take(8)
            .collect();

        // Schema v1 -> v2 -> v3 无损迁移（不冲掉 v2/v3 自定义列序）
        if payload.version < 2 {
            for col in [
                SearchColumn::RunCount,
                SearchColumn::DateCreated,
                SearchColumn::Extension,
            ] {
                let cid = TableColId::Builtin(col);
                if !cfg.visible.contains(&cid) {
                    cfg.visible.push(cid);
                }
            }
            cfg.sort_visible_by_canonical_order();
        } else if payload.version < COLUMNS_CONFIG_SCHEMA_VERSION {
            let ext_cid = TableColId::Builtin(SearchColumn::Extension);
            if !cfg.visible.contains(&ext_cid) {
                cfg.visible.push(ext_cid);
            }
        }
        cfg.ensure_invariants();
        cfg
    }

    pub fn to_json_string(&self) -> String {
        let mut widths = HashMap::with_capacity(self.widths.len().max(ALL_COLUMNS.len()));
        for &col in ALL_COLUMNS {
            let cid = TableColId::Builtin(col);
            widths.insert(
                col.id().to_string(),
                (self.width_for_col(&cid) * 10.0).round() / 10.0,
            );
        }
        for (cid, &w) in &self.widths {
            widths.insert(cid.id_str().to_string(), (cid.clamp_width(w) * 10.0).round() / 10.0);
        }
        let payload = PersistedColumnsPayload {
            version: COLUMNS_CONFIG_SCHEMA_VERSION,
            visible: self.visible.iter().map(|c| c.id_str().to_string()).collect(),
            widths,
            auto_fit: self.auto_fit,
            recent: self.recent.iter().map(|c| c.id_str().to_string()).collect(),
        };
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn default_storage_path() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(
            PathBuf::from(base)
                .join("Tools3000")
                .join(COLUMNS_CONFIG_FILE_NAME),
        )
    }

    pub fn load_from_default_path() -> Self {
        let Some(path) = Self::default_storage_path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let loaded = Self::from_json_str(&raw);
                if !raw.contains("\"version\": 3") && !raw.contains("\"version\":3") {
                    loaded.save_to_default_path();
                }
                loaded
            }
            Err(_) => Self::default(),
        }
    }

    pub fn save_to_default_path(&self) {
        let Some(path) = Self::default_storage_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let json = self.to_json_string();
        let _ = std::fs::write(&path, json.as_bytes());
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 自适应列宽计算与 1:1 手动拖拽列宽引擎
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedColumnLayout {
    pub columns: Vec<(TableColId, f32)>,
    pub table_total_width: f32,
    pub overflows_x: bool,
}

pub fn compute_resolved_column_widths(
    config: &SearchColumnsConfig,
    available_table_w: f32,
) -> ResolvedColumnLayout {
    let visible: Vec<TableColId> = if config.visible.is_empty() {
        vec![TableColId::Builtin(SearchColumn::Name)]
    } else {
        config.visible.clone()
    };

    // 预留 16px 悬浮圆角行左右内收 + 右端 28px 列设置按钮槽位
    let budget = (available_table_w - COLUMN_SETTINGS_BTN_W - 12.0).max(200.0);
    let mut widths: Vec<f32> = visible.iter().map(|c| config.width_for_col(c)).collect();
    let sum_base: f32 = widths.iter().sum();

    if config.auto_fit {
        if sum_base < budget - 0.5 {
            let extra = budget - sum_base;
            let flex_sum: f32 = visible.iter().map(|c| c.flex_weight()).sum();
            if flex_sum > 0.0 {
                for (idx, col) in visible.iter().enumerate() {
                    let weight = col.flex_weight();
                    if weight > 0.0 {
                        widths[idx] += extra * (weight / flex_sum);
                    }
                }
            } else if let Some(first) = widths.first_mut() {
                *first += extra;
            }
        } else if sum_base > budget + 0.5 {
            let mut remaining_deficit = sum_base - budget;
            for _ in 0..4 {
                if remaining_deficit <= 0.5 {
                    break;
                }
                let shrinkable_weight: f32 = visible
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| c.flex_weight() > 0.0 && widths[*i] > c.min_width() + 0.5)
                    .map(|(_, c)| c.flex_weight())
                    .sum();
                if shrinkable_weight <= 0.0 {
                    break;
                }
                let mut absorbed = 0.0f32;
                for (i, col) in visible.iter().enumerate() {
                    let fw = col.flex_weight();
                    let min_w = col.min_width();
                    if fw > 0.0 && widths[i] > min_w + 0.5 {
                        let share = remaining_deficit * (fw / shrinkable_weight);
                        let take = share.min((widths[i] - min_w).max(0.0));
                        widths[i] -= take;
                        absorbed += take;
                    }
                }
                if absorbed <= 0.01 {
                    break;
                }
                remaining_deficit -= absorbed;
            }
            if remaining_deficit > 0.5 {
                let total_slack: f32 = visible
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (widths[i] - c.min_width()).max(0.0))
                    .sum();
                if total_slack > 0.5 {
                    let ratio = (remaining_deficit / total_slack).min(1.0);
                    for (i, col) in visible.iter().enumerate() {
                        let slack = (widths[i] - col.min_width()).max(0.0);
                        widths[i] -= slack * ratio;
                    }
                }
            }
        }
    }

    for (i, col) in visible.iter().enumerate() {
        widths[i] = widths[i].round().max(col.min_width());
    }
    let mut columns_total: f32 = widths.iter().sum();

    if config.auto_fit
        && columns_total <= budget + 2.0
        && (columns_total - budget.floor()).abs() >= 1.0
    {
        let delta = budget.floor() - columns_total;
        let target_idx = visible
            .iter()
            .position(|c| *c == TableColId::Builtin(SearchColumn::Path))
            .or_else(|| {
                visible
                    .iter()
                    .position(|c| *c == TableColId::Builtin(SearchColumn::Name))
            })
            .unwrap_or(0);
        let min_w = visible[target_idx].min_width();
        let adjusted = (widths[target_idx] + delta).max(min_w);
        columns_total += adjusted - widths[target_idx];
        widths[target_idx] = adjusted;
    }

    let columns: Vec<(TableColId, f32)> = visible.into_iter().zip(widths).collect();
    let table_total_width = columns_total + COLUMN_SETTINGS_BTN_W + 12.0;
    let overflows_x = table_total_width > available_table_w + 1.5;

    ResolvedColumnLayout {
        columns,
        table_total_width,
        overflows_x,
    }
}

pub fn estimate_text_width_px(text: &str, font_size: f32, monospace: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut units = 0.0f32;
    for ch in text.chars() {
        if ch.is_ascii() {
            if monospace {
                units += 0.62;
            } else if matches!(ch, 'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '|' | '\'' | ' ') {
                units += 0.34;
            } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '@' | '%' | '#') {
                units += 0.78;
            } else if ch.is_ascii_uppercase() {
                units += 0.66;
            } else {
                units += 0.56;
            }
        } else {
            units += 1.02;
        }
    }
    units * font_size
}

pub fn estimate_autofit_col_width(
    col: &TableColId,
    hits: &[SearchHit],
    prop_cache: &ViewportPropertyCache,
) -> f32 {
    let header_w = estimate_text_width_px(&col.label_zh(), 12.0, false) + 42.0;
    let mut max_w = header_w;
    let is_mono = col.is_mono();
    for hit in hits.iter().take(240) {
        let cell_w = match col {
            TableColId::Builtin(SearchColumn::Name) => {
                let mut w = 22.0 + 9.0 + estimate_text_width_px(&hit.name, 13.5, false) + 24.0;
                if matches!(hit.result_type.as_str(), "app" | "command" | "bookmark") {
                    w += 54.0;
                }
                w
            }
            _ => {
                let txt = resolve_any_column_text(col, hit, prop_cache);
                estimate_text_width_px(&txt, 12.5, is_mono) + 24.0
            }
        };
        if cell_w > max_w {
            max_w = cell_w;
        }
    }
    max_w.ceil().clamp(col.min_width(), col.autofit_max_width())
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元格格式化
// ─────────────────────────────────────────────────────────────────────────────

pub fn format_bytes_compact(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_table_size(hit: &SearchHit) -> String {
    if hit.is_dir || hit.result_type != "file" {
        return String::new();
    }
    format_bytes_compact(hit.size_bytes)
}

pub fn format_table_run_count(hit: &SearchHit) -> String {
    if hit.run_count > 0 {
        hit.run_count.to_string()
    } else {
        String::new()
    }
}

pub fn format_file_attributes_mask(attrs: u32, is_dir: bool) -> String {
    if attrs == 0 {
        return if is_dir { "D".into() } else { String::new() };
    }
    let mut out = String::with_capacity(7);
    if attrs & 0x0001 != 0 {
        out.push('R');
    }
    if attrs & 0x0002 != 0 {
        out.push('H');
    }
    if attrs & 0x0004 != 0 {
        out.push('S');
    }
    if attrs & 0x0010 != 0 || is_dir {
        out.push('D');
    }
    if attrs & 0x0020 != 0 {
        out.push('A');
    }
    if attrs & 0x0800 != 0 {
        out.push('C');
    }
    if attrs & 0x4000 != 0 {
        out.push('E');
    }
    out
}

pub fn format_table_extension(hit: &SearchHit) -> &str {
    hit.ext_label.as_str()
}

/// 读取单列统一文本值（供 CSV 导出、列宽 Auto-Fit 与表格渲染共用，单一事实源，单向依赖 search_properties）
pub fn resolve_any_column_text(
    col: &TableColId,
    hit: &SearchHit,
    prop_cache: &ViewportPropertyCache,
) -> String {
    match col {
        TableColId::Builtin(b) => match b {
            SearchColumn::Name => hit.name.clone(),
            SearchColumn::Path => hit.parent_dir.clone(),
            SearchColumn::Size => format_table_size(hit),
            SearchColumn::RunCount => format_table_run_count(hit),
            SearchColumn::DateModified => hit.modified_label.clone(),
            SearchColumn::DateCreated => hit.created_label.clone(),
            SearchColumn::DateAccessed => hit.accessed_label.clone(),
            SearchColumn::Extension => format_table_extension(hit).to_string(),
            SearchColumn::Type => prop_cache
                .get(&hit.path, "type")
                .map(|v| v.display.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format_table_type(hit)),
            SearchColumn::Attributes => format_file_attributes_mask(hit.attributes, hit.is_dir),
            SearchColumn::Snippet => hit
                .snippets
                .first()
                .map(|s| format!("L{}: {}", s.line_number, s.line_content.trim()))
                .unwrap_or_default(),
        },
        TableColId::Extended(id) => {
            if let Some(local) = compute_local_extended_property(id, hit) {
                return local;
            }
            prop_cache
                .get(&hit.path, id)
                .map(|v| v.display.clone())
                .unwrap_or_default()
        }
    }
}

pub fn format_table_type(hit: &SearchHit) -> String {
    match hit.result_type.as_str() {
        "app" => return i18n::t_str("search.badgeApp"),
        "bookmark" => return i18n::t_str("search.catBookmarks"),
        "command" => {
            return if hit.is_system_setting {
                i18n::t_str("search.badgeSetting")
            } else {
                i18n::tr_zh_str("系统命令")
            };
        }
        _ => {}
    }
    if hit.is_dir {
        return i18n::t_str("search.folderType");
    }
    let ext = hit
        .name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "doc" | "docx" | "wps" | "wpt" | "odt" | "rtf" => i18n::tr_zh_str("Word 文档"),
        "xls" | "xlsx" | "et" | "csv" => i18n::tr_zh_str("Excel 表格"),
        "ppt" | "pptx" | "dps" => i18n::t_str("quicklook.typePresentation"),
        "pdf" | "ofd" | "epub" => i18n::t_str("quicklook.typePdf"),
        "md" | "markdown" => "Markdown".to_string(),
        "txt" | "log" | "ini" | "cfg" | "conf" => i18n::tr_zh_str("文本文档"),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" | "avif"
        | "heic" | "tiff" | "tif" => i18n::t_str("search.catImages"),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" | "wmv" | "rmvb" => {
            i18n::t_str("search.catVideos")
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "ape" => {
            i18n::t_str("search.catAudio")
        }
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" | "bz2" | "xz" => {
            i18n::t_str("search.catArchives")
        }
        "exe" | "msi" | "lnk" | "appref-ms" => i18n::t_str("search.badgeApp"),
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "ts" | "tsx" | "js" | "jsx"
        | "py" | "go" | "java" | "kt" | "vue" | "svelte" | "lua" | "rb" | "php" | "swift"
        | "dart" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "ps1" | "sh" | "bat"
        | "cmd" | "html" | "css" | "scss" => i18n::t_str("search.catCode"),
        _ => visual_for_category(hit.category, false).2.to_string(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 全 48+ 列排序引擎（含 Tier 1 服务端全局排序 + Tier 2/3 扩展属性排序）
// ─────────────────────────────────────────────────────────────────────────────

pub fn canonical_sort_field(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("relevance") {
        return "relevance".to_string();
    }
    if let Some(cid) = TableColId::from_raw_id(trimmed) {
        if let Some(sf) = cid.sort_field_id() {
            return sf;
        }
    }
    "relevance".to_string()
}

pub fn default_sort_direction_for_field(field: &str) -> &'static str {
    TableColId::from_raw_id(field)
        .map(|c| if c.default_sort_asc() { "asc" } else { "desc" })
        .unwrap_or("desc")
}

pub fn is_server_sortable_field(field: &str) -> bool {
    matches!(
        field,
        "relevance"
            | "name"
            | "path"
            | "size"
            | "runCount"
            | "modified"
            | "created"
            | "accessed"
            | "ext"
            | "type"
            | "attributes"
    )
}

pub fn sort_hits_by_field(
    hits: &mut [SearchHit],
    sort_field: &str,
    sort_direction: &str,
    prop_cache: &ViewportPropertyCache,
) {
    if hits.len() <= 1 || sort_field == "relevance" {
        return;
    }
    let asc = sort_direction == "asc";
    let has_pinned = hits.iter().any(|h| h.top_hit_pinned);

    let cmp_item = |a: &SearchHit, b: &SearchHit| -> Ordering {
        let ord = match sort_field {
            "name" => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            "path" => a
                .parent_dir
                .to_lowercase()
                .cmp(&b.parent_dir.to_lowercase()),
            "size" => {
                let a_unsized = a.is_dir || a.result_type != "file";
                let b_unsized = b.is_dir || b.result_type != "file";
                if a_unsized && b_unsized {
                    Ordering::Equal
                } else if a_unsized {
                    return Ordering::Greater;
                } else if b_unsized {
                    return Ordering::Less;
                } else {
                    a.size_bytes.cmp(&b.size_bytes)
                }
            }
            "runCount" => a.run_count.cmp(&b.run_count),
            "modified" => {
                let a_ts = if a.last_write_time > 0 { a.last_write_time } else { a.creation_time };
                let b_ts = if b.last_write_time > 0 { b.last_write_time } else { b.creation_time };
                if a_ts == 0 && b_ts == 0 {
                    Ordering::Equal
                } else if a_ts == 0 {
                    return Ordering::Greater;
                } else if b_ts == 0 {
                    return Ordering::Less;
                } else {
                    a_ts.cmp(&b_ts).then_with(|| a.creation_time.cmp(&b.creation_time))
                }
            }
            "created" => {
                if a.creation_time == 0 && b.creation_time == 0 {
                    Ordering::Equal
                } else if a.creation_time == 0 {
                    return Ordering::Greater;
                } else if b.creation_time == 0 {
                    return Ordering::Less;
                } else {
                    a.creation_time.cmp(&b.creation_time)
                }
            }
            "accessed" => {
                if a.last_access_time == 0 && b.last_access_time == 0 {
                    Ordering::Equal
                } else if a.last_access_time == 0 {
                    return Ordering::Greater;
                } else if b.last_access_time == 0 {
                    return Ordering::Less;
                } else {
                    a.last_access_time.cmp(&b.last_access_time)
                }
            }
            "ext" => a
                .ext_label
                .to_ascii_lowercase()
                .cmp(&b.ext_label.to_ascii_lowercase()),
            "type" => format_table_type(a).cmp(&format_table_type(b)),
            "attributes" => format_file_attributes_mask(a.attributes, a.is_dir)
                .cmp(&format_file_attributes_mask(b.attributes, b.is_dir)),
            other => {
                // Tier 2 / Tier 3 扩展属性排序（优先数值键，其次文本键，空值恒置底）
                let a_num = prop_cache
                    .get(&a.path, other)
                    .and_then(|v| v.sort_number)
                    .or_else(|| {
                        compute_local_extended_property(other, a)
                            .and_then(|s| s.parse::<f64>().ok())
                    });
                let b_num = prop_cache
                    .get(&b.path, other)
                    .and_then(|v| v.sort_number)
                    .or_else(|| {
                        compute_local_extended_property(other, b)
                            .and_then(|s| s.parse::<f64>().ok())
                    });
                match (a_num, b_num) {
                    (Some(an), Some(bn)) => an.partial_cmp(&bn).unwrap_or(Ordering::Equal),
                    (Some(_), None) => return Ordering::Less,
                    (None, Some(_)) => return Ordering::Greater,
                    (None, None) => {
                        let a_txt = compute_local_extended_property(other, a)
                            .or_else(|| prop_cache.get(&a.path, other).map(|v| v.display.clone()))
                            .unwrap_or_default();
                        let b_txt = compute_local_extended_property(other, b)
                            .or_else(|| prop_cache.get(&b.path, other).map(|v| v.display.clone()))
                            .unwrap_or_default();
                        if a_txt.is_empty() && b_txt.is_empty() {
                            Ordering::Equal
                        } else if a_txt.is_empty() {
                            return Ordering::Greater;
                        } else if b_txt.is_empty() {
                            return Ordering::Less;
                        } else {
                            a_txt.to_lowercase().cmp(&b_txt.to_lowercase())
                        }
                    }
                }
            }
        };

        let directed = if asc { ord } else { ord.reverse() };
        if directed != Ordering::Equal {
            return directed;
        }
        a.match_rank
            .cmp(&b.match_rank)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.parent_dir.to_lowercase().cmp(&b.parent_dir.to_lowercase()))
    };

    if has_pinned {
        let mut pinned = Vec::new();
        let mut body = Vec::new();
        for item in hits.iter().cloned() {
            if item.top_hit_pinned {
                pinned.push(item);
            } else {
                body.push(item);
            }
        }
        body.sort_by(cmp_item);
        for (slot, item) in hits.iter_mut().zip(pinned.into_iter().chain(body.into_iter())) {
            *slot = item;
        }
    } else {
        hits.sort_by(cmp_item);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 列宽拖拽与表头拖拽重排状态机
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ColumnResizeDrag {
    pub col: TableColId,
    pub start_x: f32,
    pub start_width: f32,
}

#[derive(Debug, Clone)]
pub struct ColumnReorderDrag {
    pub col: TableColId,
    pub from_index: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub current_x: f32,
    pub current_y: f32,
    pub active: bool,
    pub target_slot: usize,
    pub table_origin_x: f32,
    pub table_origin_y: f32,
    pub scroll_x: f32,
    pub col_edges: Vec<f32>,
    pub col_width: f32,
}

#[derive(Debug, Clone)]
pub struct ColumnMenuState {
    pub x: f32,
    pub y: f32,
    pub target_col: Option<TableColId>,
}

/// 根据指针在表头内容坐标系的横坐标 `content_x` 与列边界前缀和 `col_edges`，
/// 计算目标插入间隙索引 `0..=N`（跨过列中点即平滑吸附，单调零抖动）
pub fn compute_reorder_target_slot(content_x: f32, col_edges: &[f32]) -> usize {
    if col_edges.len() < 2 {
        return 0;
    }
    let col_count = col_edges.len() - 1;
    for i in 0..col_count {
        let mid = 0.5 * (col_edges[i] + col_edges[i + 1]);
        if content_x < mid {
            return i;
        }
    }
    col_count
}

// ─────────────────────────────────────────────────────────────────────────────
// SearchAppView 表格控制、物理双轴隔离与 4 态贴边微晶滚动条渲染
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    pub(super) fn open_column_menu_at(
        &mut self,
        raw_x: f32,
        raw_y: f32,
        target_col: Option<TableColId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 248.0f32;
        let menu_h = 520.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);

        self.context_menu = None;
        self.cat_context_menu = None;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.column_menu = Some(ColumnMenuState {
            x: clamped_x,
            y: clamped_y,
            target_col,
        });
        cx.notify();
    }

    pub(super) fn toggle_column_visibility(
        &mut self,
        col: TableColId,
        cx: &mut Context<Self>,
    ) {
        if !self.columns_config.toggle_col(&col) {
            return;
        }
        self.columns_config.save_to_default_path();
        cx.notify();
    }

    pub(super) fn auto_fit_single_column(&mut self, col: TableColId, cx: &mut Context<Self>) {
        for (c, &w) in &self.last_resolved_widths {
            self.columns_config.set_col_width(c.clone(), w);
        }
        let sample = self.collect_sample_hits_for_autofit(160);
        let fitted = estimate_autofit_col_width(&col, &sample, &self.prop_cache);
        let label = col.label_zh();
        self.columns_config.set_col_width(col, fitted);
        self.columns_config.auto_fit = false;
        self.columns_config.save_to_default_path();
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已按内容自动拟合「{{label}}」列宽 ({{width}}px)",
            &[("label", &label), ("width", &format!("{fitted:.0}"))],
        ));
        cx.notify();
    }

    pub(super) fn auto_fit_all_columns(&mut self, cx: &mut Context<Self>) {
        let sample = self.collect_sample_hits_for_autofit(160);
        let cols: Vec<TableColId> = self.columns_config.visible.clone();
        for col in cols {
            let fitted = if sample.is_empty() {
                col.default_width()
            } else {
                estimate_autofit_col_width(&col, &sample, &self.prop_cache)
            };
            self.columns_config.set_col_width(col, fitted);
        }
        self.columns_config.auto_fit = true;
        self.columns_config.save_to_default_path();
        self.hscroll_px = 0.0;
        self.column_menu = None;
        self.action_notice = Some(i18n::tr_zh_str("已自动调整所有列宽至自适应布局"));
        cx.notify();
    }

    pub(super) fn reset_columns_to_default(&mut self, cx: &mut Context<Self>) {
        self.columns_config.reset_to_default();
        self.columns_config.save_to_default_path();
        self.hscroll_px = 0.0;
        self.column_menu = None;
        self.action_notice = Some(i18n::tr_zh_str("已恢复默认 7 列与初始顺序"));
        cx.notify();
    }

    pub(super) fn begin_column_resize(
        &mut self,
        col: TableColId,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        for (c, &w) in &self.last_resolved_widths {
            self.columns_config.set_col_width(c.clone(), w);
        }
        let start_width = self
            .last_resolved_widths
            .get(&col)
            .copied()
            .unwrap_or_else(|| self.columns_config.width_for_col(&col));
        self.columns_config.auto_fit = false;
        self.column_menu = None;
        self.context_menu = None;
        self.column_resize_drag = Some(ColumnResizeDrag {
            col,
            start_x,
            start_width,
        });
        cx.notify();
    }

    pub(super) fn handle_column_resize_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.column_resize_drag.clone() else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_column_resize(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let delta_x = if is_rtl() {
            drag.start_x - cur_x
        } else {
            cur_x - drag.start_x
        };
        let next_w = drag.col.clamp_width(drag.start_width + delta_x);
        let prev_w = self.columns_config.width_for_col(&drag.col);
        if (next_w - prev_w).abs() >= 0.5 {
            self.columns_config.set_col_width(drag.col, next_w);
            cx.notify();
        }
    }

    pub(super) fn finish_column_resize(&mut self, cx: &mut Context<Self>) {
        if self.column_resize_drag.take().is_some() {
            self.columns_config.save_to_default_path();
            cx.notify();
        }
    }

    pub(super) fn begin_column_reorder_candidate(
        &mut self,
        col: TableColId,
        start_x: f32,
        start_y: f32,
        cx: &mut Context<Self>,
    ) {
        if self.column_resize_drag.is_some() {
            return;
        }
        let Some(from_index) = self.columns_config.visible.iter().position(|c| c == &col) else {
            return;
        };
        let mut col_edges = Vec::with_capacity(self.columns_config.visible.len() + 1);
        let mut acc = 8.0f32;
        col_edges.push(acc);
        for c in &self.columns_config.visible {
            let w = self
                .last_resolved_widths
                .get(c)
                .copied()
                .unwrap_or_else(|| self.columns_config.width_for_col(c));
            acc += w;
            col_edges.push(acc);
        }
        let col_width = col_edges
            .get(from_index + 1)
            .zip(col_edges.get(from_index))
            .map(|(r, l)| (r - l).max(64.0))
            .unwrap_or_else(|| col.default_width());
        let table_origin_x = f32::from_bits(self.measured_table_x.load(AtomicOrdering::Relaxed));
        let table_origin_y = f32::from_bits(self.measured_table_y.load(AtomicOrdering::Relaxed));

        self.column_menu = None;
        self.context_menu = None;
        self.column_reorder_drag = Some(ColumnReorderDrag {
            col,
            from_index,
            start_x,
            start_y,
            current_x: start_x,
            current_y: start_y,
            active: false,
            target_slot: from_index,
            table_origin_x: if table_origin_x.is_finite() { table_origin_x } else { 0.0 },
            table_origin_y: if table_origin_y.is_finite() && table_origin_y > 0.0 {
                table_origin_y
            } else {
                122.0
            },
            scroll_x: self.hscroll_px,
            col_edges,
            col_width,
        });
        cx.notify();
    }

    pub(super) fn handle_column_reorder_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(ref mut drag) = self.column_reorder_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_column_reorder(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let cur_y: f32 = ev.position.y.into();
        let dx = cur_x - drag.start_x;
        let dy = cur_y - drag.start_y;
        if !drag.active && (dx.abs() >= COLUMN_REORDER_DRAG_THRESHOLD_PX || dy.abs() >= 12.0) {
            drag.active = true;
        }
        if drag.active {
            drag.current_x = cur_x;
            drag.current_y = cur_y;
            let content_x = cur_x - drag.table_origin_x + drag.scroll_x;
            drag.target_slot = compute_reorder_target_slot(content_x, &drag.col_edges);
            cx.notify();
        }
    }

    pub(super) fn finish_column_reorder(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.column_reorder_drag.take() else {
            return;
        };
        if !drag.active {
            // 移动距离 < 5px：视为精准表头点击 -> 触发 3 态列排序（默认向 -> 反向 -> 恢复相关性）
            if let Some(sf) = drag.col.sort_field_id() {
                self.column_menu = None;
                self.cycle_column_sort(&sf, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.columns_config.reorder_col(&drag.col, drag.target_slot) {
            self.columns_config.save_to_default_path();
            let col_lbl = drag.col.label_zh();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已调整列顺序：「{{label}}」",
                &[("label", &col_lbl)],
            ));
        }
        cx.notify();
    }

    pub(super) fn cancel_column_reorder(&mut self, cx: &mut Context<Self>) {
        if self.column_reorder_drag.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_column_resize_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-col-resize-scrim")
            .absolute()
            .inset_0()
            .cursor_col_resize()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_resize_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_resize(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_resize(cx);
                }),
            )
    }

    pub(super) fn render_column_reorder_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let drag = self.column_reorder_drag.as_ref();
        let vp_w: f32 = window.viewport_size().width.into();
        let ghost_el = drag.filter(|d| d.active).map(|d| {
            let is_sorted = d
                .col
                .sort_field_id()
                .map(|sf| self.settings.sort_field == sf)
                .unwrap_or(false);
            let sort_asc = self.settings.sort_direction == "asc";
            let pill_w = d.col_width.clamp(88.0, 180.0);
            let left_x = (d.current_x - pill_w * 0.5).clamp(8.0, (vp_w - pill_w - 8.0).max(8.0));
            let top_y = (d.table_origin_y - 1.0).max(40.0);

            h_dir()
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(pill_w))
                .h(px(TABLE_HEADER_HEIGHT))
                .px(px(8.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(R_CONTROL))
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(lucide_svg("grip-vertical", 12.0).text_color(pal.accent_text)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(d.col.label_zh()),
                )
                .when(is_sorted, |el| {
                    el.child(
                        lucide_svg(
                            if sort_asc { "chevron-up" } else { "chevron-down" },
                            12.0,
                        )
                        .text_color(pal.accent_text),
                    )
                })
        });

        div()
            .id("search-col-reorder-scrim")
            .absolute()
            .inset_0()
            .cursor_grabbing()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_reorder_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_reorder(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_column_reorder(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_column_reorder(cx);
                }),
            )
            .when_some(ghost_el, |root, pill| root.child(pill))
    }

    pub(super) fn render_vscroll_drag_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-vscroll-drag-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                cx.stop_propagation();
                this.handle_vscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_vscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_vscroll_drag(cx);
                }),
            )
            // 防锁死逃生阀：若系统 WM_CAPTURECHANGED 吞掉松键，下一次任意点击立刻释放透明遮罩绝不卡死界面
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_vscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_vscroll_drag(cx);
                }),
            )
    }

    pub(super) fn render_hscroll_drag_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search-hscroll-drag-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                cx.stop_propagation();
                this.handle_hscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    this.finish_hscroll_drag(cx);
                }),
            )
    }

    pub(super) fn handle_vscroll_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.vscroll_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) || !is_primary_mouse_button_physically_down()
        {
            self.finish_vscroll_drag(cx);
            return;
        }
        let track_h = self.effective_vscroll_track_height();
        let measured_ty = f32::from_bits(self.measured_vtrack_y.load(AtomicOrdering::Relaxed));
        let track_top = if measured_ty.is_finite() && measured_ty > 0.0 {
            measured_ty
        } else {
            f32::from_bits(self.measured_table_y.load(AtomicOrdering::Relaxed)) + TABLE_HEADER_HEIGHT
        };
        let usable_origin = track_top + VSCROLL_TRACK_EDGE_PAD;
        let usable_track = (track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
        let cur_y: f32 = ev.position.y.into();

        if drag.is_var_height && self.last_var_prefix_tops.len() > 1 {
            let vm = compute_var_vscroll_metrics(
                &self.last_var_prefix_tops,
                track_h,
                self.var_vscroll_px,
            );
            let ratio = compute_abs_scroll_ratio(
                cur_y,
                usable_origin,
                usable_track,
                vm.thumb_h,
                drag.grab_offset,
            );
            let next_pos = (ratio * vm.max_scroll_px).clamp(0.0, vm.max_scroll_px);
            if (next_pos - self.var_vscroll_px).abs() >= 0.25
                || (ratio == 0.0 && self.var_vscroll_px > 0.0)
                || (ratio == 1.0 && (self.var_vscroll_px - vm.max_scroll_px).abs() > 1e-3)
            {
                self.var_vscroll_px = next_pos;
                cx.notify();
            }
        } else {
            let stride = table_row_stride(self.settings.density);
            let vm = compute_vscroll_metrics(
                self.total_row_count(),
                track_h,
                stride,
                self.vscroll_row_pos,
            );
            let ratio = compute_abs_scroll_ratio(
                cur_y,
                usable_origin,
                usable_track,
                vm.thumb_h,
                drag.grab_offset,
            );
            let next_pos = (ratio * vm.max_top_row).clamp(0.0, vm.max_top_row);
            if (next_pos - self.vscroll_row_pos).abs() >= 1e-4
                || (ratio == 0.0 && self.vscroll_row_pos > 0.0)
                || (ratio == 1.0 && (self.vscroll_row_pos - vm.max_top_row).abs() > 1e-4)
            {
                self.vscroll_row_pos = next_pos;
                cx.notify();
            }
        }
    }

    pub(super) fn finish_vscroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.vscroll_drag.take().is_some() {
            self.viewport_page_throttle_pending = false;
            // 松手瞬间为当前停留视口立即补齐原生 Shell 图标与扩展属性，消除拖动期零开销占位
            self.prefetch_visible_native_icons(cx);
            cx.notify();
        }
    }

    pub(super) fn handle_hscroll_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.hscroll_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) || !is_primary_mouse_button_physically_down()
        {
            self.finish_hscroll_drag(cx);
            return;
        }
        let max_scroll_px = self.last_max_hscroll_px;
        if max_scroll_px <= 1.0 {
            self.hscroll_px = 0.0;
            self.finish_hscroll_drag(cx);
            return;
        }
        let measured_hx = f32::from_bits(self.measured_htrack_x.load(AtomicOrdering::Relaxed));
        let track_x = if measured_hx.is_finite() && measured_hx > 0.0 {
            measured_hx
        } else {
            f32::from_bits(self.measured_table_x.load(AtomicOrdering::Relaxed))
        };
        let measured_hw = f32::from_bits(self.measured_htrack_w.load(AtomicOrdering::Relaxed));
        let track_w = if measured_hw.is_finite() && measured_hw >= 80.0 {
            measured_hw
        } else {
            self.last_available_table_w.max(120.0)
        };
        let total_w = (track_w + max_scroll_px).max(track_w);
        let thumb_w = ((track_w / total_w) * track_w).clamp(36.0, track_w);
        let cur_x: f32 = ev.position.x.into();
        let ratio = compute_abs_scroll_ratio(cur_x, track_x, track_w, thumb_w, drag.grab_offset);
        let next_px = ((ratio as f32) * max_scroll_px).clamp(0.0, max_scroll_px);
        if (next_px - self.hscroll_px).abs() >= 0.25
            || (ratio == 0.0 && self.hscroll_px > 0.0)
            || (ratio == 1.0 && (self.hscroll_px - max_scroll_px).abs() > 0.25)
        {
            self.hscroll_px = next_px;
            cx.notify();
        }
    }

    pub(super) fn finish_hscroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.hscroll_drag.take().is_some() {
            cx.notify();
        }
    }

    fn render_skeleton_table_row(
        &self,
        idx: usize,
        columns: &[(TableColId, f32)],
        base_row_h: f32,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let even_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.015)
        } else {
            hsla(0.0, 0.0, 0.0, 0.018)
        };
        let skel_col = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.075)
        } else {
            hsla(0.0, 0.0, 0.0, 0.062)
        };
        let jitter = ((idx.wrapping_mul(37) % 5) as f32) * 14.0;

        div()
            .id(SharedString::from(format!("res-skel-{idx}")))
            .w_full()
            .px(px(6.0))
            .flex_shrink_0()
            .child(
                h_dir()
                    .w_full()
                    .h(px(base_row_h))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .items_center()
                    .bg(if idx % 2 == 1 {
                        even_bg
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .children(columns.iter().map(|(col, col_w)| {
                        let col_w = *col_w;
                        let bar_w = match col {
                            TableColId::Builtin(SearchColumn::Name) => {
                                (col_w * 0.52 + jitter).min(col_w - 42.0).max(52.0)
                            }
                            TableColId::Builtin(SearchColumn::Path) => {
                                (col_w * 0.62 + jitter).min(col_w - 28.0).max(60.0)
                            }
                            _ => (col_w * 0.52).min(col_w - 18.0).max(28.0),
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .pl(px(if *col == TableColId::Builtin(SearchColumn::Name) {
                                10.0
                            } else {
                                8.0
                            }))
                            .pr(px(8.0))
                            .items_center()
                            .when(col.align_right(), |el| el.justify_end())
                            .child(div().w(px(bar_w)).h(px(10.0)).rounded(px(4.0)).bg(skel_col))
                    }))
                    .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0()),
            )
    }

    /// 渲染单行搜索结果（旧版图 2 级雪白圆角悬浮行 + 双色高亮 + 独立多行全文代码块卡片 + RTL 镜像）
    #[allow(clippy::too_many_arguments)]
    fn render_single_table_row(
        &self,
        idx: usize,
        hit: &SearchHit,
        columns: &[(TableColId, f32)],
        base_row_h: f32,
        name_font_px: f32,
        icon_box_px: f32,
        icon_svg_px: f32,
        show_snippets_block: bool,
        run_count_col_visible: bool,
        keywords: &[String],
        mono_font: &SharedString,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editing = self.inline_rename.as_ref().is_some_and(|edit| edit.row == idx && edit.hit.path == hit.path);
        let selected = self.selection.contains(idx, hit) || self.selected_idx == Some(idx);
        let is_even = !selected && (idx % 2 == 1);
        let has_snippets = show_snippets_block && !hit.snippets.is_empty();
        let rtl = is_rtl();

        // 区分系统设置 / 系统命令 / 应用 / 书签四色语义徽章（对齐旧版 SearchResultRow.tsx）
        let badge_info: Option<(String, gpui_kit::Hsla, gpui_kit::Hsla, gpui_kit::Hsla)> =
            match hit.result_type.as_str() {
                "app" => Some((
                    i18n::t_str("search.badgeApp"),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(160.0 / 360.0, 0.65, 0.40, 0.18)
                    } else {
                        hsla(160.0 / 360.0, 0.72, 0.42, 0.12)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(160.0 / 360.0, 0.65, 0.48, 0.34)
                    } else {
                        hsla(160.0 / 360.0, 0.72, 0.38, 0.28)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(156.0 / 360.0, 0.72, 0.60, 1.0)
                    } else {
                        hsla(160.0 / 360.0, 0.85, 0.28, 1.0)
                    }),
                )),
                "command" if hit.is_system_setting => Some((
                    i18n::t_str("search.badgeSetting"),
                    pal.accent_soft,
                    pal.accent_border,
                    pal.accent_text,
                )),
                "command" => Some((
                    i18n::t_str("search.badgeCommand"),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(38.0 / 360.0, 0.90, 0.50, 0.18)
                    } else {
                        hsla(38.0 / 360.0, 0.92, 0.50, 0.13)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(38.0 / 360.0, 0.90, 0.55, 0.34)
                    } else {
                        hsla(38.0 / 360.0, 0.88, 0.44, 0.30)
                    }),
                    crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
                        hsla(42.0 / 360.0, 0.96, 0.64, 1.0)
                    } else {
                        hsla(32.0 / 360.0, 0.92, 0.36, 1.0)
                    }),
                )),
                "bookmark" => Some((
                    hit.browser_source
                        .clone()
                        .unwrap_or_else(|| i18n::t_str("search.catBookmarks")),
                    pal.accent_soft,
                    pal.accent_border,
                    pal.accent_text,
                )),
                _ => None,
            };

        let even_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.015)
        } else {
            hsla(0.0, 0.0, 0.0, 0.018)
        };
        let hover_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.044)
        } else {
            hsla(0.0, 0.0, 0.0, 0.032)
        };
        let selected_bg = hex_alpha(pal.accent_hex, if pal.dark { 0x24 } else { 0x13 });
        let selected_border = hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x36 });
        let row_bg = if selected {
            selected_bg
        } else if is_even {
            even_bg
        } else {
            gpui_kit::transparent_black()
        };

        let snippet_box_bg = if pal.dark {
            hsla(0.0, 0.0, 0.0, 0.28)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.10, 0.030)
        };
        let snippet_box_border = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.075)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.10, 0.068)
        };
        let dash_color = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.28)
        } else {
            hsla(0.0, 0.0, 0.0, 0.28)
        };

        let folder_scope_ref = self.folder_scope.as_deref();

        let main_row = h_dir()
            .w_full()
            .h(px(base_row_h))
            .items_center()
            .children(columns.iter().enumerate().map(|(col_i, (col, col_w))| {
                let col_w = *col_w;
                let cell_inner_w = (col_w - 18.0).max(16.0);
                match col {
                    TableColId::Builtin(SearchColumn::Name) => {
                        let badge = badge_info.clone();
                        let reserved_badge_w = if badge.is_some() { 48.0 } else { 0.0 }
                            + if !run_count_col_visible && hit.run_count > 0 { 36.0 } else { 0.0 };
                        let name_avail_w =
                            (col_w - 21.0 - icon_box_px - 9.0 - reserved_badge_w).max(24.0);
                        let name_inner = div()
                            .w_full()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(name_font_px))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(render_highlighted_text(hit.name.clone(), keywords, pal));
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .pl(px(11.0))
                            .pr(px(10.0))
                            .gap(px(9.0))
                            .items_center()
                            .child(self.render_hit_icon(hit, icon_box_px, icon_svg_px, pal))
                            .child(if editing {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px((base_row_h - 4.0).max(20.0)))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(pal.accent)
                                    .bg(pal.surface_bg)
                                    .cursor_text()
                                    .overflow_hidden()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                    .child(super::Input::new(&self.rename_input).appearance(false))
                                    .into_any_element()
                            } else {
                                wrap_truncated_cell_tooltip(
                                    SharedString::from(format!("sc-{idx}-name")),
                                    hit.name.clone(),
                                    name_avail_w,
                                    name_font_px,
                                    name_inner,
                                ).into_any_element()
                            })
                            .when_some(badge, |r, (tag, bbg, bbd, bfg)| {
                                r.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.5))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(bbg)
                                        .border_1()
                                        .border_color(bbd)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(bfg)
                                        .child(tag),
                                )
                            })
                            .when(!run_count_col_visible && hit.run_count > 0, |r| {
                                r.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(&format!("×{}", hit.run_count))),
                                )
                            })
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Path) => {
                        let is_localized_source = hit.result_type == "app"
                            && hit.path.to_ascii_lowercase().starts_with("shell:appsfolder\\");
                        let display_dir = if hit.result_type == "command" {
                            hit.command_hint
                                .clone()
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| hit.path.clone())
                        } else if hit.result_type == "bookmark" {
                            hit.path.clone()
                        } else if is_localized_source {
                            i18n::t_str("search.windowsAppSource")
                        } else if let Some(scope) = folder_scope_ref {
                            format_relative_dir_in_scope(&hit.parent_dir, Some(scope))
                        } else {
                            hit.parent_dir.clone()
                        };
                        let empty_dir = display_dir.is_empty();
                        let dir_tip = if !empty_dir && !is_localized_source {
                            ltr_isolate(&display_dir).to_string()
                        } else {
                            display_dir.clone()
                        };
                        let dir_rendered = if !empty_dir && !is_localized_source && rtl {
                            ltr_isolate(&display_dir).to_string()
                        } else {
                            display_dir
                        };
                        let dir_inner = div()
                            .w_full()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if empty_dir {
                                dash_color
                            } else if selected {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            })
                            .truncate()
                            .child(if empty_dir {
                                div().child("—").into_any_element()
                            } else {
                                render_highlighted_text(dir_rendered, keywords, pal)
                                    .into_any_element()
                            });
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(wrap_truncated_cell_tooltip(
                                SharedString::from(format!("sc-{idx}-path")),
                                if empty_dir { String::new() } else { dir_tip },
                                cell_inner_w,
                                12.5,
                                dir_inner,
                            ))
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Size) => {
                        let size_txt = format_table_size(hit);
                        let is_empty = size_txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(&size_txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-size")),
                                    disp,
                                    cell_inner_w,
                                    12.3,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::RunCount) => {
                        let count_txt = format_table_run_count(hit);
                        let has_runs = hit.run_count > 0;
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(if has_runs {
                                div()
                                    .px(px(6.5))
                                    .py(px(0.5))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(ltr_isolate(&count_txt))
                                    .into_any_element()
                            } else {
                                div()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(dash_color)
                                    .child("—")
                                    .into_any_element()
                            })
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateModified) => {
                        let txt = &hit.modified_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-dm")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_secondary
                                    } else {
                                        pal.text_muted
                                    },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateCreated) => {
                        let txt = &hit.created_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-dc")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_secondary
                                    } else {
                                        pal.text_muted
                                    },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::DateAccessed) => {
                        let txt = &hit.accessed_label;
                        let is_empty = txt.is_empty() || txt == "—";
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .justify_end()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-da")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_muted },
                                )
                                .font_family(mono_font.clone())
                                .text_end_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Extension) => {
                        let ext = format_table_extension(hit);
                        let is_empty = ext.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(ext).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-ext")),
                                    disp,
                                    cell_inner_w,
                                    12.0,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .font_family(mono_font.clone())
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Type) => {
                        let txt = resolve_any_column_text(col, hit, &self.prop_cache);
                        let is_empty = txt.is_empty();
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-type")),
                                    if is_empty { "—".to_string() } else { txt },
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_secondary },
                                )
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Attributes) => {
                        let attr_txt = format_file_attributes_mask(hit.attributes, hit.is_dir);
                        let is_empty = attr_txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else {
                            ltr_isolate(&attr_txt).to_string()
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-attr")),
                                    disp,
                                    cell_inner_w,
                                    12.0,
                                    FontWeight::MEDIUM,
                                    if is_empty { dash_color } else { pal.text_muted },
                                )
                                .font_family(mono_font.clone())
                                .text_start_dir(),
                            )
                            .into_any_element()
                    }
                    TableColId::Builtin(SearchColumn::Snippet) => {
                        let snip_opt = hit.snippets.first().cloned();
                        let extra_cnt = hit.snippets.len().saturating_sub(1);
                        let snip_avail_w = (col_w - 64.0).max(24.0);
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .gap(px(6.0))
                            .items_center()
                            .when_some(snip_opt, |cell, snip| {
                                let snip_tip = format!("L{}: {}", snip.line_number, snip.line_content.trim());
                                let snip_inner = div()
                                    .w_full()
                                    .min_w_0()
                                    .text_start_dir()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(render_snippet_highlighted_text(
                                        snip.line_content,
                                        keywords,
                                        pal,
                                    ));
                                cell.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .font_family(mono_font.clone())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(&format!("L{}", snip.line_number))),
                                )
                                .child(wrap_truncated_cell_tooltip(
                                    SharedString::from(format!("sc-{idx}-snip")),
                                    snip_tip,
                                    snip_avail_w,
                                    12.0,
                                    snip_inner,
                                ))
                                .when(extra_cnt > 0, |r| {
                                    r.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(ltr_isolate(&format!("+{extra_cnt}"))),
                                    )
                                })
                            })
                            .into_any_element()
                    }
                    TableColId::Extended(_) => {
                        let txt = resolve_any_column_text(col, hit, &self.prop_cache);
                        let is_empty = txt.is_empty();
                        let disp = if is_empty {
                            "—".to_string()
                        } else if col.is_mono() {
                            ltr_isolate(&txt).to_string()
                        } else {
                            txt
                        };
                        h_dir()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .min_w_0()
                            .px(px(9.0))
                            .items_center()
                            .when(col.align_right(), |el| el.justify_end())
                            .child(
                                auto_tooltip_cell_text(
                                    SharedString::from(format!("sc-{idx}-ext-{col_i}")),
                                    disp,
                                    cell_inner_w,
                                    12.2,
                                    FontWeight::MEDIUM,
                                    if is_empty {
                                        dash_color
                                    } else if selected {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    },
                                )
                                .when(col.is_mono(), |el| el.font_family(mono_font.clone()))
                                .when(col.align_right(), |el| el.text_end_dir())
                                .when(!col.align_right(), |el| el.text_start_dir()),
                            )
                            .into_any_element()
                    }
                }
            }))
            .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0());

        // ── 旧版图 2 灵魂复刻：独立圆角浅灰全文代码块卡片（完整展开 1~5 条命中行 + L{n} 单行点击复制 + 琥珀荧光高亮）──
        let snippets_card = if has_snippets {
            let snips = hit.snippets.iter().take(5).cloned().collect::<Vec<_>>();
            Some(
                v_flex()
                    .when(!rtl, |d| d.ml(px(34.0)).mr(px(14.0)))
                    .when(rtl, |d| d.mr(px(34.0)).ml(px(14.0)))
                    .mt(px(3.0))
                    .mb(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .gap(px(3.0))
                    .rounded(px(6.0))
                    .bg(snippet_box_bg)
                    .border_1()
                    .border_color(snippet_box_border)
                    .children(snips.into_iter().enumerate().map(|(si, snip)| {
                        let line_num = snip.line_number;
                        let copy_text = snip.line_content.trim().to_string();
                        h_dir()
                            .w_full()
                            .h(px(22.0))
                            .gap(px(8.0))
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .id(SharedString::from(format!("snip-cp-{idx}-{si}")))
                                    .flex_shrink_0()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.accent_soft)
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.accent).text_color(gpui_kit::white()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ));
                                        this.action_notice = Some(i18n::tr_zh_fmt_str(
                                            "已复制第 {{line}} 行命中内容",
                                            &[("line", &format!("L{line_num}"))],
                                        ));
                                        cx.notify();
                                    }))
                                    .child(ltr_isolate(&format!("L{line_num}"))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(render_snippet_highlighted_text(
                                        snip.line_content,
                                        keywords,
                                        pal,
                                    )),
                            )
                    })),
            )
        } else {
            None
        };

        div()
            .id(SharedString::from(format!("res-row-{idx}")))
            .w_full()
            .px(px(6.0))
            .flex_shrink_0()
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .rounded(px(8.0))
                    .bg(row_bg)
                    .border_1()
                    .border_color(if selected {
                        selected_border
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(hover_bg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.results_focus, cx);
                            this.select_file_row(idx, ev.modifiers.control, ev.modifiers.shift);
                            this.context_menu = None;
                            this.column_menu = None;
                            this.cat_context_menu = None;
                            if ev.click_count >= 2 && !ev.modifiers.control && !ev.modifiers.shift {
                                if let Some(h) = this.hit_cloned(idx) {
                                    this.open_hit(h, false, window, cx);
                                }
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if !this.hit_at(idx).is_some_and(|hit| this.selection.contains(idx, hit)) {
                                this.selection = super::batch::Selection::default();
                            }
                            this.selected_idx = Some(idx);
                            this.column_menu = None;
                            this.cat_context_menu = None;
                            this.open_context_menu_for_hit(idx, ev, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    // 选中态逻辑起始侧居中 3px 主题色强调竖条
                    .when(selected, |el| {
                        el.child(
                            div()
                                .absolute()
                                .when(!rtl, |d| d.left(px(3.0)))
                                .when(rtl, |d| d.right(px(3.0)))
                                .top(px(7.0))
                                .bottom(px(7.0))
                                .w(px(3.0))
                                .rounded(px(99.0))
                                .bg(pal.accent),
                        )
                    })
                    .child(main_row)
                    .when_some(snippets_card, |c, card| c.child(card)),
            )
    }

    /// 渲染 Everything + Spotlight 旗舰级多列表格（物理双轴隔离 + 贴窗最右缘 14px 4 态自适应微晶滚动条）
    pub(super) fn render_results_table(
        &mut self,
        layout: &ResolvedColumnLayout,
        available_table_w: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let keywords = self.highlight_keywords.clone();
        let total_rows = self.total_row_count();
        let base_row_h = row_height_for_density(self.settings.density);
        let name_font_px = match self.settings.density {
            "compact" => 13.0f32,
            "comfortable" => 14.2f32,
            _ => 13.5f32,
        };
        let (icon_box_px, icon_svg_px) = match self.settings.density {
            "compact" => (18.0f32, 13.0f32),
            "comfortable" => (22.0f32, 15.0f32),
            _ => (20.0f32, 14.0f32),
        };
        let snippet_col_visible = self.columns_config.is_visible(SearchColumn::Snippet);
        let show_snippets_block = self.settings.show_inline_snippets && !snippet_col_visible;
        let run_count_col_visible = self.columns_config.is_visible(SearchColumn::RunCount);
        let mono_font = cached_mono_font_family();

        let active_drag_col = self.column_resize_drag.as_ref().map(|d| d.col.clone());
        let active_reorder = self.column_reorder_drag.as_ref().filter(|d| d.active);
        let active_reorder_col = active_reorder.map(|d| d.col.clone());
        let active_reorder_insert_x = active_reorder.and_then(|d| {
            if d.target_slot == d.from_index || d.target_slot == d.from_index + 1 {
                None
            } else {
                d.col_edges.get(d.target_slot).copied()
            }
        });

        let has_var_snippets = !self.viewport.active
            && show_snippets_block
            && self.results.iter().any(|h| !h.snippets.is_empty());

        // 受控横向偏移夹紧（0 `.overflow_x_scroll()`，绝不劫持垂直滚轮！）
        let max_hscroll = (layout.table_total_width - available_table_w).max(0.0);
        self.last_available_table_w = available_table_w;
        self.last_max_hscroll_px = max_hscroll;
        if max_hscroll <= 1.0 {
            self.hscroll_px = 0.0;
        } else {
            self.hscroll_px = self.hscroll_px.clamp(0.0, max_hscroll);
        }
        if self.inline_rename.is_some() {
            let name_start: f32 = layout.columns.iter()
                .take_while(|(col, _)| !col.is_required())
                .map(|(_, width)| *width)
                .sum();
            self.hscroll_px = name_start.min(max_hscroll);
        }
        let cur_hscroll = self.hscroll_px;
        let show_hscroll_bar = max_hscroll > 1.5;

        let header_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.018)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.97, 1.0)
        };
        let sep_line_col = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.08)
        } else {
            hsla(240.0 / 360.0, 0.06, 0.12, 0.085)
        };

        let mut divider_positions: Vec<(TableColId, f32)> =
            Vec::with_capacity(layout.columns.len());
        let mut acc_x = 6.0f32;
        for (col, col_w) in &layout.columns {
            acc_x += *col_w;
            divider_positions.push((col.clone(), acc_x));
        }
        let active_guide_x = active_drag_col.as_ref().and_then(|dc| {
            divider_positions
                .iter()
                .find(|(c, _)| c == dc)
                .map(|(_, x)| *x)
        });

        // ── 1. 轻盈吸顶表头（5px 死区点击 3 态排序 / 拖动重排 + 12px 跨缝列宽手柄 + 贴逻辑末端列设置钮，支持 RTL）──
        let rtl = is_rtl();
        let content_w = layout.table_total_width.max(available_table_w);
        let header_inner = div()
            .id("search-table-header-inner")
            .relative()
            .w(px(content_w))
            .h_full()
            .when(!rtl, |d| d.ml(px(-cur_hscroll)))
            .when(rtl, |d| d.mr(px(-cur_hscroll)))
            .child(
                h_dir()
                    .size_full()
                    .when(!rtl, |d| d.pl(px(6.0)))
                    .when(rtl, |d| d.pr(px(6.0)))
                    .items_center()
                    .children(layout.columns.iter().map(|(col, col_w)| {
                        let col = col.clone();
                        let col_w = *col_w;
                        let sort_field_id = col.sort_field_id();
                        let is_sorted = sort_field_id
                            .as_deref()
                            .map(|sf| self.settings.sort_field == sf)
                            .unwrap_or(false);
                        let sort_asc = self.settings.sort_direction == "asc";
                        let is_reordering_this = active_reorder_col.as_ref() == Some(&col);
                        let col_for_left = col.clone();
                        let col_for_right = col.clone();

                        div()
                            .relative()
                            .w(px(col_w))
                            .h_full()
                            .flex_shrink_0()
                            .when(is_reordering_this, |el| {
                                el.opacity(0.36).bg(hex_alpha(
                                    pal.accent_hex,
                                    if pal.dark { 0x1E } else { 0x12 },
                                ))
                            })
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("col-hdr-{}", col.id_str())))
                                    .size_full()
                                    .pl(px(if col == TableColId::Builtin(SearchColumn::Name) {
                                        11.0
                                    } else {
                                        9.0
                                    }))
                                    .pr(px(10.0))
                                    .gap(px(4.0))
                                    .items_center()
                                    .when(col.align_right(), |el| el.justify_end())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            if this.column_resize_drag.is_some() {
                                                return;
                                            }
                                            cx.stop_propagation();
                                            this.begin_column_reorder_candidate(
                                                col_for_left.clone(),
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                cx,
                                            );
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                            this.open_column_menu_at(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                Some(col_for_right.clone()),
                                                window,
                                                cx,
                                            );
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .when(col.align_right(), |d| d.text_end_dir())
                                            .when(!col.align_right(), |d| d.text_start_dir())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_sorted {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(col.label_zh()),
                                    )
                                    .when(is_sorted, |el| {
                                        el.child(
                                            div().flex_shrink_0().child(
                                                lucide_svg(
                                                    if sort_asc { "chevron-up" } else { "chevron-down" },
                                                    12.0,
                                                )
                                                .text_color(pal.accent_text),
                                            ),
                                        )
                                    }),
                            )
                    }))
                    .child(div().w(px(COLUMN_SETTINGS_BTN_W)).h_full().flex_shrink_0()),
            )
            .children(divider_positions.into_iter().map(|(col, right_x)| {
                let is_dragging_this = active_drag_col.as_ref() == Some(&col);
                let col_for_drag = col.clone();
                let handle_left = if rtl {
                    (content_w - right_x - 6.0).max(0.0)
                } else {
                    (right_x - 6.0).max(0.0)
                };
                div()
                    .id(SharedString::from(format!("col-resize-{}", col.id_str())))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(handle_left))
                    .w(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_col_resize()
                    .hover(|s| {
                        s.bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0x26 } else { 0x16 },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                this.auto_fit_single_column(col_for_drag.clone(), cx);
                            } else {
                                this.begin_column_resize(
                                    col_for_drag.clone(),
                                    f32::from(ev.position.x),
                                    cx,
                                );
                            }
                        }),
                    )
                    .child(
                        div()
                            .w(px(if is_dragging_this { 2.0 } else { 1.0 }))
                            .h(px(if is_dragging_this {
                                TABLE_HEADER_HEIGHT - 6.0
                            } else {
                                13.0
                            }))
                            .rounded(px(99.0))
                            .bg(if is_dragging_this {
                                pal.accent
                            } else {
                                sep_line_col
                            }),
                    )
            }))
            .when_some(active_reorder_insert_x, |hdr, ix| {
                let vis_ix = if rtl {
                    (content_w - ix).max(0.0)
                } else {
                    ix
                };
                hdr.child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .bottom(px(2.0))
                        .left(px((vis_ix - 1.25).max(0.0)))
                        .w(px(2.5))
                        .rounded(px(2.0))
                        .bg(pal.accent),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(1.0))
                        .left(px((vis_ix - 4.0).max(0.0)))
                        .size(px(8.0))
                        .rounded(px(99.0))
                        .bg(pal.accent),
                )
            });

        let header_bar = div()
            .id("search-table-header")
            .relative()
            .w_full()
            .h(px(TABLE_HEADER_HEIGHT))
            .flex()
            .when(rtl, |d| d.justify_end())
            .flex_shrink_0()
            .overflow_hidden()
            .bg(header_bg)
            .border_b_1()
            .border_color(pal.border_hairline)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.open_column_menu_at(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        None,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(header_inner)
            // 表头逻辑末端常驻列设置按钮（紧邻 14px 滚动槽，LTR 在右、RTL 在左）
            .child(
                div()
                    .id("col-hdr-settings-btn")
                    .absolute()
                    .top_0()
                    .when(!rtl, |d| d.right_0().border_l_1())
                    .when(rtl, |d| d.left_0().border_r_1())
                    .w(px(COLUMN_SETTINGS_BTN_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if self.column_menu.is_some() {
                        pal.control_active
                    } else {
                        header_bg
                    })
                    .border_color(pal.border_hairline)
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.column_menu.is_some() {
                                this.column_menu = None;
                                cx.notify();
                            } else {
                                let menu_x = if rtl {
                                    f32::from(ev.position.x) + 4.0
                                } else {
                                    f32::from(ev.position.x) - 236.0
                                };
                                this.open_column_menu_at(
                                    menu_x,
                                    f32::from(ev.position.y) + 14.0,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .child(
                        lucide_svg("sliders-horizontal", 12.5).text_color(
                            if self.column_menu.is_some() {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            },
                        ),
                    ),
            );

        // ── 2. 统一纵滚计算（物理轨道唯一事实源：严禁重复扣减 HSCROLL_GUTTER_H，与右侧轨道 0.00px 对齐）──
        let body_vp_h = self.effective_vscroll_track_height();
        let row_stride = table_row_stride(self.settings.density);

        let (
            vis_range,
            sub_top_px,
            v_scrollable,
            v_thumb_h,
            v_thumb_top,
            v_max_scroll,
            v_display_first_row,
        ) = if has_var_snippets {
            let mut prefix = Vec::with_capacity(self.results.len() + 1);
            let mut acc = 0.0f64;
            prefix.push(0.0);
            for h in &self.results {
                acc += (row_stride + snippet_card_extra_height(h.snippets.len())) as f64;
                prefix.push(acc);
            }
            let vm = compute_var_vscroll_metrics(&prefix, body_vp_h, self.var_vscroll_px);
            self.var_vscroll_px = vm.clamped_px;
            self.last_var_prefix_tops = prefix;
            (
                vm.first_row..vm.visible_end,
                vm.sub_top_px,
                vm.scrollable,
                vm.thumb_h,
                vm.thumb_top,
                vm.max_scroll_px,
                vm.first_row,
            )
        } else {
            self.last_var_prefix_tops.clear();
            let vm = compute_vscroll_metrics(total_rows, body_vp_h, row_stride, self.vscroll_row_pos);
            self.vscroll_row_pos = vm.clamped_pos;
            (
                vm.first_row..vm.visible_end,
                vm.sub_row_px,
                vm.scrollable,
                vm.thumb_h,
                vm.thumb_top,
                vm.max_top_row,
                vm.first_row,
            )
        };

        if self.inline_rename.as_ref().is_some_and(|edit| !vis_range.contains(&edit.row) && !edit.saving) {
            self.inline_rename = None;
            self.restore_query_focus = true;
            cx.notify();
        }
        self.ensure_viewport_pages_loaded(vis_range.clone(), cx);
        // 高速拖拽滚动条期间跳过过路行的原生 Shell 图标与扩展属性 IPC 预取，稳住 120fps 0 卡顿，松手即补全！
        if self.vscroll_drag.is_none() {
            self.prefetch_native_icons_for_range(vis_range.clone(), cx);
            self.prefetch_extended_properties_for_range(vis_range.clone(), cx);
        }

        let mut rendered_rows = Vec::with_capacity(vis_range.len());
        for idx in vis_range {
            if let Some(hit) = self.hit_cloned(idx) {
                rendered_rows.push(
                    self.render_single_table_row(
                        idx,
                        &hit,
                        &layout.columns,
                        base_row_h,
                        name_font_px,
                        icon_box_px,
                        icon_svg_px,
                        show_snippets_block,
                        run_count_col_visible,
                        &keywords,
                        &mono_font,
                        pal,
                        cx,
                    )
                    .into_any_element(),
                );
            } else {
                rendered_rows.push(
                    self.render_skeleton_table_row(idx, &layout.columns, base_row_h, pal)
                        .into_any_element(),
                );
            }
        }

        let measured_h_slot = self.measured_table_h.clone();
        let measured_x_slot = self.measured_table_x.clone();
        let measured_y_slot = self.measured_table_y.clone();
        let measured_vtrack_y_slot = self.measured_vtrack_y.clone();
        let measured_vtrack_h_slot = self.measured_vtrack_h.clone();
        let measured_vtrack_h_body_sync = self.measured_vtrack_h.clone();
        let measured_htrack_x_slot = self.measured_htrack_x.clone();
        let measured_htrack_w_slot = self.measured_htrack_w.clone();

        // ── 3. 表体视口：严格物理双轴滚轮隔离（垂直滚轮 100% 锁死 Y 轴 + stop_propagation）──
        let body_viewport = div()
            .id("search-results-vviewport")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .when(rtl, |d| d.items_end())
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.table_body_hovered != *hovered {
                    this.table_body_hovered = *hovered;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                // 严禁任何滚轮事件泄漏冒泡至父层引发误横滚
                cx.stop_propagation();
                let (raw_dx, raw_dy): (f64, f64) = match ev.delta {
                    ScrollDelta::Lines(pt) => ((pt.x as f64) * 36.0, (pt.y as f64) * 3.0),
                    ScrollDelta::Pixels(pt) => (
                        f32::from(pt.x) as f64,
                        (f32::from(pt.y) as f64) / (row_stride as f64),
                    ),
                };

                // 仅 Shift+滚轮 或 触摸板/倾斜滚轮原生水平分量大于垂直分量时才横向滚动
                let wants_horizontal = ev.modifiers.shift
                    || (raw_dx.abs() > 0.1
                        && match ev.delta {
                            ScrollDelta::Lines(pt) => pt.x.abs() > pt.y.abs(),
                            ScrollDelta::Pixels(pt) => {
                                f32::from(pt.x).abs() > f32::from(pt.y).abs()
                            }
                        });

                if wants_horizontal {
                    if max_hscroll > 1.0 {
                        let step_px = if ev.modifiers.shift && raw_dx.abs() < 0.1 {
                            -(raw_dy as f32) * 42.0
                        } else {
                            -(raw_dx as f32)
                        };
                        let next_x = (this.hscroll_px + step_px).clamp(0.0, max_hscroll);
                        if (next_x - this.hscroll_px).abs() >= 0.5 {
                            this.hscroll_px = next_x;
                            cx.notify();
                        }
                    }
                    return;
                }

                // 默认垂直滚轮 100% 只驱动纵向滚动（即使触顶/触底也绝不横滚 1px！）
                if raw_dy.abs() > 1e-6 {
                    if has_var_snippets {
                        let dy_px = match ev.delta {
                            ScrollDelta::Lines(pt) => -(pt.y as f64) * (row_stride as f64) * 2.5,
                            ScrollDelta::Pixels(pt) => -(f32::from(pt.y) as f64),
                        };
                        let next = (this.var_vscroll_px + dy_px).clamp(0.0, v_max_scroll);
                        if (next - this.var_vscroll_px).abs() >= 0.5 {
                            this.var_vscroll_px = next;
                            cx.notify();
                        }
                    } else {
                        let next = (this.vscroll_row_pos - raw_dy).clamp(0.0, v_max_scroll);
                        if (next - this.vscroll_row_pos).abs() > 1e-4 {
                            this.vscroll_row_pos = next;
                            cx.notify();
                        }
                    }
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let h: f32 = bounds.size.height.into();
                        if h.is_finite() && h >= 48.0 {
                            let prev = f32::from_bits(measured_h_slot.load(AtomicOrdering::Relaxed));
                            if (h - prev).abs() >= 1.0 {
                                measured_h_slot.store(h.to_bits(), AtomicOrdering::Relaxed);
                                // 若轨道高度尚为 0，先同步一次并立刻刷新下一帧，杜绝窗口拉伸/F11/横幅变动后滑块悬空
                                if f32::from_bits(
                                    measured_vtrack_h_body_sync.load(AtomicOrdering::Relaxed),
                                ) < 48.0
                                {
                                    measured_vtrack_h_body_sync
                                        .store(h.to_bits(), AtomicOrdering::Relaxed);
                                }
                                window.refresh();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                v_flex()
                    .w(px(content_w))
                    .when(!rtl, |d| d.ml(px(-cur_hscroll)))
                    .when(rtl, |d| d.mr(px(-cur_hscroll)))
                    .mt(px(-sub_top_px))
                    .py(px(TABLE_BODY_PAD_Y))
                    .gap(px(2.0))
                    .children(rendered_rows),
            )
            .when_some(active_guide_x, |el, gx| {
                let guide_x = if rtl {
                    (available_table_w - (gx - cur_hscroll) - 0.75).max(0.0)
                } else {
                    (gx - cur_hscroll - 0.75).max(0.0)
                };
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(guide_x))
                        .w(px(1.5))
                        .bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0xB0 } else { 0x88 },
                        )),
                )
            })
            .when_some(active_reorder_insert_x, |el, ix| {
                let ins_x = if rtl {
                    (available_table_w - (ix - cur_hscroll) - 1.0).max(0.0)
                } else {
                    (ix - cur_hscroll - 1.0).max(0.0)
                };
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(ins_x))
                        .w(px(2.0))
                        .bg(hex_alpha(
                            pal.accent_hex,
                            if pal.dark { 0x88 } else { 0x66 },
                        )),
                )
            });

        // ── 4. 底部受控横向微晶胶囊滚动条（全高 12px 命中热区 + 点击直达连拖 + 静默 4px -> 悬停/拖拽 9px）──
        let is_dragging_hscroll = self.hscroll_drag.is_some();
        let h_thumb_bar = if show_hscroll_bar {
            let measured_hw = f32::from_bits(self.measured_htrack_w.load(AtomicOrdering::Relaxed));
            let track_w = if measured_hw.is_finite() && measured_hw >= 80.0 {
                measured_hw
            } else {
                available_table_w.max(120.0)
            };
            let h_thumb_w = ((track_w / layout.table_total_width.max(track_w)) * track_w)
                .clamp(36.0, track_w);
            let h_travel = (track_w - h_thumb_w).max(0.0);
            let h_thumb_left = if max_hscroll > 0.0 && h_travel > 0.0 {
                (cur_hscroll / max_hscroll) * h_travel
            } else {
                0.0
            };
            let h_bar_thick = if is_dragging_hscroll {
                9.0f32
            } else if self.hscroll_gutter_hovered {
                8.0f32
            } else {
                4.0f32
            };
            let h_bg = if is_dragging_hscroll {
                pal.accent
            } else if self.hscroll_gutter_hovered {
                if pal.dark { hsla(0.0, 0.0, 1.0, 0.42) } else { hsla(0.0, 0.0, 0.0, 0.36) }
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.20)
            } else {
                hsla(0.0, 0.0, 0.0, 0.16)
            };

            Some(
                div()
                    .id("search-hscroll-track")
                    .relative()
                    .w_full()
                    .h(px(HSCROLL_GUTTER_H))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(if self.hscroll_gutter_hovered || is_dragging_hscroll {
                        pal.border_hairline
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.hscroll_gutter_hovered != *hovered {
                            this.hscroll_gutter_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let measured_hx =
                                f32::from_bits(this.measured_htrack_x.load(AtomicOrdering::Relaxed));
                            let ox = if measured_hx.is_finite() && measured_hx > 0.0 {
                                measured_hx
                            } else {
                                f32::from_bits(this.measured_table_x.load(AtomicOrdering::Relaxed))
                            };
                            let grab = h_thumb_w * 0.5;
                            let ratio = compute_abs_scroll_ratio(
                                f32::from(ev.position.x),
                                ox,
                                track_w,
                                h_thumb_w,
                                grab,
                            );
                            this.hscroll_px = ((ratio as f32) * max_hscroll).clamp(0.0, max_hscroll);
                            this.hscroll_drag = Some(HScrollDrag { grab_offset: grab });
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let hx: f32 = bounds.origin.x.into();
                                let hw: f32 = bounds.size.width.into();
                                if hx.is_finite() {
                                    measured_htrack_x_slot.store(hx.to_bits(), AtomicOrdering::Relaxed);
                                }
                                if hw.is_finite() && hw >= 80.0 {
                                    let prev = f32::from_bits(
                                        measured_htrack_w_slot.load(AtomicOrdering::Relaxed),
                                    );
                                    if (hw - prev).abs() >= 1.0 {
                                        measured_htrack_w_slot
                                            .store(hw.to_bits(), AtomicOrdering::Relaxed);
                                        window.refresh();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        // 全高 12px 透明命中热区（内部垂直居中渲染微晶胶囊，彻底杜绝抓偏）
                        div()
                            .id("search-hscroll-thumb")
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(px(h_thumb_left))
                            .w(px(h_thumb_w))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let measured_hx = f32::from_bits(
                                        this.measured_htrack_x.load(AtomicOrdering::Relaxed),
                                    );
                                    let ox = if measured_hx.is_finite() && measured_hx > 0.0 {
                                        measured_hx
                                    } else {
                                        f32::from_bits(
                                            this.measured_table_x.load(AtomicOrdering::Relaxed),
                                        )
                                    };
                                    let grab = (f32::from(ev.position.x) - (ox + h_thumb_left))
                                        .clamp(0.0, h_thumb_w);
                                    this.hscroll_drag = Some(HScrollDrag { grab_offset: grab });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(h_bar_thick))
                                    .rounded(px(99.0))
                                    .bg(h_bg),
                            ),
                    ),
            )
        } else {
            None
        };

        // ── 5. 贴窗最右缘 14px 专属槽：4 态自适应微晶胶囊纵向滚动条（永远 0 压字 + 0 悬空 + 全宽 14px 热区！）──
        //   State 0 静默/滚轮滚动: 4px 轻透细丝（命中热区恒定 14px 全槽宽）
        //   State 1 鼠标在列表区:  6px 轻唤醒胶囊
        //   State 2 鼠标悬停滚槽: 11px 饱满易抓大胶囊
        //   State 3 按住拖拽滑块: 12px 主题色胶囊 + 实时 `#行号 / 总数` 定位气泡
        let is_dragging_vscroll = self.vscroll_drag.is_some();
        let (v_capsule_w, v_thumb_color) = if is_dragging_vscroll {
            (12.0f32, pal.accent)
        } else if self.vscroll_gutter_hovered {
            (
                11.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.44)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.38)
                },
            )
        } else if self.table_body_hovered {
            (
                6.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.24)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.20)
                },
            )
        } else {
            (
                4.0f32,
                if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.14)
                } else {
                    hsla(0.0, 0.0, 0.0, 0.12)
                },
            )
        };

        let right_scrollbar_gutter = v_flex()
            .w(px(SCROLLBAR_GUTTER_W))
            .h_full()
            .flex_shrink_0()
            // 顶部对齐表头高度，视觉连续无断差
            .child(
                div()
                    .w_full()
                    .h(px(TABLE_HEADER_HEIGHT))
                    .flex_shrink_0()
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline),
            )
            .child(
                div()
                    .id("search-vscroll-track")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(if self.vscroll_gutter_hovered || is_dragging_vscroll {
                        if pal.dark {
                            hsla(0.0, 0.0, 1.0, 0.03)
                        } else {
                            hsla(0.0, 0.0, 0.0, 0.024)
                        }
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.vscroll_gutter_hovered != *hovered {
                            this.vscroll_gutter_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    // 物理实测轨道几何作为唯一事实源（窗口拉伸/F11/横幅显隐瞬间 window.refresh() 对齐，永不悬空）
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let ty: f32 = bounds.origin.y.into();
                                let th: f32 = bounds.size.height.into();
                                if ty.is_finite() {
                                    measured_vtrack_y_slot
                                        .store(ty.to_bits(), AtomicOrdering::Relaxed);
                                }
                                if th.is_finite() && th >= 48.0 {
                                    let prev = f32::from_bits(
                                        measured_vtrack_h_slot.load(AtomicOrdering::Relaxed),
                                    );
                                    if (th - prev).abs() >= 1.0 {
                                        measured_vtrack_h_slot
                                            .store(th.to_bits(), AtomicOrdering::Relaxed);
                                        window.refresh();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .when(v_scrollable, |track| {
                        track
                            // 轨道空白处按下左键：滑块中心瞬移到光标处并顺势无缝进入连续拖拽（指哪打哪、一拉即走）
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let measured_ty = f32::from_bits(
                                        this.measured_vtrack_y.load(AtomicOrdering::Relaxed),
                                    );
                                    let track_top = if measured_ty.is_finite() && measured_ty > 0.0 {
                                        measured_ty
                                    } else {
                                        f32::from_bits(
                                            this.measured_table_y.load(AtomicOrdering::Relaxed),
                                        ) + TABLE_HEADER_HEIGHT
                                    };
                                    let usable_origin = track_top + VSCROLL_TRACK_EDGE_PAD;
                                    let usable_track =
                                        (body_vp_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
                                    let grab = v_thumb_h * 0.5;
                                    let ratio = compute_abs_scroll_ratio(
                                        f32::from(ev.position.y),
                                        usable_origin,
                                        usable_track,
                                        v_thumb_h,
                                        grab,
                                    );
                                    let next_pos = (ratio * v_max_scroll).clamp(0.0, v_max_scroll);
                                    if has_var_snippets {
                                        this.var_vscroll_px = next_pos;
                                    } else {
                                        this.vscroll_row_pos = next_pos;
                                    }
                                    this.vscroll_drag = Some(VScrollDrag {
                                        grab_offset: grab,
                                        is_var_height: has_var_snippets,
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                // 全宽 14px 透明命中热区（内部居中渲染 4/6/11/12px 精致微晶胶囊，绝不抓偏！）
                                div()
                                    .id("search-vscroll-thumb")
                                    .absolute()
                                    .left_0()
                                    .w_full()
                                    .top(px(v_thumb_top))
                                    .h(px(v_thumb_h))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let measured_ty = f32::from_bits(
                                                this.measured_vtrack_y.load(AtomicOrdering::Relaxed),
                                            );
                                            let track_top =
                                                if measured_ty.is_finite() && measured_ty > 0.0 {
                                                    measured_ty
                                                } else {
                                                    f32::from_bits(
                                                        this.measured_table_y
                                                            .load(AtomicOrdering::Relaxed),
                                                    ) + TABLE_HEADER_HEIGHT
                                                };
                                            let thumb_abs_top = track_top + v_thumb_top;
                                            let grab = (f32::from(ev.position.y) - thumb_abs_top)
                                                .clamp(0.0, v_thumb_h);
                                            this.vscroll_drag = Some(VScrollDrag {
                                                grab_offset: grab,
                                                is_var_height: has_var_snippets,
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(v_capsule_w))
                                            .h_full()
                                            .rounded(px(99.0))
                                            .bg(v_thumb_color),
                                    ),
                            )
                    }),
            )
            // 横向滚动条存在时在右下角补齐 12px 对齐角块，确保左表体与右轨道底边 0.00px 齐平
            .when(show_hscroll_bar, |col| {
                col.child(
                    div()
                        .w_full()
                        .h(px(HSCROLL_GUTTER_H))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(if self.hscroll_gutter_hovered || is_dragging_hscroll {
                            pal.border_hairline
                        } else {
                            gpui_kit::transparent_black()
                        }),
                )
            });

        // ── 6. 组合：主区（表头 + 表体 + 可选横滚槽）+ 贴窗逻辑末端 14px 专属滚动槽（LTR 在右，RTL 自动翻转至最左侧！）──
        h_dir()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        if ox.is_finite() {
                            measured_x_slot.store(ox.to_bits(), AtomicOrdering::Relaxed);
                        }
                        if oy.is_finite() {
                            measured_y_slot.store(oy.to_bits(), AtomicOrdering::Relaxed);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(header_bar)
                    .child(body_viewport)
                    .when_some(h_thumb_bar, |col, hbar| col.child(hbar)),
            )
            .child(right_scrollbar_gutter)
            // 百万行高速拖滑块时的实时行号浮标（RTL 时自动跟随左侧滚动条）
            .when(is_dragging_vscroll && total_rows > 1_000, |root| {
                let display_row = (v_display_first_row + 1).min(total_rows);
                let badge_top = (TABLE_HEADER_HEIGHT + v_thumb_top + v_thumb_h * 0.5 - 13.0)
                    .clamp(
                        TABLE_HEADER_HEIGHT + 4.0,
                        (TABLE_HEADER_HEIGHT + body_vp_h - 30.0).max(TABLE_HEADER_HEIGHT + 4.0),
                    );
                root.child(
                    div()
                        .absolute()
                        .top(px(badge_top))
                        .when(!rtl, |d| d.right(px(SCROLLBAR_GUTTER_W + 6.0)))
                        .when(rtl, |d| d.left(px(SCROLLBAR_GUTTER_W + 6.0)))
                        .h(px(24.0))
                        .px(px(9.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow(floating_shadows(pal.dark))
                        .flex()
                        .items_center()
                        .font_family(mono_font.clone())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(ltr_isolate(&format!(
                            "#{} / {}",
                            format_thousands_u64(display_row as u64),
                            format_thousands_u64(total_rows as u64)
                        ))),
                )
            })
    }

    /// 渲染表头右键 / 右端设置按钮弹出的完整列管理浮卡（含单列拟合/隐藏 + Tier1 勾选 + 最近使用 + 添加 48+ 属性列 + 管理列）
    pub(super) fn render_column_menu_overlay(
        &self,
        menu: &ColumnMenuState,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible_count = self.columns_config.visible.len();
        let target_col = menu.target_col.clone();
        let menu_max_h = (vp_h - menu.y - 12.0).clamp(200.0, 560.0);
        let recent_ext: Vec<TableColId> = self
            .columns_config
            .recent
            .iter()
            .filter(|c| matches!(c, TableColId::Extended(_)))
            .take(5)
            .cloned()
            .collect();

        div()
            .id("search-col-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.column_menu = None;
                    cx.notify();
                }),
            )
            .child(
                // 外层绝对定位外壳与内层 overflow_y_scrollbar 物理分层，确保右键列菜单精准落位光标处
                div()
                    .id("search-col-menu-card")
                    .absolute()
                    .left(px(menu.x))
                    .top(px(menu.y))
                    .w(px(268.0))
                    .max_h(px(menu_max_h))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        v_flex()
                            .w_full()
                            .max_h(px((menu_max_h - 2.0).max(160.0)))
                            .overflow_y_scrollbar()
                            .p(px(5.0))
                            .gap(px(2.0))
                            // 顶部标题与拖拽提示
                    .child(
                        v_flex()
                            .px(px(9.0))
                            .py(px(4.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("选择与管理列")),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt(
                                                "已显 {{count}} 列",
                                                &[("count", &visible_count.to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("拖拽表头可自由调序 · 双击分隔线拟合列宽")),
                            ),
                    )
                    // 针对当前右键列的快捷项（单列拟合 + 隐藏当前列）
                    .when_some(target_col, |card, tcol| {
                        let tlabel = tcol.label_zh();
                        let tcol_fit = tcol.clone();
                        let tcol_hide = tcol.clone();
                        let can_hide = !tcol.is_required();
                        card.child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .id("col-menu-fit-target")
                                    .w_full()
                                    .h(px(27.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(8.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.column_menu = None;
                                        this.auto_fit_single_column(tcol_fit.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg("maximize-2", 12.5).text_color(pal.text_secondary)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "自动调整「{{label}}」列宽",
                                                &[("label", &tlabel)],
                                            )),
                                    ),
                            )
                            .when(can_hide, |c2| {
                                c2.child(
                                    h_dir()
                                        .id("col-menu-hide-target")
                                        .w_full()
                                        .h(px(27.0))
                                        .px(px(9.0))
                                        .rounded(px(R_CONTROL))
                                        .gap(px(8.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.column_menu = None;
                                            if this.columns_config.hide_col(&tcol_hide) {
                                                this.columns_config.save_to_default_path();
                                                cx.notify();
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .child(lucide_svg("eye-off", 12.5).text_color(pal.text_secondary)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(i18n::tr_zh_fmt(
                                                    "隐藏「{{label}}」列",
                                                    &[("label", &tlabel)],
                                                )),
                                        ),
                                )
                            })
                    })
                    .child(flat_divider(pal))
                    // Tier 1 全部 11 个基础列快速勾选
                    .children(ALL_COLUMNS.iter().map(|&col| {
                        let sp = col.spec();
                        let cid = TableColId::Builtin(col);
                        let checked = self.columns_config.is_col_visible(&cid);
                        let required = sp.required;
                        h_dir()
                            .id(SharedString::from(format!("col-menu-item-{}", sp.id)))
                            .w_full()
                            .h(px(25.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .justify_between()
                            .when(!required, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_column_visibility(cid.clone(), cx);
                                    }))
                            })
                            .child(
                                h_dir()
                                    .flex_1()
                                    .gap(px(8.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .size(px(14.0))
                                            .rounded(px(4.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if checked {
                                                if required {
                                                    pal.control_track
                                                } else {
                                                    pal.accent_soft
                                                }
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if checked {
                                                if required {
                                                    pal.border_strong
                                                } else {
                                                    pal.accent_border
                                                }
                                            } else {
                                                pal.border_strong
                                            })
                                            .when(checked, |box_el| {
                                                box_el.child(
                                                    lucide_svg("check", 10.5).text_color(
                                                        if required {
                                                            pal.text_muted
                                                        } else {
                                                            pal.accent_text
                                                        },
                                                    ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if required {
                                                pal.text_muted
                                            } else {
                                                pal.text_primary
                                            })
                                            .truncate()
                                            .child(sp.label()),
                                    ),
                            )
                            .when(required, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("必选")),
                                )
                            })
                    }))
                    // 最近使用的扩展属性快捷开关
                    .when(!recent_ext.is_empty(), |card| {
                        card.child(flat_divider(pal))
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .px(px(9.0))
                                    .py(px(2.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("最近使用的扩展列")),
                            )
                            .children(recent_ext.into_iter().map(|rc| {
                                let checked = self.columns_config.is_col_visible(&rc);
                                let label = rc.label_zh();
                                let rid = rc.id_str().to_string();
                                h_dir()
                                    .id(SharedString::from(format!("col-menu-recent-{rid}")))
                                    .w_full()
                                    .h(px(25.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(8.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_column_visibility(rc.clone(), cx);
                                    }))
                                    .child(
                                        div().flex_shrink_0().child(
                                            lucide_svg(
                                                if checked { "check" } else { "plus" },
                                                11.5,
                                            )
                                            .text_color(if checked {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(label),
                                    )
                            }))
                    })
                    .child(flat_divider(pal))
                    // Tier 2 / Tier 3 属性选择器与列管理器弹窗入口
                    .child(
                        h_dir()
                            .id("col-menu-add-props")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_property_picker_modal(false, window, cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("plus", 13.0).text_color(pal.accent_text)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(i18n::tr_zh("添加属性列（48+ 媒体/EXIF/哈希）…")),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("col-menu-organize")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_column_manager_modal(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("columns-3", 13.0).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("管理表格列与顺序…")),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .id("col-menu-autofit-all")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_fit_all_columns(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("sliders-horizontal", 12.5).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("自动调整所有列宽（自适应）")),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("col-menu-reset-default")
                            .w_full()
                            .h(px(27.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_columns_to_default(cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("rotate-ccw", 12.5).text_color(pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("恢复默认 7 列与顺序")),
                            ),
                    ),
                    ),
            )
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::search_view::ContentSnippet;

    fn mock_hit(
        name: &str,
        parent_dir: &str,
        is_dir: bool,
        result_type: &str,
        size_bytes: u64,
        last_write_time: u64,
        creation_time: u64,
        ext_label: &str,
        run_count: u64,
        top_hit_pinned: bool,
    ) -> SearchHit {
        SearchHit {
            name: name.into(),
            path: if parent_dir.is_empty() {
                name.into()
            } else {
                format!("{parent_dir}\\{name}")
            },
            parent_dir: parent_dir.into(),
            is_dir,
            size_bytes,
            last_write_time,
            creation_time,
            last_access_time: last_write_time,
            modified_label: if last_write_time > 0 { "2026-04-05 03:49".into() } else { "—".into() },
            created_label: if creation_time > 0 { "2026-04-04 22:28".into() } else { "—".into() },
            accessed_label: if last_write_time > 0 { "2026-04-05 09:00".into() } else { "—".into() },
            attributes: if is_dir { 0x10 } else { 0x20 },
            category: if is_dir { "folder" } else { "document" },
            result_type: result_type.into(),
            ext_label: ext_label.into(),
            browser_source: None,
            bookmark_folder: None,
            command_hint: None,
            icon_hint: None,
            is_system_setting: false,
            run_count,
            top_hit_pinned,
            match_rank: 0,
            content_relevance_tier: None,
            content_relevance_score: 0.0,
            snippets: Vec::new(),
            icon_cache_key: format!("ext:{ext_label}"),
            icon_ext: ext_label.to_ascii_lowercase(),
            icon_request_path: None,
        }
    }

    #[test]
    fn default_seven_columns_contract_includes_extension_run_count_and_protects_name() {
        let mut cfg = SearchColumnsConfig::default();
        assert_eq!(cfg.visible, default_visible_col_ids());
        assert_eq!(cfg.visible.len(), 7);
        assert!(cfg.is_visible(SearchColumn::RunCount));
        assert!(cfg.is_visible(SearchColumn::DateCreated));
        assert!(cfg.is_visible(SearchColumn::Extension));
        assert!(SearchColumn::RunCount.spec().min_width >= 88.0);
        assert!(!cfg.toggle_column(SearchColumn::Name));
        assert!(cfg.toggle_col(&TableColId::Extended("dimensions".into())));
        assert!(cfg.is_col_visible(&TableColId::Extended("dimensions".into())));
    }

    #[test]
    fn column_reorder_moves_cleanly_preserves_custom_order_on_toggle_and_persists() {
        let mut cfg = SearchColumnsConfig::default();
        let ext = TableColId::Builtin(SearchColumn::Extension);
        let size = TableColId::Builtin(SearchColumn::Size);
        assert!(cfg.reorder_col(&ext, 1));
        assert_eq!(cfg.visible[0], TableColId::Builtin(SearchColumn::Name));
        assert_eq!(cfg.visible[1], ext);
        assert!(!cfg.reorder_col(&ext, 1));
        assert!(!cfg.reorder_col(&ext, 2));
        assert!(cfg.reorder_col(&size, cfg.visible.len()));
        assert_eq!(cfg.visible.last(), Some(&size));
        assert!(cfg.toggle_column(SearchColumn::Type));
        assert_eq!(cfg.visible[1], ext);

        let saved = cfg.to_json_string();
        let reloaded = SearchColumnsConfig::from_json_str(&saved);
        assert_eq!(reloaded.visible, cfg.visible);

        let edges = [0.0f32, 200.0, 400.0, 500.0];
        assert_eq!(compute_reorder_target_slot(-10.0, &edges), 0);
        assert_eq!(compute_reorder_target_slot(99.0, &edges), 0);
        assert_eq!(compute_reorder_target_slot(101.0, &edges), 1);
        assert_eq!(compute_reorder_target_slot(301.0, &edges), 2);
        assert_eq!(compute_reorder_target_slot(451.0, &edges), 3);
    }

    #[test]
    fn columns_config_json_migrates_v1_and_v2_to_v3_with_extension_and_extended_props() {
        let legacy_v2 = r#"{
            "version": 2,
            "visible": ["name", "size", "path", "runCount", "modified", "created"],
            "widths": { "path": 420.0 },
            "autoFit": false
        }"#;
        let migrated_v2 = SearchColumnsConfig::from_json_str(legacy_v2);
        assert!(migrated_v2.is_visible(SearchColumn::Extension));
        assert_eq!(migrated_v2.visible[1], TableColId::Builtin(SearchColumn::Size));
        assert_eq!(migrated_v2.visible[2], TableColId::Builtin(SearchColumn::Path));

        let with_ext = r#"{
            "version": 3,
            "visible": ["name", "dimensions", "System.Photo.Flash"],
            "widths": { "dimensions": 150.0 },
            "autoFit": false
        }"#;
        let parsed = SearchColumnsConfig::from_json_str(with_ext);
        assert!(parsed.is_col_visible(&TableColId::Extended("dimensions".into())));
        assert!(parsed.is_col_visible(&TableColId::Extended("System.Photo.Flash".into())));
        assert_eq!(
            parsed.active_backend_property_ids(),
            vec!["dimensions".to_string(), "System.Photo.Flash".to_string()]
        );
    }

    #[test]
    fn manual_path_drag_shrink_moves_right_edge_1_to_1_without_cancellation() {
        let mut cfg = SearchColumnsConfig::default();
        let initial = compute_resolved_column_widths(&cfg, 1280.0);
        assert!(!initial.overflows_x);
        for (c, w) in &initial.columns {
            cfg.set_col_width(c.clone(), *w);
        }
        let path_id = TableColId::Builtin(SearchColumn::Path);
        let name_id = TableColId::Builtin(SearchColumn::Name);
        let orig_name_w = cfg.width_for_col(&name_id);
        let orig_path_w = cfg.width_for_col(&path_id);

        cfg.auto_fit = false;
        cfg.set_col_width(path_id.clone(), orig_path_w - 120.0);
        let shrunk = compute_resolved_column_widths(&cfg, 1280.0);
        let new_name_w = shrunk.columns.iter().find(|(c, _)| c == &name_id).unwrap().1;
        let new_path_w = shrunk.columns.iter().find(|(c, _)| c == &path_id).unwrap().1;
        assert!((new_name_w - orig_name_w).abs() < 1.5);
        assert!((new_path_w - (orig_path_w - 120.0)).abs() < 1.5);
    }

    #[test]
    fn sort_hits_supports_run_count_and_extended_properties_with_pinned_guard() {
        let mut hits = vec![
            mock_hit("pinned.exe", "C:\\Apps", false, "app", 0, 100, 100, "APP", 1, true),
            mock_hit("beta.txt", "D:\\Z", false, "file", 200, 300, 100, "TXT", 2, false),
            mock_hit("alpha.rs", "D:\\A", false, "file", 5000, 200, 400, "RS", 18, false),
            mock_hit("docs", "D:\\M", true, "file", 0, 500, 200, "DIR", 7, false),
        ];
        let cache = ViewportPropertyCache::default();
        sort_hits_by_field(&mut hits, "runCount", "desc", &cache);
        assert_eq!(hits[0].name, "pinned.exe");
        assert_eq!(hits[1].name, "alpha.rs");
        assert_eq!(hits[2].name, "docs");
        assert_eq!(hits[3].name, "beta.txt");
    }

    #[test]
    fn recycle_preserves_physical_page_offsets_and_hides_stale_hits() {
        let hits: Vec<_> = (0..130).map(|i| mock_hit(&format!("test{i}.txt"), r"C:\t3k-test-unavailable", false, "file", 0,0,0,"TXT",0,false)).collect();
        let mut vp = VirtualViewportStore::default();
        vp.install_open(1, "name".into(), 130, vec![], hits[..128].to_vec());
        vp.hide_recycled(&HashSet::from([hits[0].path.clone(),hits[127].path.clone()]));
        assert_eq!(vp.total_len(),128);
        assert_eq!(vp.get(0).unwrap().name, "test1.txt");
        assert!(vp.missing_pages_for_range(126..128).contains(&1));
        vp.insert_page(1,hits[128..].to_vec());
        assert_eq!(vp.get(126).unwrap().name, "test128.txt");
        assert_eq!(vp.collect_sample_hits(200).len(),128);
        vp.install_open(2,"name".into(),130,vec![],hits[..128].to_vec());
        assert_eq!(vp.total_len(),128);
        let refreshed = hits[1..127].iter().chain(&hits[128..]).cloned().collect();
        vp.install_open(3,"name".into(),128,vec![],refreshed);
        assert_eq!(vp.total_len(),128);
    }

    #[test]
    fn short_tail_page_tightens_service_total_preventing_permanent_skeletons() {
        let mut vp = VirtualViewportStore::default();
        let page0 = (0..VIEWPORT_PAGE_SIZE)
            .map(|i| mock_hit(&format!("f{i}.txt"), "D:\\A", false, "file", 10, 100, 100, "TXT", 0, false))
            .collect();
        vp.install_open(99, "direct_chunked".into(), 200, Vec::new(), page0);
        let tail_items: Vec<SearchHit> = (0..61)
            .map(|i| mock_hit(&format!("t{i}.txt"), "D:\\Z", false, "file", 10, 100, 100, "TXT", 0, false))
            .collect();
        vp.insert_page(1, tail_items);
        assert_eq!(vp.service_total, 189);
        assert_eq!(vp.total_len(), 189);
        assert!(vp.get(188).is_some());
        assert!(vp.get(189).is_none());
    }

    #[test]
    fn var_vscroll_metrics_handle_multi_line_snippet_cards_without_clipping() {
        let mut prefix = vec![0.0f64];
        for i in 0..50usize {
            let extra = snippet_card_extra_height((i % 3) + 1);
            prefix.push(prefix.last().unwrap() + (38.0 + extra) as f64);
        }
        let m = compute_var_vscroll_metrics(&prefix, 480.0, 900.0);
        assert!(m.scrollable);
        assert!(m.first_row > 0 && m.visible_end <= 50);
        assert!(m.thumb_h >= 32.0);
        let m_end = compute_var_vscroll_metrics(&prefix, 480.0, 999999.0);
        assert_eq!(m_end.visible_end, 50);
        assert_eq!(m_end.clamped_px, m_end.max_scroll_px);
    }

    #[test]
    fn vscroll_f64_metrics_stay_subpixel_exact_at_50_million_rows() {
        let total = 50_000_000usize;
        let m = compute_vscroll_metrics(total, 540.0, 38.0, 49_999_980.5);
        assert!(m.scrollable);
        assert_eq!(m.first_row, 49_999_980);
        assert!((m.sub_row_px - 19.0).abs() < 0.01);
        // 540 - 2*TABLE_BODY_PAD_Y(4) = 532 => 532/38 = 14.0 行，+2 缓冲行 = 16 行
        assert!((m.viewport_rows - 14.0).abs() < 1e-6);
        assert_eq!(m.visible_end, 49_999_996);
        let m_end = compute_vscroll_metrics(total, 540.0, 38.0, total as f64);
        assert_eq!(m_end.visible_end, total);
        let mut long_hit = mock_hit("a.txt", "D:\\X", false, "file", 10, 1, 1, "TXT", 0, false);
        long_hit.snippets.push(ContentSnippet { line_number: 6, line_content: "EXPIRATION=99991231".into() });
        assert!(snippet_card_extra_height(long_hit.snippets.len()) > 30.0);
    }

    #[test]
    fn offline_install_open_slices_over_one_page_and_never_leaves_blank_tail() {
        let mut vp = VirtualViewportStore::default();
        let all_200: Vec<SearchHit> = (0..200)
            .map(|i| mock_hit(&format!("bm_{i}.html"), "书签栏", false, "bookmark", 0, 100, 100, "EDGE", 0, false))
            .collect();
        vp.install_open(0, "local_only".into(), 200, Vec::new(), all_200);
        assert_eq!(vp.total_len(), 200);
        assert_eq!(vp.get(0).map(|h| h.name.as_str()), Some("bm_0.html"));
        assert_eq!(vp.get(127).map(|h| h.name.as_str()), Some("bm_127.html"));
        assert_eq!(vp.get(128).map(|h| h.name.as_str()), Some("bm_128.html"));
        assert_eq!(vp.get(199).map(|h| h.name.as_str()), Some("bm_199.html"));
        assert!(vp.missing_pages_for_range(128..200).is_empty());
    }

    #[test]
    fn insert_page_rejects_empty_non_tail_and_prioritizes_visible_pages_with_inflight_expiry() {
        let mut vp = VirtualViewportStore::default();
        let page0: Vec<SearchHit> = (0..VIEWPORT_PAGE_SIZE)
            .map(|i| mock_hit(&format!("d{i}.docx"), "D:\\Docs", false, "file", 1024, 100, 100, "DOCX", 0, false))
            .collect();
        vp.install_open(77, "compact_sorted_4b".into(), 5000, Vec::new(), page0);

        // 1. 非尾页异常返回空 Vec：绝不缓存空 Vec，且提示调用方自愈重开
        let outcome = vp.insert_page(10, Vec::new());
        assert_eq!(outcome, ViewportPageInsertOutcome::UnexpectedEmptyNonTail);
        assert!(!vp.pages.contains_key(&10));
        assert_eq!(vp.service_total, 5000);

        // 2. 缺失页规划严格优先可视页，再预取邻页
        let missing = vp.missing_pages_for_range(1280..1320); // page 10 visible, prefetch 9 & 11
        assert!(!missing.is_empty());
        assert_eq!(missing[0], 10);

        // 3. 在途页超时自动回收
        let now = Instant::now();
        let old = now - Duration::from_secs(10);
        vp.pages_in_flight.insert(10, old);
        vp.prune_expired_in_flight(now);
        assert!(!vp.pages_in_flight.contains_key(&10));

        // 4. 自愈重开冷却期内防风暴，过期后可重新触发
        assert!(vp.try_claim_stale_reopen(now));
        assert!(!vp.try_claim_stale_reopen(now + Duration::from_millis(300)));
        assert!(vp.try_claim_stale_reopen(now + Duration::from_secs(2)));
    }

    #[test]
    fn vscroll_thumb_kisses_track_bottom_without_floating_and_abs_drag_tracks_1_to_1() {
        let track_h = 620.0f32;
        let stride = table_row_stride("standard");
        assert!((stride - 40.0).abs() < 1e-3);

        let top_m = compute_vscroll_metrics(1772, track_h, stride, 0.0);
        assert!((top_m.thumb_top - VSCROLL_TRACK_EDGE_PAD).abs() < 1e-3);

        let end_m = compute_vscroll_metrics(1772, track_h, stride, 999999.0);
        let bottom_edge = end_m.thumb_top + end_m.thumb_h;
        assert!(
            (bottom_edge - (track_h - VSCROLL_TRACK_EDGE_PAD)).abs() < 0.01,
            "thumb bottom {bottom_edge} must kiss track bottom {}",
            track_h - VSCROLL_TRACK_EDGE_PAD
        );

        // 绝对坐标映射：按下瞬间 0 跳动，拖至底部严格到 1.0，拖至顶部严格到 0.0
        let track_origin = 140.0f32;
        let usable_origin = track_origin + VSCROLL_TRACK_EDGE_PAD;
        let usable_len = track_h - VSCROLL_TRACK_EDGE_PAD * 2.0;
        let mid_m = compute_vscroll_metrics(1772, track_h, stride, end_m.max_top_row * 0.4);
        let grab_offset = mid_m.thumb_h * 0.35;
        let press_y = track_origin + mid_m.thumb_top + grab_offset;
        let r0 = compute_abs_scroll_ratio(press_y, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
        assert!((r0 - 0.4).abs() < 1e-4, "zero jump on press: got {r0}");
        let r_top = compute_abs_scroll_ratio(track_origin - 80.0, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
        assert_eq!(r_top, 0.0);
        let r_bot = compute_abs_scroll_ratio(track_origin + track_h + 120.0, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
        assert_eq!(r_bot, 1.0);

        // 变高全文卡片滑块同样严格贴顶/贴底，绝不悬空
        let mut prefix = vec![0.0f64];
        for i in 0..132usize {
            prefix.push(prefix.last().unwrap() + (stride + snippet_card_extra_height((i % 3) + 1)) as f64);
        }
        let vm_end = compute_var_vscroll_metrics(&prefix, track_h, 999_999.0);
        assert!(
            ((vm_end.thumb_top + vm_end.thumb_h) - (track_h - VSCROLL_TRACK_EDGE_PAD)).abs() < 0.01
        );
    }
}
