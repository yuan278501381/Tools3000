//! 截图历史环形缓存 (`CaptureHistory`) 与历史/固定选区管理器 (`CaptureRegionHistory`)。
//!
//! 1:1 对齐 `main:src/capture/CaptureHistory.cpp` 与 `main:src/capture/CaptureRegionHistory.h`：
//! 1. `CaptureHistory`：
//!    - 彻底消灭裸存未压缩 BGRA：已落盘截图仅常驻 160px 缩略图 (~15KB) + 路径，纯剪贴板截图常驻 WIC 无损压缩 PNG 字节流；
//!    - 默认 16 MiB 内存预算上限（与 `main` 受限/标准预算对齐，可配置），星标收藏条目豁免淘汰（仅在超预算且有磁盘背书时释放冗余内存 PNG）；
//!    - 原子落盘至 `<data_dir>/cache/capture_history/index.json` + `entry_<id>.png`（120 MiB 磁盘上限 + 孤立文件自动清理 + 损坏自愈）；
//!    - 按需无损水合 (`get_hydrated` / `get_hydrated_by_id`)，元数据 (`get_metadata` / `to_metadata_json`) 与缩略图 (`get_thumbnail`) 全程零原图解码；
//! 2. `CaptureRegionHistory`：
//!    - 0..=50 条 LRU 未置顶历史 + 最多 50 条永久置顶固定选区；
//!    - 1:1 对齐 `/capture/regionHistoryItems` 配置契约（兼容对象格式 `{id,l,t,r,b,name,pinned,updatedAt}` 与旧 4 元数组 `[l,t,r,b]`），支持 `ConfigStore` 与沙箱 `config.json` 原子持久化；
//!    - `R / Shift+R` 双向回溯游标与外接副屏拔除自动回落主屏中心安全裁剪 (`sanitize_to_bounds`)。

#[cfg(feature = "full")]
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::Path;
#[cfg(feature = "full")]
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
#[cfg(feature = "full")]
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_system::RectI;
#[cfg(feature = "full")]
use t3k_graphics::{ImageBuf, PixelFormat, resize_area};
#[cfg(feature = "full")]
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::fs_atomic::atomic_write_bytes;
use t3k_system::paths::resolve_current_app_data_directory;

#[cfg(feature = "full")]
use crate::backend::CaptureRegion;
#[cfg(feature = "full")]
use crate::history_codec::{
    MAX_DECODE_IMAGE_BYTES, MIN_VALID_IMAGE_BYTES, decode_image_file_to_image_buf,
    decode_png_bytes_to_image_buf, encode_image_buf_to_png,
};

pub const REGION_HISTORY_ITEMS_CONFIG_KEY: &str = "/capture/regionHistoryItems";
pub const REGION_HISTORY_LIMIT_CONFIG_KEY: &str = "/capture/regionHistoryLimit";
pub const AUTO_APPLY_LAST_REGION_CONFIG_KEY: &str = "/capture/autoApplyLastRegion";

// ── CaptureHistory ───────────────────────────────────────────────────────────

/// 水合后的截图历史单条完整视图（调用 `get_hydrated` / `get_hydrated_by_id` 按需解码产出）。
#[cfg(feature = "full")]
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
    pub cache_file_path: String,
    pub source_app: String,
    pub window_title: String,
    pub starred: bool,
    pub approx_bytes: usize,
}

/// 内部常驻存储条目：绝不裸存未压缩全尺寸 BGRA（仅保留压缩 PNG 流或磁盘路径 + 160px 缩略图）。
#[cfg(feature = "full")]
#[derive(Debug, Clone)]
struct StoredHistoryEntry {
    id: u64,
    /// 仅当 WIC PNG 编码极端失败时才会暂存的回退原图；正常情况下恒为 `None`。
    fallback_raw_image: Option<Arc<ImageBuf>>,
    /// 未落盘纯剪贴板截图常驻的无损压缩 PNG 字节流；已有可读 `file_path` 时为空。
    compressed_png: Vec<u8>,
    thumbnail: Option<Arc<ImageBuf>>,
    region: CaptureRegion,
    corner_radius: f32,
    image_width: u32,
    image_height: u32,
    content_fingerprint: u64,
    timestamp: String,
    file_path: String,
    cache_file_path: String,
    source_app: String,
    window_title: String,
    starred: bool,
}

#[cfg(feature = "full")]
impl StoredHistoryEntry {
    fn resident_bytes(&self) -> usize {
        self.compressed_png.len()
            + self
                .fallback_raw_image
                .as_ref()
                .map_or(0, |img| img.as_bytes().len())
            + self
                .thumbnail
                .as_ref()
                .map_or(0, |t| t.as_bytes().len())
    }
}

/// 零解码轻量元数据（供 F3 历史贴图去重与 IPC 列表展示）。
#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
fn has_readable_backing_file(path_str: &str) -> bool {
    if path_str.is_empty() {
        return false;
    }
    let Ok(meta) = std::fs::metadata(path_str) else {
        return false;
    };
    meta.is_file()
        && meta.len() > MIN_VALID_IMAGE_BYTES
        && meta.len() <= MAX_DECODE_IMAGE_BYTES
}

#[cfg(feature = "full")]
fn is_safe_cache_file_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("entry_") else {
        return false;
    };
    let Some(digits) = rest.strip_suffix(".png") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(feature = "full")]
fn default_history_cache_dir() -> PathBuf {
    resolve_current_app_data_directory()
        .path
        .join("cache")
        .join("capture_history")
}

/// 截图历史环形缓存管理器（默认 20 条、16 MiB 内存预算 + 压缩 PNG + `cache/capture_history/index.json` 原子持久化）。
#[cfg(feature = "full")]
#[derive(Debug)]
pub struct CaptureHistory {
    entries: VecDeque<StoredHistoryEntry>,
    next_id: u64,
    max_size: usize,
    max_memory_bytes: usize,
    max_disk_bytes: u64,
    total_bytes: usize,
    persist_enabled: bool,
    cache_dir_override: Option<PathBuf>,
    loaded_cache_dir: Option<PathBuf>,
}

#[cfg(feature = "full")]
impl Default for CaptureHistory {
    fn default() -> Self {
        Self::new(Self::DEFAULT_MAX_SIZE, Self::DEFAULT_MAX_MEMORY_BYTES)
    }
}

#[cfg(feature = "full")]
impl CaptureHistory {
    pub const DEFAULT_MAX_SIZE: usize = 20;
    /// 16 MiB 默认内存预算（压缩 PNG + 160px 缩略图，零未压缩 BGRA 裸存）。
    pub const DEFAULT_MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;
    pub const DEFAULT_MAX_DISK_CACHE_BYTES: u64 = 120 * 1024 * 1024;
    pub const DEFAULT_THUMB_MAX_WIDTH: u32 = 160;

    pub fn new(max_size: usize, max_memory_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            next_id: 1,
            max_size: max_size.max(1),
            max_memory_bytes: max_memory_bytes.max(64 * 1024),
            max_disk_bytes: Self::DEFAULT_MAX_DISK_CACHE_BYTES,
            total_bytes: 0,
            persist_enabled: false,
            cache_dir_override: None,
            loaded_cache_dir: None,
        }
    }

    /// 创建启用磁盘持久化且绑定显式缓存目录的实例（支持生产目录与离线隔离单测目录）。
    pub fn with_persistence(
        max_size: usize,
        max_memory_bytes: usize,
        cache_dir: Option<PathBuf>,
    ) -> Self {
        let mut h = Self::new(max_size, max_memory_bytes);
        h.persist_enabled = true;
        h.cache_dir_override = cache_dir;
        h
    }

    /// 进程级全局共享截图历史单例（供 `live_window` 与 IPC 跨模块联动）。
    pub fn global() -> &'static Mutex<CaptureHistory> {
        static INST: OnceLock<Mutex<CaptureHistory>> = OnceLock::new();
        INST.get_or_init(|| {
            let mut h = CaptureHistory::with_persistence(
                Self::DEFAULT_MAX_SIZE,
                Self::DEFAULT_MAX_MEMORY_BYTES,
                None,
            );
            h.load_from_disk_if_needed();
            Mutex::new(h)
        })
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.cache_dir_override
            .clone()
            .unwrap_or_else(default_history_cache_dir)
    }

    pub fn set_cache_dir(&mut self, dir: PathBuf) {
        self.cache_dir_override = Some(dir);
        self.loaded_cache_dir = None;
    }

    pub fn set_persist_enabled(&mut self, enabled: bool) {
        if self.persist_enabled == enabled {
            return;
        }
        self.persist_enabled = enabled;
        if enabled {
            if !self.entries.is_empty() {
                let _ = self.save_to_disk();
            }
        } else {
            self.clear_persisted_cache();
            self.entries.retain(|e| {
                e.fallback_raw_image.is_some()
                    || !e.compressed_png.is_empty()
                    || has_readable_backing_file(&e.file_path)
            });
            self.recompute_total_bytes();
        }
    }

    pub fn is_persist_enabled(&self) -> bool {
        self.persist_enabled
    }

    pub fn set_max_size(&mut self, max_size: usize) {
        self.max_size = max_size.max(1);
        self.evict_over_limits();
        if self.persist_enabled {
            let _ = self.save_to_disk();
        }
    }

    pub fn max_size(&self) -> usize {
        self.max_size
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

    /// 推入新截图历史：自动压缩为 PNG 字节流或按可读磁盘文件走 Disk-Backed Lazy Hydration，绝不常驻裸 BGRA。
    pub fn push(
        &mut self,
        image: Arc<ImageBuf>,
        region: CaptureRegion,
        timestamp: String,
        file_path: String,
        source_app: String,
        window_title: String,
    ) -> u64 {
        self.push_with_pre_encoded_png(
            image,
            region,
            0.0,
            timestamp,
            file_path,
            None,
            source_app,
            window_title,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_with_pre_encoded_png(
        &mut self,
        image: Arc<ImageBuf>,
        mut region: CaptureRegion,
        corner_radius: f32,
        timestamp: String,
        file_path: String,
        pre_encoded_png: Option<Vec<u8>>,
        source_app: String,
        window_title: String,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        if region.width <= 0 {
            region.width = image.width() as i32;
        }
        if region.height <= 0 {
            region.height = image.height() as i32;
        }

        let thumb = Self::create_thumbnail(&image, Self::DEFAULT_THUMB_MAX_WIDTH).map(Arc::new);
        let fingerprint = Self::compute_image_fingerprint(&image);

        let mut compressed_png = Vec::new();
        let mut fallback_raw_image = None;

        if !has_readable_backing_file(&file_path) {
            if let Some(png_bytes) = pre_encoded_png.filter(|b| !b.is_empty()) {
                compressed_png = png_bytes;
                compressed_png.shrink_to_fit();
            } else {
                match encode_image_buf_to_png(&image) {
                    Ok(mut bytes) if !bytes.is_empty() => {
                        bytes.shrink_to_fit();
                        compressed_png = bytes;
                    }
                    Ok(_) | Err(_) => {
                        fallback_raw_image = Some(image.clone());
                    }
                }
            }
        }

        let entry = StoredHistoryEntry {
            id,
            fallback_raw_image,
            compressed_png,
            thumbnail: thumb,
            region,
            corner_radius: corner_radius.max(0.0),
            image_width: image.width(),
            image_height: image.height(),
            content_fingerprint: fingerprint,
            timestamp,
            file_path,
            cache_file_path: String::new(),
            source_app,
            window_title,
            starred: false,
        };
        self.total_bytes += entry.resident_bytes();
        self.entries.push_front(entry);
        self.evict_over_limits();

        if self.persist_enabled {
            let _ = self.save_to_disk();
        }
        id
    }

    fn materialize_stored(stored: &StoredHistoryEntry) -> Option<CaptureHistoryEntry> {
        let img = if let Some(raw) = &stored.fallback_raw_image {
            Arc::clone(raw)
        } else if !stored.compressed_png.is_empty() {
            Arc::new(decode_png_bytes_to_image_buf(&stored.compressed_png).ok()?)
        } else if has_readable_backing_file(&stored.file_path) {
            Arc::new(decode_image_file_to_image_buf(Path::new(&stored.file_path)).ok()?)
        } else if has_readable_backing_file(&stored.cache_file_path) {
            Arc::new(decode_image_file_to_image_buf(Path::new(&stored.cache_file_path)).ok()?)
        } else {
            return None;
        };
        let thumb = stored
            .thumbnail
            .clone()
            .or_else(|| Self::create_thumbnail(&img, Self::DEFAULT_THUMB_MAX_WIDTH).map(Arc::new));
        let fp = if stored.content_fingerprint != 0 {
            stored.content_fingerprint
        } else {
            Self::compute_image_fingerprint(&img)
        };
        Some(CaptureHistoryEntry {
            id: stored.id,
            image_width: if stored.image_width > 0 {
                stored.image_width
            } else {
                img.width()
            },
            image_height: if stored.image_height > 0 {
                stored.image_height
            } else {
                img.height()
            },
            content_fingerprint: fp,
            image: img,
            thumbnail: thumb,
            region: stored.region,
            timestamp: stored.timestamp.clone(),
            file_path: stored.file_path.clone(),
            cache_file_path: stored.cache_file_path.clone(),
            source_app: stored.source_app.clone(),
            window_title: stored.window_title.clone(),
            starred: stored.starred,
            approx_bytes: stored.resident_bytes(),
        })
    }

    /// 按索引按需无损水合历史截图（0 = 最新）。
    pub fn get(&self, index: usize) -> Option<CaptureHistoryEntry> {
        self.entries.get(index).and_then(Self::materialize_stored)
    }

    /// 按稳定条目 ID 按需无损水合历史截图。
    pub fn get_by_id(&self, id: u64) -> Option<CaptureHistoryEntry> {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .and_then(Self::materialize_stored)
    }

    /// 零解码轻量读取元数据（O(1) 内存读取，绝不触发磁盘读图或 PNG 解码）。
    pub fn get_metadata(&self, index: usize) -> Option<CaptureHistoryMetadata> {
        self.entries.get(index).map(Self::entry_to_metadata)
    }

    /// 零解码按 ID 读取元数据。
    pub fn get_metadata_by_id(&self, id: u64) -> Option<CaptureHistoryMetadata> {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .map(Self::entry_to_metadata)
    }

    /// 轻量读取缩略图（已缓存则 0 解码，否则按需从磁盘解码生成缩略图并缓存）。
    pub fn get_thumbnail(&mut self, index: usize) -> Option<Arc<ImageBuf>> {
        let entry = self.entries.get_mut(index)?;
        if let Some(t) = &entry.thumbnail {
            return Some(Arc::clone(t));
        }
        let img = if !entry.compressed_png.is_empty() {
            decode_png_bytes_to_image_buf(&entry.compressed_png).ok()?
        } else if has_readable_backing_file(&entry.file_path) {
            decode_image_file_to_image_buf(Path::new(&entry.file_path)).ok()?
        } else if has_readable_backing_file(&entry.cache_file_path) {
            decode_image_file_to_image_buf(Path::new(&entry.cache_file_path)).ok()?
        } else {
            return None;
        };
        let thumb = Arc::new(Self::create_thumbnail(&img, Self::DEFAULT_THUMB_MAX_WIDTH)?);
        self.total_bytes += thumb.as_bytes().len();
        entry.thumbnail = Some(Arc::clone(&thumb));
        Some(thumb)
    }

    /// 检查指定条目是否已以压缩 PNG 或磁盘背书形式存储（绝不裸存原图）。
    pub fn is_entry_compressed_or_disk_backed(&self, id: u64) -> bool {
        self.entries.iter().find(|e| e.id == id).is_some_and(|e| {
            e.fallback_raw_image.is_none()
                && (!e.compressed_png.is_empty()
                    || has_readable_backing_file(&e.file_path)
                    || has_readable_backing_file(&e.cache_file_path))
        })
    }

    pub fn set_starred(&mut self, id: u64, starred: bool) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        let changed = entry.starred != starred;
        entry.starred = starred;
        if changed && self.persist_enabled {
            let _ = self.save_to_disk();
        }
        true
    }

    pub fn is_starred(&self, id: u64) -> bool {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| e.starred)
    }

    pub fn remove_by_id(&mut self, id: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        if let Some(removed) = self.entries.remove(pos) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.resident_bytes());
            if self.persist_enabled {
                let _ = self.save_to_disk();
            }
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
            self.recompute_total_bytes();
        }
        if self.persist_enabled {
            let _ = self.save_to_disk();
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

    /// 原子落盘 `cache/capture_history/index.json` 与 `entry_<id>.png`，并清扫已被淘汰的孤立缓存文件。
    pub fn save_to_disk(&mut self) -> Result<(), String> {
        if !self.persist_enabled {
            return Ok(());
        }
        let cache_dir = self.cache_dir();
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("create capture_history dir failed: {e}"))?;

        let mut entries_json = Vec::with_capacity(self.entries.len());
        let mut kept_cache_files: HashSet<String> = HashSet::new();
        let mut used_disk_bytes = 0u64;
        let mut non_starred_persisted = 0usize;

        for e in &mut self.entries {
            if !e.starred && non_starred_persisted >= self.max_size {
                continue;
            }
            let user_file_readable = !e.file_path.is_empty()
                && e.compressed_png.is_empty()
                && e.cache_file_path.is_empty()
                && has_readable_backing_file(&e.file_path);

            let mut saved_cache_file = String::new();
            if !user_file_readable {
                let cache_name = format!("entry_{}.png", e.id);
                let png_path = cache_dir.join(&cache_name);
                let existing_size = std::fs::metadata(&png_path)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
                    .unwrap_or(0);

                let png_bytes_opt: Option<Vec<u8>> = if existing_size > 0 {
                    None
                } else if !e.compressed_png.is_empty() {
                    Some(e.compressed_png.clone())
                } else if let Some(raw) = &e.fallback_raw_image {
                    encode_image_buf_to_png(raw).ok()
                } else {
                    None
                };

                let png_size = if existing_size > 0 {
                    existing_size
                } else {
                    png_bytes_opt.as_ref().map_or(0, |b| b.len() as u64)
                };
                if png_size == 0 {
                    continue;
                }
                if !e.starred
                    && used_disk_bytes.saturating_add(png_size) > self.max_disk_bytes
                    && (used_disk_bytes > 0 || png_size > self.max_disk_bytes)
                {
                    continue;
                }
                if existing_size == 0 {
                    let Some(bytes) = png_bytes_opt else {
                        continue;
                    };
                    if let Err(err) = atomic_write_bytes(&png_path, &bytes, false) {
                        t3k_warn!("CaptureHistory: atomic write {} failed: {err}", cache_name);
                        continue;
                    }
                }
                used_disk_bytes = used_disk_bytes.saturating_add(png_size);
                saved_cache_file = cache_name.clone();
                e.cache_file_path = png_path.to_string_lossy().into_owned();
                kept_cache_files.insert(cache_name.to_ascii_lowercase());
            } else if !has_readable_backing_file(&e.file_path) {
                continue;
            }

            entries_json.push(json!({
                "id": e.id,
                "timestamp": e.timestamp,
                "filePath": e.file_path,
                "cacheFile": saved_cache_file,
                "sourceApp": e.source_app,
                "windowTitle": e.window_title,
                "starred": e.starred,
                "imageWidth": e.image_width,
                "imageHeight": e.image_height,
                "contentFingerprint": e.content_fingerprint,
                "region": {
                    "x": e.region.x,
                    "y": e.region.y,
                    "width": e.region.width,
                    "height": e.region.height,
                    "cornerRadius": e.corner_radius,
                }
            }));
            if !e.starred {
                non_starred_persisted += 1;
            }
        }

        let root = json!({
            "version": 1,
            "entries": entries_json,
        });
        let serialized = serde_json::to_vec(&root).map_err(|e| e.to_string())?;
        let index_path = cache_dir.join("index.json");
        atomic_write_bytes(&index_path, &serialized, false)
            .map_err(|e| format!("atomic write index.json failed: {e}"))?;

        // 清理已被淘汰的孤立 entry_*.png 与遗留 .tmp.* 文件
        if let Ok(rd) = std::fs::read_dir(&cache_dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                if !path.is_file() {
                    continue;
                }
                let lower = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if lower == "index.json" {
                    continue;
                }
                let is_entry_png = lower.starts_with("entry_") && lower.ends_with(".png");
                let is_stale_tmp = lower.contains(".tmp.");
                if (is_entry_png && !kept_cache_files.contains(&lower)) || is_stale_tmp {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        Ok(())
    }

    /// 惰性加载磁盘持久化历史索引（仅恢复元数据与磁盘路径，零全图解码；发现断链自动自愈写盘）。
    pub fn load_from_disk_if_needed(&mut self) -> usize {
        if !self.persist_enabled {
            return 0;
        }
        let cache_dir = self.cache_dir();
        if self.loaded_cache_dir.as_ref() == Some(&cache_dir) {
            return 0;
        }
        self.loaded_cache_dir = Some(cache_dir.clone());

        let index_path = cache_dir.join("index.json");
        let Ok(raw) = std::fs::read_to_string(&index_path) else {
            return 0;
        };
        let Ok(root) = serde_json::from_str::<Value>(&raw) else {
            t3k_warn!("CaptureHistory: corrupt index.json ignored");
            return 0;
        };
        let Some(arr) = root.get("entries").and_then(Value::as_array) else {
            return 0;
        };

        let mut restored = Vec::with_capacity(arr.len());
        let mut max_loaded_id = 0u64;
        let mut needs_self_heal = false;

        for item in arr {
            let Some(obj) = item.as_object() else {
                needs_self_heal = true;
                continue;
            };
            let id = obj.get("id").and_then(Value::as_u64).unwrap_or(0);
            if id == 0 {
                needs_self_heal = true;
                continue;
            }
            let file_path = obj
                .get("filePath")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cache_file = obj
                .get("cacheFile")
                .and_then(Value::as_str)
                .unwrap_or("");

            let resolved_cache_path = if !cache_file.is_empty() {
                if !is_safe_cache_file_name(cache_file) {
                    needs_self_heal = true;
                    continue;
                }
                let candidate = cache_dir.join(cache_file);
                let cand_str = candidate.to_string_lossy().into_owned();
                if !has_readable_backing_file(&cand_str) {
                    needs_self_heal = true;
                    continue;
                }
                cand_str
            } else {
                if !has_readable_backing_file(&file_path) {
                    needs_self_heal = true;
                    continue;
                }
                String::new()
            };

            let image_width = obj.get("imageWidth").and_then(Value::as_u64).unwrap_or(0) as u32;
            let image_height = obj.get("imageHeight").and_then(Value::as_u64).unwrap_or(0) as u32;
            let (region, corner_radius) = if let Some(reg) = obj.get("region").and_then(Value::as_object) {
                (
                    CaptureRegion {
                        x: reg.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
                        y: reg.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
                        width: reg
                            .get("width")
                            .and_then(Value::as_i64)
                            .unwrap_or(image_width as i64) as i32,
                        height: reg
                            .get("height")
                            .and_then(Value::as_i64)
                            .unwrap_or(image_height as i64) as i32,
                    },
                    reg.get("cornerRadius")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32,
                )
            } else {
                (
                    CaptureRegion::new(0, 0, image_width as i32, image_height as i32),
                    0.0,
                )
            };

            max_loaded_id = max_loaded_id.max(id);
            restored.push(StoredHistoryEntry {
                id,
                fallback_raw_image: None,
                compressed_png: Vec::new(),
                thumbnail: None,
                region,
                corner_radius,
                image_width,
                image_height,
                content_fingerprint: obj
                    .get("contentFingerprint")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                timestamp: obj
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                file_path,
                cache_file_path: resolved_cache_path,
                source_app: obj
                    .get("sourceApp")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                window_title: obj
                    .get("windowTitle")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                starred: obj.get("starred").and_then(Value::as_bool).unwrap_or(false),
            });
        }

        if max_loaded_id >= self.next_id {
            self.next_id = max_loaded_id + 1;
        }
        let mut existing_ids: HashSet<u64> = self.entries.iter().map(|e| e.id).collect();
        let mut non_starred_count = self.entries.iter().filter(|e| !e.starred).count();
        let mut restored_count = 0usize;
        for e in restored {
            if !e.starred && non_starred_count >= self.max_size {
                continue;
            }
            if existing_ids.insert(e.id) {
                if !e.starred {
                    non_starred_count += 1;
                }
                self.entries.push_back(e);
                restored_count += 1;
            }
        }
        self.recompute_total_bytes();
        if restored_count > 0 || needs_self_heal {
            t3k_info!(
                "CaptureHistory: restored {} persisted entries (self_heal={})",
                restored_count,
                needs_self_heal
            );
        }
        if needs_self_heal && self.persist_enabled {
            let _ = self.save_to_disk();
        }
        restored_count
    }

    /// 彻底清扫内部磁盘缓存目录，做到零残留。
    pub fn clear_persisted_cache(&mut self) {
        let cache_dir = self.cache_dir();
        self.loaded_cache_dir = None;
        for e in &mut self.entries {
            e.cache_file_path.clear();
        }
        if let Ok(rd) = std::fs::read_dir(&cache_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }

    fn entry_to_metadata(e: &StoredHistoryEntry) -> CaptureHistoryMetadata {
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

    fn recompute_total_bytes(&mut self) {
        self.total_bytes = self.entries.iter().map(StoredHistoryEntry::resident_bytes).sum();
    }

    fn evict_over_limits(&mut self) {
        loop {
            let unpinned_count = self.entries.iter().filter(|e| !e.starred).count();
            let over_count = unpinned_count > self.max_size;
            let over_mem = self.total_bytes > self.max_memory_bytes && self.entries.len() > 1;
            if !over_count && !over_mem {
                break;
            }
            // 优先从最旧的非星标条目（且不删最新索引 0）开始淘汰
            let victim_idx = (1..self.entries.len())
                .rev()
                .find(|&idx| !self.entries[idx].starred);
            if let Some(idx) = victim_idx {
                if let Some(removed) = self.entries.remove(idx) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.resident_bytes());
                }
                continue;
            }
            // 其余均为星标：绝不误删星标，仅对已有磁盘背书的最旧条目释放冗余内存 PNG 字节流
            if self.total_bytes > self.max_memory_bytes {
                let mut trimmed = false;
                for idx in (1..self.entries.len()).rev() {
                    let e = &mut self.entries[idx];
                    let has_disk = has_readable_backing_file(&e.file_path)
                        || has_readable_backing_file(&e.cache_file_path);
                    if has_disk && (!e.compressed_png.is_empty() || e.fallback_raw_image.is_some()) {
                        let before = e.resident_bytes();
                        e.compressed_png.clear();
                        e.compressed_png.shrink_to_fit();
                        e.fallback_raw_image = None;
                        let after = e.resident_bytes();
                        self.total_bytes = self.total_bytes.saturating_sub(before.saturating_sub(after));
                        trimmed = true;
                        break;
                    }
                }
                if trimmed {
                    continue;
                }
            }
            break;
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

/// 截图历史与固定选区管理器（支持负坐标副屏、外接屏拔除回落主屏中心与 `/capture/regionHistoryItems` 持久化）。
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

    /// 进程级全局共享历史选区管理器单例（启动时自动加载默认沙箱配置）。
    pub fn global() -> &'static Mutex<CaptureRegionHistory> {
        static INST: OnceLock<Mutex<CaptureRegionHistory>> = OnceLock::new();
        INST.get_or_init(|| {
            let mut rh = CaptureRegionHistory::new();
            let app_dir = resolve_current_app_data_directory().path;
            for cfg_path in [
                app_dir.join("config").join("config.json"),
                app_dir.join("config.json"),
            ] {
                if cfg_path.is_file() {
                    let _ = rh.load_from_sandbox_config_file(&cfg_path);
                    break;
                }
            }
            Mutex::new(rh)
        })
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

    fn sanitize_name(raw: &str) -> String {
        let trimmed = raw.trim();
        let mut out = String::new();
        for ch in trimmed.chars() {
            if out.len() + ch.len_utf8() > 96 {
                break;
            }
            out.push(ch);
        }
        out
    }

    pub fn set_max_entries(&mut self, limit: usize) {
        self.max_entries = limit.min(Self::MAX_CONFIGURABLE_ENTRIES);
        self.trim_unpinned();
        self.clamp_cursor();
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// 序列化为 1:1 对齐 `main` `/capture/regionHistoryItems` 的 JSON 数组。
    pub fn to_config_json_value(&self) -> Value {
        Value::Array(
            self.entries
                .iter()
                .map(|e| {
                    json!({
                        "id": e.id,
                        "l": e.rect.left,
                        "t": e.rect.top,
                        "r": e.rect.right,
                        "b": e.rect.bottom,
                        "name": e.name,
                        "pinned": e.pinned,
                        "updatedAt": e.updated_at_ms,
                    })
                })
                .collect(),
        )
    }

    /// 从 `main` `/capture/regionHistoryItems` JSON 数组恢复（兼容完整对象与旧版 `[l,t,r,b]` 4 元数组）。
    pub fn load_from_config_json_value(&mut self, value: &Value) {
        let Some(arr) = value.as_array() else {
            return;
        };
        let mut restored = Vec::with_capacity(arr.len());
        for item in arr {
            if let Some(obj) = item.as_object() {
                if let (Some(l), Some(t), Some(r), Some(b)) = (
                    obj.get("l").and_then(Value::as_i64),
                    obj.get("t").and_then(Value::as_i64),
                    obj.get("r").and_then(Value::as_i64),
                    obj.get("b").and_then(Value::as_i64),
                ) {
                    restored.push(CaptureRegionEntry {
                        id: obj
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        rect: RectI::new(l as i32, t as i32, r as i32, b as i32),
                        name: obj
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        pinned: obj.get("pinned").and_then(Value::as_bool).unwrap_or(false),
                        updated_at_ms: obj.get("updatedAt").and_then(Value::as_i64).unwrap_or(0),
                    });
                }
            } else if let Some(tuple) = item.as_array()
                && tuple.len() == 4
                && let (Some(l), Some(t), Some(r), Some(b)) = (
                    tuple[0].as_i64(),
                    tuple[1].as_i64(),
                    tuple[2].as_i64(),
                    tuple[3].as_i64(),
                )
            {
                restored.push(CaptureRegionEntry {
                    id: String::new(),
                    rect: RectI::new(l as i32, t as i32, r as i32, b as i32),
                    name: String::new(),
                    pinned: false,
                    updated_at_ms: 0,
                });
            }
        }
        self.load_entries(restored);
    }

    pub fn load_entries(&mut self, items: Vec<CaptureRegionEntry>) {
        self.entries.clear();
        self.cursor = None;
        let mut pinned_count = 0usize;
        let mut unpinned_count = 0usize;
        for raw in items {
            let norm = Self::normalize_rect(raw.rect);
            if !Self::is_valid_rect(norm) {
                continue;
            }
            if raw.pinned && pinned_count >= Self::MAX_PINNED_ENTRIES {
                continue;
            }
            if !raw.pinned && unpinned_count >= self.max_entries {
                continue;
            }
            let clean_name = Self::sanitize_name(&raw.name);
            if self
                .entries
                .iter()
                .any(|e| e.rect == norm && e.name == clean_name)
            {
                continue;
            }
            let id = if raw.id.is_empty() {
                self.id_seq += 1;
                format!("reg_{}_{}", raw.updated_at_ms.max(1), self.id_seq)
            } else {
                raw.id
            };
            let is_pinned = raw.pinned;
            self.entries.push_back(CaptureRegionEntry {
                id,
                rect: norm,
                name: clean_name,
                pinned: is_pinned,
                updated_at_ms: raw.updated_at_ms.max(1),
            });
            if is_pinned {
                pinned_count += 1;
            } else {
                unpinned_count += 1;
            }
        }
    }

    /// 从统一配置中心 `ConfigStore` 加载 `/capture/regionHistoryLimit` 与 `/capture/regionHistoryItems`。
    pub fn load_from_config_store(&mut self, store: &ConfigStore) {
        let limit: usize = store.get_or(REGION_HISTORY_LIMIT_CONFIG_KEY, Self::DEFAULT_MAX_ENTRIES);
        self.set_max_entries(limit);
        if let Some(val) = store.get_value(REGION_HISTORY_ITEMS_CONFIG_KEY) {
            self.load_from_config_json_value(&val);
        }
    }

    /// 将当前历史与固定选区写回统一配置中心 `ConfigStore` (`/capture/regionHistoryItems`)。
    pub fn save_to_config_store(&self, store: &ConfigStore) -> Result<bool, String> {
        store
            .set_value(REGION_HISTORY_ITEMS_CONFIG_KEY, self.to_config_json_value())
            .map_err(|e| e.to_string())
    }

    /// 直接从沙箱 `config.json` 加载 `/capture/regionHistoryLimit` 与 `/capture/regionHistoryItems`。
    pub fn load_from_sandbox_config_file(&mut self, config_path: &Path) -> Result<(), String> {
        let raw = std::fs::read_to_string(config_path).map_err(|e| e.to_string())?;
        let root: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if let Some(cap) = root.get("capture") {
            if let Some(limit) = cap.get("regionHistoryLimit").and_then(Value::as_u64) {
                self.set_max_entries(limit as usize);
            }
            if let Some(items) = cap.get("regionHistoryItems") {
                self.load_from_config_json_value(items);
            }
        }
        Ok(())
    }

    /// 原子将 `/capture/regionHistoryItems` 合并写回沙箱 `config.json`（保留其余配置段零损耗）。
    pub fn save_to_sandbox_config_file(&self, config_path: &Path) -> Result<(), String> {
        let mut root = std::fs::read_to_string(config_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let root_map = root.as_object_mut().expect("root object");
        let cap_val = root_map
            .entry("capture".to_string())
            .or_insert_with(|| json!({}));
        if !cap_val.is_object() {
            *cap_val = json!({});
        }
        if let Some(cap_map) = cap_val.as_object_mut() {
            cap_map.insert("regionHistoryItems".to_string(), self.to_config_json_value());
        }
        let bytes = serde_json::to_vec_pretty(&root).map_err(|e| e.to_string())?;
        atomic_write_bytes(config_path, &bytes, false).map_err(|e| e.to_string())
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
        self.upsert_custom_region_with_id(raw_rect, name, pinned, None, now_ms)
    }

    pub fn upsert_custom_region_with_id(
        &mut self,
        raw_rect: RectI,
        name: &str,
        pinned: bool,
        existing_id: Option<&str>,
        now_ms: i64,
    ) -> Option<String> {
        let norm = Self::normalize_rect(raw_rect);
        if !Self::is_valid_rect(norm) {
            return None;
        }
        let clean_name = Self::sanitize_name(name);
        if let Some(eid) = existing_id.filter(|s| !s.is_empty())
            && let Some(entry) = self.entries.iter_mut().find(|e| e.id == eid)
        {
            entry.rect = norm;
            entry.name = clean_name;
            entry.pinned = pinned;
            entry.updated_at_ms = now_ms;
            let out = entry.id.clone();
            self.trim_unpinned();
            self.clamp_cursor();
            return Some(out);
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
            name: clean_name,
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

    pub fn rename(&mut self, id: &str, new_name: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        entry.name = Self::sanitize_name(new_name);
        true
    }

    pub fn remove_by_id(&mut self, id: &str) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        self.entries.remove(pos);
        self.clamp_cursor();
        true
    }

    pub fn clear_unpinned(&mut self) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.pinned);
        self.clamp_cursor();
        before - self.entries.len()
    }

    pub fn find_by_id(&self, id: &str) -> Option<CaptureRegionEntry> {
        self.entries.iter().find(|e| e.id == id).cloned()
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = None;
    }

    pub fn cursor_index(&self) -> Option<usize> {
        self.cursor
    }

    pub fn clear(&mut self) {
        self.entries.clear();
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

    pub fn snapshot(&self) -> Vec<RectI> {
        self.entries.iter().map(|e| e.rect).collect()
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

    #[cfg(feature = "full")]
    #[test]
    fn capture_history_fingerprint_and_starred_eviction_exemption() {
        let bgra = ImageBuf::filled_bgra(32, 32, PixelFormat::Bgra8Straight, [10, 20, 30, 255]).unwrap();
        let bgr = ImageBuf::filled_bgra(32, 32, PixelFormat::Bgr8, [10, 20, 30, 255]).unwrap();
        assert_eq!(
            CaptureHistory::compute_image_fingerprint(&bgra),
            CaptureHistory::compute_image_fingerprint(&bgr)
        );

        let mut hist = CaptureHistory::new(2, CaptureHistory::DEFAULT_MAX_MEMORY_BYTES);
        let id1 = hist.push(
            Arc::new(bgra.clone()),
            CaptureRegion::new(0, 0, 32, 32),
            "t1".into(),
            "".into(),
            "app".into(),
            "w1".into(),
        );
        assert!(hist.is_entry_compressed_or_disk_backed(id1));
        assert!(hist.set_starred(id1, true));
        let _id2 = hist.push(
            Arc::new(bgra.clone()),
            CaptureRegion::new(0, 0, 32, 32),
            "t2".into(),
            "".into(),
            "app".into(),
            "w2".into(),
        );
        let _id3 = hist.push(
            Arc::new(bgra.clone()),
            CaptureRegion::new(0, 0, 32, 32),
            "t3".into(),
            "".into(),
            "app".into(),
            "w3".into(),
        );
        let _id4 = hist.push(
            Arc::new(bgra),
            CaptureRegion::new(0, 0, 32, 32),
            "t4".into(),
            "".into(),
            "app".into(),
            "w4".into(),
        );
        assert!(hist.get_by_id(id1).is_some());
        assert_eq!(hist.len(), 3);
    }

    #[cfg(feature = "full")]
    #[test]
    fn capture_history_png_compression_disk_persistence_hydration_and_budget_eviction() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_cap_hist_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        // 生成 320x240 渐变图（裸 BGRA = 307,200 字节）验证压缩 PNG 内存大幅缩小 + 原子落盘
        let mut grad = ImageBuf::new_zeroed(320, 240, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..240 {
            let row = grad.row_mut(y);
            for x in 0..320usize {
                let off = x * 4;
                row[off] = (x % 256) as u8;
                row[off + 1] = (y % 256) as u8;
                row[off + 2] = ((x + y as usize) % 256) as u8;
                row[off + 3] = 255;
            }
        }
        let raw_bgra_bytes = grad.as_bytes().len();

        let id_saved = {
            let mut h = CaptureHistory::with_persistence(
                10,
                CaptureHistory::DEFAULT_MAX_MEMORY_BYTES,
                Some(dir.clone()),
            );
            let id = h.push(
                Arc::new(grad.clone()),
                CaptureRegion::new(10, 20, 320, 240),
                "2026-10-01T12:00:00".into(),
                "".into(),
                "Code.exe".into(),
                "Editor".into(),
            );
            assert!(h.is_entry_compressed_or_disk_backed(id));
            // 压缩 PNG + 160px 缩略图远小于裸 BGRA 307KB
            assert!(
                h.total_memory_bytes() < raw_bgra_bytes / 2,
                "resident={} vs raw={}",
                h.total_memory_bytes(),
                raw_bgra_bytes
            );
            assert!(dir.join("index.json").is_file());
            assert!(dir.join(format!("entry_{id}.png")).is_file());
            id
        };

        // 模拟重启后从 index.json 懒加载：初始内存为 0 字节，按需水合精确还原像素！
        let mut restored = CaptureHistory::with_persistence(
            10,
            CaptureHistory::DEFAULT_MAX_MEMORY_BYTES,
            Some(dir.clone()),
        );
        assert_eq!(restored.load_from_disk_if_needed(), 1);
        assert_eq!(restored.total_memory_bytes(), 0);
        let meta = restored.get_metadata(0).expect("meta");
        assert_eq!(meta.id, id_saved);
        assert_eq!(meta.source_app, "Code.exe");
        let hydrated = restored.get_by_id(id_saved).expect("hydrated entry");
        assert_eq!((hydrated.image.width(), hydrated.image.height()), (320, 240));
        assert_eq!(&hydrated.image.row(15)[40 * 4..40 * 4 + 4], &[40, 15, 55, 255]);

        // 验证预算淘汰：设严格 64KB 预算并推入高熵噪点图，最旧非星标必须被淘汰
        let mut tight = CaptureHistory::new(20, 64 * 1024);
        let mut noisy = ImageBuf::new_zeroed(256, 256, PixelFormat::Bgra8Straight).unwrap();
        let mut seed = 0x1234_5678u32;
        for b in noisy.as_bytes_mut().as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            b[0] = (seed >> 24) as u8;
            b[1] = (seed >> 16) as u8;
            b[2] = (seed >> 8) as u8;
            b[3] = 255;
        }
        let first_id = tight.push(
            Arc::new(noisy.clone()),
            CaptureRegion::new(0, 0, 256, 256),
            "n1".into(),
            "".into(),
            "app".into(),
            "n1".into(),
        );
        let _second_id = tight.push(
            Arc::new(noisy),
            CaptureRegion::new(0, 0, 256, 256),
            "n2".into(),
            "".into(),
            "app".into(),
            "n2".into(),
        );
        assert!(tight.get_metadata_by_id(first_id).is_none());
        assert_eq!(tight.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn region_history_handles_disconnected_negative_monitor_and_config_persistence() {
        let mut rh = CaptureRegionHistory::new();
        let pinned_id = rh
            .upsert_custom_region(RectI::new(-1600, 100, -1000, 500), "Left Mon", true, 100)
            .expect("upsert pinned");
        assert_eq!(rh.pinned_count(), 1);
        assert!(rh.record(RectI::new(100, 100, 500, 400), 200));

        // 校验 ConfigStore /capture/regionHistoryItems 持久化往返（含固定选区与名称）
        let store = ConfigStore::new();
        rh.save_to_config_store(&store).expect("save to config store");
        let mut reloaded = CaptureRegionHistory::new();
        reloaded.load_from_config_store(&store);
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded.pinned_count(), 1);

        // 兼容旧版 [l, t, r, b] 4 元数组格式
        let mut legacy = CaptureRegionHistory::new();
        legacy.load_from_config_json_value(&json!([[10, 20, 310, 220]]));
        assert_eq!(legacy.snapshot(), vec![RectI::new(10, 20, 310, 220)]);

        // 拔除左侧负坐标副屏后，仅剩主屏 [0..1920, 0..1080]
        let single_virt = RectI::new(0, 0, 1920, 1080);
        let (r0, _) = rh.step_older(single_virt, Some(single_virt)).unwrap();
        assert_eq!(r0, RectI::new(100, 100, 500, 400));
        let (r1, name1) = rh.step_older(single_virt, Some(single_virt)).unwrap();
        assert_eq!(name1, "Left Mon");
        assert_eq!(r1.width(), 600);
        assert_eq!(r1.height(), 400);
        assert!(single_virt.contains_rect(r1));
        assert!(rh.set_pinned(&pinned_id, true));
    }
}
