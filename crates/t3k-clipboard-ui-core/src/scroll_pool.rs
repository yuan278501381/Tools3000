// ─────────────────────────────────────────────────────────────────────────────
// scroll_pool.rs — 剪贴板列表虚拟滚动与防闪烁纯数学引擎
//
// 核心能力（零 UI 渲染器耦合）:
//   1. 定高虚拟滚动窗口计算 (`compute_virtual_scroll_window`)；
//   2. 模锚定常驻槽位虚拟池纯数学算法 (`compute_modulo_slot_row`)；
//   3. 双向预热窗口求解器 (`compute_prefetch_window`) 与缩略图后台预热调度；
//   4. 滚动期悬停冻结防抖状态机 (`ScrollFreezeState`)；
//   5. WM_MOUSEWHEEL 光标同步防抖节流器 (`WheelCursorThrottle`)；
//   6. 卡片主预览文本与备注优先格式化 (`format_item_display_preview`)。
// ─────────────────────────────────────────────────────────────────────────────

use std::ops::Range;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::domain::{parse_color_formats, parse_file_entries};
use crate::media::SharedMediaCache;
use crate::protocol::ClipboardItemDto;

pub const VIRTUAL_POOL_SLOT_COUNT: usize = 48;
pub const VIRTUAL_POOL_OVERSCAN_ROWS: usize = 2;
pub const THUMB_PREFETCH_RADIUS_ROWS: usize = 8;
pub const SCROLL_FREEZE_DEBOUNCE_MS: u64 = 140;

/// 定高虚拟滚动可视区间求解结果（供 GPUI 虚拟列表与模锚定槽位池共用）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VirtualScrollWindow {
    pub first_visible_row: usize,
    pub visible_rows: usize,
    pub overscan_start: usize,
    pub overscan_end: usize,
}

impl VirtualScrollWindow {
    #[inline]
    pub fn overscan_range(&self) -> Range<usize> {
        self.overscan_start..self.overscan_end
    }
}

/// 纯数学（f64 高精度）：给定滚动偏移（支持 100 万+ 行，彻底消除 f32 在 1.67e7 px 后的精度跳行）、
/// 视口高度、单行固定高度、总条目数与前后过扫行数，计算定高虚拟滚动窗口。
pub fn compute_virtual_scroll_window_f64(
    scroll_offset_y: f64,
    viewport_height: f64,
    row_height: f64,
    total_rows: usize,
    overscan_rows: usize,
) -> VirtualScrollWindow {
    if total_rows == 0
        || !row_height.is_finite()
        || row_height <= 0.0
        || !viewport_height.is_finite()
        || viewport_height <= 0.0
    {
        return VirtualScrollWindow::default();
    }
    let clamped_scroll = if scroll_offset_y.is_finite() && scroll_offset_y > 0.0 {
        scroll_offset_y
    } else {
        0.0
    };
    let first_visible = ((clamped_scroll / row_height).floor() as usize).min(total_rows - 1);
    let visible_count = ((viewport_height / row_height).ceil() as usize + 1)
        .min(total_rows.saturating_sub(first_visible));
    let overscan_start = first_visible.saturating_sub(overscan_rows);
    let overscan_end = first_visible
        .saturating_add(visible_count)
        .saturating_add(overscan_rows)
        .min(total_rows);
    VirtualScrollWindow {
        first_visible_row: first_visible,
        visible_rows: visible_count,
        overscan_start,
        overscan_end,
    }
}

/// 纯数学（f32 兼容包装）：委托至 `compute_virtual_scroll_window_f64`。
pub fn compute_virtual_scroll_window(
    scroll_offset_y: f32,
    viewport_height: f32,
    row_height: f32,
    total_rows: usize,
    overscan_rows: usize,
) -> VirtualScrollWindow {
    compute_virtual_scroll_window_f64(
        scroll_offset_y as f64,
        viewport_height as f64,
        row_height as f64,
        total_rows,
        overscan_rows,
    )
}

/// 滚动期双向预热缩略图窗口 [first_row - radius .. first_row + radius]（低优后台 WIC 解码）
pub fn prefetch_thumbs_around(
    media: Option<&SharedMediaCache>,
    items: &[ClipboardItemDto],
    first_row: usize,
    dpi_scale: f32,
    ui_scale: f32,
) {
    let Some(mc) = media else { return };
    let range = compute_prefetch_window(first_row, items.len(), THUMB_PREFETCH_RADIUS_ROWS);
    if range.is_empty() {
        return;
    }
    let effective_scale = (dpi_scale.max(1.0) * ui_scale.clamp(0.85, 1.50)).max(1.0);
    let tw = (56.0 * effective_scale).round() as u32;
    let th = (40.0 * effective_scale).round() as u32;
    if let Ok(mut guard) = mc.lock() {
        guard.update_viewport_row(first_row);
        for row in range {
            if let Some(item) = items.get(row)
                && item.kind == "image"
                && !item.image_file.is_empty()
            {
                let _ = guard.request_thumb(
                    row,
                    &item.image_file,
                    item.image_width,
                    item.image_height,
                    tw,
                    th,
                );
            }
        }
    }
}

/// 组装卡片展示主预览文本：图片/文件/颜色在自定义备注非空时优先显示备注（粘贴仍走原始载荷永不混入备注）。
pub fn format_item_display_preview(item: &ClipboardItemDto) -> String {
    let note_trimmed = item.note.trim();
    match item.kind.as_str() {
        "image" => {
            if !note_trimmed.is_empty() {
                note_trimmed.to_string()
            } else {
                item.preview.clone()
            }
        }
        "color" => {
            if !note_trimmed.is_empty() {
                note_trimmed.to_string()
            } else if !item.preview.is_empty()
                && !item.preview.eq_ignore_ascii_case(&item.color_hex)
            {
                item.preview.clone()
            } else {
                parse_color_formats(&item.color_hex)
                    .map(|c| c.rgb)
                    .unwrap_or_default()
            }
        }
        "files" => {
            if !note_trimmed.is_empty() {
                return note_trimmed.to_string();
            }
            let raw = item.text.as_deref().unwrap_or(&item.preview);
            let entries = parse_file_entries(raw, false);
            if entries.is_empty() {
                item.preview.clone()
            } else if entries.len() == 1 {
                entries[0].file_name.clone()
            } else {
                let head: Vec<&str> = entries
                    .iter()
                    .take(2)
                    .map(|e| e.file_name.as_str())
                    .collect();
                if entries.len() > 2 {
                    format!("{} (+{})", head.join(", "), entries.len() - 2)
                } else {
                    head.join(", ")
                }
            }
        }
        _ => item.preview.clone(),
    }
}

/// 纯数学：计算常驻虚拟池第 `slot_idx` 个物理槽位在窗口起点 `pool_start` 下绑定的逻辑行索引。
/// 保证同一逻辑行在滚入、穿越视口、滚出顶边 2 行 overscan 的全程恒定绑定同一物理槽位，0 重建、0 闪烁。
#[inline]
pub fn compute_modulo_slot_row(slot_idx: usize, pool_start: usize, slot_count: usize) -> usize {
    if slot_count == 0 {
        return pool_start;
    }
    let s = slot_idx % slot_count;
    let p_mod = pool_start % slot_count;
    let offset = (s + slot_count - p_mod) % slot_count;
    pool_start + offset
}

/// 纯数学：给定滚动首行索引与总数，返回应异步预热的缩略图双向窗口范围 [center-r ..= center+r]
#[inline]
pub fn compute_prefetch_window(
    center_row: usize,
    total_rows: usize,
    radius: usize,
) -> Range<usize> {
    if total_rows == 0 {
        return 0..0;
    }
    let clamped = center_row.min(total_rows - 1);
    let start = clamped.saturating_sub(radius);
    let end = clamped.saturating_add(radius + 1).min(total_rows);
    start..end
}

/// 滚动冻结防抖纯状态机（滚动期抑制悬浮操作条闪烁，停滚 `SCROLL_FREEZE_DEBOUNCE_MS` 后解冻）
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScrollFreezeState {
    pub is_scrolling: bool,
    pub debounce_gen: u64,
}

impl ScrollFreezeState {
    /// 记录一次滚动事件，进入冻结态并递增单调代际号
    pub fn on_scroll_activity(&mut self) -> u64 {
        self.is_scrolling = true;
        self.debounce_gen = self.debounce_gen.wrapping_add(1);
        self.debounce_gen
    }

    /// 停滚防抖定时器到期回调核验：仅当 `timer_gen` 为最新代际时解除冻结并返回 `true`
    pub fn try_unfreeze(&mut self, timer_gen: u64) -> bool {
        if !self.is_scrolling || timer_gen != self.debounce_gen {
            return false;
        }
        self.is_scrolling = false;
        true
    }

    /// 隐藏或重置列表时立刻解除冻结并作废在途防抖回调
    pub fn reset(&mut self) {
        self.is_scrolling = false;
        self.debounce_gen = self.debounce_gen.wrapping_add(1);
    }
}

/// 滚轮前光标同步防抖节流器：仅当客户区光标坐标发生变化（或弹窗显隐重置后首次滚轮）时才补发 WM_MOUSEMOVE，
/// 彻底消除原地连续滚轮每格触发冗余 hover 状态机重算与卡片闪烁。
pub struct WheelCursorThrottle {
    last_x: AtomicI32,
    last_y: AtomicI32,
}

impl Default for WheelCursorThrottle {
    fn default() -> Self {
        Self::new()
    }
}

impl WheelCursorThrottle {
    pub const fn new() -> Self {
        Self {
            last_x: AtomicI32::new(i32::MIN),
            last_y: AtomicI32::new(i32::MIN),
        }
    }

    pub fn reset(&self) {
        self.last_x.store(i32::MIN, Ordering::Release);
        self.last_y.store(i32::MIN, Ordering::Release);
    }

    pub fn should_dispatch(&self, client_x: i32, client_y: i32) -> bool {
        let prev_x = self.last_x.swap(client_x, Ordering::AcqRel);
        let prev_y = self.last_y.swap(client_y, Ordering::AcqRel);
        prev_x != client_x || prev_y != client_y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modulo_slot_pool_keeps_visible_rows_pinned_to_same_slot_across_scroll() {
        let end_overlap = 3 + VIRTUAL_POOL_SLOT_COUNT;
        for row in 4..end_overlap {
            let slot_before = (0..VIRTUAL_POOL_SLOT_COUNT)
                .find(|&s| compute_modulo_slot_row(s, 3, VIRTUAL_POOL_SLOT_COUNT) == row)
                .unwrap();
            let slot_after = (0..VIRTUAL_POOL_SLOT_COUNT)
                .find(|&s| compute_modulo_slot_row(s, 4, VIRTUAL_POOL_SLOT_COUNT) == row)
                .unwrap();
            assert_eq!(
                slot_before, slot_after,
                "row {} must stay pinned to the exact same physical slot across scroll",
                row
            );
        }
        assert_eq!(compute_modulo_slot_row(3, 3, VIRTUAL_POOL_SLOT_COUNT), 3);
        assert_eq!(
            compute_modulo_slot_row(3, 4, VIRTUAL_POOL_SLOT_COUNT),
            3 + VIRTUAL_POOL_SLOT_COUNT
        );
    }

    #[test]
    fn virtual_scroll_window_computes_overscan_and_clamps_boundaries() {
        assert_eq!(
            compute_virtual_scroll_window(0.0, 500.0, 68.0, 0, VIRTUAL_POOL_OVERSCAN_ROWS),
            VirtualScrollWindow::default()
        );
        let top = compute_virtual_scroll_window(0.0, 340.0, 68.0, 100, 2);
        assert_eq!(top.first_visible_row, 0);
        assert_eq!(top.visible_rows, 6);
        assert_eq!(top.overscan_range(), 0..8);

        let mid = compute_virtual_scroll_window(680.0, 340.0, 68.0, 100, 2);
        assert_eq!(mid.first_visible_row, 10);
        assert_eq!(mid.overscan_range(), 8..18);

        let bottom = compute_virtual_scroll_window(10_000.0, 340.0, 68.0, 20, 2);
        assert_eq!(bottom.first_visible_row, 19);
        assert_eq!(bottom.overscan_range(), 17..20);
    }

    #[test]
    fn scroll_freeze_debounce_ignores_stale_generations() {
        let mut st = ScrollFreezeState::default();
        assert!(!st.is_scrolling);
        let g1 = st.on_scroll_activity();
        assert!(st.is_scrolling);
        let g2 = st.on_scroll_activity();
        assert!(g2 > g1);
        assert!(!st.try_unfreeze(g1));
        assert!(st.is_scrolling);
        assert!(st.try_unfreeze(g2));
        assert!(!st.is_scrolling);
        assert!(!st.try_unfreeze(g2));
    }

    #[test]
    fn prefetch_window_handles_edges_and_empty_safely() {
        assert_eq!(compute_prefetch_window(0, 0, 8), 0..0);
        assert_eq!(compute_prefetch_window(2, 50, 8), 0..11);
        assert_eq!(compute_prefetch_window(20, 50, 8), 12..29);
        assert_eq!(compute_prefetch_window(48, 50, 8), 40..50);
    }

    #[test]
    fn wheel_cursor_throttle_skips_identical_coordinates_until_reset() {
        let throttle = WheelCursorThrottle::new();
        assert!(throttle.should_dispatch(120, 240));
        assert!(!throttle.should_dispatch(120, 240));
        assert!(!throttle.should_dispatch(120, 240));
        assert!(throttle.should_dispatch(121, 240));
        assert!(!throttle.should_dispatch(121, 240));
        throttle.reset();
        assert!(throttle.should_dispatch(121, 240));
    }

    #[test]
    fn format_item_display_preview_uses_note_for_image_and_preserves_text_body() {
        let img = ClipboardItemDto {
            kind: "image".into(),
            preview: "Image 1920x1080".into(),
            note: "审批流截图".into(),
            ..Default::default()
        };
        assert_eq!(format_item_display_preview(&img), "审批流截图");

        let txt = ClipboardItemDto {
            kind: "text".into(),
            preview: "SELECT * FROM users".into(),
            note: "生产查询SQL".into(),
            ..Default::default()
        };
        assert_eq!(format_item_display_preview(&txt), "SELECT * FROM users");
    }

    #[test]
    fn virtual_scroll_window_f64_preserves_exact_subpixel_precision_at_one_million_rows() {
        // 1,000,000 行 × 116px = 1.16e8 px（远超 f32 24-bit 尾数精确整数上限 1.677e7 px）
        let row_h = 116.0_f64;
        let target_row = 999_990usize;
        let scroll_y = (target_row as f64) * row_h + 17.5_f64;
        let win = compute_virtual_scroll_window_f64(scroll_y, 580.0, row_h, 1_000_000, 3);
        assert_eq!(win.first_visible_row, target_row);
        assert_eq!(win.overscan_start, target_row - 3);
        assert_eq!(win.overscan_end, 999_999);
        // 验证在 f64 下局部顶偏移严格无精度漂移
        let top_offset = ((win.overscan_start as f64) * row_h - scroll_y) as f32;
        assert!((top_offset - (-3.0 * 116.0 - 17.5)).abs() < 0.01);
    }
}
