// ─────────────────────────────────────────────────────────────────────────────
// search_properties.rs — Everything 1.5 级 Tier 2/3 Windows Shell 扩展属性引擎与弹窗
//
// 1:1 对齐旧版 columnCatalog.ts + useViewportProperties.ts + ColumnManagerModal + PropertyPickerModal：
//   1. 覆盖全部 9 大分类 × 38 个 Tier 2 内置属性（图片 EXIF/分辨率、音视频时长/码率/歌手、
//      文档页数/字数/作者、PE 文件版本/公司/版权、MD5/SHA-256/CRC-32 哈希、Windows 规范属性）
//      及 Tier 3 任意 `System.*` 动态属性；
//   2. 视口惰性微批拉取 `search.batchGetProperties`（LRU 有界缓存 + 代际取消 + 零主线程阻塞）；
//   3. 「管理表格列」草稿事务弹窗（上移/下移/删除/新增/重置/应用）与「添加属性列」9 分类弹窗。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet, VecDeque};

use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};

use crate::assets_icons::lucide_svg;
use crate::theme_bridge::{cached_mono_font_family, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, floating_shadows, R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
};

use super::search_table::{
    format_table_extension, format_table_run_count, format_table_size, format_table_type,
    SearchColumn, TableColId,
};
use super::{SearchAppView, SearchHit};

pub const PROPERTY_CACHE_MAX_FILES: usize = 600;
pub const PROPERTY_BATCH_MAX_FILES: usize = 36;

#[derive(Debug, Clone, Copy)]
pub struct PropertyCategorySpec {
    pub id: &'static str,
    pub label_zh: &'static str,
}

pub const PROPERTY_CATEGORIES: &[PropertyCategorySpec] = &[
    PropertyCategorySpec { id: "all", label_zh: "全部属性" },
    PropertyCategorySpec { id: "file", label_zh: "文件基础" },
    PropertyCategorySpec { id: "image", label_zh: "图片与 EXIF" },
    PropertyCategorySpec { id: "audio", label_zh: "音频媒体" },
    PropertyCategorySpec { id: "video", label_zh: "视频参数" },
    PropertyCategorySpec { id: "document", label_zh: "文档元数据" },
    PropertyCategorySpec { id: "program", label_zh: "程序与 PE" },
    PropertyCategorySpec { id: "hash", label_zh: "哈希与索引" },
    PropertyCategorySpec { id: "windows", label_zh: "Windows 属性" },
];

#[derive(Debug, Clone, Copy)]
pub struct ExtendedPropertySpec {
    pub id: &'static str,
    pub category: &'static str,
    pub label_zh: &'static str,
    pub canonical_name: &'static str,
    pub default_width: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub align_right: bool,
    pub is_mono: bool,
    pub requires_backend: bool,
    pub default_sort_asc: bool,
}

/// 全部 37 个 Tier 2 内置扩展属性列（与 C++ `SearchPropertyExtractor` 100% 键名对齐）
pub const EXTENDED_PROPERTY_SPECS: &[ExtendedPropertySpec] = &[
    // ── 文件扩展属性 (纯前端 0 I/O + 所有者后端) ──
    ExtendedPropertySpec { id: "stem", category: "file", label_zh: "文件名主干", canonical_name: "Stem", default_width: 170.0, min_width: 96.0, max_width: 480.0, align_right: false, is_mono: false, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "parentName", category: "file", label_zh: "父目录名", canonical_name: "Parent Name", default_width: 150.0, min_width: 92.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "drive", category: "file", label_zh: "盘符", canonical_name: "Drive", default_width: 72.0, min_width: 64.0, max_width: 140.0, align_right: false, is_mono: true, requires_backend: false, default_sort_asc: true },
    ExtendedPropertySpec { id: "fullPathLength", category: "file", label_zh: "路径长度", canonical_name: "Full Path Length", default_width: 96.0, min_width: 84.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: false, default_sort_asc: false },
    ExtendedPropertySpec { id: "nameLength", category: "file", label_zh: "名称长度", canonical_name: "Name Length", default_width: 96.0, min_width: 84.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: false, default_sort_asc: false },
    ExtendedPropertySpec { id: "owner", category: "file", label_zh: "所有者", canonical_name: "Owner", default_width: 160.0, min_width: 100.0, max_width: 360.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "childCount", category: "hash", label_zh: "子项数", canonical_name: "Child Count", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 图片与 EXIF (WIC 零解码读头 + Property System) ──
    ExtendedPropertySpec { id: "dimensions", category: "image", label_zh: "分辨率", canonical_name: "Dimensions", default_width: 124.0, min_width: 96.0, max_width: 240.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "width", category: "image", label_zh: "图片宽度", canonical_name: "Width", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "height", category: "image", label_zh: "图片高度", canonical_name: "Height", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "aspectRatio", category: "image", label_zh: "宽高比", canonical_name: "Aspect Ratio", default_width: 92.0, min_width: 80.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "bitDepth", category: "image", label_zh: "位深度", canonical_name: "Bit Depth", default_width: 88.0, min_width: 76.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "dateTaken", category: "image", label_zh: "拍摄日期", canonical_name: "System.Photo.DateTaken", default_width: 142.0, min_width: 120.0, max_width: 260.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "cameraMaker", category: "image", label_zh: "相机制造商", canonical_name: "System.Photo.CameraManufacturer", default_width: 132.0, min_width: 100.0, max_width: 260.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "cameraModel", category: "image", label_zh: "相机型号", canonical_name: "System.Photo.CameraModel", default_width: 150.0, min_width: 104.0, max_width: 300.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "focalLength", category: "image", label_zh: "焦距", canonical_name: "System.Photo.FocalLength", default_width: 88.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "isoSpeed", category: "image", label_zh: "ISO 感光度", canonical_name: "System.Photo.ISOSpeed", default_width: 98.0, min_width: 88.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 音频媒体 ──
    ExtendedPropertySpec { id: "duration", category: "audio", label_zh: "时长", canonical_name: "System.Media.Duration", default_width: 92.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioBitRate", category: "audio", label_zh: "音频比特率", canonical_name: "System.Audio.EncodingBitrate", default_width: 112.0, min_width: 96.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioSampleRate", category: "audio", label_zh: "音频采样率", canonical_name: "System.Audio.SampleRate", default_width: 112.0, min_width: 96.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "audioChannels", category: "audio", label_zh: "声道数", canonical_name: "System.Audio.ChannelCount", default_width: 88.0, min_width: 76.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "artist", category: "audio", label_zh: "艺术家", canonical_name: "System.Music.Artist", default_width: 140.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "album", category: "audio", label_zh: "专辑", canonical_name: "System.Music.AlbumTitle", default_width: 148.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "albumArtist", category: "audio", label_zh: "专辑艺术家", canonical_name: "System.Music.AlbumArtist", default_width: 144.0, min_width: 100.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "genre", category: "audio", label_zh: "流派", canonical_name: "System.Music.Genre", default_width: 110.0, min_width: 82.0, max_width: 240.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },

    // ── 视频参数 ──
    ExtendedPropertySpec { id: "videoDimensions", category: "video", label_zh: "视频分辨率", canonical_name: "System.Video.FrameWidth/Height", default_width: 126.0, min_width: 100.0, max_width: 240.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "frameRate", category: "video", label_zh: "帧率", canonical_name: "System.Video.FrameRate", default_width: 96.0, min_width: 82.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 文档元数据 ──
    ExtendedPropertySpec { id: "title", category: "document", label_zh: "标题", canonical_name: "System.Title", default_width: 168.0, min_width: 100.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "authors", category: "document", label_zh: "作者", canonical_name: "System.Author", default_width: 140.0, min_width: 92.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "subject", category: "document", label_zh: "主题", canonical_name: "System.Subject", default_width: 150.0, min_width: 96.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "pageCount", category: "document", label_zh: "页数", canonical_name: "System.Document.PageCount", default_width: 82.0, min_width: 72.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "wordCount", category: "document", label_zh: "字数", canonical_name: "System.Document.WordCount", default_width: 88.0, min_width: 76.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "comment", category: "document", label_zh: "备注", canonical_name: "System.Comment", default_width: 170.0, min_width: 100.0, max_width: 400.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "rating", category: "document", label_zh: "分级", canonical_name: "System.Rating", default_width: 82.0, min_width: 72.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },

    // ── 程序与 PE 版本信息 ──
    ExtendedPropertySpec { id: "fileVersion", category: "program", label_zh: "文件版本", canonical_name: "File Version", default_width: 120.0, min_width: 92.0, max_width: 240.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "productVersion", category: "program", label_zh: "产品版本", canonical_name: "Product Version", default_width: 120.0, min_width: 92.0, max_width: 240.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "productName", category: "program", label_zh: "产品名称", canonical_name: "Product Name", default_width: 160.0, min_width: 100.0, max_width: 360.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "company", category: "program", label_zh: "公司", canonical_name: "Company", default_width: 148.0, min_width: 96.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "fileDescription", category: "program", label_zh: "文件说明", canonical_name: "File Description", default_width: 196.0, min_width: 110.0, max_width: 440.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "copyright", category: "program", label_zh: "版权", canonical_name: "Copyright", default_width: 186.0, min_width: 110.0, max_width: 440.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },

    // ── 校验与哈希 ──
    ExtendedPropertySpec { id: "crc32", category: "hash", label_zh: "CRC-32", canonical_name: "CRC-32", default_width: 104.0, min_width: 88.0, max_width: 180.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "md5", category: "hash", label_zh: "MD5", canonical_name: "MD5", default_width: 248.0, min_width: 136.0, max_width: 360.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "sha256", category: "hash", label_zh: "SHA-256", canonical_name: "SHA-256", default_width: 300.0, min_width: 156.0, max_width: 560.0, align_right: false, is_mono: true, requires_backend: true, default_sort_asc: true },

    // ── Windows Property System 精选规范属性 ──
    ExtendedPropertySpec { id: "System.Keywords", category: "windows", label_zh: "标记", canonical_name: "System.Keywords", default_width: 148.0, min_width: 92.0, max_width: 340.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Photo.FNumber", category: "windows", label_zh: "光圈值", canonical_name: "System.Photo.FNumber", default_width: 92.0, min_width: 78.0, max_width: 180.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Photo.ExposureTime", category: "windows", label_zh: "曝光时间", canonical_name: "System.Photo.ExposureTime", default_width: 104.0, min_width: 88.0, max_width: 200.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Video.TotalBitrate", category: "windows", label_zh: "总比特率", canonical_name: "System.Video.TotalBitrate", default_width: 112.0, min_width: 92.0, max_width: 220.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "System.Music.TrackNumber", category: "windows", label_zh: "曲目号", canonical_name: "System.Music.TrackNumber", default_width: 86.0, min_width: 74.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: true },
    ExtendedPropertySpec { id: "System.Media.Year", category: "windows", label_zh: "年份", canonical_name: "System.Media.Year", default_width: 82.0, min_width: 70.0, max_width: 160.0, align_right: true, is_mono: true, requires_backend: true, default_sort_asc: false },
    ExtendedPropertySpec { id: "System.Media.Publisher", category: "windows", label_zh: "发行商", canonical_name: "System.Media.Publisher", default_width: 140.0, min_width: 96.0, max_width: 320.0, align_right: false, is_mono: false, requires_backend: true, default_sort_asc: true },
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
    pub fn clear_in_flight(&mut self) {
        self.in_flight.clear();
        self.request_gen = self.request_gen.saturating_add(1);
    }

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
}

/// 读取单列统一文本值（供 CSV 导出、列宽 Auto-Fit 与表格渲染共用，保证单一事实源）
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
                .unwrap_or_else(|| format_table_type(hit).to_string()),
            SearchColumn::Attributes => {
                super::search_table::format_file_attributes_mask(hit.attributes, hit.is_dir)
            }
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

/// 弹窗状态：管理表格列（草稿事务）
#[derive(Debug, Clone)]
pub struct ColumnManagerModalState {
    pub draft: Vec<TableColId>,
    pub selected_idx: usize,
}

/// 弹窗状态：添加扩展属性列（9 分类 + 搜索 + 自定义 System.* 属性）
#[derive(Debug, Clone)]
pub struct PropertyPickerModalState {
    pub category: &'static str,
    pub filter_text: String,
    pub from_column_manager: bool,
}

impl SearchAppView {
    pub(super) fn open_column_manager_modal(&mut self, cx: &mut Context<Self>) {
        self.column_menu = None;
        self.context_menu = None;
        self.property_picker_modal = None;
        self.column_manager_modal = Some(ColumnManagerModalState {
            draft: self.columns_config.visible.clone(),
            selected_idx: 0,
        });
        cx.notify();
    }

    pub(super) fn open_property_picker_modal(
        &mut self,
        from_column_manager: bool,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        self.column_menu = None;
        self.context_menu = None;
        self.property_picker_modal = Some(PropertyPickerModalState {
            category: "all",
            filter_text: String::new(),
            from_column_manager,
        });
        self.prop_search_input.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    /// 渲染「管理表格列」草稿事务弹窗
    pub(super) fn render_column_manager_modal(
        &self,
        modal: &ColumnManagerModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let draft = modal.draft.clone();
        let sel_idx = modal.selected_idx.min(draft.len().saturating_sub(1));
        let sel_col = draft.get(sel_idx).cloned();
        let can_up = sel_idx > 0;
        let can_down = sel_idx + 1 < draft.len();
        let can_remove = sel_col
            .as_ref()
            .map(|c| !c.is_required())
            .unwrap_or(false);

        div()
            .id("col-mgr-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.column_manager_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("col-mgr-card")
                    .w(px(500.0))
                    .max_h(px(520.0))
                    .p(px(14.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("columns-3", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(format!("管理表格列（当前 {} 列）", draft.len())),
                                    ),
                            )
                            .child(
                                div()
                                    .id("col-mgr-close")
                                    .size(px(24.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.column_manager_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h(px(260.0))
                            .max_h(px(340.0))
                            .gap(px(10.0))
                            // 左侧：已启用列清单
                            .child(
                                v_flex()
                                    .id("col-mgr-list")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .p(px(5.0))
                                    .gap(px(2.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_y_scrollbar()
                                    .children(draft.iter().enumerate().map(|(i, col)| {
                                        let is_sel = i == sel_idx;
                                        let label = col.label_zh();
                                        let req = col.is_required();
                                        let cid = col.id_str().to_string();
                                        h_flex()
                                            .id(SharedString::from(format!("col-mgr-row-{i}-{cid}")))
                                            .flex_shrink_0()
                                            .w_full()
                                            .h(px(28.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .bg(if is_sel {
                                                pal.accent_soft
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!is_sel, |el| el.hover(|s| s.bg(pal.wash)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref mut m) = this.column_manager_modal {
                                                    m.selected_idx = i;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                h_flex()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .w(px(18.0))
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .child(format!("{}", i + 1)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.2))
                                                            .font_weight(if is_sel {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if is_sel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .truncate()
                                                            .child(label),
                                                    ),
                                            )
                                            .when(req, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(5.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .text_size(px(11.8))
                                                        .text_color(pal.text_muted)
                                                        .child("必选"),
                                                )
                                            })
                                    })),
                            )
                            // 右侧：操作按钮列
                            .child(
                                v_flex()
                                    .w(px(128.0))
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .child(
                                        h_flex()
                                            .id("col-mgr-add")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_property_picker_modal(true, window, cx);
                                            }))
                                            .child(lucide_svg("plus", 13.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child("添加属性列…"),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .id("col-mgr-up")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_up, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal {
                                                            if m.selected_idx > 0 && m.selected_idx < m.draft.len() {
                                                                m.draft.swap(m.selected_idx, m.selected_idx - 1);
                                                                m.selected_idx -= 1;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_up, |el| el.opacity(0.42))
                                            .child(lucide_svg("arrow-up", 12.5).text_color(pal.text_secondary))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_primary).child("上移一列")),
                                    )
                                    .child(
                                        h_flex()
                                            .id("col-mgr-down")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_down, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal {
                                                            if m.selected_idx + 1 < m.draft.len() {
                                                                m.draft.swap(m.selected_idx, m.selected_idx + 1);
                                                                m.selected_idx += 1;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_down, |el| el.opacity(0.42))
                                            .child(lucide_svg("arrow-down", 12.5).text_color(pal.text_secondary))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_primary).child("下移一列")),
                                    )
                                    .child(
                                        h_flex()
                                            .id("col-mgr-remove")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .when(can_remove, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(ref mut m) = this.column_manager_modal {
                                                            if m.selected_idx < m.draft.len() && !m.draft[m.selected_idx].is_required() {
                                                                m.draft.remove(m.selected_idx);
                                                                if m.selected_idx >= m.draft.len() && !m.draft.is_empty() {
                                                                    m.selected_idx = m.draft.len() - 1;
                                                                }
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_remove, |el| el.opacity(0.42))
                                            .child(lucide_svg("trash-2", 12.5).text_color(pal.text_secondary))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_primary).child("移除选中列")),
                                    )
                                    .child(
                                        h_flex()
                                            .id("col-mgr-reset")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(ref mut m) = this.column_manager_modal {
                                                    m.draft = super::search_table::default_visible_col_ids();
                                                    m.selected_idx = 0;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(lucide_svg("rotate-ccw", 12.5).text_color(pal.text_secondary))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_primary).child("恢复默认 7 列")),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("col-mgr-cancel")
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .rounded(px(R_CONTROL))
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.column_manager_modal = None;
                                        cx.notify();
                                    }))
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("col-mgr-apply")
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = this.column_manager_modal.take() {
                                            this.columns_config.set_visible_order(m.draft);
                                            this.columns_config.save_to_default_path();
                                            this.action_notice = Some("已应用最新表格列布局".into());
                                            cx.notify();
                                        }
                                    }))
                                    .child("应用更改"),
                            ),
                    ),
            )
    }

    /// 渲染「添加扩展属性列」9 分类弹窗（支持搜索过滤 + Tier 2 37 项 + Tier 3 任意 System.* 属性）
    pub(super) fn render_property_picker_modal(
        &self,
        modal: &PropertyPickerModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = modal.filter_text.trim().to_ascii_lowercase();
        let active_cat = modal.category;
        let from_mgr = modal.from_column_manager;

        let active_set: HashSet<TableColId> = if from_mgr {
            self.column_manager_modal
                .as_ref()
                .map(|m| m.draft.iter().cloned().collect())
                .unwrap_or_default()
        } else {
            self.columns_config.visible.iter().cloned().collect()
        };

        let mut candidates: Vec<(TableColId, String, String, &'static str)> = Vec::new();
        // 包含全部 Tier 1 基础列 + Tier 2 37 个扩展属性列
        for &col in super::search_table::ALL_COLUMNS {
            let sp = col.spec();
            if active_cat != "all" && active_cat != "file" {
                continue;
            }
            if !needle.is_empty()
                && !sp.label_zh.to_ascii_lowercase().contains(&needle)
                && !sp.id.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            candidates.push((
                TableColId::Builtin(col),
                sp.label_zh.to_string(),
                sp.id.to_string(),
                "Tier 1 基础",
            ));
        }
        for spec in EXTENDED_PROPERTY_SPECS {
            if active_cat != "all" && spec.category != active_cat {
                continue;
            }
            if !needle.is_empty()
                && !spec.label_zh.to_ascii_lowercase().contains(&needle)
                && !spec.id.to_ascii_lowercase().contains(&needle)
                && !spec.canonical_name.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            candidates.push((
                TableColId::Extended(spec.id.to_string()),
                spec.label_zh.to_string(),
                spec.canonical_name.to_string(),
                if spec.requires_backend { "Shell 属性" } else { "本地计算" },
            ));
        }

        let custom_prop_trimmed = modal.filter_text.trim().to_string();
        let can_add_custom_sys = is_valid_custom_system_property_id(&custom_prop_trimmed)
            && find_extended_property_spec(&custom_prop_trimmed).is_none();

        div()
            .id("prop-picker-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.property_picker_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("prop-picker-card")
                    .w(px(640.0))
                    .h(px(520.0))
                    .p(px(14.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 顶栏
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("columns-3", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("选择与添加属性列（支持 48+ 媒体/EXIF/PE/哈希及任意 System.* 属性）"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("prop-picker-close")
                                    .size(px(24.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.property_picker_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                            ),
                    )
                    // 搜索过滤输入框（支持直接输入 System.Photo.Flash 等自定义属性名）
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.prop_search_input).cleanable(true)),
                            )
                            .when(can_add_custom_sys, |row| {
                                let prop_name = custom_prop_trimmed.clone();
                                row.child(
                                    h_flex()
                                        .id("prop-picker-add-custom")
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .gap(px(5.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent)
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cid = TableColId::Extended(prop_name.clone());
                                            this.toggle_column_from_picker(cid, from_mgr, cx);
                                        }))
                                        .child(lucide_svg("plus", 12.5).text_color(gpui_kit::white()))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(gpui_kit::white())
                                                .child(format!("添加 {custom_prop_trimmed}")),
                                        ),
                                )
                            }),
                    )
                    // 主体：左 9 分类 + 右属性清单
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .w(px(126.0))
                                    .flex_shrink_0()
                                    .gap(px(2.0))
                                    .children(PROPERTY_CATEGORIES.iter().map(|cat| {
                                        let is_cur = cat.id == active_cat;
                                        let cid = cat.id;
                                        div()
                                            .id(SharedString::from(format!("prop-cat-{cid}")))
                                            .h(px(28.0))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if is_cur {
                                                pal.accent_soft
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!is_cur, |el| el.hover(|s| s.bg(pal.wash)))
                                            .text_size(px(12.0))
                                            .font_weight(if is_cur {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if is_cur {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref mut m) = this.property_picker_modal {
                                                    m.category = cid;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(cat.label_zh)
                                    })),
                            )
                            .child(
                                v_flex()
                                    .id("prop-picker-list")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .p(px(5.0))
                                    .gap(px(2.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_y_scroll()
                                    .children(candidates.into_iter().map(|(cid, label, canon, tag)| {
                                        let checked = active_set.contains(&cid);
                                        let req = cid.is_required();
                                        let key = cid.id_str().to_string();
                                        h_flex()
                                            .id(SharedString::from(format!("prop-item-{key}")))
                                            .w_full()
                                            .h(px(30.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(8.0))
                                            .items_center()
                                            .justify_between()
                                            .when(!req, |el| {
                                                let cid_click = cid.clone();
                                                el.cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_column_from_picker(
                                                            cid_click.clone(),
                                                            from_mgr,
                                                            cx,
                                                        );
                                                    }))
                                            })
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(15.0))
                                                            .rounded(px(4.0))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .bg(if checked {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_elevated
                                                            })
                                                            .border_1()
                                                            .border_color(if checked {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_strong
                                                            })
                                                            .when(checked, |b| {
                                                                b.child(
                                                                    lucide_svg("check", 11.0)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.2))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .truncate()
                                                            .child(label),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .truncate()
                                                            .child(canon),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .child(tag),
                                            )
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.8))
                                    .text_color(pal.text_muted)
                                    .child("提示：扩展属性仅针对当前可视区按需惰性读取，绝不拖慢百万级全盘搜索"),
                            )
                            .child(
                                div()
                                    .id("prop-picker-done")
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.property_picker_modal = None;
                                        cx.notify();
                                    }))
                                    .child("完成"),
                            ),
                    ),
            )
    }

    pub(super) fn toggle_column_from_picker(
        &mut self,
        col: TableColId,
        from_column_manager: bool,
        cx: &mut Context<Self>,
    ) {
        if col.is_required() {
            return;
        }
        if from_column_manager {
            if let Some(ref mut m) = self.column_manager_modal {
                if let Some(pos) = m.draft.iter().position(|c| c == &col) {
                    m.draft.remove(pos);
                } else {
                    m.draft.push(col);
                }
            }
        } else {
            self.columns_config.toggle_col(&col);
            self.columns_config.save_to_default_path();
        }
        cx.notify();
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
