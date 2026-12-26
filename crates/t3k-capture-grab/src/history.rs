//! 截图历史环形缓存 (`CaptureHistory`) 与历史/固定选区管理器 (`CaptureRegionHistory`)。
//!
//! 关键工程特性：
//! 1. `CaptureHistory`：零 OpenCV、基于 `Arc<ImageBuf>` + 64-bit RGB-only FNV-1a 全像素指纹、
//!    160px 缩略图生成 (`t3k_graphics::resize_area`)、32 MiB 内存预算上限与星标收藏淘汰豁免；
//! 2. `CaptureRegionHistory`：0..=50 条 LRU 未置顶历史 + 最多 50 条永久置顶固定选区、
//!    `R / Shift+R` 双向回溯游标与负坐标/拔除副屏回落主屏中心安全裁剪 (`sanitize_to_bounds`)。

use std::collections::VecDeque;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_graphics::{ImageBuf, PixelFormat, RectI, resize_area};

use crate::backend::CaptureRegion;

// ── CaptureHistory ───────────────────────────────────────────────────────────

/// 截图历史单条记录。
#[derive(Debug, Clone)]
pub struct CaptureHistoryEntry {
    pub id: u64,
    pub image: Arc<ImageBuf>,
    pub thumbnail: Option<Arc<ImageBuf>>,
    pub region: CaptureRegion,
    pub image_width: u32,
    pub image_height: u32,
    pub content_fingerprint: u64,
    pub timestamp: String,
    pub file_path: String,
    pub source_app: String,
    pub window_title: String,
    pub starred: bool,
    pub approx_bytes: usize,
}

/// 零解码轻量元数据（供 F3 历史贴图去重与 IPC 列表展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureHistoryMetadata {
    pub id: u64,
    pub region: CaptureRegion,
    pub image_width: u32,
    pub image_height: u32,
    pub content_fingerprint: u64,
    pub timestamp: String,
    pub file_path: String,
    pub source_app: String,
    pub window_title: String,
    pub starred: bool,
}

/// 截图历史环形缓存管理器（默认 20 条、32 MiB 预算，星标条目豁免自动淘汰）。
#[derive(Debug)]
pub struct CaptureHistory {
    entries: VecDeque<CaptureHistoryEntry>,
    next_id: u64,
    max_size: usize,
    max_memory_bytes: usize,
    total_bytes: usize,
}

impl Default for CaptureHistory {
    fn default() -> Self {
        Self::new(Self::DEFAULT_MAX_SIZE, Self::DEFAULT_MAX_MEMORY_BYTES)
    }
}

impl CaptureHistory {
    pub const DEFAULT_MAX_SIZE: usize = 20;
    pub const DEFAULT_MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
    pub const DEFAULT_THUMB_MAX_WIDTH: u32 = 160;

    pub fn new(max_size: usize, max_memory_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            next_id: 1,
            max_size: max_size.max(1),
            max_memory_bytes: max_memory_bytes.max(64 * 1024),
            total_bytes: 0,
        }
    }

    /// 64-bit 全像素 RGB-only FNV-1a 指纹（消除 BGRA / BGR 封装差异）。
    pub fn compute_image_fingerprint(img: &ImageBuf) -> u64 {
        let mut h: u64 = 14_695_981_039_346_656_037;
        let mix = |h: &mut u64, byte: u8| {
            *h ^= byte as u64;
            *h = h.wrapping_mul(1_099_511_628_211);
        };
        for b in img.width().to_le_bytes() {
            mix(&mut h, b);
        }
        for b in img.height().to_le_bytes() {
            mix(&mut h, b);
        }
        for y in 0..img.height() {
            let row = img.row(y);
            match img.format() {
                PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
                    for px in row.as_chunks::<4>().0 {
                        mix(&mut h, px[0]);
                        mix(&mut h, px[1]);
                        mix(&mut h, px[2]);
                    }
                }
                PixelFormat::Bgr8 => {
                    for px in row.as_chunks::<3>().0 {
                        mix(&mut h, px[0]);
                        mix(&mut h, px[1]);
                        mix(&mut h, px[2]);
                    }
                }
                PixelFormat::Gray8 => {
                    for &g in row {
                        mix(&mut h, g);
                        mix(&mut h, g);
                        mix(&mut h, g);
                    }
                }
            }
        }
        h
    }

    pub fn create_thumbnail(source: &ImageBuf, max_width: u32) -> Option<ImageBuf> {
        let safe_max = max_width.max(16);
        if source.width() <= safe_max {
            return Some(source.to_tight());
        }
        let ratio = (safe_max as f64) / (source.width() as f64);
        let dst_h = ((source.height() as f64) * ratio).round().max(1.0) as u32;
        resize_area(source, safe_max, dst_h)
    }

    pub fn push(
        &mut self,
        image: Arc<ImageBuf>,
        region: CaptureRegion,
        timestamp: String,
        file_path: String,
        source_app: String,
        window_title: String,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let thumb = Self::create_thumbnail(&image, Self::DEFAULT_THUMB_MAX_WIDTH).map(Arc::new);
        let approx_bytes = image.as_bytes().len()
            + thumb.as_ref().map_or(0, |t| t.as_bytes().len());
        let entry = CaptureHistoryEntry {
            id,
            image_width: image.width(),
            image_height: image.height(),
            content_fingerprint: Self::compute_image_fingerprint(&image),
            image,
            thumbnail: thumb,
            region,
            timestamp,
            file_path,
            source_app,
            window_title,
            starred: false,
            approx_bytes,
        };
        self.total_bytes += entry.approx_bytes;
        self.entries.push_front(entry);
        self.evict_over_limits();
        id
    }

    pub fn get(&self, index: usize) -> Option<&CaptureHistoryEntry> {
        self.entries.get(index)
    }

    pub fn get_by_id(&self, id: u64) -> Option<&CaptureHistoryEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_metadata(&self, index: usize) -> Option<CaptureHistoryMetadata> {
        self.entries.get(index).map(Self::entry_to_metadata)
    }

    pub fn set_starred(&mut self, id: u64, starred: bool) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        entry.starred = starred;
        true
    }

    pub fn remove_by_id(&mut self, id: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        if let Some(removed) = self.entries.remove(pos) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.approx_bytes);
            return true;
        }
        false
    }

    pub fn clear(&mut self, include_starred: bool) {
        if include_starred {
            self.entries.clear();
            self.total_bytes = 0;
        } else {
            self.entries.retain(|e| e.starred);
            self.total_bytes = self.entries.iter().map(|e| e.approx_bytes).sum();
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_memory_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn to_metadata_json(&self) -> Value {
        let items: Vec<Value> = self
            .entries
            .iter()
            .enumerate()
            .map(|(idx, e)| {
                json!({
                    "id": e.id,
                    "index": idx,
                    "timestamp": e.timestamp,
                    "width": e.image_width,
                    "height": e.image_height,
                    "filePath": e.file_path,
                    "sourceApp": e.source_app,
                    "windowTitle": e.window_title,
                    "starred": e.starred,
                    "contentFingerprint": e.content_fingerprint,
                })
            })
            .collect();
        Value::Array(items)
    }

    fn entry_to_metadata(e: &CaptureHistoryEntry) -> CaptureHistoryMetadata {
        CaptureHistoryMetadata {
            id: e.id,
            region: e.region,
            image_width: e.image_width,
            image_height: e.image_height,
            content_fingerprint: e.content_fingerprint,
            timestamp: e.timestamp.clone(),
            file_path: e.file_path.clone(),
            source_app: e.source_app.clone(),
            window_title: e.window_title.clone(),
            starred: e.starred,
        }
    }

    fn evict_over_limits(&mut self) {
        loop {
            let unpinned_count = self.entries.iter().filter(|e| !e.starred).count();
            let over_count = unpinned_count > self.max_size;
            let over_mem = self.total_bytes > self.max_memory_bytes && unpinned_count > 1;
            if !over_count && !over_mem {
                break;
            }
            let Some(victim_idx) = self.entries.iter().rposition(|e| !e.starred) else {
                break;
            };
            if let Some(removed) = self.entries.remove(victim_idx) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.approx_bytes);
            }
        }
    }
}

// ── CaptureRegionHistory ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRegionEntry {
    pub id: String,
    pub rect: RectI,
    pub name: String,
    pub pinned: bool,
    pub updated_at_ms: i64,
}

/// 截图历史与固定选区管理器（支持负坐标副屏与外接屏拔除回落主屏中心）。
#[derive(Debug, Clone)]
pub struct CaptureRegionHistory {
    entries: VecDeque<CaptureRegionEntry>,
    max_entries: usize,
    id_seq: u64,
    cursor: Option<usize>,
}

impl Default for CaptureRegionHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureRegionHistory {
    pub const DEFAULT_MAX_ENTRIES: usize = 10;
    pub const MAX_CONFIGURABLE_ENTRIES: usize = 50;
    pub const MAX_PINNED_ENTRIES: usize = 50;
    pub const MIN_DIMENSION: i32 = 4;

    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: Self::DEFAULT_MAX_ENTRIES,
            id_seq: 0,
            cursor: None,
        }
    }

    pub fn normalize_cycle_key_name(raw: &str) -> &'static str {
        let compact: String = raw
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        match compact.as_str() {
            "" | "NONE" | "OFF" | "DISABLED" => "",
            "R" => "R",
            "`" | "BACKQUOTE" | "TILDE" => "`",
            "F2" => "F2",
            "F4" => "F4",
            _ => "R",
        }
    }

    pub fn parse_cycle_key_vk(raw: &str) -> u32 {
        match Self::normalize_cycle_key_name(raw) {
            "" => 0,
            "R" => b'R' as u32,
            "`" => 0xC0, // VK_OEM_3
            "F2" => 0x71,
            "F4" => 0x73,
            _ => b'R' as u32,
        }
    }

    pub fn format_cycle_hint_pair(raw: &str) -> String {
        let norm = Self::normalize_cycle_key_name(raw);
        if norm.is_empty() {
            String::new()
        } else {
            format!("{norm} / Shift+{norm}")
        }
    }

    pub const fn normalize_rect(rc: RectI) -> RectI {
        let (l, r) = if rc.left <= rc.right {
            (rc.left, rc.right)
        } else {
            (rc.right, rc.left)
        };
        let (t, b) = if rc.top <= rc.bottom {
            (rc.top, rc.bottom)
        } else {
            (rc.bottom, rc.top)
        };
        RectI::new(l, t, r, b)
    }

    pub const fn is_valid_rect(rc: RectI) -> bool {
        let n = Self::normalize_rect(rc);
        n.width() >= Self::MIN_DIMENSION && n.height() >= Self::MIN_DIMENSION
    }

    /// 按当前虚拟桌面边界安全裁剪历史矩形；若副屏拔除导致无交集，则自动平移回主屏中心并安全限幅。
    pub fn sanitize_to_bounds(
        raw_rect: RectI,
        virtual_bounds: RectI,
        primary_bounds: Option<RectI>,
    ) -> Option<RectI> {
        let vb = Self::normalize_rect(virtual_bounds);
        if vb.width() < Self::MIN_DIMENSION || vb.height() < Self::MIN_DIMENSION {
            return None;
        }
        let r = Self::normalize_rect(raw_rect);
        let raw_w = r.width();
        let raw_h = r.height();
        if raw_w < Self::MIN_DIMENSION || raw_h < Self::MIN_DIMENSION {
            return None;
        }

        let il = r.left.max(vb.left);
        let it = r.top.max(vb.top);
        let ir = r.right.min(vb.right);
        let ib = r.bottom.min(vb.bottom);
        if ir - il >= Self::MIN_DIMENSION && ib - it >= Self::MIN_DIMENSION {
            return Some(RectI::new(il, it, ir, ib));
        }

        let mut target = vb;
        if let Some(pb_raw) = primary_bounds {
            let pb = Self::normalize_rect(pb_raw);
            let pl = pb.left.max(vb.left);
            let pt = pb.top.max(vb.top);
            let pr = pb.right.min(vb.right);
            let pbm = pb.bottom.min(vb.bottom);
            if pr - pl >= Self::MIN_DIMENSION && pbm - pt >= Self::MIN_DIMENSION {
                target = RectI::new(pl, pt, pr, pbm);
            }
        }

        let tw = target.width();
        let th = target.height();
        let cw = raw_w.clamp(Self::MIN_DIMENSION, tw);
        let ch = raw_h.clamp(Self::MIN_DIMENSION, th);
        let left = (target.left + (tw - cw) / 2).clamp(target.left, target.right - cw);
        let top = (target.top + (th - ch) / 2).clamp(target.top, target.bottom - ch);
        Some(RectI::from_xywh(left, top, cw, ch))
    }

    pub fn set_max_entries(&mut self, limit: usize) {
        self.max_entries = limit.min(Self::MAX_CONFIGURABLE_ENTRIES);
        self.trim_unpinned();
        self.clamp_cursor();
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn record(&mut self, screen_rect: RectI, now_ms: i64) -> bool {
        let norm = Self::normalize_rect(screen_rect);
        if !Self::is_valid_rect(norm) {
            return false;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.rect == norm) {
            let mut promoted = self.entries.remove(pos).unwrap();
            promoted.updated_at_ms = now_ms;
            self.entries.push_front(promoted);
            self.cursor = None;
            return true;
        }
        if self.max_entries == 0 {
            self.cursor = None;
            return false;
        }
        self.id_seq += 1;
        let id = format!("reg_{now_ms}_{}", self.id_seq);
        self.entries.push_front(CaptureRegionEntry {
            id,
            rect: norm,
            name: String::new(),
            pinned: false,
            updated_at_ms: now_ms,
        });
        self.trim_unpinned();
        self.cursor = None;
        true
    }

    pub fn upsert_custom_region(
        &mut self,
        raw_rect: RectI,
        name: &str,
        pinned: bool,
        now_ms: i64,
    ) -> Option<String> {
        let norm = Self::normalize_rect(raw_rect);
        if !Self::is_valid_rect(norm) {
            return None;
        }
        if pinned && self.pinned_count() >= Self::MAX_PINNED_ENTRIES {
            return None;
        }
        if !pinned && self.max_entries == 0 {
            return None;
        }
        self.id_seq += 1;
        let id = format!("reg_{now_ms}_{}", self.id_seq);
        self.entries.push_front(CaptureRegionEntry {
            id: id.clone(),
            rect: norm,
            name: name.trim().chars().take(48).collect(),
            pinned,
            updated_at_ms: now_ms,
        });
        self.trim_unpinned();
        self.cursor = None;
        Some(id)
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> bool {
        let pinned_now = self.pinned_count();
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        if pinned && !entry.pinned && pinned_now >= Self::MAX_PINNED_ENTRIES {
            return false;
        }
        entry.pinned = pinned;
        self.trim_unpinned();
        self.clamp_cursor();
        true
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = None;
    }

    pub fn step_older(
        &mut self,
        virtual_bounds: RectI,
        primary_bounds: Option<RectI>,
    ) -> Option<(RectI, String)> {
        if self.entries.is_empty() {
            return None;
        }
        let next = match self.cursor {
            None => 0,
            Some(c) if c + 1 < self.entries.len() => c + 1,
            Some(_) => self.entries.len() - 1,
        };
        let sanitized =
            Self::sanitize_to_bounds(self.entries[next].rect, virtual_bounds, primary_bounds)?;
        self.cursor = Some(next);
        Some((sanitized, self.entries[next].name.clone()))
    }

    pub fn step_newer(
        &mut self,
        virtual_bounds: RectI,
        primary_bounds: Option<RectI>,
    ) -> Option<(RectI, String)> {
        if self.entries.is_empty() {
            return None;
        }
        let next = match self.cursor {
            None | Some(0) => 0,
            Some(c) => c - 1,
        };
        let sanitized =
            Self::sanitize_to_bounds(self.entries[next].rect, virtual_bounds, primary_bounds)?;
        self.cursor = Some(next);
        Some((sanitized, self.entries[next].name.clone()))
    }

    pub fn entries(&self) -> Vec<CaptureRegionEntry> {
        self.entries.iter().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn pinned_count(&self) -> usize {
        self.entries.iter().filter(|e| e.pinned).count()
    }

    fn trim_unpinned(&mut self) {
        let mut unpinned = self.entries.iter().filter(|e| !e.pinned).count();
        while unpinned > self.max_entries {
            let Some(victim) = self.entries.iter().rposition(|e| !e.pinned) else {
                break;
            };
            self.entries.remove(victim);
            unpinned -= 1;
        }
    }

    fn clamp_cursor(&mut self) {
        if self.entries.is_empty() {
            self.cursor = None;
        } else if let Some(c) = self.cursor
            && c >= self.entries.len()
        {
            self.cursor = Some(self.entries.len() - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_history_fingerprint_and_starred_eviction_exemption() {
        let bgra = ImageBuf::filled_bgra(32, 32, PixelFormat::Bgra8Straight, [10, 20, 30, 255]).unwrap();
        let bgr = ImageBuf::filled_bgra(32, 32, PixelFormat::Bgr8, [10, 20, 30, 255]).unwrap();
        assert_eq!(
            CaptureHistory::compute_image_fingerprint(&bgra),
            CaptureHistory::compute_image_fingerprint(&bgr)
        );

        let mut hist = CaptureHistory::new(2, 32 * 1024 * 1024);
        let id1 = hist.push(Arc::new(bgra.clone()), CaptureRegion::new(0, 0, 32, 32), "t1".into(), "".into(), "app".into(), "w1".into());
        assert!(hist.set_starred(id1, true));
        let _id2 = hist.push(Arc::new(bgra.clone()), CaptureRegion::new(0, 0, 32, 32), "t2".into(), "".into(), "app".into(), "w2".into());
        let _id3 = hist.push(Arc::new(bgra.clone()), CaptureRegion::new(0, 0, 32, 32), "t3".into(), "".into(), "app".into(), "w3".into());
        let _id4 = hist.push(Arc::new(bgra), CaptureRegion::new(0, 0, 32, 32), "t4".into(), "".into(), "app".into(), "w4".into());
        // 星标条目 id1 豁免淘汰，总计 1 条星标 + 2 条最新未星标
        assert!(hist.get_by_id(id1).is_some());
        assert_eq!(hist.len(), 3);
    }

    #[test]
    fn region_history_handles_disconnected_negative_monitor_fallback() {
        let mut rh = CaptureRegionHistory::new();
        let pinned_id = rh
            .upsert_custom_region(RectI::new(-1600, 100, -1000, 500), "Left Mon", true, 100)
            .expect("upsert pinned");
        assert_eq!(rh.pinned_count(), 1);
        assert!(rh.record(RectI::new(100, 100, 500, 400), 200));

        // 拔除左侧负坐标副屏后，仅剩主屏 [0..1920, 0..1080]
        let single_virt = RectI::new(0, 0, 1920, 1080);
        let (r0, _) = rh.step_older(single_virt, Some(single_virt)).unwrap();
        assert_eq!(r0, RectI::new(100, 100, 500, 400));
        // 继续回溯到原负坐标副屏固定选区 -> 自动居中回落主屏且保持原 600x400 尺寸
        let (r1, name1) = rh.step_older(single_virt, Some(single_virt)).unwrap();
        assert_eq!(name1, "Left Mon");
        assert_eq!(r1.width(), 600);
        assert_eq!(r1.height(), 400);
        assert!(single_virt.contains_rect(r1));
        assert!(rh.set_pinned(&pinned_id, true));
    }
}
