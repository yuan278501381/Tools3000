// ─────────────────────────────────────────────────────────────────────────────
// media.rs — 原生 Win32 WIC 硬件加速图片/缩略图/应用图标/文件存在性后台调度与分级 LRU 缓存
//
// 世界级 HDD / Win10 / Win11 治理特性:
//   1. 0 额外图片解码 Crate 体积膨胀：复用 Windows 原生 WIC (SIMD 加速 PNG/JPEG/BMP/WebP)；
//   2. 严格按目标物理像素预缩放（列表 56x40*scale，右栏按预览盒尺寸），杜绝软件渲染器缩放 4K 原图；
//   3. 后台工作线程严格先在普通优先级下完成 COM/WIC 工厂初始化（避开 LdrpLoaderLock 优先级反转死锁），
//      随后切入 THREAD_MODE_BACKGROUND_BEGIN（内核最低 CPU + 最低磁盘 I/O 优先级），
//      退出前先恢复 THREAD_MODE_BACKGROUND_END 并显式释放 COM 工厂再 CoUninitialize；
//   4. 4 级有界优先级调度（Preview > FileProbe > LIFO 视口优先 Thumb > AppIcon）：
//      快速滚动机械盘图片列表时，滚出可视区窗口 [center-18..center+18] 的旧缩略图立即丢弃并
//      原子移出 in_flight，当前屏幕可见图片永远插队最先解码；
//   5. 分级缓存修剪（trim_tiered）：隐藏 15~45s 仅释放十几 MB 4K 预览大图，轻量缩略图按
//      HDD / 内存画像保留热点配额（keep_hot_thumbs），彻底消除机械盘反复随机寻道解码。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
};
use windows::core::{Interface, PCWSTR};

use crate::domain::{ParsedFileEntry, parse_file_entries};

const MAX_QUEUED_THUMBS: usize = 32;
const VIEWPORT_HALF_WINDOW_ROWS: usize = 18;

/// 与 `tools3000_clipboard_rs::blob_store::blob_shard_bucket` 1:1 对齐的 256 分桶哈希（零额外依赖）。
#[inline]
fn blob_shard_bucket_hex(safe_filename: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in safe_filename.bytes() {
        h ^= b.to_ascii_lowercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    let byte = ((h >> 24) ^ (h & 0xFF)) as u8;
    format!("{:02x}", byte)
}

/// 优先定位分桶目录 `blobs/<xx>/<name>`，未命中自动回退旧版平铺 `blobs/<name>`。
pub fn resolve_media_blob_path(blobs_dir: &Path, file_name: &str) -> PathBuf {
    let p = Path::new(file_name);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let base = file_name.rsplit(['\\', '/']).next().unwrap_or("").trim();
    if !base.is_empty() && base != "." && base != ".." {
        let sharded = blobs_dir.join(blob_shard_bucket_hex(base)).join(base);
        if sharded.is_file() {
            return sharded;
        }
        return blobs_dir.join(base);
    }
    blobs_dir.join(file_name)
}

#[derive(Debug, Clone)]
pub struct RgbaBitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageCacheKey {
    pub file_name: String,
    pub max_w: u32,
    pub max_h: u32,
}

#[derive(Debug, Clone)]
pub enum DecodedMediaResult {
    Thumb {
        key: ImageCacheKey,
        bitmap: RgbaBitmap,
    },
    Preview {
        item_id: u64,
        key: ImageCacheKey,
        bitmap: RgbaBitmap,
    },
    AppIcon {
        app_key: String,
        bitmap: RgbaBitmap,
    },
    FileEntries {
        item_id: u64,
        generation: u64,
        entries: Vec<ParsedFileEntry>,
    },
}

#[derive(Debug, Clone)]
struct ThumbJob {
    row_index: usize,
    key: ImageCacheKey,
    primary_path: PathBuf,
    fallback_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct PreviewJob {
    item_id: u64,
    generation: u64,
    key: ImageCacheKey,
    path: PathBuf,
}

#[derive(Debug, Clone)]
struct FileProbeJob {
    item_id: u64,
    generation: u64,
    raw_text: String,
}

#[derive(Debug, Clone)]
struct AppIconJob {
    app_key: String,
    data_url: String,
}

enum ScheduledWork {
    Preview(PreviewJob),
    FileProbe(FileProbeJob),
    Thumb(ThumbJob),
    AppIcon(AppIconJob),
    Shutdown,
}

struct MediaJobQueue {
    shutdown: bool,
    preview: Option<PreviewJob>,
    file_probe: Option<FileProbeJob>,
    thumbs: VecDeque<ThumbJob>,
    in_flight_thumbs: HashSet<ImageCacheKey>,
    app_icons: VecDeque<AppIconJob>,
    viewport_center: usize,
    viewport_half_window: usize,
    skipped_stale_thumbs: u64,
}

impl MediaJobQueue {
    fn new() -> Self {
        Self {
            shutdown: false,
            preview: None,
            file_probe: None,
            thumbs: VecDeque::new(),
            in_flight_thumbs: HashSet::new(),
            app_icons: VecDeque::new(),
            viewport_center: 0,
            viewport_half_window: VIEWPORT_HALF_WINDOW_ROWS,
            skipped_stale_thumbs: 0,
        }
    }

    fn update_viewport_row(&mut self, row: usize) {
        self.viewport_center = row;
    }

    fn enqueue_thumb(&mut self, job: ThumbJob) -> bool {
        if !self.in_flight_thumbs.insert(job.key.clone()) {
            return false;
        }
        while self.thumbs.len() >= MAX_QUEUED_THUMBS {
            if let Some(evicted) = self.thumbs.pop_front() {
                self.in_flight_thumbs.remove(&evicted.key);
                self.skipped_stale_thumbs = self.skipped_stale_thumbs.saturating_add(1);
            }
        }
        self.thumbs.push_back(job);
        true
    }

    fn has_pending_work(&self) -> bool {
        self.shutdown
            || self.preview.is_some()
            || self.file_probe.is_some()
            || !self.thumbs.is_empty()
            || !self.app_icons.is_empty()
    }

    /// 严格按 4 级优先级出队：Preview > FileProbe > 视口内 LIFO Thumb > AppIcon
    fn pop_next_work(&mut self) -> Option<ScheduledWork> {
        if self.shutdown {
            return Some(ScheduledWork::Shutdown);
        }
        if let Some(preview) = self.preview.take() {
            return Some(ScheduledWork::Preview(preview));
        }
        if let Some(probe) = self.file_probe.take() {
            return Some(ScheduledWork::FileProbe(probe));
        }
        while let Some(thumb) = self.thumbs.pop_back() {
            let dist = thumb.row_index.abs_diff(self.viewport_center);
            if dist > self.viewport_half_window {
                self.in_flight_thumbs.remove(&thumb.key);
                self.skipped_stale_thumbs = self.skipped_stale_thumbs.saturating_add(1);
                continue;
            }
            return Some(ScheduledWork::Thumb(thumb));
        }
        if let Some(icon) = self.app_icons.pop_front() {
            return Some(ScheduledWork::AppIcon(icon));
        }
        None
    }

    fn finish_thumb_in_flight(&mut self, key: &ImageCacheKey) {
        self.in_flight_thumbs.remove(key);
    }

    fn clear_pending_thumbs(&mut self) {
        self.thumbs.clear();
        self.in_flight_thumbs.clear();
    }
}

pub struct MediaCache {
    blobs_dir: PathBuf,
    thumbs: HashMap<ImageCacheKey, RgbaBitmap>,
    thumb_lru: VecDeque<ImageCacheKey>,
    preview_cache: Option<(u64, ImageCacheKey, RgbaBitmap)>,
    app_icons: HashMap<String, RgbaBitmap>,
    app_names: HashMap<String, String>,
    in_flight_icons: HashSet<String>,
    queue: Arc<(Mutex<MediaJobQueue>, Condvar)>,
    worker: Option<JoinHandle<()>>,
    preview_gen: Arc<AtomicU64>,
    file_probe_gen: Arc<AtomicU64>,
    max_thumbs: usize,
}

impl MediaCache {
    pub fn new(
        blobs_dir: PathBuf,
        on_decoded: Arc<dyn Fn(DecodedMediaResult) + Send + Sync>,
    ) -> Self {
        let queue = Arc::new((Mutex::new(MediaJobQueue::new()), Condvar::new()));
        let preview_gen = Arc::new(AtomicU64::new(0));
        let file_probe_gen = Arc::new(AtomicU64::new(0));
        let worker_queue = queue.clone();
        let worker_preview_gen = preview_gen.clone();
        let worker_file_probe_gen = file_probe_gen.clone();

        let worker = thread::Builder::new()
            .name("T3k-ClipMedia".to_string())
            .spawn(move || {
                // 关键修复（杜绝优先级反转死锁）：
                // 必须先在普通线程优先级下完成 CoInitializeEx 与 CoCreateInstance(CLSID_WICImagingFactory)
                // （会加载 WindowsCodecs.dll 并持有进程级 LdrpLoaderLock / COM 锁），
                // 初始化完毕后再切换至 THREAD_MODE_BACKGROUND_BEGIN 进入低优解码循环。
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                {
                    let factory: Option<IWICImagingFactory> = unsafe {
                        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
                    };
                    let entered_bg = unsafe {
                        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN).is_ok()
                    };

                    'worker: loop {
                        let next_work = {
                            let (lock, cv) = &*worker_queue;
                            let Ok(mut guard) = lock.lock() else {
                                break 'worker;
                            };
                            while !guard.has_pending_work() {
                                guard = match cv.wait(guard) {
                                    Ok(g) => g,
                                    Err(_) => break 'worker,
                                };
                            }
                            guard.pop_next_work()
                        };

                        let Some(work) = next_work else {
                            continue;
                        };

                        match work {
                            ScheduledWork::Shutdown => break,
                            ScheduledWork::FileProbe(job) => {
                                if worker_file_probe_gen.load(Ordering::Acquire) != job.generation {
                                    continue;
                                }
                                let entries = parse_file_entries(&job.raw_text, true);
                                if worker_file_probe_gen.load(Ordering::Acquire) == job.generation {
                                    on_decoded(DecodedMediaResult::FileEntries {
                                        item_id: job.item_id,
                                        generation: job.generation,
                                        entries,
                                    });
                                }
                            }
                            ScheduledWork::Thumb(job) => {
                                let decoded = factory.as_ref().and_then(|f| {
                                    decode_image_file_scaled(
                                        f,
                                        &job.primary_path,
                                        job.key.max_w,
                                        job.key.max_h,
                                    )
                                    .or_else(|| {
                                        job.fallback_path.as_ref().and_then(|fb| {
                                            decode_image_file_scaled(
                                                f,
                                                fb,
                                                job.key.max_w,
                                                job.key.max_h,
                                            )
                                        })
                                    })
                                });
                                if let Ok(mut guard) = worker_queue.0.lock() {
                                    guard.finish_thumb_in_flight(&job.key);
                                }
                                if let Some(bitmap) = decoded {
                                    on_decoded(DecodedMediaResult::Thumb {
                                        key: job.key,
                                        bitmap,
                                    });
                                }
                            }
                            ScheduledWork::Preview(job) => {
                                if worker_preview_gen.load(Ordering::Acquire) != job.generation {
                                    continue;
                                }
                                let decoded = factory.as_ref().and_then(|f| {
                                    decode_image_file_scaled(
                                        f,
                                        &job.path,
                                        job.key.max_w,
                                        job.key.max_h,
                                    )
                                });
                                if let Some(bitmap) = decoded
                                    && worker_preview_gen.load(Ordering::Acquire) == job.generation
                                {
                                    on_decoded(DecodedMediaResult::Preview {
                                        item_id: job.item_id,
                                        key: job.key,
                                        bitmap,
                                    });
                                }
                            }
                            ScheduledWork::AppIcon(job) => {
                                if let Some(f) = factory.as_ref()
                                    && let Some(png_bytes) = decode_base64_data_url(&job.data_url)
                                    && let Some(bitmap) =
                                        decode_image_bytes_scaled(f, &png_bytes, 32, 32)
                                {
                                    on_decoded(DecodedMediaResult::AppIcon {
                                        app_key: job.app_key,
                                        bitmap,
                                    });
                                }
                            }
                        }
                    }
                    // 释放 COM 指针与 CoUninitialize 前恢复普通优先级，杜绝退出阶段低优持锁
                    if entered_bg {
                        unsafe {
                            let _ =
                                SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
                        }
                    }
                    // 确保 IWICImagingFactory COM 指针严格在 CoUninitialize() 之前释放，绝不跨公寓析构
                    drop(factory);
                }

                if com_ok {
                    unsafe {
                        CoUninitialize();
                    }
                }
            })
            .ok();

        Self {
            blobs_dir,
            thumbs: HashMap::new(),
            thumb_lru: VecDeque::new(),
            preview_cache: None,
            app_icons: HashMap::new(),
            app_names: HashMap::new(),
            in_flight_icons: HashSet::new(),
            queue,
            worker,
            preview_gen,
            file_probe_gen,
            max_thumbs: 180,
        }
    }

    pub fn set_blobs_dir(&mut self, dir: PathBuf) {
        self.blobs_dir = dir;
    }

    pub fn set_max_thumbs(&mut self, max_thumbs: usize) {
        let clamped = max_thumbs.clamp(32, 256);
        self.max_thumbs = clamped;
        while self.thumb_lru.len() > self.max_thumbs {
            if let Some(oldest) = self.thumb_lru.pop_front() {
                self.thumbs.remove(&oldest);
            }
        }
    }

    pub fn max_thumbs(&self) -> usize {
        self.max_thumbs
    }

    pub fn update_viewport_row(&mut self, row: usize) {
        if let Ok(mut q) = self.queue.0.lock() {
            q.update_viewport_row(row);
        }
    }

    pub fn get_thumb(&self, key: &ImageCacheKey) -> Option<&RgbaBitmap> {
        self.thumbs.get(key)
    }

    fn touch_thumb_lru(&mut self, key: &ImageCacheKey) {
        if let Some(pos) = self.thumb_lru.iter().position(|k| k == key) {
            self.thumb_lru.remove(pos);
        }
        self.thumb_lru.push_back(key.clone());
    }

    pub fn request_thumb(
        &mut self,
        row_index: usize,
        image_file: &str,
        width: u32,
        height: u32,
        max_w: u32,
        max_h: u32,
    ) -> Option<RgbaBitmap> {
        if image_file.is_empty() {
            return None;
        }
        let key = ImageCacheKey {
            file_name: image_file.to_string(),
            max_w: max_w.clamp(32, 320),
            max_h: max_h.clamp(24, 240),
        };
        if let Some(hit) = self.thumbs.get(&key).cloned() {
            self.touch_thumb_lru(&key);
            return Some(hit);
        }

        let full_path = resolve_media_blob_path(&self.blobs_dir, image_file);
        let (primary_path, fallback_path) =
            if let Some(thumb_name) =
                crate::domain::resolve_thumbnail_filename(image_file, width, height)
            {
                (
                    resolve_media_blob_path(&self.blobs_dir, &thumb_name),
                    Some(full_path),
                )
            } else {
                (full_path, None)
            };

        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.update_viewport_row(row_index);
            if q.enqueue_thumb(ThumbJob {
                row_index,
                key,
                primary_path,
                fallback_path,
            }) {
                cv.notify_one();
            }
        }
        None
    }

    pub fn request_preview(
        &mut self,
        item_id: u64,
        image_file: &str,
        max_w: u32,
        max_h: u32,
    ) -> Option<RgbaBitmap> {
        if image_file.is_empty() {
            return None;
        }
        let key = ImageCacheKey {
            file_name: image_file.to_string(),
            max_w: max_w.clamp(160, 1920),
            max_h: max_h.clamp(120, 1280),
        };
        if let Some((cached_id, cached_key, bmp)) = &self.preview_cache
            && *cached_id == item_id
            && *cached_key == key
        {
            return Some(bmp.clone());
        }
        let generation = self.preview_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let path = resolve_media_blob_path(&self.blobs_dir, image_file);
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.preview = Some(PreviewJob {
                item_id,
                generation,
                key,
                path,
            });
            cv.notify_one();
        }
        None
    }

    /// 异步低优探测详情区文件条目存在性与目录标志，彻底避免机械盘休眠或离线 SMB 路径阻塞 UI 线程
    pub fn request_file_probe(&mut self, item_id: u64, raw_text: String) -> u64 {
        let generation = self
            .file_probe_gen
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.file_probe = Some(FileProbeJob {
                item_id,
                generation,
                raw_text,
            });
            cv.notify_one();
        }
        generation
    }

    pub fn current_file_probe_gen(&self) -> u64 {
        self.file_probe_gen.load(Ordering::Acquire)
    }

    pub fn upsert_app_meta(
        &mut self,
        app_key: String,
        friendly_name: String,
        icon_data_url: String,
    ) {
        let k = app_key.to_ascii_lowercase();
        if !friendly_name.is_empty() {
            self.app_names.insert(k.clone(), friendly_name);
        }
        if !icon_data_url.is_empty()
            && !self.app_icons.contains_key(&k)
            && self.in_flight_icons.insert(k.clone())
        {
            let (lock, cv) = &*self.queue;
            if let Ok(mut q) = lock.lock() {
                q.app_icons.push_back(AppIconJob {
                    app_key: k,
                    data_url: icon_data_url,
                });
                cv.notify_one();
            }
        }
    }

    pub fn app_display_name(&self, raw_source_app: &str) -> String {
        let key = raw_source_app.trim().to_ascii_lowercase();
        if let Some(name) = self.app_names.get(&key)
            && !name.is_empty()
        {
            return name.clone();
        }
        crate::domain::fallback_app_display_name(raw_source_app)
    }

    pub fn get_app_icon(&self, raw_source_app: &str) -> Option<&RgbaBitmap> {
        let key = raw_source_app.trim().to_ascii_lowercase();
        self.app_icons.get(&key)
    }

    pub fn insert_decoded(&mut self, result: DecodedMediaResult) {
        match result {
            DecodedMediaResult::Thumb { key, bitmap } => {
                if !self.thumbs.contains_key(&key) {
                    while self.thumb_lru.len() >= self.max_thumbs {
                        if let Some(oldest) = self.thumb_lru.pop_front() {
                            self.thumbs.remove(&oldest);
                        }
                    }
                    self.thumb_lru.push_back(key.clone());
                } else {
                    self.touch_thumb_lru(&key);
                }
                self.thumbs.insert(key, bitmap);
            }
            DecodedMediaResult::Preview {
                item_id,
                key,
                bitmap,
            } => {
                self.preview_cache = Some((item_id, key, bitmap));
            }
            DecodedMediaResult::AppIcon { app_key, bitmap } => {
                self.in_flight_icons.remove(&app_key);
                if self.app_icons.len() >= 192
                    && let Some(first_key) = self.app_icons.keys().next().cloned()
                {
                    self.app_icons.remove(&first_key);
                }
                self.app_icons.insert(app_key, bitmap);
            }
            DecodedMediaResult::FileEntries { .. } => {}
        }
    }

    /// 分级缓存修剪：
    /// - keep_hot_thumbs = None：仅释放 4K 大预览图，100% 保留轻量缩略图（第 1 阶段 15~45s 清理）；
    /// - keep_hot_thumbs = Some(0)：全清缩略图与预览；
    /// - keep_hot_thumbs = Some(k)：仅保留最近热区 k 张缩略图，避免 HDD 反复随机寻道重解。
    pub fn trim_tiered(&mut self, clear_preview: bool, keep_hot_thumbs: Option<usize>) {
        if clear_preview {
            self.preview_cache = None;
            self.preview_gen.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut q) = self.queue.0.lock() {
                q.preview = None;
            }
        }
        if let Some(keep_n) = keep_hot_thumbs {
            if keep_n == 0 {
                self.thumbs.clear();
                self.thumb_lru.clear();
                if let Ok(mut q) = self.queue.0.lock() {
                    q.clear_pending_thumbs();
                }
            } else {
                while self.thumb_lru.len() > keep_n {
                    if let Some(oldest) = self.thumb_lru.pop_front() {
                        self.thumbs.remove(&oldest);
                    }
                }
            }
        }
    }

    /// 清空全部重型图片 RGBA 缓存（保留轻量 32x32 App 图标）
    pub fn trim_heavy_caches(&mut self) {
        self.trim_tiered(true, Some(0));
    }

    pub fn thumb_count(&self) -> usize {
        self.thumbs.len()
    }

    pub fn icon_count(&self) -> usize {
        self.app_icons.len()
    }

    pub fn skipped_stale_thumbs(&self) -> u64 {
        self.queue
            .0
            .lock()
            .map(|q| q.skipped_stale_thumbs)
            .unwrap_or(0)
    }
}

impl Drop for MediaCache {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.queue;
            if let Ok(mut q) = lock.lock() {
                q.shutdown = true;
                cv.notify_all();
            }
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn decode_image_file_scaled(
    factory: &IWICImagingFactory,
    path: &Path,
    max_w: u32,
    max_h: u32,
) -> Option<RgbaBitmap> {
    if !path.is_file() {
        return None;
    }
    let mut wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    wide.push(0);
    unsafe {
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        scale_wic_source_to_rgba(
            factory,
            &frame.cast::<IWICBitmapSource>().ok()?,
            max_w,
            max_h,
        )
    }
}

fn decode_image_bytes_scaled(
    factory: &IWICImagingFactory,
    bytes: &[u8],
    max_w: u32,
    max_h: u32,
) -> Option<RgbaBitmap> {
    if bytes.is_empty() {
        return None;
    }
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(hglobal);
        let stream = CreateStreamOnHGlobal(hglobal, true).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        scale_wic_source_to_rgba(
            factory,
            &frame.cast::<IWICBitmapSource>().ok()?,
            max_w,
            max_h,
        )
    }
}

unsafe fn scale_wic_source_to_rgba(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
    max_w: u32,
    max_h: u32,
) -> Option<RgbaBitmap> {
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    unsafe {
        source.GetSize(&mut src_w, &mut src_h).ok()?;
    }
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let (dst_w, dst_h) = compute_fit_dimensions(src_w, src_h, max_w, max_h);
    let scaled_source: IWICBitmapSource = if dst_w != src_w || dst_h != src_h {
        unsafe {
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(source, dst_w, dst_h, WICBitmapInterpolationModeFant)
                .ok()?;
            scaler.cast().ok()?
        }
    } else {
        source.clone()
    };

    let stride = dst_w.checked_mul(4)?;
    let buf_len = (stride as usize).checked_mul(dst_h as usize)?;
    if buf_len == 0 || buf_len > 32 * 1024 * 1024 {
        return None;
    }
    let mut pixels = vec![0u8; buf_len];
    unsafe {
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaled_source,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
    }
    Some(RgbaBitmap {
        width: dst_w,
        height: dst_h,
        pixels: Arc::new(pixels),
    })
}

pub fn compute_fit_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w <= max_w && src_h <= max_h {
        return (src_w.max(1), src_h.max(1));
    }
    let rw = max_w as f64 / src_w as f64;
    let rh = max_h as f64 / src_h as f64;
    let ratio = rw.min(rh);
    let w = ((src_w as f64 * ratio).round() as u32).clamp(1, max_w.max(1));
    let h = ((src_h as f64 * ratio).round() as u32).clamp(1, max_h.max(1));
    (w, h)
}

/// 零依赖轻量 Base64 解码器（解析 data:image/png;base64,... 应用图标）
pub fn decode_base64_data_url(url: &str) -> Option<Vec<u8>> {
    let b64 = url.split_once("base64,")?.1.trim();
    if b64.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity((b64.len() * 3) / 4);
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for byte in b64.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// 供多线程共享缓存访问的便捷包装
pub type SharedMediaCache = Arc<Mutex<MediaCache>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_thumb_job(row: usize) -> ThumbJob {
        ThumbJob {
            row_index: row,
            key: ImageCacheKey {
                file_name: format!("img_{row}.png"),
                max_w: 64,
                max_h: 48,
            },
            primary_path: PathBuf::from(format!("img_{row}.png")),
            fallback_path: None,
        }
    }

    #[test]
    fn computes_aspect_preserving_fit_dimensions() {
        assert_eq!(compute_fit_dimensions(3115, 1920, 112, 80), (112, 69));
        assert_eq!(compute_fit_dimensions(200, 100, 500, 500), (200, 100));
        assert_eq!(compute_fit_dimensions(1000, 2000, 400, 400), (200, 400));
    }

    #[test]
    fn decodes_base64_data_url_correctly() {
        let decoded = decode_base64_data_url("data:image/png;base64,SGVsbG8=").unwrap();
        assert_eq!(decoded, b"Hello");
        assert!(decode_base64_data_url("not-a-data-url").is_none());
    }

    #[test]
    fn lifo_viewport_queue_skips_offscreen_rows_and_releases_inflight() {
        let mut q = MediaJobQueue::new();
        for row in 0..50 {
            q.update_viewport_row(row);
            assert!(q.enqueue_thumb(dummy_thumb_job(row)));
        }
        assert_eq!(q.thumbs.len(), MAX_QUEUED_THUMBS);
        assert!(q.skipped_stale_thumbs >= 18);

        q.update_viewport_row(49);
        match q.pop_next_work() {
            Some(ScheduledWork::Thumb(job)) => {
                assert_eq!(job.row_index, 49);
                q.finish_thumb_in_flight(&job.key);
            }
            _ => panic!("expected top visible thumb row 49"),
        }

        q.update_viewport_row(0);
        let popped = q.pop_next_work();
        if let Some(ScheduledWork::Thumb(job)) = popped {
            assert!(job.row_index <= VIEWPORT_HALF_WINDOW_ROWS);
        }
        assert!(q.enqueue_thumb(dummy_thumb_job(45)));
    }

    #[test]
    fn preview_and_file_probe_preempt_thumb_queue() {
        let mut q = MediaJobQueue::new();
        assert!(q.enqueue_thumb(dummy_thumb_job(0)));
        q.file_probe = Some(FileProbeJob {
            item_id: 7,
            generation: 1,
            raw_text: "C:\\a.txt".to_string(),
        });
        q.preview = Some(PreviewJob {
            item_id: 9,
            generation: 2,
            key: ImageCacheKey {
                file_name: "hero.png".to_string(),
                max_w: 800,
                max_h: 600,
            },
            path: PathBuf::from("hero.png"),
        });

        assert!(matches!(q.pop_next_work(), Some(ScheduledWork::Preview(_))));
        assert!(matches!(
            q.pop_next_work(),
            Some(ScheduledWork::FileProbe(_))
        ));
        assert!(matches!(q.pop_next_work(), Some(ScheduledWork::Thumb(_))));
    }

    #[test]
    fn tiered_trim_preserves_hot_thumbs_while_releasing_preview() {
        let mut cache = MediaCache::new(PathBuf::from("."), Arc::new(|_| {}));
        cache.set_max_thumbs(40);
        let bmp = RgbaBitmap {
            width: 2,
            height: 2,
            pixels: Arc::new(vec![255u8; 16]),
        };
        for i in 0..30 {
            cache.insert_decoded(DecodedMediaResult::Thumb {
                key: ImageCacheKey {
                    file_name: format!("t_{i}.png"),
                    max_w: 64,
                    max_h: 48,
                },
                bitmap: bmp.clone(),
            });
        }
        cache.insert_decoded(DecodedMediaResult::Preview {
            item_id: 1,
            key: ImageCacheKey {
                file_name: "big.png".to_string(),
                max_w: 1200,
                max_h: 800,
            },
            bitmap: bmp.clone(),
        });
        assert_eq!(cache.thumb_count(), 30);
        assert!(cache.preview_cache.is_some());

        cache.trim_tiered(true, None);
        assert!(cache.preview_cache.is_none());
        assert_eq!(cache.thumb_count(), 30);

        cache.trim_tiered(true, Some(16));
        assert_eq!(cache.thumb_count(), 16);
        assert!(
            cache
                .get_thumb(&ImageCacheKey {
                    file_name: "t_29.png".to_string(),
                    max_w: 64,
                    max_h: 48,
                })
                .is_some()
        );
        assert!(
            cache
                .get_thumb(&ImageCacheKey {
                    file_name: "t_0.png".to_string(),
                    max_w: 64,
                    max_h: 48,
                })
                .is_none()
        );

        cache.trim_tiered(true, Some(0));
        assert_eq!(cache.thumb_count(), 0);
    }
}
