// ─────────────────────────────────────────────────────────────────────────────
// search/model.rs — 搜索数据模型、时间与高亮工具、分类/语法表与远端配置快照
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

// ─────────────────────────────────────────────────────────────────────────────
// Windows FILETIME 精确本地日期时间转换 (零外部 crate 依赖)
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct WinFileTime {
    low_date_time: u32,
    high_date_time: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FileTimeToSystemTime(ft: *const WinFileTime, st: *mut WinSystemTime) -> i32;
    fn SystemTimeToTzSpecificLocalTime(
        tz: *const core::ffi::c_void,
        universal: *const WinSystemTime,
        local: *mut WinSystemTime,
    ) -> i32;
    fn GetLocalTime(st: *mut WinSystemTime);
}

/// Howard Hinnant 公历算法：将 Unix 秒转换为 UTC (year, month, day, hour, minute)
pub fn civil_from_unix_secs(unix_secs: i64) -> Option<(i32, u32, u32, u32, u32)> {
    if unix_secs < 0 {
        return None;
    }
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32; // [1, 12]
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    Some((year, m, d, hour, minute))
}

/// 将 Windows FILETIME（自 1601-01-01 起的 100ns tick）格式化为 UTC `YYYY-MM-DD HH:MM`
pub fn format_windows_filetime_utc(filetime: u64) -> Option<String> {
    if filetime <= FILETIME_UNIX_EPOCH_TICKS {
        return None;
    }
    let unix_secs = ((filetime - FILETIME_UNIX_EPOCH_TICKS) / FILETIME_TICKS_PER_SEC) as i64;
    let (y, m, d, hh, mm) = civil_from_unix_secs(unix_secs)?;
    if !(1970..=2999).contains(&y) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}"))
}

/// 将 Windows FILETIME 精确转换为本机时区 `YYYY-MM-DD HH:MM`（含历史日期夏令时校准）
pub fn format_windows_filetime_local(filetime: u64) -> Option<String> {
    if filetime <= FILETIME_UNIX_EPOCH_TICKS {
        return None;
    }
    #[cfg(windows)]
    {
        let ft = WinFileTime {
            low_date_time: (filetime & 0xFFFF_FFFF) as u32,
            high_date_time: (filetime >> 32) as u32,
        };
        let mut utc_st = WinSystemTime::default();
        let mut local_st = WinSystemTime::default();
        let ok = unsafe {
            FileTimeToSystemTime(&ft, &mut utc_st) != 0
                && SystemTimeToTzSpecificLocalTime(core::ptr::null(), &utc_st, &mut local_st) != 0
        };
        if ok && (1970..=2999).contains(&local_st.year) {
            return Some(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                local_st.year, local_st.month, local_st.day, local_st.hour, local_st.minute
            ));
        }
    }
    format_windows_filetime_utc(filetime)
}

pub(super) fn current_local_timestamp_compact() -> String {
    #[cfg(windows)]
    {
        let mut st = WinSystemTime::default();
        unsafe { GetLocalTime(&mut st) };
        if st.year >= 2000 {
            return format!(
                "{:04}{:02}{:02}_{:02}{:02}{:02}",
                st.year, st.month, st.day, st.hour, st.minute, st.second
            );
        }
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

pub(super) fn parse_u64_field(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

pub(super) fn format_thousands_u64(n: u64) -> String {
    let s = n.to_string();
    let len = s.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + len / 3);
    let rem = len % 3;
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && i % 3 == rem {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// 零依赖 Base64 解码与原生 Shell 图标 Image 构造
// ─────────────────────────────────────────────────────────────────────────────

pub(super) fn decode_base64_std(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

pub(super) fn detect_image_format(mime_hint: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF8") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some(ImageFormat::Ico);
    }
    let hint = mime_hint.to_ascii_lowercase();
    if hint.contains("png") {
        Some(ImageFormat::Png)
    } else if hint.contains("jpeg") || hint.contains("jpg") {
        Some(ImageFormat::Jpeg)
    } else if hint.contains("webp") {
        Some(ImageFormat::Webp)
    } else if hint.contains("gif") {
        Some(ImageFormat::Gif)
    } else if hint.contains("bmp") {
        Some(ImageFormat::Bmp)
    } else if hint.contains("icon") || hint.contains("ico") {
        Some(ImageFormat::Ico)
    } else {
        None
    }
}

pub fn decode_icon_data_uri(raw: &str) -> Option<Arc<Image>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (mime_hint, b64_part) = if let Some(comma_pos) = trimmed.find(',') {
        let header = &trimmed[..comma_pos];
        if header.to_ascii_lowercase().contains("base64") {
            (header, &trimmed[comma_pos + 1..])
        } else {
            ("", trimmed)
        }
    } else {
        ("", trimmed)
    };
    let bytes = decode_base64_std(b64_part)?;
    let fmt = detect_image_format(mime_hint, &bytes)?;
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

// ─────────────────────────────────────────────────────────────────────────────
// UTF-8 安全关键字高亮区间提取
// ─────────────────────────────────────────────────────────────────────────────

/// 提取用于高亮展示的纯查询关键词（剔除算子前缀、`!` 排除词与盘符）
pub fn extract_highlight_keywords(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return out;
    }
    let tokens = tokenize_quote_aware(trimmed);
    for tok in tokens {
        if tok == "|" || tok.starts_with('!') || matches!(tok.as_str(), "AND" | "OR" | "NOT") {
            continue;
        }
        let norm_tok = normalize_fullwidth_colon(&tok);
        // 跳过盘符路径如 c:\ 或 d:\repo
        let bytes = norm_tok.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let is_drive = bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/';
            if is_drive {
                continue;
            }
        }
        let body = if let Some((prefix, rest)) = norm_tok.split_once(':') {
            let p = prefix.to_ascii_lowercase();
            if matches!(
                p.as_str(),
                "ext"
                    | "extension"
                    | "size"
                    | "dm"
                    | "dc"
                    | "date"
                    | "modified"
                    | "created"
                    | "datemodified"
                    | "datecreated"
                    | "sort"
                    | "orderby"
                    | "regex"
                    | "r"
                    | "pinyin"
                    | "py"
                    | "parent"
                    | "p"
                    | "path"
                    | "empty"
                    | "len"
                    | "depth"
                    | "parents"
                    | "后缀"
                    | "大小"
                    | "日期"
                    | "修改日期"
                    | "创建日期"
                    | "路径"
            ) {
                continue;
            }
            rest
        } else {
            norm_tok.as_str()
        };
        let unquoted = body.trim().trim_matches('"');
        for seg in unquoted.split(|c: char| c.is_whitespace() || c == '\\' || c == '/') {
            let clean: String = seg
                .chars()
                .filter(|c| *c != '*' && *c != '?' && *c != '"')
                .collect();
            let clean = clean.trim().to_lowercase();
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    out
}

/// 在 `text` 中按 UTF-8 字符边界精确计算大小写不敏感匹配区间（升序、无重叠）
pub fn compute_highlight_ranges(text: &str, keywords: &[String]) -> Vec<Range<usize>> {
    if text.is_empty() || keywords.is_empty() {
        return Vec::new();
    }
    // 构建逐字符小写文本及其在原字符串中的精确字节偏移映射
    let mut lower_chars: Vec<(char, usize, usize)> = Vec::with_capacity(text.len());
    for (byte_idx, ch) in text.char_indices() {
        let next_idx = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lower_chars.push((lc, byte_idx, next_idx));
        }
    }
    let lower_str: String = lower_chars.iter().map(|(c, _, _)| *c).collect();
    // 建立 lower_str 字节偏移 -> lower_chars 索引映射
    let mut byte_to_char_idx = Vec::with_capacity(lower_str.len() + 1);
    for (ci, (ch, _, _)) in lower_chars.iter().enumerate() {
        for _ in 0..ch.len_utf8() {
            byte_to_char_idx.push(ci);
        }
    }

    let mut raw_ranges: Vec<Range<usize>> = Vec::new();
    for kw in keywords {
        let kw_lower = kw.to_lowercase();
        if kw_lower.is_empty() {
            continue;
        }
        let mut search_from = 0usize;
        while search_from < lower_str.len() {
            let Some(rel) = lower_str[search_from..].find(&kw_lower) else {
                break;
            };
            let hit_start_b = search_from + rel;
            let hit_end_b = hit_start_b + kw_lower.len();
            if let (Some(&c_start), Some(&c_end_last)) = (
                byte_to_char_idx.get(hit_start_b),
                byte_to_char_idx.get(hit_end_b.saturating_sub(1)),
            ) {
                let orig_start = lower_chars[c_start].1;
                let orig_end = lower_chars[c_end_last].2;
                if orig_start < orig_end
                    && text.is_char_boundary(orig_start)
                    && text.is_char_boundary(orig_end)
                {
                    raw_ranges.push(orig_start..orig_end);
                }
            }
            search_from = hit_end_b.max(search_from + 1);
            while search_from < lower_str.len() && !lower_str.is_char_boundary(search_from) {
                search_from += 1;
            }
        }
    }

    if raw_ranges.is_empty() {
        return raw_ranges;
    }
    raw_ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(raw_ranges.len());
    for r in raw_ranges {
        if let Some(last) = merged.last_mut() {
            if r.start <= last.end {
                if r.end > last.end {
                    last.end = r.end;
                }
                continue;
            }
        }
        merged.push(r);
    }
    merged
}

/// 文件名 / 路径关键词浅冰蓝柔和底块高亮（1:1 复刻旧版 WebView2 图 2 质感）
pub(super) fn render_highlighted_text(
    text: String,
    keywords: &[String],
    pal: GpuiPalette,
) -> impl IntoElement {
    let ranges = compute_highlight_ranges(&text, keywords);
    if ranges.is_empty() {
        return StyledText::new(text);
    }
    let hl = HighlightStyle {
        color: Some(pal.accent_text),
        background_color: Some(hex_alpha(pal.accent_hex, if pal.dark { 0x36 } else { 0x20 })),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(text).with_highlights(ranges.into_iter().map(move |r| (r, hl)))
}

/// 全文内容片段暖琥珀荧光笔高亮（1:1 复刻旧版 WebView2 图 2 视觉层级，与文件名冷蓝高亮清晰分色）
pub(super) fn render_snippet_highlighted_text(
    text: String,
    keywords: &[String],
    pal: GpuiPalette,
) -> impl IntoElement {
    let ranges = compute_highlight_ranges(&text, keywords);
    if ranges.is_empty() {
        return StyledText::new(text);
    }
    let amber_bg = crate::theme_bridge::calibrate_srgb_hsla(if pal.dark {
        hsla(45.0 / 360.0, 0.93, 0.47, 0.34)
    } else {
        hsla(45.0 / 360.0, 0.93, 0.47, 0.28)
    });
    let amber_fg = if pal.dark {
        gpui_kit::Hsla::from(rgb(0xFEF08A))
    } else {
        gpui_kit::Hsla::from(rgb(0x92400E))
    };
    let hl = HighlightStyle {
        color: Some(amber_fg),
        background_color: Some(amber_bg),
        font_weight: Some(FontWeight::SEMIBOLD),
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(if pal.dark {
                hsla(45.0 / 360.0, 0.95, 0.65, 0.55)
            } else {
                hsla(38.0 / 360.0, 0.92, 0.40, 0.45)
            }),
            wavy: false,
        }),
        ..Default::default()
    };
    StyledText::new(text).with_highlights(ranges.into_iter().map(move |r| (r, hl)))
}

/// 目录作用域内显示简洁相对路径（如限定 `D:\Work` 时，`D:\Work\Sub` 展示为 `.\Sub`）
pub(super) fn format_relative_dir_in_scope(parent_dir: &str, scope: Option<&str>) -> String {
    let Some(scope_raw) = scope else {
        return parent_dir.to_string();
    };
    if parent_dir.is_empty() || scope_raw.is_empty() {
        return parent_dir.to_string();
    }
    let p_norm = parent_dir.replace('/', "\\");
    let s_norm = scope_raw.replace('/', "\\");
    let s_trim = s_norm.trim_end_matches('\\');
    let p_low = p_norm.to_ascii_lowercase();
    let s_low = s_trim.to_ascii_lowercase();
    if p_low == s_low {
        return ".".to_string();
    }
    let prefix_low = format!("{s_low}\\");
    if p_low.starts_with(&prefix_low) && p_norm.len() > s_trim.len() {
        return format!(".{}", &p_norm[s_trim.len()..]);
    }
    parent_dir.to_string()
}

/// 索引阶段 100% 国际化（杜绝状态栏裸露英文 `syncing` / `scanning`）
pub(super) fn localize_index_phase(phase: &str) -> String {
    match phase.trim().to_ascii_lowercase().as_str() {
        "scanning" | "scan" | "mft" => i18n::tr_zh_str("正在扫描磁盘"),
        "building" | "indexing" | "rebuild" => i18n::tr_zh_str("正在构建索引"),
        "loading" | "snapshot" | "hydrating" => i18n::tr_zh_str("正在加载快照"),
        "syncing" | "sync" | "usn" | "updating" => i18n::tr_zh_str("正在同步变更"),
        "saving" | "flushing" => i18n::tr_zh_str("正在写入快照"),
        "idle" | "ready" | "" => i18n::tr_zh_str("索引就绪"),
        _ => i18n::tr_zh_str("正在同步索引"),
    }
}


// ─────────────────────────────────────────────────────────────────────────────
// 搜索数据模型、11 大分类、30 条 5 分类语法目录与配置模型
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContentSnippet {
    pub line_number: u64,
    pub line_content: String,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub parent_dir: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub last_write_time: u64,
    pub creation_time: u64,
    pub last_access_time: u64,
    pub modified_label: String,
    pub created_label: String,
    pub accessed_label: String,
    pub attributes: u32,
    pub category: &'static str,
    pub result_type: String,
    pub ext_label: String,
    pub browser_source: Option<String>,
    pub bookmark_folder: Option<String>,
    pub command_hint: Option<String>,
    pub icon_hint: Option<String>,
    pub is_system_setting: bool,
    pub run_count: u64,
    pub top_hit_pinned: bool,
    pub pinned_keyword_match: bool,
    pub matched_keyword: Option<String>,
    pub launch_args: Option<String>,
    pub match_rank: i64,
    pub content_relevance_tier: Option<i64>,
    pub content_relevance_score: f64,
    pub snippets: Vec<ContentSnippet>,
    pub icon_cache_key: String,
    pub icon_ext: String,
    pub icon_request_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedSearchItem {
    pub id: String,
    pub name: String,
    pub query: String,
    pub folder_scope: Option<String>,
    pub category: Option<String>,
    pub search_mode: Option<String>,
}

/// 融合 #342（首页固定应用/文件/快捷方式）与 #215（手动本地启动项 + 关键词精确命中置顶）的单一事实源模型
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedLaunchItem {
    pub id: String,
    pub kind: String, // "app" | "shortcut" | "file" | "folder" | "bookmark" | "command"
    pub title: String,
    pub target: String,
    pub args: String,
    pub keywords: Vec<String>,
    pub show_on_home: bool,
    pub is_directory: bool,
    pub missing: bool,
    pub category_id: String,
    pub launch_count: u64,
    pub last_launched_at: u64,
}

#[derive(Debug, Clone)]
pub struct SearchHistoryItem {
    pub search: String,
    pub search_count: u64,
    pub last_search_date: u64,
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub letter: String,
    pub volume_label: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DbStatsInfo {
    pub total_records: u64,
    pub volume_count: u64,
    pub indexing: bool,
    pub rebuild_in_progress: bool,
    pub phase: String,
    pub current_drive: String,
    pub scanned_records: u64,
    pub estimated_records: u64,
    pub progress_percent: f64,
    pub db_size_bytes: u64,
    pub excluded_drives: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SearchUserSettings {
    pub default_search_mode: String,
    pub ranking_profile: String, // "balanced_frecency" | "launcher_first" | "files_first"
    pub result_type_order: Vec<String>,
    pub disabled_result_types: Vec<String>,
    pub web_search: WebSearchConfig,
    pub default_category: String,
    pub default_pinned_search_id: String,
    pub pinyin_enabled: bool,
    pub match_path: bool,
    pub case_sensitive: bool,
    pub max_results: u64,
    pub icon_style: String, // "native" | "vector"
    pub hide_on_blur: bool,
    pub hide_on_open: bool,
    pub clear_query_on_show: bool,
    pub auto_scope_active_folder: bool,
    pub enable_apps_and_commands: bool,
    pub keep_window_resident: bool,
    pub preview_shortcut: String,
    pub live_refresh_enabled: bool,
    pub enabled_drives: Vec<String>,
    pub index_exclude_drives: Vec<String>,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    pub exclude_system_metadata: bool,
    pub exclude_git_and_modules: bool,
    pub custom_excluded_paths: Vec<String>,
    pub custom_excluded_file_patterns: Vec<String>,
    pub include_bookmarks: bool,
    pub excluded_bookmark_browsers: Vec<String>,
    pub excluded_bookmark_folders: Vec<String>,
    pub discovered_bookmark_browsers: Vec<(String, usize)>,
    pub custom_content_formats: Vec<String>,
    pub disabled_content_formats: Vec<String>,
    pub pinned_searches: Vec<PinnedSearchItem>,
    pub pinned_items: Vec<PinnedLaunchItem>,
    pub pinned_categories: Vec<super::pinned_categories::PinnedCategory>,
    pub pinned_sort_mode: String, // "manual" | "frequency"
    pub home_section_order: Vec<String>,
    pub category_order: Vec<String>,
    pub hidden_categories: Vec<String>,
    pub style_preset_chosen: bool,
    pub empty_query_mode: String, // "quick_launch" | "all_files" | "recent"
    pub density: &'static str, // "compact" | "standard" | "comfortable"
    pub sort_field: String, // "relevance" | "name" | "path" | ... | 任意扩展属性列 ID
    pub sort_direction: &'static str, // "asc" | "desc"
    pub empty_query_show_all: bool, // Everything 体验：空输入自动列出全盘全部文件
    pub show_inline_snippets: bool, // 全文匹配行内展开 1~5 行独立代码块卡片
    pub show_pinned_items_on_empty: bool, // 快捷启动页是否展开「常用固定（应用/文件/快捷方式）」区（默认开启）
    pub show_pinned_on_empty: bool, // 空态引导页是否展开「固定常用搜索」区（默认隐藏，顶栏星标随时可用）
    pub show_history_on_empty: bool, // 空态引导页是否展开「最近搜索历史」区（默认隐藏，顶栏时钟随时可用）
    pub explorer_type_to_search: bool, // 在资源管理器文件列表区直接打字自动搜索当前文件夹 (#278)
    pub prefs_hint_seen: bool, // 是否已首次打开过搜索设置抽屉（用于首次高亮胶囊与提示点一次性收敛）
    pub seasonal: seasonal_decorations::SeasonalConfig, // 离线节日点缀配置（来自 /general/seasonal*）
}

impl Default for SearchUserSettings {
    fn default() -> Self {
        Self {
            default_search_mode: "name".into(),
            ranking_profile: "balanced_frecency".into(),
            result_type_order: default_result_type_order(),
            disabled_result_types: Vec::new(),
            web_search: WebSearchConfig::default(),
            default_category: "all".into(),
            default_pinned_search_id: String::new(),
            pinyin_enabled: true,
            match_path: false,
            case_sensitive: false,
            max_results: 0,
            icon_style: "native".into(),
            hide_on_blur: false,
            hide_on_open: false,
            clear_query_on_show: false,
            auto_scope_active_folder: false,
            enable_apps_and_commands: true,
            keep_window_resident: false,
            preview_shortcut: "Alt+P".into(),
            live_refresh_enabled: true,
            enabled_drives: Vec::new(),
            index_exclude_drives: Vec::new(),
            exclude_hidden: false,
            exclude_system: false,
            exclude_system_metadata: true,
            exclude_git_and_modules: true,
            custom_excluded_paths: Vec::new(),
            custom_excluded_file_patterns: Vec::new(),
            include_bookmarks: true,
            excluded_bookmark_browsers: Vec::new(),
            excluded_bookmark_folders: Vec::new(),
            discovered_bookmark_browsers: Vec::new(),
            custom_content_formats: Vec::new(),
            disabled_content_formats: Vec::new(),
            pinned_searches: Vec::new(),
            pinned_items: Vec::new(),
            pinned_categories: Vec::new(),
            pinned_sort_mode: "manual".into(),
            home_section_order: super::pinned_items::DEFAULT_HOME_SECTIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            category_order: SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect(),
            hidden_categories: Vec::new(),
            style_preset_chosen: false,
            empty_query_mode: "quick_launch".into(),
            density: "standard",
            sort_field: "relevance".into(),
            sort_direction: "desc",
            empty_query_show_all: false,
            show_inline_snippets: true,
            show_pinned_items_on_empty: true,
            show_pinned_on_empty: false,
            show_history_on_empty: false,
            explorer_type_to_search: false,
            prefs_hint_seen: false,
            seasonal: seasonal_decorations::SeasonalConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemoteSearchSyncSnapshot {
    pinyin_enabled: bool,
    match_path: bool,
    case_sensitive: bool,
    result_type_order: Vec<String>,
    disabled_result_types: Vec<String>,
    enabled_drives: Vec<String>,
    index_exclude_drives: Vec<String>,
    exclude_hidden: bool,
    exclude_system: bool,
    exclude_system_metadata: bool,
    exclude_git_and_modules: bool,
    hidden_categories: Vec<String>,
    style_preset_chosen: bool,
    empty_query_mode: String,
    custom_excluded_paths: Vec<String>,
    custom_excluded_file_patterns: Vec<String>,
    max_results: u64,
    default_search_mode: String,
    default_category: String,
    default_pinned_search_id: String,
    pinned_searches: Vec<PinnedSearchItem>,
    active_mode: &'static str,
    active_category: &'static str,
    pub(super) icon_style: String,
    ranking_profile: String,
    enable_apps_and_commands: bool,
    include_bookmarks: bool,
    empty_query_show_all: bool,
    show_pinned_items_on_empty: bool,
    show_pinned_on_empty: bool,
    show_history_on_empty: bool,
    home_section_order: Vec<String>,
    pinned_items: Vec<PinnedLaunchItem>,
    pinned_categories: Vec<super::pinned_categories::PinnedCategory>,
    pinned_sort_mode: String,
    explorer_type_to_search: bool,
    prefs_hint_seen: bool,
    web_search: WebSearchConfig,
    pub(super) seasonal: seasonal_decorations::SeasonalConfig,
}

impl RemoteSearchSyncSnapshot {
    pub(super) fn capture(
        s: &SearchUserSettings,
        active_mode: &'static str,
        active_category: &'static str,
    ) -> Self {
        Self {
            pinyin_enabled: s.pinyin_enabled,
            match_path: s.match_path,
            case_sensitive: s.case_sensitive,
            result_type_order: s.result_type_order.clone(),
            disabled_result_types: s.disabled_result_types.clone(),
            enabled_drives: s.enabled_drives.clone(),
            index_exclude_drives: s.index_exclude_drives.clone(),
            exclude_hidden: s.exclude_hidden,
            exclude_system: s.exclude_system,
            exclude_system_metadata: s.exclude_system_metadata,
            exclude_git_and_modules: s.exclude_git_and_modules,
            hidden_categories: s.hidden_categories.clone(),
            style_preset_chosen: s.style_preset_chosen,
            empty_query_mode: s.empty_query_mode.clone(),
            custom_excluded_paths: s.custom_excluded_paths.clone(),
            custom_excluded_file_patterns: s.custom_excluded_file_patterns.clone(),
            max_results: s.max_results,
            default_search_mode: s.default_search_mode.clone(),
            default_category: s.default_category.clone(),
            default_pinned_search_id: s.default_pinned_search_id.clone(),
            pinned_searches: s.pinned_searches.clone(),
            active_mode,
            active_category,
            icon_style: s.icon_style.clone(),
            ranking_profile: s.ranking_profile.clone(),
            enable_apps_and_commands: s.enable_apps_and_commands,
            include_bookmarks: s.include_bookmarks,
            empty_query_show_all: s.empty_query_show_all,
            show_pinned_items_on_empty: s.show_pinned_items_on_empty,
            show_pinned_on_empty: s.show_pinned_on_empty,
            show_history_on_empty: s.show_history_on_empty,
            home_section_order: s.home_section_order.clone(),
            pinned_items: s.pinned_items.clone(),
            pinned_categories: s.pinned_categories.clone(),
            pinned_sort_mode: s.pinned_sort_mode.clone(),
            explorer_type_to_search: s.explorer_type_to_search,
            prefs_hint_seen: s.prefs_hint_seen,
            web_search: s.web_search.clone(),
            seasonal: s.seasonal.clone(),
        }
    }

    pub(super) fn needs_requery(&self, next: &Self) -> bool {
        self.pinyin_enabled != next.pinyin_enabled
            || self.match_path != next.match_path
            || self.case_sensitive != next.case_sensitive
            || self.result_type_order != next.result_type_order
            || self.disabled_result_types != next.disabled_result_types
            || self.enabled_drives != next.enabled_drives
            || self.index_exclude_drives != next.index_exclude_drives
            || self.exclude_hidden != next.exclude_hidden
            || self.exclude_system != next.exclude_system
            || self.exclude_system_metadata != next.exclude_system_metadata
            || self.exclude_git_and_modules != next.exclude_git_and_modules
            || self.custom_excluded_paths != next.custom_excluded_paths
            || self.custom_excluded_file_patterns != next.custom_excluded_file_patterns
            || self.max_results != next.max_results
            || self.default_search_mode != next.default_search_mode
            || self.active_mode != next.active_mode
            || self.active_category != next.active_category
            || self.ranking_profile != next.ranking_profile
            || self.enable_apps_and_commands != next.enable_apps_and_commands
            || self.include_bookmarks != next.include_bookmarks
            || self.empty_query_show_all != next.empty_query_show_all
    }

    pub(super) fn needs_redraw(&self, next: &Self) -> bool {
        self.needs_requery(next)
            || self.icon_style != next.icon_style
            || self.show_pinned_items_on_empty != next.show_pinned_items_on_empty
            || self.show_pinned_on_empty != next.show_pinned_on_empty
            || self.show_history_on_empty != next.show_history_on_empty
            || self.home_section_order != next.home_section_order
            || self.pinned_items != next.pinned_items
            || self.explorer_type_to_search != next.explorer_type_to_search
            || self.prefs_hint_seen != next.prefs_hint_seen
            || self.hidden_categories != next.hidden_categories
            || self.style_preset_chosen != next.style_preset_chosen
            || self.empty_query_mode != next.empty_query_mode
            || self.web_search != next.web_search
            || self.default_category != next.default_category
            || self.default_pinned_search_id != next.default_pinned_search_id
            || self.pinned_searches != next.pinned_searches
            || self.seasonal != next.seasonal
    }
}

pub(super) fn apply_remote_settings_to_struct(s: &mut SearchUserSettings, val: &Value) {
    if !val.is_object() {
        return;
    }
    s.seasonal.apply_from_json(val);
    if let Some(m) = val.get("defaultSearchMode").and_then(Value::as_str) {
        if matches!(m, "name" | "both" | "content") {
            s.default_search_mode = m.to_string();
        }
    }
    if let Some(rp) = val.get("rankingProfile").and_then(Value::as_str) {
        if matches!(rp, "balanced_frecency" | "launcher_first" | "files_first") {
            s.ranking_profile = rp.to_string();
        }
    }
    if let Some(rto_arr) = val.get("resultTypeOrder").and_then(Value::as_array) {
        let raw: Vec<String> = rto_arr
            .iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect();
        s.result_type_order = normalize_result_type_order(&raw);
    }
    if let Some(dis_arr) = val.get("disabledResultTypes").and_then(Value::as_array) {
        let raw: Vec<String> = dis_arr
            .iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect();
        s.disabled_result_types = normalize_disabled_result_types(&raw);
    }
    if let Some(ws_val) = val.get("webSearch") {
        if ws_val.is_object() {
            s.web_search = WebSearchConfig::from_json(ws_val);
        }
    }
    let has_top_level_default_category = if let Some(cat) = val.get("defaultCategory").and_then(Value::as_str) {
        if !cat.is_empty() {
            s.default_category = if cat == "content" {
                "all".into()
            } else {
                cat.to_string()
            };
        }
        true
    } else {
        false
    };
    let has_top_level_default_pinned = if let Some(pid) = val.get("defaultPinnedSearchId").and_then(Value::as_str) {
        s.default_pinned_search_id = pid.trim().to_string();
        true
    } else {
        false
    };
    if let Some(v) = val.get("pinyinEnabled").and_then(Value::as_bool) {
        s.pinyin_enabled = v;
    }
    if let Some(v) = val.get("matchPath").and_then(Value::as_bool) {
        s.match_path = v;
    }
    if let Some(v) = val.get("caseSensitive").and_then(Value::as_bool) {
        s.case_sensitive = v;
    }
    let has_top_level_max_results = if let Some(n) = val.get("maxResults").and_then(Value::as_u64) {
        s.max_results = n.min(DEFAULT_UNLIMITED_QUERY_LIMIT);
        true
    } else {
        false
    };
    if let Some(st) = val.get("iconStyle").and_then(Value::as_str) {
        if st == "native" || st == "vector" {
            s.icon_style = st.to_string();
        }
    }
    if let Some(v) = val.get("hideOnBlur").and_then(Value::as_bool) {
        s.hide_on_blur = v;
    }
    if let Some(v) = val.get("hideOnOpen").and_then(Value::as_bool) {
        s.hide_on_open = v;
    }
    if let Some(v) = val.get("clearQueryOnShow").and_then(Value::as_bool) {
        s.clear_query_on_show = v;
    }
    if let Some(v) = val.get("autoScopeActiveFolder").and_then(Value::as_bool) {
        s.auto_scope_active_folder = v;
    }
    if let Some(v) = val.get("enableAppsAndCommands").and_then(Value::as_bool) {
        s.enable_apps_and_commands = v;
    }
    if let Some(v) = val.get("keepWindowResident").and_then(Value::as_bool) {
        s.keep_window_resident = v;
    }
    if let Some(v) = val.get("previewShortcut").and_then(Value::as_str) {
        s.preview_shortcut = v.trim().to_string();
    }
    if let Some(v) = val.get("liveRefreshEnabled").and_then(Value::as_bool) {
        s.live_refresh_enabled = v;
    }
    if let Some(v) = val.get("excludeHidden").and_then(Value::as_bool) {
        s.exclude_hidden = v;
    }
    if let Some(v) = val.get("excludeSystem").and_then(Value::as_bool) {
        s.exclude_system = v;
    }
    if let Some(v) = val.get("excludeSystemMetadata").and_then(Value::as_bool) {
        s.exclude_system_metadata = v;
    }
    if let Some(dr_str) = val.get("enabledDrives").and_then(Value::as_str) {
        s.enabled_drives = dr_str
            .split(',')
            .map(|x| x.trim().to_ascii_uppercase())
            .filter(|x| !x.is_empty())
            .collect();
    } else if let Some(dr_arr) = val.get("enabledDrives").and_then(Value::as_array) {
        s.enabled_drives = dr_arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_ascii_uppercase())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(ex_arr) = val.get("indexExcludeDrives").and_then(Value::as_array) {
        s.index_exclude_drives = ex_arr
            .iter()
            .filter_map(Value::as_str)
            .filter_map(normalize_exclude_volume_key)
            .collect();
    }
    if let Some(arr) = val.get("customExcludedPaths").and_then(Value::as_array) {
        s.custom_excluded_paths = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(arr) = val
        .get("customExcludedFilePatterns")
        .or_else(|| val.pointer("/uiPreferences/customExcludedFilePatterns"))
        .and_then(Value::as_array)
    {
        s.custom_excluded_file_patterns = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(v) = val.get("includeBookmarks").and_then(Value::as_bool) {
        s.include_bookmarks = v;
    }
    if let Some(arr) = val.get("excludedBookmarkBrowsers").and_then(Value::as_array) {
        s.excluded_bookmark_browsers = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(arr) = val.get("excludedBookmarkFolders").and_then(Value::as_array) {
        s.excluded_bookmark_folders = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(arr) = val.get("discoveredBookmarkBrowsers").and_then(Value::as_array) {
        s.discovered_bookmark_browsers = arr
            .iter()
            .filter_map(|item| {
                let browser = item.get("browser").and_then(Value::as_str)?.trim();
                if browser.is_empty() {
                    return None;
                }
                let count = parse_u64_field(item, "count") as usize;
                Some((browser.to_string(), count))
            })
            .collect();
    }
    if let Some(arr) = val.get("customContentFormats").and_then(Value::as_array) {
        s.custom_content_formats = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }
    if let Some(arr) = val.get("disabledContentFormats").and_then(Value::as_array) {
        s.disabled_content_formats = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
    }

    if let Some(prefs) = val.get("uiPreferences").and_then(Value::as_object) {
        if let Some(m) = prefs.get("searchMode").and_then(Value::as_str) {
            if matches!(m, "name" | "both" | "content") {
                s.default_search_mode = m.to_string();
            }
        }
        if !has_top_level_default_category {
            if let Some(cat) = prefs.get("defaultCategory").and_then(Value::as_str) {
                if !cat.is_empty() {
                    s.default_category = if cat == "content" {
                        "all".into()
                    } else {
                        cat.to_string()
                    };
                }
            }
        }
        if !has_top_level_default_pinned {
            if let Some(pid) = prefs.get("defaultPinnedSearchId").and_then(Value::as_str) {
                s.default_pinned_search_id = pid.trim().to_string();
            }
        }
        // 以顶层权威 maxResults 为单一事实源；仅当顶层缺席时兼容回退 uiPreferences.maxResultLimit，不再受旧枚举白名单覆写
        if !has_top_level_max_results {
            if let Some(lim) = prefs.get("maxResultLimit").and_then(Value::as_u64) {
                s.max_results = lim.min(DEFAULT_UNLIMITED_QUERY_LIMIT);
            }
        }
        if let Some(v) = prefs.get("excludeSystemMetadata").and_then(Value::as_bool) {
            if val.get("excludeSystemMetadata").is_none() {
                s.exclude_system_metadata = v;
            }
        }
        if let Some(v) = prefs.get("excludeGitAndModules").and_then(Value::as_bool) {
            s.exclude_git_and_modules = v;
        }
        if let Some(arr) = prefs.get("hiddenCategories").and_then(Value::as_array) {
            let mut next_hidden = Vec::new();
            for item in arr {
                if let Some(raw) = item.as_str() {
                    let cid = raw.trim().to_ascii_lowercase();
                    if !cid.is_empty() && cid != "all" && !next_hidden.contains(&cid) {
                        next_hidden.push(cid);
                    }
                }
            }
            s.hidden_categories = next_hidden;
        }
        if let Some(v) = prefs.get("stylePresetChosen").and_then(Value::as_bool) {
            s.style_preset_chosen = v;
        }
        if let Some(d) = prefs.get("density").and_then(Value::as_str) {
            s.density = match d {
                "compact" => "compact",
                "comfortable" => "comfortable",
                _ => "standard",
            };
        }
        if let Some(sf) = prefs.get("sortField").and_then(Value::as_str) {
            s.sort_field = canonical_sort_field(sf);
        }
        if let Some(sd) = prefs.get("sortDirection").and_then(Value::as_str) {
            s.sort_direction = if sd == "asc" { "asc" } else { "desc" };
        }
        if let Some(mode) = prefs.get("emptyQueryMode").and_then(Value::as_str) {
            match mode {
                "all_files" => {
                    s.empty_query_mode = "all_files".into();
                    s.empty_query_show_all = true;
                }
                "recent" => {
                    s.empty_query_mode = "recent".into();
                    s.empty_query_show_all = false;
                }
                "quick_launch" => {
                    s.empty_query_mode = "quick_launch".into();
                    s.empty_query_show_all = false;
                }
                _ => {}
            }
        } else if let Some(v) = prefs
            .get("emptyQueryShowAll")
            .or_else(|| prefs.get("showAllOnEmpty"))
            .and_then(Value::as_bool)
        {
            s.empty_query_show_all = v;
            s.empty_query_mode = if v { "all_files" } else { "quick_launch" }.into();
        }
        if let Some(v) = prefs.get("showInlineSnippets").and_then(Value::as_bool) {
            s.show_inline_snippets = v;
        }
        if let Some(v) = prefs.get("showPinnedItemsOnEmpty").and_then(Value::as_bool) {
            s.show_pinned_items_on_empty = v;
        }
        if let Some(v) = prefs.get("showPinnedOnEmpty").and_then(Value::as_bool) {
            s.show_pinned_on_empty = v;
        }
        if let Some(v) = prefs.get("showHistoryOnEmpty").and_then(Value::as_bool) {
            s.show_history_on_empty = v;
        }
        if let Some(arr) = prefs.get("homeSectionOrder").and_then(Value::as_array) {
            let raw: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            if !raw.is_empty() {
                s.home_section_order = super::pinned_items::normalize_home_section_order(&raw);
            }
        }
        if let Some(pi_val) = prefs.get("pinnedItems") {
            s.pinned_items = super::pinned_items::parse_pinned_items_from_value(pi_val);
        }
        if let Some(pc_val) = prefs.get("pinnedCategories") {
            s.pinned_categories =
                super::pinned_categories::parse_pinned_categories_from_value(pc_val);
        }
        if let Some(sm) = prefs.get("pinnedSortMode").and_then(Value::as_str) {
            s.pinned_sort_mode = super::pinned_categories::normalize_pinned_sort_mode(sm);
        }
        if let Some(v) = prefs.get("prefsHintSeen").and_then(Value::as_bool) {
            s.prefs_hint_seen = v;
        }
        if let Some(arr) = prefs.get("customContentFormats").and_then(Value::as_array) {
            s.custom_content_formats = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|x| x.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|x| !x.is_empty())
                .collect();
        }
        if let Some(arr) = prefs.get("disabledContentFormats").and_then(Value::as_array) {
            s.disabled_content_formats = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|x| x.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|x| !x.is_empty())
                .collect();
        }
        if let Some(ps_val) = prefs.get("pinnedSearches") {
            s.pinned_searches = parse_pinned_searches_from_value(ps_val);
        }
        if let Some(co_arr) = prefs.get("categoryOrder").and_then(Value::as_array) {
            let raw: Vec<String> = co_arr
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            if !raw.is_empty() {
                s.category_order = normalize_category_order(&raw);
            }
        }
    }

    if let Some(v) = val.get("explorerTypeToSearch").and_then(Value::as_bool) {
        s.explorer_type_to_search = v;
    }
    if let Some(ps_val) = val.get("pinnedSearches") {
        s.pinned_searches = parse_pinned_searches_from_value(ps_val);
    }
    if let Some(pi_val) = val.get("pinnedItems") {
        s.pinned_items = super::pinned_items::parse_pinned_items_from_value(pi_val);
    }
    if let Some(pc_val) = val.get("pinnedCategories") {
        s.pinned_categories =
            super::pinned_categories::parse_pinned_categories_from_value(pc_val);
    }
    if let Some(sm) = val.get("pinnedSortMode").and_then(Value::as_str) {
        s.pinned_sort_mode = super::pinned_categories::normalize_pinned_sort_mode(sm);
    }
    if let Some(arr) = val.get("homeSectionOrder").and_then(Value::as_array) {
        let raw: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect();
        if !raw.is_empty() {
            s.home_section_order = super::pinned_items::normalize_home_section_order(&raw);
        }
    }

    // 单一事实源向下兼容：若历史配置关闭了 enableAppsAndCommands / includeBookmarks / webSearch，
    // 自动同步映射到 disabled_result_types，确保 7 类排序开关与实际生效态 100% 一致
    if !s.enable_apps_and_commands {
        for tid in ["app", "command"] {
            if !s.disabled_result_types.iter().any(|x| x == tid) {
                s.disabled_result_types.push(tid.to_string());
            }
        }
    }
    if !s.include_bookmarks && !s.disabled_result_types.iter().any(|x| x == "bookmark") {
        s.disabled_result_types.push("bookmark".to_string());
    }
    if (!s.web_search.enabled || !s.web_search.show_in_results)
        && !s.disabled_result_types.iter().any(|x| x == "web")
    {
        s.disabled_result_types.push("web".to_string());
    } else if s.disabled_result_types.iter().any(|x| x == "web") {
        s.web_search.show_in_results = false;
    }
}

pub(super) fn compose_viewport_open_payload(
    settings: &SearchUserSettings,
    query_seq: u64,
    backend_query: &str,
) -> Value {
    let mut excludes: Vec<String> = Vec::new();
    if settings.exclude_git_and_modules {
        for def in [
            "$Recycle.Bin",
            "System Volume Information",
            "node_modules",
            ".git",
            "__pycache__",
        ] {
            excludes.push(def.to_string());
        }
    }
    for custom in &settings.custom_excluded_paths {
        if !custom.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(custom)) {
            excludes.push(custom.clone());
        }
    }
    for rule in &settings.custom_excluded_file_patterns {
        let encoded = encode_file_exclusion_for_service(rule);
        if !encoded.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(&encoded)) {
            excludes.push(encoded);
        }
    }
    let effective_match_path = settings.match_path || query_requests_path_match(backend_query);

    let mut payload = json!({
        "query": backend_query,
        "queryId": query_seq,
        "pinyinEnabled": settings.pinyin_enabled,
        "matchPath": effective_match_path,
        "caseSensitive": settings.case_sensitive,
        "excludeHidden": settings.exclude_hidden,
        "excludeSystem": settings.exclude_system,
        "excludeSystemMetadata": settings.exclude_system_metadata,
        "rankingProfile": settings.ranking_profile,
        "resultTypeOrder": settings.result_type_order,
        "disabledResultTypes": settings.disabled_result_types,
        "enableAppsAndCommands": settings.enable_apps_and_commands,
        "includeBookmarks": settings.include_bookmarks,
        "maxResults": settings.max_results,
        "sortField": settings.sort_field,
        "sortDirection": settings.sort_direction,
        "pageSize": VIEWPORT_PAGE_SIZE,
    });
    if !settings.enabled_drives.is_empty() {
        payload["drives"] = json!(settings.enabled_drives);
    }
    if !excludes.is_empty() {
        payload["excludes"] = json!(excludes);
    }
    payload
}

/// 纯函数：新增自定义全文格式并同步清理 `disabled_content_formats` 中残留的同名后缀
pub(super) fn add_custom_content_formats(
    custom: &mut Vec<String>,
    disabled: &mut Vec<String>,
    raw_input: &str,
) -> (usize, bool) {
    let mut added = 0usize;
    let mut disabled_changed = false;
    for part in raw_input.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let ext = part.trim().trim_start_matches('.').to_ascii_lowercase();
        if ext.is_empty()
            || ext.len() > 16
            || !ext
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let before_dis = disabled.len();
        disabled.retain(|e| !e.eq_ignore_ascii_case(&ext));
        if disabled.len() != before_dis {
            disabled_changed = true;
        }
        if !custom.iter().any(|e| e.eq_ignore_ascii_case(&ext)) {
            custom.push(ext);
            added += 1;
        }
    }
    (added, disabled_changed)
}

/// 纯函数：移除自定义全文格式并同步清理 `disabled_content_formats` 中残留的同名后缀
pub(super) fn remove_custom_content_format_entry(
    custom: &mut Vec<String>,
    disabled: &mut Vec<String>,
    ext: &str,
) {
    custom.retain(|e| !e.eq_ignore_ascii_case(ext));
    disabled.retain(|e| !e.eq_ignore_ascii_case(ext));
}

/// 纯函数：切换检索驱动器勾选状态，强制「至少保留 1 个驱动器」防误反选全盘护栏
pub(super) fn toggle_drive_selection(
    current: &[String],
    all_drives: &[String],
    letter: &str,
) -> Result<Vec<String>, &'static str> {
    let up = letter.to_ascii_uppercase();
    if current.is_empty() {
        let next: Vec<String> = all_drives
            .iter()
            .map(|d| d.to_ascii_uppercase())
            .filter(|l| l != &up)
            .collect();
        if next.is_empty() {
            return Err("至少需保留 1 个驱动器参与索引");
        }
        return Ok(next);
    }
    if let Some(pos) = current.iter().position(|d| d.eq_ignore_ascii_case(&up)) {
        if current.len() <= 1 {
            return Err("至少需保留 1 个驱动器参与索引");
        }
        let mut next = current.to_vec();
        next.remove(pos);
        return Ok(next);
    }
    let mut next = current.to_vec();
    next.push(up);
    next.sort();
    next.dedup();
    if !all_drives.is_empty() && next.len() >= all_drives.len() {
        next.clear();
    }
    Ok(next)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CategorySpec {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub prefix: &'static str,
    pub placeholder_hint: (&'static str, &'static str),
}

/// 顶栏默认常驻显示的分类标签数量上限（全部 + 6 个高频常驻分类，其余自动收入末尾「更多」下拉）
pub(super) const PRIMARY_CATEGORY_VISIBLE_LIMIT: usize = 7;

pub(super) const SEARCH_CATEGORIES: &[CategorySpec] = &[
    CategorySpec {
        id: "all",
        label: "全部",
        icon: "sparkles",
        prefix: "",
        placeholder_hint: ("搜索文件、应用、书签或网页…", "Search files, apps, bookmarks, or the web..."),
    },
    CategorySpec {
        id: "app",
        label: "应用",
        icon: "app-window",
        prefix: "app:",
        placeholder_hint: (
            "离线秒搜已安装应用、便携软件与系统命令（退格键清除范围）",
            "Instantly search installed apps, portable tools & commands (Backspace to clear)",
        ),
    },
    CategorySpec {
        id: "file",
        label: "文件",
        icon: "file",
        prefix: "file:",
        placeholder_hint: ("仅匹配文件（不含文件夹，退格键清除范围）", "Match files only (excluding folders; Backspace to clear)"),
    },
    CategorySpec {
        id: "folder",
        label: "文件夹",
        icon: "folder",
        prefix: "folder:",
        placeholder_hint: (
            "仅匹配文件夹与目录（退格键清除范围）",
            "Match folders and directories only (Backspace to clear)",
        ),
    },
    CategorySpec {
        id: "bookmark",
        label: "书签",
        icon: "bookmark",
        prefix: "b:",
        placeholder_hint: (
            "离线秒搜 Edge / Chrome / Brave 浏览器书签（退格键清除范围）",
            "Instantly search Edge / Chrome / Brave bookmarks (Backspace to clear)",
        ),
    },
    CategorySpec {
        id: "system",
        label: "系统",
        icon: "settings",
        prefix: "cmd:",
        placeholder_hint: (
            "离线秒搜 Windows 系统设置与管理工具（如 env 环境变量、服务、设备管理器、hosts…）",
            "Instantly search Windows settings & system tools (e.g. env, services, hosts...)",
        ),
    },
    CategorySpec {
        id: "content",
        label: "文档内容",
        icon: "file-text",
        prefix: "content:",
        placeholder_hint: (
            "穿透文档、代码、PDF、Office 与配置文件搜索正文内容…",
            "Search inside documents, code, PDF, Office and config files...",
        ),
    },
    CategorySpec {
        id: "doc",
        label: "文档",
        icon: "file-text",
        prefix: "doc:",
        placeholder_hint: (
            "在 50+ 文档格式中搜索（Office / WPS / PDF / OFD / Markdown / TXT）",
            "Search across 50+ document formats (Office / WPS / PDF / OFD / Markdown / TXT)",
        ),
    },
    CategorySpec {
        id: "image",
        label: "图片",
        icon: "image",
        prefix: "pic:",
        placeholder_hint: (
            "在 35+ 图片与设计格式中搜索（PNG / JPG / WebP / SVG / PSD）",
            "Search across 35+ image & design formats (PNG / JPG / WebP / SVG / PSD)",
        ),
    },
    CategorySpec {
        id: "video",
        label: "视频",
        icon: "film",
        prefix: "video:",
        placeholder_hint: (
            "在视频文件中搜索（MP4 / MKV / MOV / AVI / WebM）",
            "Search video files (MP4 / MKV / MOV / AVI / WebM)",
        ),
    },
    CategorySpec {
        id: "audio",
        label: "音频",
        icon: "music",
        prefix: "audio:",
        placeholder_hint: (
            "在音频文件中搜索（MP3 / FLAC / WAV / AAC / OGG）",
            "Search audio files (MP3 / FLAC / WAV / AAC / OGG)",
        ),
    },
    CategorySpec {
        id: "code",
        label: "代码",
        icon: "code",
        prefix: "code:",
        placeholder_hint: (
            "在 85+ 代码与配置格式中搜索（C++/TS/Rust/Python/Vue/Lua/SQL）",
            "Search across 85+ code & config formats (C++/TS/Rust/Python/Vue/Lua/SQL)",
        ),
    },
    CategorySpec {
        id: "archive",
        label: "压缩包",
        icon: "archive",
        prefix: "archive:",
        placeholder_hint: (
            "在压缩包与镜像文件中搜索（ZIP / RAR / 7Z / TAR / ISO）",
            "Search archives and disk images (ZIP / RAR / 7Z / TAR / ISO)",
        ),
    },
    CategorySpec {
        id: "shortcut",
        label: "快捷方式",
        icon: "external-link",
        prefix: "lnk:",
        placeholder_hint: (
            "检索桌面与全盘 .lnk / .url 快捷方式（退格键清除范围）",
            "Search desktop & system .lnk / .url shortcuts (Backspace to clear)",
        ),
    },
];

/// 首页空态 6 枚快捷示例芯片
pub(super) const HOME_QUICK_EXAMPLES: &[(&str, &str)] = &[
    ("*.docx", "Word 文档"),
    ("ext:png", "PNG 图片"),
    ("size:>100mb", "超大文件"),
    ("content:meeting", "全文内容"),
    ("dm:today", "今日修改"),
    ("255 to hex", "进制换算"),
];

/// 5 个语法分类 Tab（全部 / 文件与路径 / 正文内容 / 逻辑与正则 / 大小时间与计算器；全部条目数由 SYNTAX_GUIDE_ITEMS.len() 动态计算）
pub(super) const SYNTAX_TABS: &[(&str, &str)] = &[
    ("all", "全部"),
    ("path", "文件与路径"),
    ("content", "正文内容"),
    ("logic", "逻辑与正则"),
    ("meta_calc", "大小时间与计算器"),
];

#[derive(Debug, Clone, Copy)]
pub(super) struct SyntaxGuideItem {
    pub(super) tab: &'static str,
    pub(super) group: &'static str,
    pub(super) example: &'static str,
    pub(super) desc: &'static str,
    pub(super) highlight: bool,
}

/// 完整 30 条 5 分类检索语法目录（100% 覆盖全部算子与计算器）
pub(super) const SYNTAX_GUIDE_ITEMS: &[SyntaxGuideItem] = &[
    // 正文内容 (3)
    SyntaxGuideItem { tab: "content", group: "全文", example: "content:SELECT", desc: "穿透代码、文档、Office、PDF 与配置搜索正文", highlight: true },
    SyntaxGuideItem { tab: "content", group: "格式全文", example: "ext:docx;sql content:order", desc: "限定特定扩展名集合内进行正文内容检索", highlight: false },
    SyntaxGuideItem { tab: "content", group: "目录全文", example: "c:\\ content:report", desc: "限定在指定盘符或目录树下搜索正文内容", highlight: false },
    // 文件与路径 (12)
    SyntaxGuideItem { tab: "path", group: "盘符", example: "c:\\", desc: "限定检索范围在 C 盘根目录及子目录", highlight: false },
    SyntaxGuideItem { tab: "path", group: "子目录", example: "c:\\repo\\ *.ts", desc: "在指定目录中匹配特定扩展名通配符", highlight: false },
    SyntaxGuideItem { tab: "path", group: "跨层拼音", example: "gzml\\user", desc: "斜杠跨目录路径匹配，自动支持拼音首字母与全拼", highlight: true },
    SyntaxGuideItem { tab: "path", group: "跨层通配", example: "*gzml*\\*user*", desc: "跨多级嵌套子目录的通配符与拼音混合匹配", highlight: false },
    SyntaxGuideItem { tab: "path", group: "父目录", example: "parent:gzml\\user", desc: "按父目录路径筛选（支持简写 p: 与拼音）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "全路径", example: "path:windows", desc: "在完整文件路径中匹配指定关键词", highlight: false },
    SyntaxGuideItem { tab: "path", group: "文件夹", example: "folder: project", desc: "仅匹配文件夹与目录，自动排除普通文件", highlight: false },
    SyntaxGuideItem { tab: "path", group: "通配符", example: "*.txt", desc: "使用 * / ? 通配符匹配所有 txt 文件", highlight: false },
    SyntaxGuideItem { tab: "path", group: "多扩展名", example: "ext:jpg;png;webp", desc: "一次筛选多种扩展名（英文分号分隔）", highlight: true },
    SyntaxGuideItem { tab: "path", group: "仅文件", example: "file: *.pdf", desc: "仅匹配普通文件，自动排除同名文件夹", highlight: false },
    SyntaxGuideItem { tab: "path", group: "短语", example: "\"Program Files\"", desc: "双引号精确短语匹配（完美支持带空格路径）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "全名精确", example: "exact:README.md", desc: "精确匹配完整文件名，排除部分子串干扰", highlight: false },
    SyntaxGuideItem { tab: "path", group: "完整文件名", example: "wfn:Cargo.toml", desc: "wfn: 精确匹配完整文件名（不含路径）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "整词匹配", example: "ww:main", desc: "按单词边界精确匹配（不误中 remain/domain）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "名称前缀", example: "startwith:2026", desc: "仅匹配文件名以指定字符开头的条目", highlight: false },
    SyntaxGuideItem { tab: "path", group: "名称后缀", example: "endwith:_v2", desc: "仅匹配文件名（不含扩展名）以指定字符结尾的条目", highlight: false },
    SyntaxGuideItem { tab: "path", group: "目录层级", example: "depth:<=3", desc: "按目录深度筛选（支持 = / <= / >= / 区间 2..4）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "空文件/目录", example: "empty:", desc: "快速定位 0 字节空文件或空目录", highlight: false },
    SyntaxGuideItem { tab: "path", group: "名称长度", example: "len:>20", desc: "按文件名字符长度筛选（如 len:4..12）", highlight: false },
    SyntaxGuideItem { tab: "path", group: "中文算子", example: "后缀:pdf;docx", desc: "支持中文别名（后缀/大小/日期/创建日期/路径）", highlight: true },
    // 逻辑与正则 (6)
    SyntaxGuideItem { tab: "logic", group: "排除 NOT", example: "report !draft", desc: "包含 report 且排除含 draft 的条目", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "或 OR", example: "ext:jpg | ext:png", desc: "逻辑或组合条件，满足任一分支即可命中", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "正则", example: "regex:^app_\\d+\\.log$", desc: "正则表达式精确筛选复杂命名规律", highlight: true },
    SyntaxGuideItem { tab: "logic", group: "大小写", example: "case:Tools3000", desc: "强制区分大小写精确匹配", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "拼音", example: "pinyin:wd", desc: "显式按拼音首字母或全拼检索中文文件名", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "禁拼音", example: "nopy:wd", desc: "关闭本词拼音展开，仅按英文字面匹配", highlight: false },
    // 大小时间、直达通道与计算器 (14)
    SyntaxGuideItem { tab: "meta_calc", group: "同大小重复", example: "sizedupe: size:>1mb", desc: "跨全盘查找体积相同的重复文件（支持同大小:、按体积降序成组对比）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "同名重复", example: "dupe: *.pdf", desc: "跨全盘查找同名重复文件（支持重复:、同名紧挨排列方便对比）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "文件体积", example: "size:>10mb", desc: "按体积筛选（支持 kb/mb/gb、区间 1mb..50mb 与 > < >= <=）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "体积档位", example: "size:gigantic", desc: "按体积预设档位筛选（empty/tiny/small/medium/large/huge/gigantic）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "修改时间", example: "dm:today", desc: "按修改日期筛选（today/yesterday/thisweek/2026-12）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "相对日期", example: "dm:lastweek", desc: "支持 lastweek/lastmonth/lastyear/past7days/past30days/上周", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "创建时间", example: "dc:thisweek", desc: "按文件创建日期筛选（支持 dc:/datecreated:/创建日期:）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "书签直搜", example: "b:github", desc: "离线秒搜 Edge/Chrome/Brave 书签（不唤醒索引）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "应用直搜", example: "app:code", desc: "离线秒搜开始菜单、App Paths 与便携应用", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "快捷方式", example: "lnk:code", desc: "快速定位桌面与全盘 .lnk / .url 快捷方式（支持 shortcut:/快捷方式:）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "系统命令", example: "cmd:env", desc: "直达 35+ Windows 系统命令（env/services/hosts）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "系统设置", example: "set:display", desc: "直达 85+ Windows 10/11 系统设置（wifi/proxy/sound）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "科学计算", example: "exp(2) + log2(8)", desc: "离线科学计算（含 sqrt/atan2/sinh/cosh/tanh/pi）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "进制换算", example: "255 to hex", desc: "程序员进制转换与运算（0xFF/0b1010/hex/bin/oct）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "单位换算", example: "1024mb to gb", desc: "离线存储/长度(含 yd)/重量/时间/温度换算", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "网页搜索", example: "bi rust gpui", desc: "前缀+空格一键指定 Bing 搜索（或 Shift+Enter 默认引擎直搜）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "Google 搜", example: "g windows api", desc: "使用 Google 浏览器检索（支持 bd/gh/so/zh/bl 等及自定义引擎）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "GitHub 搜", example: "gh gpui", desc: "直达 GitHub 代码仓库检索（可在搜索设置→网页搜索自由增删）", highlight: false },
];

/// 4 档窗口尺寸预设
// ─────────────────────────────────────────────────────────────────────────────
// 路径、分类、图标请求、排序、查询合成与 CSV 导出工具
// ─────────────────────────────────────────────────────────────────────────────

pub(super) fn format_size(bytes: u64, is_dir: bool, result_type: &str) -> String {
    if result_type == "bookmark" {
        return i18n::t_str("search.catBookmarks");
    }
    if result_type == "command" {
        return i18n::tr_zh_str("命令");
    }
    if is_dir {
        return i18n::t_str("search.catFolders");
    }
    if bytes == 0 && result_type == "app" {
        return i18n::t_str("search.catApps");
    }
    if bytes == 0 && result_type == "shortcut" {
        return i18n::tr_zh_str("快捷方式");
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// InputState selections use UTF-8 byte offsets.
pub(super) fn rename_stem_end(name: &str, is_dir: bool) -> usize {
    if is_dir { return name.len(); }
    name.rfind('.').filter(|&pos| pos != 0).unwrap_or(name.len())
}

#[cfg(windows)]
pub(super) fn rename_without_overwrite(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::MoveFileW};
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(source), wide(target));
    // Both buffers are NUL terminated and live for the duration of MoveFileW.
    unsafe { MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr())) }
        .map_err(std::io::Error::from)
}

/// 仅用于视觉图标与类型徽章映射 —— 绝不用于对后端返回的搜索结果做二次过滤！
pub(super) fn visual_category_for_ext(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" | "avif"
        | "heic" | "tiff" | "tif" => "image",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "markdown"
        | "csv" | "wps" | "wpt" | "et" | "dps" | "ofd" | "rtf" | "odt" | "ods" | "odp"
        | "epub" | "mobi" | "azw3" | "vsd" | "vsdx" | "pps" | "ppsx" | "xmind" => "doc",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" | "m2ts" | "wmv" | "rmvb" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "ape" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" | "bz2" | "xz" | "apk" => "archive",
        "lnk" | "url" | "appref-ms" | "desklink" => "shortcut",
        "exe" | "msi" | "bat" | "cmd" => "app",
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "ts" | "tsx" | "mts" | "cts"
        | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "java" | "kt" | "vue" | "svelte" | "lua"
        | "rb" | "php" | "swift" | "dart" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql"
        | "ps1" | "sh" | "html" | "css" | "scss" | "diff" | "patch" => "code",
        _ => "file",
    }
}

pub(super) fn is_pinnable_image_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "svg" | "ico")
}

pub(super) fn can_run_as_admin_hit(hit: &SearchHit) -> bool {
    if hit.result_type == "command" || hit.result_type == "app" || hit.result_type == "shortcut" {
        return true;
    }
    if hit.is_dir {
        return false;
    }
    let ext = hit.name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "exe" | "bat" | "cmd" | "ps1" | "msi" | "vbs" | "lnk")
}

pub(super) fn visual_for_category(cat: &str, dark: bool) -> (&'static str, u32, SharedString) {
    match cat {
        "folder" => ("folder", if dark { 0x60A5FA } else { 0x2563EB }, i18n::t("search.catFolders")),
        "image" => ("image", if dark { 0xFB7185 } else { 0xE11D48 }, i18n::t("search.catImages")),
        "doc" => ("file-text", if dark { 0x34D399 } else { 0x059669 }, i18n::t("search.catDocs")),
        "code" => ("code", if dark { 0xA78BFA } else { 0x7C3AED }, i18n::t("search.catCode")),
        "app" => ("app-window", if dark { 0x22D3EE } else { 0x0891B2 }, i18n::t("search.catApps")),
        "shortcut" => ("external-link", if dark { 0x2DD4BF } else { 0x0D9488 }, i18n::tr_zh("快捷方式")),
        "command" => ("terminal", if dark { 0x38BDF8 } else { 0x0284C7 }, i18n::tr_zh("命令")),
        "bookmark" => ("bookmark", if dark { 0xFBBF24 } else { 0xD97706 }, i18n::t("search.catBookmarks")),
        "content" => ("file-text", if dark { 0x38BDF8 } else { 0x0284C7 }, i18n::t("search.catContent")),
        "archive" => ("archive", if dark { 0xFBBF24 } else { 0xD97706 }, i18n::t("search.catArchives")),
        "video" => ("film", if dark { 0xF472B6 } else { 0xDB2777 }, i18n::t("search.catVideos")),
        "audio" => ("music", if dark { 0x818CF8 } else { 0x4F46E5 }, i18n::t("search.catAudio")),
        _ => ("file", if dark { 0x94A3B8 } else { 0x64748B }, i18n::tr_zh("文件")),
    }
}

pub(super) fn is_initializing_error_text(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("initializing") || lower.contains("starting")
}

/// 规范化排除卷键（与 C++ `VolumeMountPolicy::normalizeExcludeVolumeToken` 同构）：
/// - 单字母盘符："D" / "d:" / "D:\\" / "D:/" -> "D"
/// - 无盘符目录挂载卷："C:\\Users\\alice\\work\\" -> "c:\\users\\alice\\work"
pub(super) fn normalize_exclude_volume_key(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let b = s.as_bytes();
    if b[0].is_ascii_alphabetic() {
        let up = (b[0] as char).to_ascii_uppercase().to_string();
        if b.len() == 1
            || (b.len() == 2 && matches!(b[1], b':' | b'\\' | b'/'))
            || (b.len() == 3 && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        {
            return Some(up);
        }
    }
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        let rest = &s[4..];
        if rest.as_bytes().get(..7).is_some_and(|h| h.eq_ignore_ascii_case(b"Volume{")) {
            return None;
        }
        s = rest;
    }
    let sb = s.as_bytes();
    if sb.len() < 2 || !sb[0].is_ascii_alphabetic() || sb[1] != b':' {
        return None;
    }
    if sb.len() > 2 && !matches!(sb[2], b'\\' | b'/') {
        return None;
    }
    let mut norm = String::with_capacity(s.len());
    norm.push((sb[0] as char).to_ascii_uppercase());
    norm.push(':');
    let mut prev_slash = false;
    for ch in s[2..].chars() {
        let c = if ch == '/' { '\\' } else { ch };
        if c == '\\' {
            if !prev_slash {
                norm.push('\\');
                prev_slash = true;
            }
        } else {
            norm.push(c);
            prev_slash = false;
        }
    }
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    if norm.len() == 2 || (norm.len() == 3 && norm.ends_with('\\')) {
        return Some((sb[0] as char).to_ascii_uppercase().to_string());
    }
    Some(norm.to_lowercase())
}

#[cfg(test)]
mod exclude_volume_key_tests {
    use super::*;

    #[test]
    fn normalizes_drive_letters_and_mount_points_without_truncation() {
        assert_eq!(normalize_exclude_volume_key("d"), Some("D".into()));
        assert_eq!(normalize_exclude_volume_key("d:"), Some("D".into()));
        assert_eq!(normalize_exclude_volume_key(r"D:\"), Some("D".into()));
        assert_eq!(normalize_exclude_volume_key("D:/"), Some("D".into()));
        assert_eq!(
            normalize_exclude_volume_key(r"C:\Users\alice\work\"),
            Some(r"c:\users\alice\work".into())
        );
        assert_eq!(
            normalize_exclude_volume_key("c:/Users//Alice Smith/work/"),
            Some(r"c:\users\alice smith\work".into())
        );
        assert_eq!(
            normalize_exclude_volume_key(r"\\?\C:\Users\alice\work\"),
            Some(r"c:\users\alice\work".into())
        );
        assert_eq!(
            normalize_exclude_volume_key(r"\\?\C:\中文\工作区\"),
            Some(r"c:\中文\工作区".into())
        );
        assert_eq!(
            normalize_exclude_volume_key(r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\"),
            None
        );
        assert_eq!(normalize_exclude_volume_key("C:relative"), None);
        assert_eq!(normalize_exclude_volume_key("   "), None);
    }

    #[test]
    fn apply_remote_settings_preserves_mount_point_exclusions() {
        let mut s = SearchUserSettings::default();
        apply_remote_settings_to_struct(
            &mut s,
            &json!({
                "indexExcludeDrives": [
                    "e:",
                    r"C:\Users\alice\work\",
                    r"D:\Mount\Data Disk"
                ]
            }),
        );
        assert_eq!(
            s.index_exclude_drives,
            vec![
                "E".to_string(),
                r"c:\users\alice\work".to_string(),
                r"d:\mount\data disk".to_string(),
            ]
        );
    }
}

