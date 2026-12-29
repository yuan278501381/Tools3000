// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/image_handles.rs — RgbaBitmap -> Arc<RenderImage> 零拷贝 LRU 句柄缓存
//
// 核心契约：
//   1. `t3k-clipboard-ui-core::media::RgbaBitmap` 为标准 RGBA8 像素布局；
//   2. GPUI 0.3 `RenderImage` 内部采用 BGRA8 像素布局，转换期一次性完成 R<->B 交换，
//      绝不经由 PNG/JPEG 编码二次压缩，消除列表滚动与大图预览的 CPU 热点；
//   3. 按内容像素指针地址 (`Arc::as_ptr`) 与尺寸做 O(1) 命中判定，避免重绘帧重复构造纹理；
//   4. 分级修剪与 `MediaCache::trim_tiered` 严格联动：释放预览大纹理或按热点配额收缩缩略图。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use t3k_clipboard_ui_core::media::{ImageCacheKey, RgbaBitmap};

/// 将 `t3k-clipboard-ui-core` 的 RGBA8 位图转换为 GPUI 0.3 原生 BGRA8 `Arc<RenderImage>`
pub fn rgba_bitmap_to_render_image(bitmap: &RgbaBitmap) -> Option<Arc<RenderImage>> {
    let w = bitmap.width;
    let h = bitmap.height;
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || bitmap.pixels.len() < expected {
        return None;
    }

    let mut bgra = Vec::with_capacity(expected);
    for px in bitmap.pixels[..expected].as_chunks::<4>().0 {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }

    let img_buf = RgbaImage::from_raw(w, h, bgra)?;
    let frame = Frame::new(img_buf);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

#[derive(Clone)]
struct CachedHandleEntry {
    pixel_ptr: usize,
    width: u32,
    height: u32,
    handle: Arc<RenderImage>,
}

/// 剪贴板 GPUI `RenderImage` 分级 LRU 句柄缓存（缩略图 / 详情大图 / 应用图标物理隔离）
pub struct ClipboardImageHandleCache {
    thumbs: HashMap<ImageCacheKey, CachedHandleEntry>,
    thumb_lru: VecDeque<ImageCacheKey>,
    max_thumbs: usize,
    preview: Option<(u64, ImageCacheKey, CachedHandleEntry)>,
    app_icons: HashMap<String, CachedHandleEntry>,
    max_icons: usize,
}

impl Default for ClipboardImageHandleCache {
    fn default() -> Self {
        Self::new(180)
    }
}

impl ClipboardImageHandleCache {
    pub fn new(max_thumbs: usize) -> Self {
        Self {
            thumbs: HashMap::new(),
            thumb_lru: VecDeque::new(),
            max_thumbs: max_thumbs.clamp(32, 256),
            preview: None,
            app_icons: HashMap::new(),
            max_icons: 192,
        }
    }

    pub fn set_max_thumbs(&mut self, max_thumbs: usize) {
        self.max_thumbs = max_thumbs.clamp(32, 256);
        while self.thumb_lru.len() > self.max_thumbs {
            if let Some(oldest) = self.thumb_lru.pop_front() {
                self.thumbs.remove(&oldest);
            }
        }
    }

    fn touch_thumb(&mut self, key: &ImageCacheKey) {
        if let Some(pos) = self.thumb_lru.iter().position(|k| k == key) {
            self.thumb_lru.remove(pos);
        }
        self.thumb_lru.push_back(key.clone());
    }

    /// 按键与像素源指针获取或构建列表缩略图 `Arc<RenderImage>`
    pub fn get_or_build_thumb(
        &mut self,
        key: &ImageCacheKey,
        bitmap: &RgbaBitmap,
    ) -> Option<Arc<RenderImage>> {
        let ptr = Arc::as_ptr(&bitmap.pixels) as usize;
        if let Some(hit) = self.thumbs.get(key)
            && hit.pixel_ptr == ptr && hit.width == bitmap.width && hit.height == bitmap.height {
                let handle = Arc::clone(&hit.handle);
                self.touch_thumb(key);
                return Some(handle);
            }
        let handle = rgba_bitmap_to_render_image(bitmap)?;
        let entry = CachedHandleEntry {
            pixel_ptr: ptr,
            width: bitmap.width,
            height: bitmap.height,
            handle: Arc::clone(&handle),
        };
        if !self.thumbs.contains_key(key) {
            while self.thumb_lru.len() >= self.max_thumbs {
                if let Some(oldest) = self.thumb_lru.pop_front() {
                    self.thumbs.remove(&oldest);
                }
            }
            self.thumb_lru.push_back(key.clone());
        } else {
            self.touch_thumb(key);
        }
        self.thumbs.insert(key.clone(), entry);
        Some(handle)
    }

    /// 仅查已有缩略图句柄（纯渲染快路径，绝不阻塞）
    pub fn get_cached_thumb(&self, key: &ImageCacheKey) -> Option<Arc<RenderImage>> {
        self.thumbs.get(key).map(|e| Arc::clone(&e.handle))
    }

    /// 获取或构建右侧详情区大图 `Arc<RenderImage>`（单槽位，切换条目即自动回收旧 4K 纹理）
    pub fn get_or_build_preview(
        &mut self,
        item_id: u64,
        key: &ImageCacheKey,
        bitmap: &RgbaBitmap,
    ) -> Option<Arc<RenderImage>> {
        let ptr = Arc::as_ptr(&bitmap.pixels) as usize;
        if let Some((cid, ckey, entry)) = &self.preview
            && *cid == item_id
                && ckey == key
                && entry.pixel_ptr == ptr
                && entry.width == bitmap.width
                && entry.height == bitmap.height
            {
                return Some(Arc::clone(&entry.handle));
            }
        let handle = rgba_bitmap_to_render_image(bitmap)?;
        self.preview = Some((
            item_id,
            key.clone(),
            CachedHandleEntry {
                pixel_ptr: ptr,
                width: bitmap.width,
                height: bitmap.height,
                handle: Arc::clone(&handle),
            },
        ));
        Some(handle)
    }

    #[allow(dead_code)]
    pub fn get_preview_for_item(&self, item_id: u64) -> Option<Arc<RenderImage>> {
        self.preview
            .as_ref()
            .filter(|(id, _, _)| *id == item_id)
            .map(|(_, _, e)| Arc::clone(&e.handle))
    }

    /// 精确匹配 `(item_id, file_name)` 的详情大图句柄，防止 `replace_base` 原地替换图片后短暂命中旧图缓存。
    pub fn get_preview_for_item_file(
        &self,
        item_id: u64,
        file_name: &str,
    ) -> Option<Arc<RenderImage>> {
        self.preview
            .as_ref()
            .filter(|(id, key, _)| *id == item_id && key.file_name == file_name)
            .map(|(_, _, e)| Arc::clone(&e.handle))
    }

    #[allow(dead_code)]
    pub fn clear_preview(&mut self) {
        self.preview = None;
    }

    /// 获取或构建来源应用 32x32 图标 `Arc<RenderImage>`
    pub fn get_or_build_app_icon(
        &mut self,
        app_key: &str,
        bitmap: &RgbaBitmap,
    ) -> Option<Arc<RenderImage>> {
        let norm = app_key.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        let ptr = Arc::as_ptr(&bitmap.pixels) as usize;
        if let Some(hit) = self.app_icons.get(&norm)
            && hit.pixel_ptr == ptr && hit.width == bitmap.width && hit.height == bitmap.height {
                return Some(Arc::clone(&hit.handle));
            }
        let handle = rgba_bitmap_to_render_image(bitmap)?;
        if self.app_icons.len() >= self.max_icons && !self.app_icons.contains_key(&norm)
            && let Some(first) = self.app_icons.keys().next().cloned() {
                self.app_icons.remove(&first);
            }
        self.app_icons.insert(
            norm,
            CachedHandleEntry {
                pixel_ptr: ptr,
                width: bitmap.width,
                height: bitmap.height,
                handle: Arc::clone(&handle),
            },
        );
        Some(handle)
    }

    pub fn get_cached_app_icon(&self, raw_source_app: &str) -> Option<Arc<RenderImage>> {
        let norm = raw_source_app.trim().to_ascii_lowercase();
        self.app_icons.get(&norm).map(|e| Arc::clone(&e.handle))
    }

    /// 与 `MediaCache::trim_tiered` 对齐的分级修剪：
    /// - `clear_preview = true`：释放右侧详情大图；
    /// - `keep_hot_thumbs = Some(0)`：全清缩略图；
    /// - `keep_hot_thumbs = Some(k)`：仅保留最近热区 k 张缩略图；
    /// - `keep_hot_thumbs = None`：保留全部缩略图。
    pub fn trim_tiered(&mut self, clear_preview: bool, keep_hot_thumbs: Option<usize>) {
        if clear_preview {
            self.preview = None;
        }
        if let Some(keep_n) = keep_hot_thumbs {
            if keep_n == 0 {
                self.thumbs.clear();
                self.thumb_lru.clear();
            } else {
                while self.thumb_lru.len() > keep_n {
                    if let Some(oldest) = self.thumb_lru.pop_front() {
                        self.thumbs.remove(&oldest);
                    }
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn thumb_len(&self) -> usize {
        self.thumbs.len()
    }

    #[allow(dead_code)]
    pub fn icon_len(&self) -> usize {
        self.app_icons.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_rgba(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> RgbaBitmap {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&[r, g, b, a]);
        }
        RgbaBitmap {
            width: w,
            height: h,
            pixels: Arc::new(pixels),
        }
    }

    #[test]
    fn rgba_to_render_image_swaps_red_and_blue_to_bgra() {
        let bmp = mk_rgba(2, 2, 0xE1, 0x5A, 0x20, 0xFF);
        let ri = rgba_bitmap_to_render_image(&bmp).expect("valid render image");
        let bytes = ri.as_bytes(0).expect("frame 0 bytes");
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[0..4], &[0x20, 0x5A, 0xE1, 0xFF]);
    }

    #[test]
    fn handle_cache_hits_on_same_ptr_and_trims_lru_tiered() {
        let mut cache = ClipboardImageHandleCache::new(40);
        let bmp = mk_rgba(4, 4, 10, 20, 30, 255);
        for i in 0..35 {
            let key = ImageCacheKey {
                file_name: format!("img_{i}.png"),
                max_w: 64,
                max_h: 48,
            };
            let h1 = cache.get_or_build_thumb(&key, &bmp).expect("thumb");
            let h2 = cache.get_or_build_thumb(&key, &bmp).expect("thumb hit");
            assert!(Arc::ptr_eq(&h1, &h2));
        }
        assert_eq!(cache.thumb_len(), 35);

        let pkey = ImageCacheKey {
            file_name: "hero.png".into(),
            max_w: 800,
            max_h: 600,
        };
        assert!(cache.get_or_build_preview(99, &pkey, &bmp).is_some());
        assert!(cache.get_preview_for_item(99).is_some());
        assert!(cache.get_preview_for_item_file(99, "hero.png").is_some());
        assert!(cache.get_preview_for_item_file(99, "hero_v2.png").is_none());

        cache.trim_tiered(true, None);
        assert!(cache.get_preview_for_item(99).is_none());
        assert_eq!(cache.thumb_len(), 35);

        cache.trim_tiered(true, Some(12));
        assert_eq!(cache.thumb_len(), 12);

        cache.trim_tiered(true, Some(0));
        assert_eq!(cache.thumb_len(), 0);
    }
}
