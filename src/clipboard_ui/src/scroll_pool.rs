// ─────────────────────────────────────────────────────────────────────────────
// scroll_pool.rs — 剪贴板列表防闪烁路线 B 核心引擎：
//   1. 模锚定常驻槽位虚拟池纯数学算法 (Modulo-Pinned Fixed Slot Pool)
//   2. 双向预热窗口求解器 ([center-8 .. center+8])
//   3. slint::Image 零拷贝句柄 LRU 缓存（消灭每帧 SharedPixelBuffer::new + memcpy）
//   4. WM_MOUSEWHEEL 光标同步防抖节流器（消灭原地滚轮每格重发 WM_MOUSEMOVE）
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicI32, Ordering};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::domain::{fallback_app_display_name, parse_color_formats, parse_file_entries};
use crate::media::{ImageCacheKey, RgbaBitmap, SharedMediaCache};
use crate::protocol::ClipboardItemDto;

pub const VIRTUAL_POOL_SLOT_COUNT: usize = 48;
pub const VIRTUAL_POOL_OVERSCAN_ROWS: usize = 2;
pub const THUMB_PREFETCH_RADIUS_ROWS: usize = 8;
pub const SCROLL_FREEZE_DEBOUNCE_MS: u64 = 140;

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
            if let Some(item) = items.get(row) {
                if item.kind == "image" && !item.image_file.is_empty() {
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
}

/// 列表行媒体解析（复用 SlintImageHandleCache 零拷贝句柄缓存，杜绝每帧 SharedPixelBuffer memcpy）
pub fn resolve_row_media_cached(
    media: Option<&SharedMediaCache>,
    handles: &mut SlintImageHandleCache,
    row: usize,
    item: &ClipboardItemDto,
    dpi_scale: f32,
    ui_scale: f32,
) -> (String, Image, bool, Image, bool) {
    let Some(mc) = media else {
        return (
            fallback_app_display_name(&item.source_app),
            Image::default(),
            false,
            Image::default(),
            false,
        );
    };
    let Ok(mut guard) = mc.lock() else {
        return (
            fallback_app_display_name(&item.source_app),
            Image::default(),
            false,
            Image::default(),
            false,
        );
    };
    guard.update_viewport_row(row);
    let app_name = guard.app_display_name(&item.source_app);
    let app_icon_img = guard
        .get_app_icon(&item.source_app)
        .map(|bmp| handles.get_or_build_icon(&item.source_app, bmp));
    let thumb_img = if item.kind == "image" && !item.image_file.is_empty() {
        let effective_scale = (dpi_scale.max(1.0) * ui_scale.clamp(0.85, 1.50)).max(1.0);
        let tw = (56.0 * effective_scale).round() as u32;
        let th = (40.0 * effective_scale).round() as u32;
        guard
            .request_thumb(row, &item.image_file, item.image_width, item.image_height, tw, th)
            .map(|b| {
                let key = ImageCacheKey {
                    file_name: item.image_file.clone(),
                    max_w: tw.max(1),
                    max_h: th.max(1),
                };
                handles.get_or_build_thumb(&key, &b)
            })
    } else {
        None
    };
    let has_icon = app_icon_img.is_some();
    let has_thumb = thumb_img.is_some();
    (
        app_name,
        app_icon_img.unwrap_or_default(),
        has_icon,
        thumb_img.unwrap_or_default(),
        has_thumb,
    )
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
pub fn compute_prefetch_window(center_row: usize, total_rows: usize, radius: usize) -> Range<usize> {
    if total_rows == 0 {
        return 0..0;
    }
    let clamped = center_row.min(total_rows - 1);
    let start = clamped.saturating_sub(radius);
    let end = clamped.saturating_add(radius + 1).min(total_rows);
    start..end
}

/// 零拷贝 slint::Image 句柄 LRU 缓存（线程局部 UI 线程专用）：
/// 避免在 Slint Model::row_data 每次回调中重复执行 SharedPixelBuffer::new + copy_from_slice。
pub struct SlintImageHandleCache {
    thumbs: HashMap<ImageCacheKey, Image>,
    thumb_lru: VecDeque<ImageCacheKey>,
    max_thumbs: usize,
    icons: HashMap<String, Image>,
    icon_lru: VecDeque<String>,
    max_icons: usize,
}

impl Default for SlintImageHandleCache {
    fn default() -> Self {
        Self::new(192, 96)
    }
}

impl SlintImageHandleCache {
    pub fn new(max_thumbs: usize, max_icons: usize) -> Self {
        Self {
            thumbs: HashMap::new(),
            thumb_lru: VecDeque::new(),
            max_thumbs: max_thumbs.max(32),
            icons: HashMap::new(),
            icon_lru: VecDeque::new(),
            max_icons: max_icons.max(16),
        }
    }

    pub fn get_or_build_thumb(&mut self, key: &ImageCacheKey, bmp: &RgbaBitmap) -> Image {
        if let Some(hit) = self.thumbs.get(key).cloned() {
            return hit;
        }
        let img = rgba_bitmap_to_slint_image(bmp);
        self.thumbs.insert(key.clone(), img.clone());
        self.thumb_lru.push_back(key.clone());
        while self.thumb_lru.len() > self.max_thumbs {
            if let Some(oldest) = self.thumb_lru.pop_front() {
                self.thumbs.remove(&oldest);
            }
        }
        img
    }

    pub fn get_or_build_icon(&mut self, app_key: &str, bmp: &RgbaBitmap) -> Image {
        let norm = app_key.to_ascii_lowercase();
        if let Some(hit) = self.icons.get(&norm).cloned() {
            return hit;
        }
        let img = rgba_bitmap_to_slint_image(bmp);
        self.icons.insert(norm.clone(), img.clone());
        self.icon_lru.push_back(norm);
        while self.icon_lru.len() > self.max_icons {
            if let Some(oldest) = self.icon_lru.pop_front() {
                self.icons.remove(&oldest);
            }
        }
        img
    }

    pub fn clear_thumbs(&mut self) {
        self.thumbs.clear();
        self.thumb_lru.clear();
    }

    pub fn clear_all(&mut self) {
        self.thumbs.clear();
        self.thumb_lru.clear();
        self.icons.clear();
        self.icon_lru.clear();
    }
}

pub fn rgba_bitmap_to_slint_image(bmp: &RgbaBitmap) -> Image {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(bmp.width, bmp.height);
    let dst = buf.make_mut_bytes();
    if dst.len() == bmp.pixels.len() {
        dst.copy_from_slice(&bmp.pixels);
    }
    Image::from_rgba8(buf)
}

/// 滚轮前光标同步防抖节流器：仅当客户区光标坐标发生变化（或弹窗显隐重置后首次滚轮）时才补发 WM_MOUSEMOVE，
/// 彻底消除原地连续滚轮每格触发冗余 Slint hover 状态机重算与卡片闪烁。
pub struct WheelCursorThrottle {
    last_x: AtomicI32,
    last_y: AtomicI32,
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
        // 向下滚动 1 行（pool_start 3 -> 4）：所有仍在窗口内的行 (4..3+N) 必须仍留在完全相同的物理槽位！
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
        // 只有彻底离开 overscan 顶部的旧第 3 行对应的槽位 3 被复用到新底部的第 3+N 行
        assert_eq!(compute_modulo_slot_row(3, 3, VIRTUAL_POOL_SLOT_COUNT), 3);
        assert_eq!(
            compute_modulo_slot_row(3, 4, VIRTUAL_POOL_SLOT_COUNT),
            3 + VIRTUAL_POOL_SLOT_COUNT
        );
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
        let mut img = ClipboardItemDto::default();
        img.kind = "image".into();
        img.preview = "Image 1920x1080".into();
        img.note = "审批流截图".into();
        assert_eq!(format_item_display_preview(&img), "审批流截图");

        let mut txt = ClipboardItemDto::default();
        txt.kind = "text".into();
        txt.preview = "SELECT * FROM users".into();
        txt.note = "生产查询SQL".into();
        assert_eq!(format_item_display_preview(&txt), "SELECT * FROM users");
    }
}
