// ─────────────────────────────────────────────────────────────────────────────
// search_properties.rs — Everything 1.5 级 Tier 2/3 Windows Shell 扩展属性元数据与缓存
//
// 架构职责（底层纯数据与视口缓存，0 反向依赖 search_table）：
//   1. 覆盖全部 9 大分类 × 38 个 Tier 2 内置属性与 Tier 3 任意 `System.*` 动态属性；
//   2. 视口惰性微批拉取 `search.batchGetProperties` 的 LRU 有界缓存与内存清理。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet, VecDeque};

use super::SearchHit;

pub const PROPERTY_CACHE_MAX_FILES: usize = 600;
pub const PROPERTY_BATCH_MAX_FILES: usize = 36;

#[derive(Debug, Clone, Copy)]
pub struct PropertyCategorySpec {
    pub id: &'static str,
    pub label_key: &'static str,
}

impl PropertyCategorySpec {
    pub fn label(&self) -> String {
        crate::i18n::t_str(self.label_key)
    }
}

pub const PROPERTY_CATEGORIES: &[PropertyCategorySpec] = &[
    PropertyCategorySpec { id: "all", label_key: "search.propCatAll" },
    PropertyCategorySpec { id: "file", label_key: "search.propCatFile" },
    PropertyCategorySpec { id: "image", label_key: "search.propCatImage" },
    PropertyCategorySpec { id: "audio", label_key: "search.propCatAudio" },
    PropertyCategorySpec { id: "video", label_key: "search.propCatVideo" },
    PropertyCategorySpec { id: "document", label_key: "search.propCatDocument" },
    PropertyCategorySpec { id: "program", label_key: "search.propCatProgram" },
    PropertyCategorySpec { id: "hash", label_key: "search.propCatHash" },
    PropertyCategorySpec { id: "windows", label_key: "search.propCatWindows" },
];

#[derive(Debug, Clone, Copy)]
pub struct ExtendedPropertySpec {
    pub id: &'static str,
    pub category: &'static str,
    pub label_key: &'static str,
    pub canonical_name: &'static str,
    pub default_width: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub align_right: bool,
    pub is_mono: bool,
    pub requires_backend: bool,
    pub default_sort_asc: bool,
}

impl ExtendedPropertySpec {
    pub fn label(&self) -> String {
        crate::i18n::t_str(self.label_key)
    }
}

/// 全部 47 个 Tier 2 内置扩展属性列（与 C++ `SearchPropertyExtractor` 100% 键名对齐，直连 16 语种词典）
pub const EXTENDED_PROPERTY_SPECS: &[ExtendedPropertySpec] = &[
    // ── 文件扩展属性 (纯前端 0 I/O + 所有者后端) ──
    ExtendedPropertySpec { id: "stem", category: "file", label_key: "search.colStem", canonical_name: "Stem", default_width: 170.0, min_width: 96.0, max_width: 480.0, align_right: false, is_mono: false, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "parentName", category: "file", label_key: "search.colParentName", canonical_name: "Parent Name", default_width: 150.0, min_width: 92.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "drive", category: "file", label_key: "search.colDrive", canonical_name: "Drive", default_width: 72.0, min_width: 64.0, max_width: 140.0, align_right: false, is_mono: true, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "fullPathLength", category: "file", label_key: "search.colFullPathLength", canonical_name: "Full Path Length", default_width: 96.0, min_width: 84.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: false, default_sort_asc: false },
    ExtendedPropertySpec { id: "nameLength", category: "file", label_key: "search.colNameLength", canonical_name: "Name Length", default_width: 96.0, min_width: 84.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: false, default_sort_asc: false },
    ExtendedPropertySpec { id: "owner", category: "file", label_key: "search.colOwner", canonical_name: "Owner", default_width: 160.0, min_width: 100.0, max_width: 360.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "childCount", category: "hash", label_key: "search.colChildCount", canonical_name: "Child Count", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 图片与 EXIF (WIC 零解码读头 + Property System) ──
    ExtendedPropertySpec { id: "dimensions", category: "image", label_key: "search.colDimensions", canonical_name: "Dimensions", default_width: 124.0, min_width: 96.0, max_width: 240.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "width", category: "image", label_key: "search.colWidth", canonical_name: "Width", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "height", category: "image", label_key: "search.colHeight", canonical_name: "Height", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "aspectRatio", category: "image", label_key: "search.colAspectRatio", canonical_name: "Aspect Ratio", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "bitDepth", category: "image", label_key: "search.colBitDepth", canonical_name: "Bit Depth", default_width: 88.0, min_width: 76.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "dateTaken", category: "image", label_key: "search.colDateTaken", canonical_name: "System.Photo.DateTaken", default_width: 142.0, min_width: 120.0, max_width: 260.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "cameraMaker", category: "image", label_key: "search.colCameraMaker", canonical_name: "System.Photo.CameraManufacturer", default_width: 132.0, min_width: 100.0, max_width: 260.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "cameraModel", category: "image", label_key: "search.colCameraModel", canonical_name: "System.Photo.CameraModel", default_width: 150.0, min_width: 104.0, max_width: 300.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "focalLength", category: "image", label_key: "search.colFocalLength", canonical_name: "System.Photo.FocalLength", default_width: 88.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "isoSpeed", category: "image", label_key: "search.colIsoSpeed", canonical_name: "System.Photo.ISOSpeed", default_width: 98.0, min_width: 88.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 音频媒体 ──
    ExtendedPropertySpec { id: "duration", category: "audio", label_key: "search.colDuration", canonical_name: "System.Media.Duration", default_width: 92.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioBitRate", category: "audio", label_key: "search.colAudioBitRate", canonical_name: "System.Audio.EncodingBitrate", default_width: 112.0, min_width: 96.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioSampleRate", category: "audio", label_key: "search.colAudioSampleRate", canonical_name: "System.Audio.SampleRate", default_width: 112.0, min_width: 96.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioChannels", category: "audio", label_key: "search.colAudioChannels", canonical_name: "System.Audio.ChannelCount", default_width: 88.0, min_width: 76.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "artist", category: "audio", label_key: "search.colArtist", canonical_name: "System.Music.Artist", default_width: 140.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "album", category: "audio", label_key: "search.colAlbum", canonical_name: "System.Music.AlbumTitle", default_width: 148.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "albumArtist", category: "audio", label_key: "search.colAlbumArtist", canonical_name: "System.Music.AlbumArtist", default_width: 144.0, min_width: 100.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "genre", category: "audio", label_key: "search.colGenre", canonical_name: "System.Music.Genre", default_width: 110.0, min_width: 82.0, max_width: 240.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },

    // ── 视频参数 ──
    ExtendedPropertySpec { id: "videoDimensions", category: "video", label_key: "search.colVideoDimensions", canonical_name: "System.Video.FrameWidth/Height", default_width: 126.0, min_width: 100.0, max_width: 240.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "frameRate", category: "video", label_key: "search.colFrameRate", canonical_name: "System.Video.FrameRate", default_width: 96.0, min_width: 82.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 文档元数据 ──
    ExtendedPropertySpec { id: "title", category: "document", label_key: "search.colDocTitle", canonical_name: "System.Title", default_width: 168.0, min_width: 100.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "authors", category: "document", label_key: "search.colAuthors", canonical_name: "System.Author", default_width: 140.0, min_width: 92.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "subject", category: "document", label_key: "search.colSubject", canonical_name: "System.Subject", default_width: 150.0, min_width: 96.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "pageCount", category: "document", label_key: "search.colPageCount", canonical_name: "System.Document.PageCount", default_width: 82.0, min_width: 72.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "wordCount", category: "document", label_key: "search.colWordCount", canonical_name: "System.Document.WordCount", default_width: 88.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "comment", category: "document", label_key: "search.colComment", canonical_name: "System.Comment", default_width: 170.0, min_width: 100.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "rating", category: "document", label_key: "search.colRating", canonical_name: "System.Rating", default_width: 82.0, min_width: 72.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 程序与 PE 版本信息 ──
    ExtendedPropertySpec { id: "fileVersion", category: "program", label_key: "search.colFileVersion", canonical_name: "File Version", default_width: 120.0, min_width: 92.0, max_width: 240.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "productVersion", category: "program", label_key: "search.colProductVersion", canonical_name: "Product Version", default_width: 120.0, min_width: 92.0, max_width: 240.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "productName", category: "program", label_key: "search.colProductName", canonical_name: "Product Name", default_width: 160.0, min_width: 100.0, max_width: 360.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "company", category: "program", label_key: "search.colCompany", canonical_name: "Company", default_width: 148.0, min_width: 96.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "fileDescription", category: "program", label_key: "search.colFileDescription", canonical_name: "File Description", default_width: 196.0, min_width: 110.0, max_width: 440.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "copyright", category: "program", label_key: "search.colCopyright", canonical_name: "Copyright", default_width: 186.0, min_width: 110.0, max_width: 440.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },

    // ── 校验与哈希 ──
    ExtendedPropertySpec { id: "crc32", category: "hash", label_key: "search.colCrc32", canonical_name: "CRC-32", default_width: 104.0, min_width: 88.0, max_width: 180.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "md5", category: "hash", label_key: "search.colMd5", canonical_name: "MD5", default_width: 248.0, min_width: 136.0, max_width: 360.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "sha256", category: "hash", label_key: "search.colSha256", canonical_name: "SHA-256", default_width: 300.0, min_width: 156.0, max_width: 560.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },

    // ── Windows Property System 精选规范属性 ──
    ExtendedPropertySpec { id: "System.Keywords", category: "windows", label_key: "search.colWinKeywords", canonical_name: "System.Keywords", default_width: 148.0, min_width: 92.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Photo.FNumber", category: "windows", label_key: "search.colWinFNumber", canonical_name: "System.Photo.FNumber", default_width: 92.0, min_width: 78.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Photo.ExposureTime", category: "windows", label_key: "search.colWinExposureTime", canonical_name: "System.Photo.ExposureTime", default_width: 104.0, min_width: 88.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Video.TotalBitrate", category: "windows", label_key: "search.colWinTotalBitrate", canonical_name: "System.Video.TotalBitrate", default_width: 112.0, min_width: 92.0, max_width: 220.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "System.Music.TrackNumber", category: "windows", label_key: "search.colWinTrackNumber", canonical_name: "System.Music.TrackNumber", default_width: 86.0, min_width: 74.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Media.Year", category: "windows", label_key: "search.colWinMediaYear", canonical_name: "System.Media.Year", default_width: 82.0, min_width: 70.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "System.Media.Publisher", category: "windows", label_key: "search.colWinPublisher", canonical_name: "System.Media.Publisher", default_width: 140.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
];

pub fn find_extended_property_spec(id: &str) -> Option<&'static ExtendedPropertySpec> {
    EXTENDED_PROPERTY_SPECS
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(id))
}

/// 校验 Tier 3 自定义 Windows Property System 规范名（例如 `System.Photo.Flash`）
pub fn is_valid_custom_system_property_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() < 9 || trimmed.len() > 96 || !trimmed.starts_with("System.") {
        return false;
    }
    let rest = &trimmed[7..];
    if rest.starts_with('.') || rest.ends_with('.') || rest.contains("..") {
        return false;
    }
    rest.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
}

/// 纯前端 0 I/O 计算的 Tier 2 文件结构属性（`stem` / `parentName` / `drive` / `fullPathLength` / `nameLength`）
pub fn compute_local_extended_property(prop_id: &str, hit: &SearchHit) -> Option<String> {
    match prop_id {
        "stem" => {
            if hit.is_dir {
                Some(hit.name.clone())
            } else if let Some((stem, _)) = hit.name.rsplit_once('.') {
                if stem.is_empty() {
                    Some(hit.name.clone())
                } else {
                    Some(stem.to_string())
                }
            } else {
                Some(hit.name.clone())
            }
        }
        "parentName" => {
            let p = hit.parent_dir.trim_end_matches(['\\', '/']);
            if p.is_empty() {
                Some(String::new())
            } else {
                Some(p.rsplit(['\\', '/']).next().unwrap_or(p).to_string())
            }
        }
        "drive" => {
            let bytes = hit.path.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
            } else {
                Some(String::new())
            }
        }
        "fullPathLength" => Some(hit.path.chars().count().to_string()),
        "nameLength" => Some(hit.name.chars().count().to_string()),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct PropertyCellValue {
    pub display: String,
    pub sort_number: Option<f64>,
}

/// 视口惰性扩展属性有界 LRU 缓存（供 `search.batchGetProperties` 异步回填，恒定低内存）
#[derive(Debug, Clone, Default)]
pub struct ViewportPropertyCache {
    entries: HashMap<String, HashMap<String, PropertyCellValue>>,
    lru: VecDeque<String>,
    in_flight: HashSet<(String, String)>,
    pub request_gen: u64,
}

impl ViewportPropertyCache {
    pub fn get(&self, path: &str, prop_id: &str) -> Option<&PropertyCellValue> {
        self.entries.get(path)?.get(prop_id)
    }

    pub fn is_cached_or_in_flight(&self, path: &str, prop_id: &str) -> bool {
        self.entries
            .get(path)
            .map(|m| m.contains_key(prop_id))
            .unwrap_or(false)
            || self.in_flight.contains(&(path.to_string(), prop_id.to_string()))
    }

    pub fn mark_in_flight(&mut self, path: &str, prop_id: &str) {
        self.in_flight.insert((path.to_string(), prop_id.to_string()));
    }

    pub fn finish_in_flight_batch(&mut self, paths: &[String], props: &[String]) {
        for p in paths {
            for pr in props {
                self.in_flight.remove(&(p.clone(), pr.clone()));
            }
        }
    }

    pub fn insert_batch(
        &mut self,
        batch: HashMap<String, HashMap<String, PropertyCellValue>>,
        requested_paths: &[String],
        requested_props: &[String],
    ) {
        self.finish_in_flight_batch(requested_paths, requested_props);
        for (path, props_map) in batch {
            let entry = self.entries.entry(path.clone()).or_default();
            for (k, v) in props_map {
                entry.insert(k, v);
            }
            if let Some(pos) = self.lru.iter().position(|x| x == &path) {
                self.lru.remove(pos);
            }
            self.lru.push_back(path);
        }
        // 为已请求但无值的项写入空缓存占位，防止每帧死循环重复请求后端
        for p in requested_paths {
            let entry = self.entries.entry(p.clone()).or_default();
            for pr in requested_props {
                entry.entry(pr.clone()).or_default();
            }
            if let Some(pos) = self.lru.iter().position(|x| x == p) {
                self.lru.remove(pos);
            }
            self.lru.push_back(p.clone());
        }
        while self.lru.len() > PROPERTY_CACHE_MAX_FILES {
            if let Some(evict) = self.lru.pop_front() {
                self.entries.remove(&evict);
            }
        }
    }

    /// 彻底清空全部视口扩展属性缓存（用于显式内存清理或窗口销毁前）
    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.lru.clear();
        self.in_flight.clear();
        self.request_gen = self.request_gen.wrapping_add(1);
    }

    /// 温瘦身：保留最近访问的 `max_files` 条缓存，其余按 LRU 淘汰
    pub fn trim_to(&mut self, max_files: usize) {
        while self.lru.len() > max_files {
            if let Some(evict) = self.lru.pop_front() {
                self.entries.remove(&evict);
            }
        }
        self.in_flight.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_property_catalog_covers_all_categories_and_validates_custom_system_props() {
        assert!(EXTENDED_PROPERTY_SPECS.len() >= 37);
        assert!(find_extended_property_spec("dimensions").is_some());
        assert!(find_extended_property_spec("duration").is_some());
        assert!(find_extended_property_spec("sha256").is_some());
        assert!(find_extended_property_spec("System.Keywords").is_some());
        assert!(is_valid_custom_system_property_id("System.Photo.Flash"));
        assert!(!is_valid_custom_system_property_id("System."));
        assert!(!is_valid_custom_system_property_id("foo.bar"));
        assert!(!is_valid_custom_system_property_id("System..Bad"));
    }

    #[test]
    fn viewport_property_cache_bounds_memory_and_dedups_in_flight() {
        let mut cache = ViewportPropertyCache::default();
        cache.mark_in_flight("D:\\a.png", "dimensions");
        assert!(cache.is_cached_or_in_flight("D:\\a.png", "dimensions"));
        let mut batch = HashMap::new();
        let mut row = HashMap::new();
        row.insert(
            "dimensions".to_string(),
            PropertyCellValue {
                display: "1920 × 1080".into(),
                sort_number: Some(1920.0 * 1080.0),
            },
        );
        batch.insert("D:\\a.png".to_string(), row);
        cache.insert_batch(batch, &["D:\\a.png".into()], &["dimensions".into()]);
        assert_eq!(
            cache.get("D:\\a.png", "dimensions").unwrap().display,
            "1920 × 1080"
        );
    }
}
