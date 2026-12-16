// ─────────────────────────────────────────────────────────────────────────────
// search_view.rs — Tools3000 生产级全局秒搜 (GPUI 0.3.0 原生旗舰双栏指挥台)
//
// 核心架构与世界级体验：
//   1. 纯中性静谧纸张美学 (Quiet Precision) + 自适应空态首页 3 件套（告别空框）
//      + 可折叠右侧 Live Inspector + 高信息密度 24px 可交互底部状态栏；
//   2. 全量配置同步 (search.getSettings) + 真实 Windows FILETIME 本地时间转换
//      + 真实 Windows Shell 图标微批缓存 (search.batchGetIcons) + 关键字精确高亮
//      + 多条全文片段 (snippets) + 0ms 瞬搜快轨 (search.queryLocalInstant)
//      + 渐进流式全文检索 + 只读 Live Watch + UTF-8 BOM CSV 导出；
//   3. 15 项完整右键上下文菜单 (含 Shift+右键直呼原生 Shell 菜单) + F2 内嵌重命名弹窗
//      + 30 条 5 分类语法速查抽屉 + 嵌入式视图与索引偏好抽屉 + 全量快捷键闭环；
//   4. 零依赖离线科学计算器（含 sign/trunc/atan2/sinh/cosh/tanh 与 yd 单位）
//      + 严格 DEMAND_START 生命周期契约 + 热隐藏保活 (keepWindowResident)。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{v_flex, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, img, px, rgb, AppContext as _, ClipboardItem, Context, Entity, Focusable as _,
    FontWeight, HighlightStyle, Image, ImageFormat, ImageSource, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Subscription,
    UnderlineStyle, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

#[path = "search_table.rs"]
mod search_table;
#[path = "search_properties.rs"]
mod search_properties;
#[path = "search_column_modals.rs"]
mod search_column_modals;
#[path = "search_overlays.rs"]
mod search_overlays;
#[path = "search_web_rank.rs"]
mod search_web_rank;

use search_column_modals::{ColumnManagerModalState, PropertyPickerModalState};
use search_overlays::{
    apply_syntax_completion_to_query, compute_syntax_completions, localized_category_label,
    CategoryContextMenu, CategoryReorderDrag, ContentScanPausedState, PinnedEditorModalState,
    SyntaxCompletionItem, SyntaxCompletionState, EXCLUDED_PATHS_MAX_ITEMS,
};
use search_web_rank::{
    default_result_type_order, detect_web_engine_trigger, engine_brand_hex,
    is_web_prioritized_before_files, normalize_disabled_result_types, normalize_result_type_order,
    WebEngineEditorState, WebSearchConfig, WebSearchEngine,
};
use search_properties::{PropertyCellValue, ViewportPropertyCache, PROPERTY_BATCH_MAX_FILES};
use search_table::{
    canonical_sort_field, compute_resolved_column_widths, default_sort_direction_for_field,
    is_server_sortable_field, resolve_any_column_text, sort_hits_by_field, table_row_stride,
    ColumnMenuState, ColumnReorderDrag, ColumnResizeDrag, HScrollDrag, SearchColumnsConfig,
    TableColId, VScrollDrag, ViewportPageInsertOutcome, VirtualViewportStore, SCROLLBAR_GUTTER_W,
    TABLE_BODY_PAD_Y, VIEWPORT_PAGE_SIZE,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    clear_search_capsule, desktop_status_bar, flat_divider, floating_shadows, kbd_cap_compact,
    kbd_combo_compact, menu_shortcut_hint, pulsing_status_pill, svg_squircle, t3k_btn_icon,
    titlebar_clickable, tools3000_brand_logo, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP,
    R_CONTROL, R_OVERLAY,
};
use crate::window_shell::{
    find_own_window_by_title, hide_own_window_by_title, is_foreground_exempt_from_search_blur,
    is_own_window_visible, save_search_window_placement, toggle_own_window_maximized,
};

const SEARCH_WINDOW_TITLE: &str = "Tools3000 搜索";
const COLD_START_RETRY_INTERVAL_MS: u64 = 450;
const COLD_START_RETRY_MAX_SECS: u64 = 25;
const SEARCH_HISTORY_MAX_ITEMS: usize = 25;
const SEARCH_HISTORY_AUTO_RECORD_DELAY_MS: u64 = 1300;
const LIVE_WATCH_INTERVAL_MS: u64 = 3000;
const ICON_CACHE_MAX_ENTRIES: usize = 512;
const SEARCH_HIDE_WARM_TRIM_SECS: u64 = 30;
const SEARCH_WARM_KEEP_RESULTS: usize = 24;
const SEARCH_WARM_KEEP_ICONS: usize = 64;
const ICON_BATCH_MAX_ITEMS: usize = 40;
const DEFAULT_UNLIMITED_QUERY_LIMIT: u64 = 10_000;
const DEFAULT_CONTENT_QUERY_LIMIT: u64 = 500;
const MAX_SNIPPETS_PER_HIT: usize = 5;
const FILETIME_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;

// ─────────────────────────────────────────────────────────────────────────────
// Windows FILETIME 精确本地日期时间转换 (零外部 crate 依赖)
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinFileTime {
    low_date_time: u32,
    high_date_time: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinSystemTime {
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
extern "system" {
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

fn current_local_timestamp_compact() -> String {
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

fn parse_u64_field(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn format_thousands_u64(n: u64) -> String {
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

fn decode_base64_std(input: &str) -> Option<Vec<u8>> {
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

fn detect_image_format(mime_hint: &str, bytes: &[u8]) -> Option<ImageFormat> {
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
// 离线零依赖递归下降计算器 + 进制/单位换算引擎 (完整对齐科学函数与 yd 单位)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcKind {
    Arithmetic,
    Radix,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcBases {
    pub dec: String,
    pub hex: String,
    pub bin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcResult {
    pub expression: String,
    pub display_value: String,
    pub copy_value: String,
    pub equation_text: String,
    pub kind: CalcKind,
    pub explicit_equals: bool,
    pub bases: Option<CalcBases>,
}

#[derive(Debug, Clone, PartialEq)]
enum CalcTok {
    Number(f64, bool), // (value, is_radix_literal)
    Ident(String),
    Op(char), // + - * / ^
    Percent,
    LParen,
    RParen,
    Comma,
    Eof,
}

fn normalize_calc_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{FF0B}' => out.push('+'),
            '\u{FF0D}' | '\u{2212}' | '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{00D7}' | '\u{FF0A}' => out.push('*'),
            '\u{00F7}' | '\u{FF0F}' => out.push('/'),
            '\u{FF08}' => out.push('('),
            '\u{FF09}' => out.push(')'),
            '\u{FF1D}' => out.push('='),
            '\u{FF05}' => out.push('%'),
            '\u{FF0C}' => out.push(','),
            '\u{3000}' => out.push(' '),
            other => out.push(other),
        }
    }
    out.trim().to_string()
}

fn normalize_fullwidth_colon(token: &str) -> String {
    if let Some(pos) = token.find('\u{FF1A}') {
        if pos > 0 && pos <= 18 && !token[..pos].contains(':') {
            let mut s = String::with_capacity(token.len());
            s.push_str(&token[..pos]);
            s.push(':');
            s.push_str(&token[pos + '\u{FF1A}'.len_utf8()..]);
            return s;
        }
    }
    token.to_string()
}

/// 判断用户输入是否已经包含**显式文件分类 / 扩展名 / 文件类型前缀**（仅此类前缀才会覆盖顶栏所选分类，
/// 而 `dm:today`、`size:>1mb`、`path:`、`depth:` 等正交筛选算子应与当前「文档/图片/代码」分类叠加生效！）
fn has_category_or_type_prefix(expr: &str) -> bool {
    let norm = normalize_fullwidth_colon(expr);
    let Some((prefix, _)) = norm.split_once(':') else {
        return false;
    };
    let p = prefix.trim().trim_start_matches('!').to_ascii_lowercase();
    matches!(
        p.as_str(),
        "ext"
            | "extension"
            | "后缀"
            | "folder"
            | "dir"
            | "文件夹"
            | "目录"
            | "file"
            | "文件"
            | "doc"
            | "docs"
            | "document"
            | "文档"
            | "pic"
            | "img"
            | "image"
            | "图片"
            | "video"
            | "vid"
            | "视频"
            | "audio"
            | "音频"
            | "archive"
            | "zip"
            | "压缩包"
            | "code"
            | "代码"
            | "content"
            | "内容"
            | "b"
            | "bm"
            | "app"
            | "cmd"
            | "set"
            | "setting"
            | "settings"
    )
}

fn has_search_scope_prefix(expr: &str) -> bool {
    if has_category_or_type_prefix(expr) {
        return true;
    }
    let norm = normalize_fullwidth_colon(expr);
    let Some((prefix, _)) = norm.split_once(':') else {
        return false;
    };
    let p = prefix.trim().trim_start_matches('!').to_ascii_lowercase();
    matches!(
        p.as_str(),
        "path"
            | "路径"
            | "parent"
            | "p"
            | "in"
            | "size"
            | "大小"
            | "dm"
            | "dc"
            | "date"
            | "datemodified"
            | "datecreated"
            | "modified"
            | "created"
            | "日期"
            | "修改日期"
            | "创建日期"
            | "exact"
            | "wfn"
            | "wholefilename"
            | "ww"
            | "wholeword"
            | "startwith"
            | "endwith"
            | "empty"
            | "len"
            | "depth"
            | "parents"
            | "regex"
            | "r"
            | "case"
            | "cs"
            | "pinyin"
            | "py"
            | "nopy"
            | "sort"
            | "orderby"
            | "ws"
            | "workspace"
    )
}

fn looks_like_date_literal(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 8 || bytes.len() > 10 {
        return false;
    }
    let sep = if s.contains('-') {
        '-'
    } else if s.contains('/') {
        '/'
    } else if s.contains('.') {
        '.'
    } else {
        return false;
    };
    let parts: Vec<&str> = s.split(sep).collect();
    parts.len() == 3
        && parts[0].len() == 4
        && (1..=2).contains(&parts[1].len())
        && (1..=2).contains(&parts[2].len())
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_time_literal(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    (parts.len() == 2 || parts.len() == 3)
        && (1..=2).contains(&parts[0].len())
        && parts[1].len() == 2
        && (parts.len() == 2 || parts[2].len() == 2)
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_ip_or_version(s: &str) -> bool {
    let body = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    let parts: Vec<&str> = body.split('.').collect();
    (parts.len() == 3 || parts.len() == 4)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_plain_number(s: &str) -> bool {
    let b = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    if b.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for ch in b.chars() {
        if ch == '.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else if ch.is_ascii_digit() {
            digits += 1;
        } else {
            return false;
        }
    }
    digits > 0
}

fn is_known_calc_const(name: &str) -> Option<f64> {
    match name {
        "pi" => Some(std::f64::consts::PI),
        "tau" => Some(std::f64::consts::TAU),
        "e" => Some(std::f64::consts::E),
        _ => None,
    }
}

fn is_known_calc_func(name: &str) -> bool {
    matches!(
        name,
        "sqrt"
            | "cbrt"
            | "abs"
            | "sign"
            | "round"
            | "floor"
            | "ceil"
            | "trunc"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "atan2"
            | "sinh"
            | "cosh"
            | "tanh"
            | "exp"
            | "ln"
            | "log"
            | "log2"
            | "log10"
            | "pow"
            | "min"
            | "max"
    )
}

fn format_calc_number(raw: f64) -> Option<(String, String)> {
    if !raw.is_finite() {
        return None;
    }
    let mut v = if raw.abs() < 1e-13 { 0.0 } else { raw };
    if v == 0.0 {
        return Some(("0".into(), "0".into()));
    }
    let abs = v.abs();
    if abs >= 1e15 || abs < 1e-7 {
        let s = format!("{v:.6e}");
        let cleaned = if let Some((mant, exp)) = s.split_once('e') {
            let m = mant.trim_end_matches('0').trim_end_matches('.');
            format!("{m}e{exp}")
        } else {
            s
        };
        return Some((cleaned.clone(), cleaned));
    }

    let sig = format!("{v:.12e}");
    if let Ok(parsed) = sig.parse::<f64>() {
        v = parsed;
    }
    let copy = if (v - v.round()).abs() < 1e-11 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.10}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".into()
        } else {
            trimmed.to_string()
        }
    };

    let (int_part, frac_part) = match copy.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (copy.as_str(), None),
    };
    let (neg, digits) = match int_part.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, int_part),
    };
    let grouped = if digits.len() >= 5 {
        let mut buf = String::with_capacity(digits.len() + digits.len() / 3);
        let rem = digits.len() % 3;
        for (idx, ch) in digits.chars().enumerate() {
            if idx > 0 && idx % 3 == rem {
                buf.push(',');
            }
            buf.push(ch);
        }
        buf
    } else {
        digits.to_string()
    };
    let mut display = String::new();
    if neg {
        display.push('-');
    }
    display.push_str(&grouped);
    if let Some(f) = frac_part {
        display.push('.');
        display.push_str(f);
    }
    Some((display, copy))
}

fn format_bases_u32(val: f64) -> Option<CalcBases> {
    if !val.is_finite() || val.fract() != 0.0 || val < 0.0 || val > (u32::MAX as f64) {
        return None;
    }
    let n = val as u32;
    Some(CalcBases {
        dec: n.to_string(),
        hex: format!("0x{n:X}"),
        bin: format!("0b{n:b}"),
    })
}

fn tokenize_arith(input: &str) -> Option<(Vec<CalcTok>, bool, bool)> {
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut has_op_or_func = false;
    let mut has_radix = false;

    while i < n {
        let b = bytes[i];
        if b == b' ' || b == b'\t' {
            i += 1;
            continue;
        }
        if b == b'0' && i + 1 < n && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        {
            let prefix = bytes[i + 1].to_ascii_lowercase();
            let radix = match prefix {
                b'x' => 16u32,
                b'b' => 2u32,
                _ => 8u32,
            };
            let mut j = i + 2;
            while j < n {
                let c = bytes[j];
                let ok = match radix {
                    16 => c.is_ascii_hexdigit() || c == b'_',
                    2 => c == b'0' || c == b'1' || c == b'_',
                    _ => (b'0'..=b'7').contains(&c) || c == b'_',
                };
                if ok {
                    j += 1;
                } else {
                    break;
                }
            }
            let raw: String = input[i + 2..j].chars().filter(|&c| c != '_').collect();
            if raw.is_empty() {
                return None;
            }
            if j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'.' || bytes[j] == b'_') {
                return None;
            }
            let parsed = u64::from_str_radix(&raw, radix).ok()?;
            if parsed > (1u64 << 53) {
                return None;
            }
            tokens.push(CalcTok::Number(parsed as f64, true));
            has_radix = true;
            i = j;
            continue;
        }

        if b.is_ascii_digit() || (b == b'.' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let mut j = i;
            let mut dots = 0usize;
            while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                if bytes[j] == b'.' {
                    dots += 1;
                    if dots > 1 {
                        return None;
                    }
                }
                j += 1;
            }
            if j < n && (bytes[j] == b'e' || bytes[j] == b'E') {
                let mut k = j + 1;
                if k < n && (bytes[k] == b'+' || bytes[k] == b'-') {
                    k += 1;
                }
                let exp_start = k;
                while k < n && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > exp_start {
                    j = k;
                }
            }
            let val: f64 = input[i..j].parse().ok()?;
            if !val.is_finite() {
                return None;
            }
            tokens.push(CalcTok::Number(val, false));
            i = j;
            continue;
        }

        if b.is_ascii_alphabetic() {
            let mut j = i;
            while j < n && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            let digit_start = j;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let has_trailing_digits = j > digit_start;
            if j < n && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'.' || bytes[j] == b'_') {
                return None;
            }
            let ident = input[i..j].to_ascii_lowercase();
            if has_trailing_digits {
                if !is_known_calc_func(&ident) {
                    return None;
                }
                let mut k = j;
                while k < n && (bytes[k] == b' ' || bytes[k] == b'\t') {
                    k += 1;
                }
                if k >= n || bytes[k] != b'(' {
                    return None;
                }
            } else if is_known_calc_const(&ident).is_none() && !is_known_calc_func(&ident) {
                return None;
            }
            if is_known_calc_func(&ident) {
                has_op_or_func = true;
            }
            tokens.push(CalcTok::Ident(ident));
            i = j;
            continue;
        }

        if b == b'*' && i + 1 < n && bytes[i + 1] == b'*' {
            tokens.push(CalcTok::Op('^'));
            has_op_or_func = true;
            i += 2;
            continue;
        }
        if matches!(b, b'+' | b'-' | b'*' | b'/' | b'^') {
            tokens.push(CalcTok::Op(b as char));
            has_op_or_func = true;
            i += 1;
            continue;
        }
        if b == b'%' {
            tokens.push(CalcTok::Percent);
            has_op_or_func = true;
            i += 1;
            continue;
        }
        if b == b'(' {
            tokens.push(CalcTok::LParen);
            i += 1;
            continue;
        }
        if b == b')' {
            tokens.push(CalcTok::RParen);
            i += 1;
            continue;
        }
        if b == b',' {
            tokens.push(CalcTok::Comma);
            i += 1;
            continue;
        }
        return None;
    }

    tokens.push(CalcTok::Eof);
    Some((tokens, has_op_or_func, has_radix))
}

struct CalcParser {
    tokens: Vec<CalcTok>,
    pos: usize,
}

impl CalcParser {
    fn new(tokens: Vec<CalcTok>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &CalcTok {
        self.tokens.get(self.pos).unwrap_or(&CalcTok::Eof)
    }

    fn peek_next(&self) -> &CalcTok {
        self.tokens.get(self.pos + 1).unwrap_or(&CalcTok::Eof)
    }

    fn consume(&mut self) -> CalcTok {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn parse_all(&mut self) -> Option<f64> {
        let v = self.parse_add_sub()?;
        if *self.peek() != CalcTok::Eof || !v.is_finite() {
            return None;
        }
        Some(v)
    }

    fn parse_add_sub(&mut self) -> Option<f64> {
        let mut left = self.parse_mul_div()?;
        while let CalcTok::Op(op @ ('+' | '-')) = *self.peek() {
            self.consume();
            let r_start = self.pos;
            let right = self.parse_mul_div()?;
            let consumed_pct = self.pos > r_start
                && self.tokens.get(self.pos - 1) == Some(&CalcTok::Percent)
                && (self.pos - r_start == 2
                    || (self.pos - r_start == 3
                        && matches!(self.tokens.get(r_start), Some(CalcTok::Op(_)))));
            let eff_right = if consumed_pct { left * right } else { right };
            left = if op == '+' { left + eff_right } else { left - eff_right };
        }
        Some(left)
    }

    fn parse_mul_div(&mut self) -> Option<f64> {
        let mut left = self.parse_power()?;
        loop {
            match self.peek() {
                CalcTok::Op(op @ ('*' | '/')) => {
                    let op = *op;
                    self.consume();
                    let right = self.parse_power()?;
                    if op == '/' {
                        if right == 0.0 {
                            return None;
                        }
                        left /= right;
                    } else {
                        left *= right;
                    }
                }
                CalcTok::Percent => {
                    let looks_mod = matches!(
                        self.peek_next(),
                        CalcTok::Number(_, _)
                            | CalcTok::Ident(_)
                            | CalcTok::LParen
                            | CalcTok::Op('+' | '-')
                    );
                    if !looks_mod {
                        break;
                    }
                    self.consume();
                    let right = self.parse_power()?;
                    if right == 0.0 {
                        return None;
                    }
                    left %= right;
                }
                CalcTok::LParen | CalcTok::Ident(_) => {
                    let right = self.parse_power()?;
                    left *= right;
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if *self.peek() == CalcTok::Op('^') {
            self.consume();
            let exp = self.parse_power()?;
            let out = base.powf(exp);
            if !out.is_finite() {
                return None;
            }
            return Some(out);
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        if let CalcTok::Op(op @ ('+' | '-')) = *self.peek() {
            self.consume();
            let val = self.parse_unary()?;
            return Some(if op == '-' { -val } else { val });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Option<f64> {
        let mut val = self.parse_primary()?;
        while *self.peek() == CalcTok::Percent {
            let looks_mod = matches!(
                self.peek_next(),
                CalcTok::Number(_, _) | CalcTok::Ident(_) | CalcTok::LParen
            );
            if looks_mod {
                break;
            }
            self.consume();
            val /= 100.0;
        }
        Some(val)
    }

    fn parse_primary(&mut self) -> Option<f64> {
        match self.peek().clone() {
            CalcTok::Number(v, _) => {
                self.consume();
                Some(v)
            }
            CalcTok::Ident(name) => {
                self.consume();
                if let Some(c) = is_known_calc_const(&name) {
                    if *self.peek() != CalcTok::LParen {
                        return Some(c);
                    }
                }
                if !is_known_calc_func(&name) || *self.peek() != CalcTok::LParen {
                    return None;
                }
                self.consume(); // '('
                let mut args = Vec::new();
                if *self.peek() != CalcTok::RParen {
                    loop {
                        args.push(self.parse_add_sub()?);
                        if *self.peek() == CalcTok::Comma {
                            self.consume();
                            continue;
                        }
                        break;
                    }
                }
                if *self.peek() != CalcTok::RParen {
                    return None;
                }
                self.consume(); // ')'
                Self::apply_fn(&name, &args)
            }
            CalcTok::LParen => {
                self.consume();
                let inner = self.parse_add_sub()?;
                if *self.peek() != CalcTok::RParen {
                    return None;
                }
                self.consume();
                Some(inner)
            }
            _ => None,
        }
    }

    fn apply_fn(name: &str, args: &[f64]) -> Option<f64> {
        if args.is_empty() {
            return None;
        }
        let out = match name {
            "sqrt" if args.len() == 1 && args[0] >= 0.0 => args[0].sqrt(),
            "cbrt" if args.len() == 1 => args[0].cbrt(),
            "abs" if args.len() == 1 => args[0].abs(),
            "sign" if args.len() == 1 => {
                if args[0] > 0.0 {
                    1.0
                } else if args[0] < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            "round" if args.len() == 1 => args[0].round(),
            "floor" if args.len() == 1 => args[0].floor(),
            "ceil" if args.len() == 1 => args[0].ceil(),
            "trunc" if args.len() == 1 => args[0].trunc(),
            "sin" if args.len() == 1 => args[0].sin(),
            "cos" if args.len() == 1 => args[0].cos(),
            "tan" if args.len() == 1 => args[0].tan(),
            "asin" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].asin(),
            "acos" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].acos(),
            "atan" if args.len() == 1 => args[0].atan(),
            "atan2" if args.len() == 2 => args[0].atan2(args[1]),
            "sinh" if args.len() == 1 => args[0].sinh(),
            "cosh" if args.len() == 1 => args[0].cosh(),
            "tanh" if args.len() == 1 => args[0].tanh(),
            "exp" if args.len() == 1 => args[0].exp(),
            "ln" if args.len() == 1 && args[0] > 0.0 => args[0].ln(),
            "log" | "log10" if args.len() == 1 && args[0] > 0.0 => args[0].log10(),
            "log2" if args.len() == 1 && args[0] > 0.0 => args[0].log2(),
            "pow" if args.len() == 2 => args[0].powf(args[1]),
            "min" => args.iter().copied().fold(f64::INFINITY, f64::min),
            "max" => args.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            _ => return None,
        };
        if out.is_finite() { Some(out) } else { None }
    }
}

fn eval_pure_arith(expr: &str) -> Option<(f64, bool, bool)> {
    let (tokens, has_op_or_func, has_radix) = tokenize_arith(expr)?;
    let mut parser = CalcParser::new(tokens);
    let val = parser.parse_all()?;
    Some((val, has_op_or_func, has_radix))
}

fn split_conversion_connector(expr: &str) -> Option<(&str, &str)> {
    let lower = expr.to_ascii_lowercase();
    for kw in [" to ", " in ", " as "] {
        if let Some(pos) = lower.rfind(kw) {
            let lhs = expr[..pos].trim();
            let rhs = expr[pos + kw.len()..].trim();
            if !lhs.is_empty() && !rhs.is_empty() {
                return Some((lhs, rhs));
            }
        }
    }
    None
}

fn try_eval_radix_conversion(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let (lhs_raw, rhs_raw) = split_conversion_connector(expr)?;
    let target = rhs_raw.to_ascii_lowercase();
    if !matches!(target.as_str(), "hex" | "bin" | "oct" | "dec") {
        return None;
    }
    let (val, _, _) = eval_pure_arith(lhs_raw)?;
    if val.fract() != 0.0 || val < 0.0 || val > (u32::MAX as f64) {
        return None;
    }
    let u = val as u32;
    let out = match target.as_str() {
        "hex" => format!("0x{u:X}"),
        "bin" => format!("0b{u:b}"),
        "oct" => format!("0o{u:o}"),
        _ => u.to_string(),
    };
    Some(CalcResult {
        expression: expr.to_string(),
        display_value: out.clone(),
        copy_value: out.clone(),
        equation_text: format!("{expr} = {out}"),
        kind: CalcKind::Radix,
        explicit_equals,
        bases: format_bases_u32(val),
    })
}

fn linear_unit_spec(key: &str) -> Option<(&'static str, f64, &'static str)> {
    const K: f64 = 1024.0;
    match key {
        // 存储（1024 进制）
        "b" | "byte" | "bytes" => Some(("storage", 1.0, "B")),
        "kb" => Some(("storage", K, "KB")),
        "kib" => Some(("storage", K, "KiB")),
        "mb" => Some(("storage", K * K, "MB")),
        "mib" => Some(("storage", K * K, "MiB")),
        "gb" => Some(("storage", K * K * K, "GB")),
        "gib" => Some(("storage", K * K * K, "GiB")),
        "tb" => Some(("storage", K * K * K * K, "TB")),
        "tib" => Some(("storage", K * K * K * K, "TiB")),
        // 长度（基准: m）
        "mm" => Some(("length", 0.001, "mm")),
        "cm" => Some(("length", 0.01, "cm")),
        "m" => Some(("length", 1.0, "m")),
        "km" => Some(("length", 1000.0, "km")),
        "in" | "inch" => Some(("length", 0.0254, "in")),
        "ft" => Some(("length", 0.3048, "ft")),
        "yd" | "yard" | "yards" => Some(("length", 0.9144, "yd")),
        "mi" | "mile" => Some(("length", 1609.344, "mi")),
        // 重量（基准: g）
        "mg" => Some(("mass", 0.001, "mg")),
        "g" => Some(("mass", 1.0, "g")),
        "kg" => Some(("mass", 1000.0, "kg")),
        "t" => Some(("mass", 1_000_000.0, "t")),
        "oz" => Some(("mass", 28.349_523_125, "oz")),
        "lb" => Some(("mass", 453.592_37, "lb")),
        // 时间（基准: s）
        "ms" => Some(("time", 0.001, "ms")),
        "s" | "sec" => Some(("time", 1.0, "s")),
        "min" => Some(("time", 60.0, "min")),
        "h" | "hr" => Some(("time", 3600.0, "h")),
        "d" | "day" => Some(("time", 86_400.0, "d")),
        _ => None,
    }
}

fn temp_unit_label(key: &str) -> Option<(char, &'static str)> {
    match key {
        "c" | "celsius" => Some(('c', "°C")),
        "f" | "fahrenheit" => Some(('f', "°F")),
        "k" | "kelvin" => Some(('k', "K")),
        _ => None,
    }
}

fn try_eval_unit_conversion(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let (lhs_raw, rhs_raw) = split_conversion_connector(expr)?;
    let to_key = rhs_raw.to_ascii_lowercase();
    if !to_key.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    let split_idx = lhs_raw
        .char_indices()
        .find(|(_, c)| c.is_ascii_alphabetic())
        .map(|(i, _)| i)?;
    let num_str = lhs_raw[..split_idx].trim();
    let from_key = lhs_raw[split_idx..].trim().to_ascii_lowercase();
    if from_key.is_empty() || !from_key.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if from_key == to_key {
        return None;
    }
    let num: f64 = num_str.parse().ok()?;
    if !num.is_finite() {
        return None;
    }

    if let (Some((f_kind, f_lbl)), Some((t_kind, t_lbl))) =
        (temp_unit_label(&from_key), temp_unit_label(&to_key))
    {
        let c = match f_kind {
            'c' => num,
            'f' => (num - 32.0) * (5.0 / 9.0),
            'k' => num - 273.15,
            _ => return None,
        };
        let out_val = match t_kind {
            'c' => c,
            'f' => c * (9.0 / 5.0) + 32.0,
            'k' => c + 273.15,
            _ => return None,
        };
        let (disp, copy) = format_calc_number(out_val)?;
        let display_value = format!("{disp} {t_lbl}");
        return Some(CalcResult {
            expression: format!("{num_str} {f_lbl} -> {t_lbl}"),
            display_value: display_value.clone(),
            copy_value: copy,
            equation_text: format!("{num_str} {f_lbl} = {display_value}"),
            kind: CalcKind::Unit,
            explicit_equals,
            bases: None,
        });
    }

    let (f_grp, f_fac, f_lbl) = linear_unit_spec(&from_key)?;
    let (t_grp, t_fac, t_lbl) = linear_unit_spec(&to_key)?;
    if f_grp != t_grp {
        return None;
    }
    let out_val = (num * f_fac) / t_fac;
    let (disp, copy) = format_calc_number(out_val)?;
    let display_value = format!("{disp} {t_lbl}");
    Some(CalcResult {
        expression: format!("{num_str} {f_lbl} -> {t_lbl}"),
        display_value: display_value.clone(),
        copy_value: copy,
        equation_text: format!("{num_str} {f_lbl} = {display_value}"),
        kind: CalcKind::Unit,
        explicit_equals,
        bases: None,
    })
}

fn try_eval_percent_of(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let lower = expr.to_ascii_lowercase();
    let idx = lower.find("% of ")?;
    let pct_str = expr[..idx].trim();
    let rhs_str = expr[idx + 5..].trim();
    let pct: f64 = pct_str.parse().ok()?;
    let (rhs_val, _, _) = eval_pure_arith(rhs_str)?;
    let out = (pct / 100.0) * rhs_val;
    let (disp, copy) = format_calc_number(out)?;
    Some(CalcResult {
        expression: format!("{pct_str}% of {rhs_str}"),
        display_value: disp,
        copy_value: copy.clone(),
        equation_text: format!("{pct_str}% of {rhs_str} = {copy}"),
        kind: CalcKind::Arithmetic,
        explicit_equals,
        bases: None,
    })
}

/// 离线零延迟实时计算器与单位/进制换算总入口
pub fn eval_quick_calculator(query: &str) -> Option<CalcResult> {
    let norm = normalize_calc_input(query);
    if norm.is_empty() || norm.len() > 160 {
        return None;
    }
    let explicit_equals = norm.starts_with('=');
    let expr = if explicit_equals {
        norm[1..].trim()
    } else {
        norm.as_str()
    };
    if expr.is_empty() {
        return None;
    }

    if has_search_scope_prefix(expr) || expr.contains('\\') {
        return None;
    }
    if !explicit_equals
        && (looks_like_date_literal(expr)
            || looks_like_time_literal(expr)
            || looks_like_ip_or_version(expr)
            || looks_like_plain_number(expr))
    {
        return None;
    }

    if let Some(res) = try_eval_radix_conversion(expr, explicit_equals) {
        return Some(res);
    }
    if let Some(res) = try_eval_unit_conversion(expr, explicit_equals) {
        return Some(res);
    }
    if let Some(res) = try_eval_percent_of(expr, explicit_equals) {
        return Some(res);
    }

    let (val, has_op_or_func, has_radix) = eval_pure_arith(expr)?;
    if !explicit_equals && !has_op_or_func && !has_radix {
        return None;
    }
    let (disp, copy) = format_calc_number(val)?;
    let pretty_expr = expr.replace('*', " × ").replace('/', " ÷ ");
    let bases = if has_radix {
        format_bases_u32(val)
    } else {
        None
    };
    Some(CalcResult {
        expression: pretty_expr,
        display_value: disp,
        copy_value: copy.clone(),
        equation_text: format!("{expr} = {copy}"),
        kind: if has_radix {
            CalcKind::Radix
        } else {
            CalcKind::Arithmetic
        },
        explicit_equals,
        bases,
    })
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
    pub match_rank: i64,
    pub content_relevance_tier: Option<i64>,
    pub content_relevance_score: f64,
    pub snippets: Vec<ContentSnippet>,
    pub icon_cache_key: String,
    pub icon_ext: String,
    pub icon_request_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PinnedSearchItem {
    pub id: String,
    pub name: String,
    pub query: String,
    pub folder_scope: Option<String>,
    pub category: Option<String>,
    pub search_mode: Option<String>,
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
}

#[derive(Debug, Clone)]
pub struct SearchUserSettings {
    pub default_search_mode: String,
    pub ranking_profile: String, // "balanced_frecency" | "launcher_first" | "files_first"
    pub result_type_order: Vec<String>,
    pub disabled_result_types: Vec<String>,
    pub web_search: WebSearchConfig,
    pub default_category: String,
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
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    pub exclude_git_and_modules: bool,
    pub custom_excluded_paths: Vec<String>,
    pub include_bookmarks: bool,
    pub excluded_bookmark_browsers: Vec<String>,
    pub excluded_bookmark_folders: Vec<String>,
    pub discovered_bookmark_browsers: Vec<(String, usize)>,
    pub custom_content_formats: Vec<String>,
    pub disabled_content_formats: Vec<String>,
    pub pinned_searches: Vec<PinnedSearchItem>,
    pub category_order: Vec<String>,
    pub density: &'static str, // "compact" | "standard" | "comfortable"
    pub sort_field: String, // "relevance" | "name" | "path" | ... | 任意扩展属性列 ID
    pub sort_direction: &'static str, // "asc" | "desc"
    pub empty_query_show_all: bool, // Everything 体验：空输入自动列出全盘全部文件
    pub show_inline_snippets: bool, // 全文匹配行内展开 1~5 行独立代码块卡片
    pub show_pinned_on_empty: bool, // 空态引导页是否展开「固定常用搜索」区（默认隐藏，顶栏星标随时可用）
    pub show_history_on_empty: bool, // 空态引导页是否展开「最近搜索历史」区（默认隐藏，顶栏时钟随时可用）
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
            exclude_hidden: false,
            exclude_system: false,
            exclude_git_and_modules: true,
            custom_excluded_paths: Vec::new(),
            include_bookmarks: true,
            excluded_bookmark_browsers: Vec::new(),
            excluded_bookmark_folders: Vec::new(),
            discovered_bookmark_browsers: Vec::new(),
            custom_content_formats: Vec::new(),
            disabled_content_formats: Vec::new(),
            pinned_searches: Vec::new(),
            category_order: SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect(),
            density: "standard",
            sort_field: "relevance".into(),
            sort_direction: "desc",
            empty_query_show_all: true,
            show_inline_snippets: true,
            show_pinned_on_empty: false,
            show_history_on_empty: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteSearchSyncSnapshot {
    pinyin_enabled: bool,
    match_path: bool,
    case_sensitive: bool,
    result_type_order: Vec<String>,
    disabled_result_types: Vec<String>,
    enabled_drives: Vec<String>,
    exclude_hidden: bool,
    exclude_system: bool,
    exclude_git_and_modules: bool,
    custom_excluded_paths: Vec<String>,
    max_results: u64,
    default_search_mode: String,
    default_category: String,
    active_mode: &'static str,
    active_category: &'static str,
    icon_style: String,
    ranking_profile: String,
    enable_apps_and_commands: bool,
    include_bookmarks: bool,
    web_search: WebSearchConfig,
}

impl RemoteSearchSyncSnapshot {
    fn capture(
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
            exclude_hidden: s.exclude_hidden,
            exclude_system: s.exclude_system,
            exclude_git_and_modules: s.exclude_git_and_modules,
            custom_excluded_paths: s.custom_excluded_paths.clone(),
            max_results: s.max_results,
            default_search_mode: s.default_search_mode.clone(),
            default_category: s.default_category.clone(),
            active_mode,
            active_category,
            icon_style: s.icon_style.clone(),
            ranking_profile: s.ranking_profile.clone(),
            enable_apps_and_commands: s.enable_apps_and_commands,
            include_bookmarks: s.include_bookmarks,
            web_search: s.web_search.clone(),
        }
    }

    fn needs_requery(&self, next: &Self) -> bool {
        self.pinyin_enabled != next.pinyin_enabled
            || self.match_path != next.match_path
            || self.case_sensitive != next.case_sensitive
            || self.result_type_order != next.result_type_order
            || self.disabled_result_types != next.disabled_result_types
            || self.enabled_drives != next.enabled_drives
            || self.exclude_hidden != next.exclude_hidden
            || self.exclude_system != next.exclude_system
            || self.exclude_git_and_modules != next.exclude_git_and_modules
            || self.custom_excluded_paths != next.custom_excluded_paths
            || self.max_results != next.max_results
            || self.default_search_mode != next.default_search_mode
            || self.default_category != next.default_category
            || self.active_mode != next.active_mode
            || self.active_category != next.active_category
            || self.ranking_profile != next.ranking_profile
            || self.enable_apps_and_commands != next.enable_apps_and_commands
            || self.include_bookmarks != next.include_bookmarks
    }

    fn needs_redraw(&self, next: &Self) -> bool {
        self.needs_requery(next)
            || self.icon_style != next.icon_style
            || self.web_search != next.web_search
    }
}

fn apply_remote_settings_to_struct(s: &mut SearchUserSettings, val: &Value) {
    if !val.is_object() {
        return;
    }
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
    if let Some(cat) = val.get("defaultCategory").and_then(Value::as_str) {
        if !cat.is_empty() {
            s.default_category = if cat == "content" {
                "all".into()
            } else {
                cat.to_string()
            };
        }
    }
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
    if let Some(arr) = val.get("customExcludedPaths").and_then(Value::as_array) {
        s.custom_excluded_paths = arr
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
        // 以顶层权威 maxResults 为单一事实源；仅当顶层缺席时兼容回退 uiPreferences.maxResultLimit，不再受旧枚举白名单覆写
        if !has_top_level_max_results {
            if let Some(lim) = prefs.get("maxResultLimit").and_then(Value::as_u64) {
                s.max_results = lim.min(DEFAULT_UNLIMITED_QUERY_LIMIT);
            }
        }
        if let Some(v) = prefs.get("excludeGitAndModules").and_then(Value::as_bool) {
            s.exclude_git_and_modules = v;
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
        if let Some(v) = prefs.get("emptyQueryShowAll").and_then(Value::as_bool) {
            s.empty_query_show_all = v;
        }
        if let Some(v) = prefs.get("showInlineSnippets").and_then(Value::as_bool) {
            s.show_inline_snippets = v;
        }
        if let Some(v) = prefs.get("showPinnedOnEmpty").and_then(Value::as_bool) {
            s.show_pinned_on_empty = v;
        }
        if let Some(v) = prefs.get("showHistoryOnEmpty").and_then(Value::as_bool) {
            s.show_history_on_empty = v;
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

    // 单一事实源向下兼容：若历史配置关闭了 enableAppsAndCommands / includeBookmarks / webSearch，
    // 自动同步映射到 disabled_result_types，确保 6 类排序开关与实际生效态 100% 一致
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

fn compose_viewport_open_payload(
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
    let effective_match_path = settings.match_path || query_requests_path_match(backend_query);

    let mut payload = json!({
        "query": backend_query,
        "queryId": query_seq,
        "pinyinEnabled": settings.pinyin_enabled,
        "matchPath": effective_match_path,
        "caseSensitive": settings.case_sensitive,
        "excludeHidden": settings.exclude_hidden,
        "excludeSystem": settings.exclude_system,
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
fn add_custom_content_formats(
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
fn remove_custom_content_format_entry(
    custom: &mut Vec<String>,
    disabled: &mut Vec<String>,
    ext: &str,
) {
    custom.retain(|e| !e.eq_ignore_ascii_case(ext));
    disabled.retain(|e| !e.eq_ignore_ascii_case(ext));
}

/// 纯函数：切换检索驱动器勾选状态，强制「至少保留 1 个驱动器」防误反选全盘护栏
fn toggle_drive_selection(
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
    pub placeholder_hint: &'static str,
}

pub(super) const SEARCH_CATEGORIES: &[CategorySpec] = &[
    CategorySpec {
        id: "all",
        label: "全部",
        icon: "sparkles",
        prefix: "",
        placeholder_hint: "输入文件名、拼音、路径或算式（如 项目\\设计稿 · 255 to hex · 回车执行）",
    },
    CategorySpec {
        id: "app",
        label: "应用",
        icon: "app-window",
        prefix: "app:",
        placeholder_hint: "离线秒搜已安装应用、便携软件与系统命令（退格键清除范围）",
    },
    CategorySpec {
        id: "bookmark",
        label: "书签",
        icon: "bookmark",
        prefix: "b:",
        placeholder_hint: "离线秒搜 Edge / Chrome / Brave 浏览器书签（退格键清除范围）",
    },
    CategorySpec {
        id: "system",
        label: "系统",
        icon: "settings",
        prefix: "cmd:",
        placeholder_hint: "离线秒搜 Windows 系统设置与管理工具（如 env 环境变量、服务、设备管理器、hosts…）",
    },
    CategorySpec {
        id: "content",
        label: "全文",
        icon: "file-text",
        prefix: "content:",
        placeholder_hint: "穿透文档、代码、PDF、Office 与配置文件搜索正文内容…",
    },
    CategorySpec {
        id: "folder",
        label: "文件夹",
        icon: "folder",
        prefix: "folder:",
        placeholder_hint: "仅匹配文件夹与目录（退格键清除范围）",
    },
    CategorySpec {
        id: "doc",
        label: "文档",
        icon: "file-text",
        prefix: "doc:",
        placeholder_hint: "在 50+ 文档格式中搜索（Office / WPS / PDF / OFD / Markdown / TXT）",
    },
    CategorySpec {
        id: "image",
        label: "图片",
        icon: "image",
        prefix: "pic:",
        placeholder_hint: "在 35+ 图片与设计格式中搜索（PNG / JPG / WebP / SVG / PSD）",
    },
    CategorySpec {
        id: "code",
        label: "代码",
        icon: "code",
        prefix: "code:",
        placeholder_hint: "在 85+ 代码与配置格式中搜索（C++/TS/Rust/Python/Vue/Lua/SQL）",
    },
    CategorySpec {
        id: "video",
        label: "视频",
        icon: "film",
        prefix: "video:",
        placeholder_hint: "在视频文件中搜索（MP4 / MKV / MOV / AVI / WebM）",
    },
    CategorySpec {
        id: "audio",
        label: "音频",
        icon: "music",
        prefix: "audio:",
        placeholder_hint: "在音频文件中搜索（MP3 / FLAC / WAV / AAC / OGG）",
    },
    CategorySpec {
        id: "archive",
        label: "压缩包",
        icon: "archive",
        prefix: "archive:",
        placeholder_hint: "在压缩包与镜像文件中搜索（ZIP / RAR / 7Z / TAR / ISO）",
    },
];

/// 首页空态 6 枚快捷示例芯片
const HOME_QUICK_EXAMPLES: &[(&str, &str)] = &[
    ("*.docx", "Word 文档"),
    ("ext:png", "PNG 图片"),
    ("size:>100mb", "超大文件"),
    ("content:meeting", "全文内容"),
    ("dm:today", "今日修改"),
    ("255 to hex", "进制换算"),
];

/// 5 个语法分类 Tab（全部 / 文件与路径 / 正文内容 / 逻辑与正则 / 大小时间与计算器；全部条目数由 SYNTAX_GUIDE_ITEMS.len() 动态计算）
const SYNTAX_TABS: &[(&str, &str)] = &[
    ("all", "全部"),
    ("path", "文件与路径"),
    ("content", "正文内容"),
    ("logic", "逻辑与正则"),
    ("meta_calc", "大小时间与计算器"),
];

#[derive(Debug, Clone, Copy)]
struct SyntaxGuideItem {
    tab: &'static str,
    group: &'static str,
    example: &'static str,
    desc: &'static str,
    highlight: bool,
}

/// 完整 30 条 5 分类检索语法目录（100% 覆盖全部算子与计算器）
const SYNTAX_GUIDE_ITEMS: &[SyntaxGuideItem] = &[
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
    SyntaxGuideItem { tab: "path", group: "完整文件名", example: "wfn:Cargo.toml", desc: "Everything 原生 wfn: 精确完整文件名匹配", highlight: false },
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
    // 大小时间、直达通道与计算器 (12)
    SyntaxGuideItem { tab: "meta_calc", group: "文件体积", example: "size:>10mb", desc: "按体积筛选（支持 kb/mb/gb、区间 1mb..50mb 与 > < >= <=）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "体积档位", example: "size:gigantic", desc: "Everything 档位词（empty/tiny/small/medium/large/huge/gigantic）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "修改时间", example: "dm:today", desc: "按修改日期筛选（today/yesterday/thisweek/2026-12）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "相对日期", example: "dm:lastweek", desc: "支持 lastweek/lastmonth/lastyear/past7days/past30days/上周", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "创建时间", example: "dc:thisweek", desc: "按文件创建日期筛选（支持 dc:/datecreated:/创建日期:）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "书签直搜", example: "b:github", desc: "离线秒搜 Edge/Chrome/Brave 书签（不唤醒索引）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "应用直搜", example: "app:code", desc: "离线秒搜开始菜单、App Paths 与便携应用", highlight: true },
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

fn format_size(bytes: u64, is_dir: bool, result_type: &str) -> String {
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

/// 仅用于视觉图标与类型徽章映射 —— 绝不用于对后端返回的搜索结果做二次过滤！
fn visual_category_for_ext(name: &str, is_dir: bool) -> &'static str {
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
        "exe" | "msi" | "lnk" | "bat" | "cmd" | "appref-ms" => "app",
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "ts" | "tsx" | "mts" | "cts"
        | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "java" | "kt" | "vue" | "svelte" | "lua"
        | "rb" | "php" | "swift" | "dart" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql"
        | "ps1" | "sh" | "html" | "css" | "scss" | "diff" | "patch" => "code",
        _ => "file",
    }
}

fn is_pinnable_image_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "svg" | "ico")
}

fn can_run_as_admin_hit(hit: &SearchHit) -> bool {
    if hit.result_type == "command" || hit.result_type == "app" {
        return true;
    }
    if hit.is_dir {
        return false;
    }
    let ext = hit.name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "exe" | "bat" | "cmd" | "ps1" | "msi" | "vbs" | "lnk")
}

fn visual_for_category(cat: &str, dark: bool) -> (&'static str, u32, SharedString) {
    match cat {
        "folder" => ("folder", if dark { 0x60A5FA } else { 0x2563EB }, i18n::t("search.catFolders")),
        "image" => ("image", if dark { 0xFB7185 } else { 0xE11D48 }, i18n::t("search.catImages")),
        "doc" => ("file-text", if dark { 0x34D399 } else { 0x059669 }, i18n::t("search.catDocs")),
        "code" => ("code", if dark { 0xA78BFA } else { 0x7C3AED }, i18n::t("search.catCode")),
        "app" => ("app-window", if dark { 0x22D3EE } else { 0x0891B2 }, i18n::t("search.catApps")),
        "command" => ("terminal", if dark { 0x38BDF8 } else { 0x0284C7 }, i18n::tr_zh("命令")),
        "bookmark" => ("bookmark", if dark { 0xFBBF24 } else { 0xD97706 }, i18n::t("search.catBookmarks")),
        "content" => ("file-text", if dark { 0x38BDF8 } else { 0x0284C7 }, i18n::t("search.catContent")),
        "archive" => ("archive", if dark { 0xFBBF24 } else { 0xD97706 }, i18n::t("search.catArchives")),
        "video" => ("film", if dark { 0xF472B6 } else { 0xDB2777 }, i18n::t("search.catVideos")),
        "audio" => ("music", if dark { 0x818CF8 } else { 0x4F46E5 }, i18n::t("search.catAudio")),
        _ => ("file", if dark { 0x94A3B8 } else { 0x64748B }, i18n::tr_zh("文件")),
    }
}

fn is_initializing_error_text(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("initializing") || lower.contains("starting")
}

/// 严格对齐 src/service/main.cpp 的 searchMode 协议值（绝不传非法 "filename"）
pub fn canonical_backend_search_mode(ui_mode: &str) -> &'static str {
    match ui_mode {
        "content" => "content",
        "both" => "both",
        _ => "name",
    }
}

/// 判断查询是否显式带有路径分隔符（例如 `项目\设计稿`），自动触发后端 matchPath
pub fn query_requests_path_match(query: &str) -> bool {
    query.contains('\\') || query.contains('/')
}

/// 判断按键是否为无修饰键的 Esc
pub fn should_dismiss_on_escape(key: &str, ctrl: bool, alt: bool, platform: bool) -> bool {
    key.eq_ignore_ascii_case("escape") && !ctrl && !alt && !platform
}

/// 判断触发新查询前是否应显式发送 `search.cancel`：
/// 后端 SearchPlugin::search.cancel 会派发独立 detached 线程调用服务端 cancelAll()，
/// 若与紧随其后的非空 search.query 并发竞争，后到达的 cancelAll() 会误杀最新查询导致 UI 永久转圈。
/// 因此仅在清空回首页（无新 search.query 接管代际）且此前有在途查询时发送显式 cancel；
/// 任何非空新查询均由服务端 issueServerEpoch 原子顶替旧查询，彻底杜绝跨线程竞态误杀。
pub fn should_dispatch_explicit_cancel_before_query(
    was_running: bool,
    next_backend_query_empty: bool,
) -> bool {
    was_running && next_backend_query_empty
}

/// 自适应键盘输入防抖（毫秒）：空串 0ms 瞬回首页，文件名/路径 65ms 合并连击，全文/混合 180ms 护航
pub fn resolve_search_debounce_ms(
    backend_query: &str,
    category: &str,
    search_mode: &str,
) -> u64 {
    if backend_query.trim().is_empty() {
        return 0;
    }
    if is_effective_content_search(backend_query, category, search_mode) {
        180
    } else {
        65
    }
}

/// 将多词 / 反斜杠路径拆分为标准化词元
pub fn tokenize_search_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '\\' || c == '/')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn tokenize_quote_aware(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = query.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        if chars[i] == '|' {
            tokens.push("|".into());
            i += 1;
            continue;
        }
        let start = i;
        let mut in_quotes = false;
        while i < n {
            let ch = chars[i];
            if ch == '"' {
                in_quotes = !in_quotes;
                i += 1;
                continue;
            }
            if !in_quotes && (ch.is_whitespace() || ch == '|') {
                break;
            }
            i += 1;
        }
        if i > start {
            tokens.push(chars[start..i].iter().collect());
        }
    }
    tokens
}

pub fn normalize_folder_scope_path(raw: &str) -> Option<String> {
    let mut clean = raw
        .trim()
        .trim_matches('"')
        .replace('/', "\\");
    if clean.is_empty() {
        return None;
    }
    if let Some(stripped) = clean.strip_prefix("\\\\?\\") {
        clean = stripped.to_string();
    }
    let bytes = clean.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let mut norm = format!("{}{}", (bytes[0] as char).to_ascii_uppercase(), &clean[1..]);
        while norm.len() > 3 && norm.ends_with('\\') {
            norm.pop();
        }
        if !norm.contains('"') {
            return Some(norm);
        }
    }
    if clean.starts_with("\\\\") && clean.len() >= 5 {
        while clean.len() > 2 && clean.ends_with('\\') {
            clean.pop();
        }
        if !clean.contains('"') {
            return Some(clean);
        }
    }
    None
}

fn folder_scope_display_label(scope: &str) -> String {
    if scope.len() == 3 && scope.ends_with(":\\") {
        return scope.to_string();
    }
    scope
        .rsplit('\\')
        .find(|s| !s.is_empty())
        .unwrap_or(scope)
        .to_string()
}

fn apply_folder_scope_to_query(base_query: &str, scope_path: &str) -> String {
    let scope_prefix = if scope_path.ends_with('\\') {
        scope_path.to_string()
    } else {
        format!("{scope_path}\\")
    };
    let scope_token = format!("\"{scope_prefix}\"");
    let trimmed = base_query.trim();
    if trimmed.is_empty() {
        return scope_token;
    }
    // 按引号外顶层 `|` 拆分支，防止 OR 右支逃逸目录作用域
    let mut branches = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '|' && !in_quotes {
            let part = trimmed[start..idx].trim();
            if !part.is_empty() {
                branches.push(part);
            }
            start = idx + 1;
        }
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        branches.push(tail);
    }
    if branches.len() <= 1 {
        format!("{scope_token} {trimmed}")
    } else {
        branches
            .into_iter()
            .map(|b| format!("{scope_token} {b}"))
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

fn query_has_content_syntax(query: &str) -> bool {
    for tok in tokenize_quote_aware(query) {
        let norm = normalize_fullwidth_colon(&tok);
        let body = norm.strip_prefix('!').unwrap_or(&norm);
        let lower = body.to_ascii_lowercase();
        if lower.starts_with("content:")
            || body.starts_with("内容:")
            || body.starts_with("文档内容:")
            || (lower.starts_with("c:")
                && body.len() > 2
                && !body[2..].starts_with('\\')
                && !body[2..].starts_with('/'))
        {
            return true;
        }
    }
    false
}

fn is_text_content_compatible_category(category: &str) -> bool {
    matches!(category, "all" | "doc" | "code" | "content")
}

/// 判断一次查询是否应触发磁盘全文正文穿透扫描：
/// - 仅在用户显式指定（点击「全文」分类 / 输入 `content:`/`c:`/`内容:` 语法），
///   或用户主动开启全文/混合模式且存在非空关键词且分类属于文档/代码/全部时触发；
/// - 空输入及视频/图片/音频/压缩包/文件夹/应用/书签/系统分类 100% 走全量毫秒级 MFT 虚拟视口，绝不被 500 条截断！
pub(super) fn is_effective_content_search(
    query: &str,
    category: &str,
    search_mode: &str,
) -> bool {
    if category == "content" || query_has_content_syntax(query) {
        return true;
    }
    let trimmed = query.trim();
    if trimmed.is_empty() || !is_text_content_compatible_category(category) {
        return false;
    }
    if strip_leading_category_prefix(trimmed).trim().is_empty() {
        return false;
    }
    search_mode == "content" || search_mode == "both"
}

fn is_local_only_prefix_query(query: &str, category: &str) -> bool {
    if category == "app" || category == "bookmark" || category == "system" {
        return true;
    }
    let norm = normalize_fullwidth_colon(query.trim()).to_ascii_lowercase();
    norm.starts_with("app:")
        || norm.starts_with("bm:")
        || (norm.starts_with("b:")
            && !norm[2..].starts_with('\\')
            && !norm[2..].starts_with('/'))
        || norm.starts_with("cmd:")
        || norm.starts_with("set:")
        || norm.starts_with("setting:")
        || norm.starts_with("settings:")
}

/// 双向同步辅助：检测用户输入开头显式敲出的分类前缀（如 `pic:`、`cmd:`、`doc:`），自动联动激活对应分类标签
fn detect_explicit_category_from_query(raw: &str) -> Option<&'static str> {
    let norm = normalize_fullwidth_colon(raw.trim()).to_ascii_lowercase();
    if norm.starts_with("app:") {
        return Some("app");
    }
    if norm.starts_with("bm:")
        || (norm.starts_with("b:")
            && !norm[2..].starts_with('\\')
            && !norm[2..].starts_with('/'))
    {
        return Some("bookmark");
    }
    if norm.starts_with("cmd:")
        || norm.starts_with("set:")
        || norm.starts_with("setting:")
        || norm.starts_with("settings:")
    {
        return Some("system");
    }
    if norm.starts_with("content:") {
        return Some("content");
    }
    if norm.starts_with("folder:") || norm.starts_with("dir:") {
        return Some("folder");
    }
    if norm.starts_with("doc:") {
        return Some("doc");
    }
    if norm.starts_with("pic:") || norm.starts_with("img:") || norm.starts_with("image:") {
        return Some("image");
    }
    if norm.starts_with("code:") {
        return Some("code");
    }
    if norm.starts_with("video:") {
        return Some("video");
    }
    if norm.starts_with("audio:") {
        return Some("audio");
    }
    if norm.starts_with("archive:") || norm.starts_with("zip:") {
        return Some("archive");
    }
    None
}

/// 切换分类时安全剥离输入开头的旧分类前缀，避免出现 `doc: pic: foo` 冲突叠加
fn strip_leading_category_prefix(raw: &str) -> String {
    let trimmed = raw.trim_start();
    let norm = normalize_fullwidth_colon(trimmed);
    let lower = norm.to_ascii_lowercase();
    for pfx in [
        "settings:", "setting:", "content:", "archive:", "folder:", "video:", "audio:",
        "image:", "code:", "app:", "cmd:", "set:", "doc:", "pic:", "img:", "dir:", "zip:", "bm:",
    ] {
        if lower.starts_with(pfx) {
            return norm[pfx.len()..].trim_start().to_string();
        }
    }
    if lower.starts_with("b:")
        && !lower[2..].starts_with('\\')
        && !lower[2..].starts_with('/')
    {
        return norm[2..].trim_start().to_string();
    }
    raw.to_string()
}

/// 解析查询中的 `sort:<col>` / `sort:<col>-asc` / `sort:<col>-desc` 快捷排序令牌
fn extract_sort_directive_from_query(raw: &str) -> Option<(String, &'static str)> {
    for tok in tokenize_quote_aware(raw) {
        let norm = normalize_fullwidth_colon(&tok).to_ascii_lowercase();
        let Some(rest) = norm.strip_prefix("sort:") else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let (field_raw, dir_override) = if let Some(f) = rest.strip_suffix("-asc") {
            (f, Some("asc"))
        } else if let Some(f) = rest.strip_suffix("-desc") {
            (f, Some("desc"))
        } else if let Some(f) = rest.strip_suffix(":asc") {
            (f, Some("asc"))
        } else if let Some(f) = rest.strip_suffix(":desc") {
            (f, Some("desc"))
        } else {
            (rest, None)
        };
        let canonical = canonical_sort_field(field_raw);
        let dir = dir_override.unwrap_or_else(|| default_sort_direction_for_field(&canonical));
        return Some((canonical, dir));
    }
    None
}

fn compose_backend_query(
    raw_trimmed: &str,
    category: &str,
    folder_scope: Option<&str>,
    content_sub_scope: Option<&str>,
) -> String {
    if category == "app" || category == "bookmark" || category == "system" {
        let norm = normalize_fullwidth_colon(raw_trimmed).to_ascii_lowercase();
        let already = (category == "app"
            && (norm.starts_with("app:")
                || norm.starts_with("cmd:")
                || norm.starts_with("set:")
                || norm.starts_with("settings:")))
            || (category == "bookmark"
                && (norm.starts_with("bm:")
                    || (norm.starts_with("b:")
                        && !norm[2..].starts_with('\\')
                        && !norm[2..].starts_with('/'))))
            || (category == "system"
                && (norm.starts_with("cmd:")
                    || norm.starts_with("set:")
                    || norm.starts_with("setting:")
                    || norm.starts_with("settings:")));
        if already {
            return raw_trimmed.to_string();
        }
        let prefix = match category {
            "app" => "app:",
            "bookmark" => "b:",
            _ => "cmd:",
        };
        return if raw_trimmed.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}{raw_trimmed}")
        };
    }

    if raw_trimmed.is_empty() {
        if let Some(scope) = folder_scope {
            let prefix = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == category)
                .map(|c| c.prefix)
                .unwrap_or("");
            let base = if category == "content" { "" } else { prefix };
            return apply_folder_scope_to_query(base, scope);
        }
        return String::new();
    }

    if is_local_only_prefix_query(raw_trimmed, "all") {
        return raw_trimmed.to_string();
    }

    let has_cat_prefix = has_category_or_type_prefix(raw_trimmed);
    let base = if category == "content" {
        if let Some(sub) = content_sub_scope {
            let sub_pfx = match sub {
                "doc" => "doc:",
                "code" => "code:",
                _ => "",
            };
            if !sub_pfx.is_empty() && !has_cat_prefix {
                format!("{sub_pfx} {raw_trimmed}")
            } else {
                raw_trimmed.to_string()
            }
        } else {
            raw_trimmed.to_string()
        }
    } else if has_cat_prefix || category == "all" {
        raw_trimmed.to_string()
    } else if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == category) {
        if spec.prefix.is_empty() {
            raw_trimmed.to_string()
        } else {
            format!("{} {}", spec.prefix, raw_trimmed)
        }
    } else {
        raw_trimmed.to_string()
    };

    if let Some(scope) = folder_scope {
        apply_folder_scope_to_query(&base, scope)
    } else {
        base
    }
}

fn is_recordable_search_query(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with(':') && has_search_scope_prefix(trimmed) {
        return false;
    }
    trimmed.chars().count() >= 2 || trimmed.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn extract_dot_extension_lower(value: &str) -> String {
    let clean = value.replace('/', "\\");
    let base = clean.rsplit('\\').next().unwrap_or(&clean);
    if let Some(pos) = base.rfind('.') {
        if pos > 0 {
            return base[pos..].to_ascii_lowercase();
        }
    }
    String::new()
}

fn is_per_instance_icon_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".exe"
            | ".lnk"
            | ".ico"
            | ".cur"
            | ".ani"
            | ".scr"
            | ".cpl"
            | ".msc"
            | ".appref-ms"
            | ".url"
    )
}

fn resolve_icon_request_fields(
    name: &str,
    path: &str,
    is_dir: bool,
    result_type: &str,
    browser_source: Option<&str>,
) -> (String, String, Option<String>) {
    if is_dir {
        return ("::dir::".into(), String::new(), None);
    }
    if result_type == "bookmark" && !path.is_empty() {
        let host_key = if let Some(scheme_pos) = path.find("://") {
            let rest = &path[scheme_pos + 3..];
            let host = rest.split('/').next().unwrap_or(rest);
            format!("{}://{}/", &path[..scheme_pos], host).to_ascii_lowercase()
        } else {
            path.to_ascii_lowercase()
        };
        let btag = browser_source.unwrap_or("").to_ascii_lowercase();
        return (
            format!("bm:{btag}:{host_key}"),
            String::new(),
            Some(path.to_string()),
        );
    }
    if result_type == "command" && !path.is_empty() {
        return (
            format!("cmd:{}", path.to_ascii_lowercase()),
            String::new(),
            Some(path.to_string()),
        );
    }
    let name_ext = extract_dot_extension_lower(name);
    let path_ext = extract_dot_extension_lower(path);
    let ext = if !name_ext.is_empty() { name_ext } else { path_ext };

    if result_type == "app" && !path.is_empty() {
        let norm_path = path.replace('/', "\\").to_ascii_lowercase();
        let is_shell = norm_path.starts_with("shell:appsfolder\\");
        let resolved_ext = if !is_shell && !ext.is_empty() && !ext.contains('!') && ext.len() <= 12
        {
            ext
        } else {
            ".exe".into()
        };
        return (
            format!("path:{norm_path}"),
            resolved_ext,
            Some(path.to_string()),
        );
    }
    if !path.is_empty() && is_per_instance_icon_ext(&ext) {
        let norm_path = path.replace('/', "\\").to_ascii_lowercase();
        return (format!("path:{norm_path}"), ext, Some(path.to_string()));
    }
    let cache_key = if ext.is_empty() {
        "ext:__none__".into()
    } else {
        ext.clone()
    };
    (cache_key, ext, None)
}

fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
    let path = v
        .get("path")
        .or_else(|| v.get("fullPath"))
        .and_then(Value::as_str)?
        .to_string();
    let pb = PathBuf::from(&path);
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            pb.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
    let result_type = v
        .get("resultType")
        .and_then(Value::as_str)
        .unwrap_or("file")
        .to_string();
    let is_dir = v
        .get("isDir")
        .or_else(|| v.get("isDirectory"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let browser_source = v
        .get("browserSource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let bookmark_folder = v
        .get("bookmarkFolder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let command_hint = v
        .get("commandHint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let icon_hint = v
        .get("iconHint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let is_system_setting = v
        .get("isSystemSetting")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || path.to_ascii_lowercase().starts_with("ms-settings:");

    let parent_dir = if result_type == "bookmark" {
        v.get("bookmarkFolder")
            .or_else(|| v.get("browserSource"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| path.clone())
    } else if result_type == "command" {
        command_hint
            .clone()
            .unwrap_or_else(|| {
                if is_system_setting {
                    i18n::tr_zh_str("Windows 系统设置")
                } else {
                    i18n::tr_zh_str("Windows 系统命令")
                }
            })
    } else {
        pb.parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    };

    let size_bytes = parse_u64_field(v, "size");
    let last_write_time = parse_u64_field(v, "lastWriteTime");
    let creation_time = parse_u64_field(v, "creationTime");
    let last_access_time = parse_u64_field(v, "lastAccessTime");
    let attributes = parse_u64_field(v, "attributes") as u32;

    let modified_label = format_windows_filetime_local(last_write_time)
        .or_else(|| {
            v.get("modifiedTime")
                .or_else(|| v.get("mtime"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
        .unwrap_or_else(|| match result_type.as_str() {
            "app" => i18n::tr_zh_str("本地应用"),
            "bookmark" => browser_source
                .as_deref()
                .map(|b| i18n::tr_zh_fmt_str("{{browser}} 书签", &[("browser", b)]))
                .unwrap_or_else(|| i18n::tr_zh_str("浏览器书签")),
            "command" if is_system_setting => i18n::tr_zh_str("系统设置"),
            "command" => i18n::tr_zh_str("系统命令"),
            _ => "—".into(),
        });

    let created_label = format_windows_filetime_local(creation_time).unwrap_or_else(|| "—".into());
    let accessed_label =
        format_windows_filetime_local(last_access_time).unwrap_or_else(|| "—".into());

    let snippets: Vec<ContentSnippet> = v
        .get("snippets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let content = s
                        .get("lineContent")
                        .and_then(Value::as_str)
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())?;
                    let line_number = parse_u64_field(s, "lineNumber").max(1);
                    Some(ContentSnippet {
                        line_number,
                        line_content: content,
                    })
                })
                .take(MAX_SNIPPETS_PER_HIT)
                .collect()
        })
        .unwrap_or_default();

    let category = match result_type.as_str() {
        "app" => "app",
        "command" => "command",
        "bookmark" => "bookmark",
        _ => visual_category_for_ext(&name, is_dir),
    };
    let ext_label = match result_type.as_str() {
        "app" => "APP".into(),
        "bookmark" => browser_source
            .as_deref()
            .map(|b| b.to_ascii_uppercase())
            .unwrap_or_else(|| "URL".into()),
        "command" if is_system_setting => i18n::tr_zh_str("设置"),
        "command" => i18n::tr_zh_str("命令"),
        _ if is_dir => "DIR".into(),
        _ => pb
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .unwrap_or_else(|| "FILE".into()),
    };

    let run_count = parse_u64_field(v, "runCount");
    let top_hit_pinned = v
        .get("topHitPinned")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let match_rank = v
        .get("matchRank")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX);
    let content_relevance_tier = v.get("contentRelevanceTier").and_then(Value::as_i64);
    let content_relevance_score = v
        .get("contentRelevanceScore")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);

    let (icon_cache_key, icon_ext, icon_request_path) = resolve_icon_request_fields(
        &name,
        &path,
        is_dir,
        &result_type,
        browser_source.as_deref(),
    );

    Some(SearchHit {
        name,
        path,
        parent_dir,
        is_dir,
        size_bytes,
        last_write_time,
        creation_time,
        last_access_time,
        modified_label,
        created_label,
        accessed_label,
        attributes,
        category,
        result_type,
        ext_label,
        browser_source,
        bookmark_folder,
        command_hint,
        icon_hint,
        is_system_setting,
        run_count,
        top_hit_pinned,
        match_rank,
        content_relevance_tier,
        content_relevance_score,
        snippets,
        icon_cache_key,
        icon_ext,
        icon_request_path,
    })
}

fn sort_hits(
    hits: &mut [SearchHit],
    sort_field: &str,
    sort_direction: &str,
    prop_cache: &ViewportPropertyCache,
) {
    sort_hits_by_field(hits, sort_field, sort_direction, prop_cache);
}

fn sort_progressive_content_hits(hits: &mut [SearchHit]) {
    if hits.len() <= 1 {
        return;
    }
    hits.sort_by(|a, b| {
        b.top_hit_pinned
            .cmp(&a.top_hit_pinned)
            .then_with(|| match (a.content_relevance_tier, b.content_relevance_tier) {
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(ta), Some(tb)) => ta.cmp(&tb).then_with(|| {
                    b.content_relevance_score
                        .partial_cmp(&a.content_relevance_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                }),
                (None, None) => std::cmp::Ordering::Equal,
            })
    });
}

fn escape_csv_cell(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn build_results_csv_utf8_bom(
    hits: &[SearchHit],
    visible_cols: &[TableColId],
    prop_cache: &ViewportPropertyCache,
) -> String {
    let cols: Vec<TableColId> = if visible_cols.is_empty() {
        search_table::default_visible_col_ids()
    } else {
        visible_cols.to_vec()
    };
    let mut out = String::from("\u{FEFF}");
    let header_row = cols
        .iter()
        .map(|c| escape_csv_cell(&c.label_zh()))
        .collect::<Vec<_>>()
        .join(",");
    out.push_str(&header_row);
    out.push_str("\r\n");
    for h in hits {
        let row = cols
            .iter()
            .map(|c| {
                let txt = resolve_any_column_text(c, h, prop_cache);
                escape_csv_cell(if txt == "—" { "" } else { &txt })
            })
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&row);
        out.push_str("\r\n");
    }
    out
}

fn standalone_local_scan(
    query: &str,
    folder_scope: Option<&str>,
    category: &str,
    limit: usize,
) -> Vec<SearchHit> {
    let stripped = query
        .trim()
        .strip_prefix("app:")
        .or_else(|| query.trim().strip_prefix("b:"))
        .or_else(|| query.trim().strip_prefix("content:"))
        .or_else(|| query.trim().strip_prefix("folder:"))
        .or_else(|| query.trim().strip_prefix("doc:"))
        .or_else(|| query.trim().strip_prefix("pic:"))
        .or_else(|| query.trim().strip_prefix("code:"))
        .or_else(|| query.trim().strip_prefix("video:"))
        .or_else(|| query.trim().strip_prefix("audio:"))
        .or_else(|| query.trim().strip_prefix("archive:"))
        .unwrap_or(query);
    let tokens = tokenize_search_query(stripped);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(scope) = folder_scope {
        roots.push(PathBuf::from(scope));
    } else {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let base = PathBuf::from(profile);
            roots.push(base.join("Desktop"));
            roots.push(base.join("Downloads"));
            roots.push(base.join("Documents"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
    }

    let mut hits = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if hits.len() >= limit || visited > 6000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if hits.len() >= limit || visited > 6000 {
                break;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build"
            {
                continue;
            }
            let path = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            if is_dir && depth < 3 {
                stack.push((path.clone(), depth + 1));
            }
            let cat = visual_category_for_ext(&name, is_dir);
            if category != "all" && category != "content" && cat != category {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let path_lower = path_str.to_lowercase();
            let matched = tokens.is_empty() || tokens.iter().all(|tok| path_lower.contains(tok));
            if matched {
                let parent_dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let ext_label = if is_dir {
                    "DIR".into()
                } else {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| "FILE".into())
                };
                let (last_write_time, modified_label) = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|st| st.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| {
                        let ft = FILETIME_UNIX_EPOCH_TICKS
                            + d.as_secs().saturating_mul(FILETIME_TICKS_PER_SEC);
                        (
                            ft,
                            format_windows_filetime_local(ft)
                                .unwrap_or_else(|| i18n::tr_zh_str("本地目录")),
                        )
                    })
                    .unwrap_or_else(|| (0, i18n::tr_zh_str("本地目录")));
                let (icon_cache_key, icon_ext, icon_request_path) =
                    resolve_icon_request_fields(&name, &path_str, is_dir, "file", None);
                hits.push(SearchHit {
                    name,
                    path: path_str,
                    parent_dir,
                    is_dir,
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    last_write_time,
                    creation_time: 0,
                    last_access_time: 0,
                    modified_label,
                    created_label: "—".into(),
                    accessed_label: "—".into(),
                    attributes: if is_dir { 0x10 } else { 0x20 },
                    category: cat,
                    result_type: "file".into(),
                    ext_label,
                    browser_source: None,
                    bookmark_folder: None,
                    command_hint: None,
                    icon_hint: None,
                    is_system_setting: false,
                    run_count: 0,
                    top_hit_pinned: false,
                    match_rank: 0,
                    content_relevance_tier: None,
                    content_relevance_score: 0.0,
                    snippets: Vec::new(),
                    icon_cache_key,
                    icon_ext,
                    icon_request_path,
                });
            }
        }
    }
    hits
}

fn apply_local_window_topmost(pinned: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    if let Some(hwnd) = find_own_window_by_title(SEARCH_WINDOW_TITLE) {
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

fn notify_search_shown_and_warmup() {
    if !is_ipc_connected() {
        return;
    }
    // 严格遵守 DEMAND_START：先置显式展示标记再按需预热索引服务
    call_rpc("search", "search.windowShown", json!({}), |_| {
        call_rpc("search", "search.warmup", json!({}), |_| {});
    });
}

fn matches_preview_shortcut(shortcut: &str, key: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut need_ctrl = false;
    let mut need_alt = false;
    let mut need_shift = false;
    let mut target_key = "";
    for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        if part.eq_ignore_ascii_case("ctrl") || part.eq_ignore_ascii_case("control") {
            need_ctrl = true;
        } else if part.eq_ignore_ascii_case("alt") {
            need_alt = true;
        } else if part.eq_ignore_ascii_case("shift") {
            need_shift = true;
        } else {
            target_key = part;
        }
    }
    if target_key.is_empty() {
        return false;
    }
    let norm_key = if target_key.eq_ignore_ascii_case("space") {
        "space"
    } else {
        target_key
    };
    let key_match = key.eq_ignore_ascii_case(norm_key) || (norm_key == "space" && key == " ");
    key_match && ctrl == need_ctrl && alt == need_alt && shift == need_shift
}

fn parse_pinned_searches_from_value(val: &Value) -> Vec<PinnedSearchItem> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let query = obj
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let folder_scope = obj
            .get("folderScope")
            .and_then(Value::as_str)
            .and_then(normalize_folder_scope_path);
        if query.is_empty() && folder_scope.is_none() {
            continue;
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("pin-{idx}"));
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| {
                if !query.is_empty() {
                    query.clone()
                } else {
                    folder_scope
                        .as_deref()
                        .map(folder_scope_display_label)
                        .unwrap_or_else(|| i18n::tr_zh_str("常用搜索"))
                }
            });
        let category = obj
            .get("category")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let search_mode = obj
            .get("searchMode")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "name" | "both" | "content"))
            .map(String::from);
        out.push(PinnedSearchItem {
            id,
            name,
            query,
            folder_scope,
            category,
            search_mode,
        });
        if out.len() >= 24 {
            break;
        }
    }
    out
}

fn normalize_category_order(raw: &[String]) -> Vec<String> {
    let valid: HashSet<&'static str> = SEARCH_CATEGORIES.iter().map(|c| c.id).collect();
    let mut out = vec!["all".to_string()];
    for item in raw {
        if item != "all" && valid.contains(item.as_str()) && !out.contains(item) {
            out.push(item.clone());
        }
    }
    for spec in SEARCH_CATEGORIES {
        if !out.iter().any(|s| s == spec.id) {
            out.push(spec.id.to_string());
        }
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// 异步回包通道、上下文菜单与重命名弹窗状态模型
// ─────────────────────────────────────────────────────────────────────────────

enum AsyncUiUpdate {
    SettingsLoaded {
        payload: Value,
        is_initial: bool,
    },
    PinnedLoaded(bool),
    DbStatsLoaded(Value),
    HistoryLoaded(Vec<SearchHistoryItem>),
    DrivesLoaded(Vec<DriveInfo>),
    LocalInstantResults {
        seq: u64,
        hits: Vec<SearchHit>,
        elapsed_ms: u64,
    },
    QueryResults {
        seq: u64,
        hits: Vec<SearchHit>,
        elapsed_ms: u64,
        total_indexed: u64,
        initializing: bool,
        busy: bool,
        error: Option<String>,
        has_more: bool,
        next_cursor: u64,
        plan_id: u64,
        total_candidates: u64,
        progressive_slice: bool,
        silent: bool,
    },
    ViewportOpened {
        seq: u64,
        session_id: u64,
        session_mode: String,
        total_matched: usize,
        total_indexed: u64,
        pinned_hits: Vec<SearchHit>,
        first_page: Vec<SearchHit>,
        elapsed_ms: u64,
        initializing: bool,
        busy: bool,
        error: Option<String>,
        silent: bool,
    },
    ViewportPageLoaded {
        seq: u64,
        session_id: u64,
        page_idx: usize,
        total_matched: usize,
        items: Vec<SearchHit>,
        stale: bool,
    },
    QueryCancelled {
        seq: u64,
    },
    IconsLoaded(Vec<(String, Option<Arc<Image>>)>),
    IndexGeneration {
        running: bool,
        ready: bool,
        generation: u64,
        total_indexed: u64,
    },
    RenameFinished {
        old_path: String,
        ok: bool,
        new_path: Option<String>,
        new_name: String,
        error: Option<String>,
    },
    PropertiesBatchLoaded {
        gen: u64,
        paths: Vec<String>,
        props: Vec<String>,
        values: HashMap<String, HashMap<String, PropertyCellValue>>,
    },
    PinnedBrowseFolderPicked(String),
    ExcludeBrowseFolderPicked(String),
    ActionNotice(String),
}

#[derive(Debug, Clone)]
struct ContextMenuState {
    x: f32,
    y: f32,
    hit: SearchHit,
}

#[derive(Debug, Clone)]
struct RenameModalState {
    hit: SearchHit,
}

#[derive(Debug, Clone)]
struct ProgressiveScanState {
    seq: u64,
    backend_query: String,
    mode: &'static str,
    cursor: u64,
    plan_id: u64,
    total_candidates: u64,
    accumulated_ms: u64,
    target_limit: usize,
    seen_paths: HashSet<String>,
}

pub struct SearchAppView {
    dark: bool,
    accent: String,
    surface_material: crate::theme_bridge::SurfaceMaterial,
    query: String,
    folder_scope: Option<String>,
    search_mode: &'static str, // "name" | "content" | "both"
    category: &'static str,
    content_sub_scope: Option<&'static str>, // Some("doc") | Some("code")
    pinned: bool,
    window_visible: bool,
    shown_at: Instant,
    hidden_at: Option<Instant>,
    warm_trimmed_after_hide: bool,
    placement_ready: bool,
    placement_save_epoch: u64,
    inspector_open: bool,

    // 浮层与抽屉状态（Esc 按栈逐层关闭）
    active_web_engine_id: Option<String>,
    web_quick_picker_open: bool,
    web_engine_editor: Option<WebEngineEditorState>,
    syntax_help_open: bool,
    syntax_tab: &'static str,
    prefs_drawer_open: bool,
    prefs_active_tab: &'static str,
    prefs_expanded_format_cats: HashSet<&'static str>,
    syntax_completion_idx: usize,
    syntax_completion_dismissed_query: String,
    history_dropdown_open: bool,
    history_active_idx: usize,
    pinned_popover_open: bool,
    pinned_editor_modal: Option<PinnedEditorModalState>,
    context_menu: Option<ContextMenuState>,
    context_menu_active_idx: usize,
    rename_modal: Option<RenameModalState>,
    column_manager_modal: Option<ColumnManagerModalState>,
    property_picker_modal: Option<PropertyPickerModalState>,

    // Everything + Spotlight 旗舰级多列表格与物理双轴独立滚动引擎状态
    columns_config: SearchColumnsConfig,
    column_menu: Option<ColumnMenuState>,
    column_resize_drag: Option<ColumnResizeDrag>,
    column_reorder_drag: Option<ColumnReorderDrag>,
    last_resolved_widths: HashMap<TableColId, f32>,
    viewport: VirtualViewportStore,
    vscroll_row_pos: f64,
    var_vscroll_px: f64,
    last_var_prefix_tops: Vec<f64>,
    vscroll_drag: Option<VScrollDrag>,
    hscroll_px: f32,
    hscroll_drag: Option<HScrollDrag>,
    table_body_hovered: bool,
    vscroll_gutter_hovered: bool,
    hscroll_gutter_hovered: bool,
    measured_table_h: Arc<AtomicU32>,
    measured_table_x: Arc<AtomicU32>,
    measured_table_y: Arc<AtomicU32>,
    measured_vtrack_y: Arc<AtomicU32>,
    measured_vtrack_h: Arc<AtomicU32>,
    measured_htrack_x: Arc<AtomicU32>,
    measured_htrack_w: Arc<AtomicU32>,
    last_available_table_w: f32,
    last_max_hscroll_px: f32,
    estimated_table_h: f32,
    viewport_page_throttle_pending: bool,
    last_drag_page_fetch: Option<Instant>,

    // 分类栏单行受控横滚与拖拽重排状态
    cat_scroll_x: f32,
    cat_reorder_drag: Option<CategoryReorderDrag>,
    result_order_drag: Option<search_web_rank::ResultOrderDrag>,
    cat_context_menu: Option<CategoryContextMenu>,
    measured_cat_x: Arc<AtomicU32>,
    measured_cat_y: Arc<AtomicU32>,

    // 48+ Windows Shell 扩展属性缓存
    prop_cache: ViewportPropertyCache,

    // 结果与运行状态（默认无选中行 None，符合搜索热键二段切换/预览规范）
    selected_idx: Option<usize>,
    elapsed_ms: u64,
    total_indexed: u64,
    searching: bool,
    service_initializing: bool,
    rebuilding_index: bool,
    query_seq: u64,
    debounce_seq: u64,
    cancel_heal_budget_seq: u64,
    history_record_seq: u64,
    main_query_arrived_for_seq: u64,
    progressive_scan: Option<ProgressiveScanState>,
    content_scan_paused: Option<ContentScanPausedState>,
    scan_progress: Option<(u64, u64)>, // (scanned, total)
    last_excluded_undo_path: Option<String>,

    // 提示与计算器反馈
    error_banner: Option<String>,
    action_notice: Option<String>,
    calc_result: Option<CalcResult>,
    calc_copied_until: Option<Instant>,
    calc_copied_label: Option<String>,

    // 数据集合
    results: Vec<SearchHit>,
    highlight_keywords: Vec<String>,
    settings: SearchUserSettings,
    db_stats: DbStatsInfo,
    search_history: Vec<SearchHistoryItem>,
    drives: Vec<DriveInfo>,
    last_recorded_query: String,
    last_index_generation: Option<u64>,
    last_live_refresh_at: Instant,

    // 原生 Shell 图标缓存（按 LRU 顺序淘汰，避免 0ms 暴清或随机驱逐）
    icon_cache: HashMap<String, Option<Arc<Image>>>,
    icon_cache_lru: VecDeque<String>,
    icon_in_flight: HashSet<String>,

    // 异步回包队列
    async_queue: Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    pump_active: bool,

    // UI 控件实体与句柄
    query_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    prop_search_input: Entity<InputState>,
    pin_name_input: Entity<InputState>,
    pin_query_input: Entity<InputState>,
    pin_folder_input: Entity<InputState>,
    custom_fmt_input: Entity<InputState>,
    bm_folder_exclude_input: Entity<InputState>,
    excl_folder_input: Entity<InputState>,
    web_eng_name_input: Entity<InputState>,
    web_eng_kw_input: Entity<InputState>,
    web_eng_url_input: Entity<InputState>,
    list_scroll_handle: ScrollHandle,
    prefs_scroll_handle: ScrollHandle,
    last_locale_code: String,
    on_hidden_callback: Option<Arc<dyn Fn() + Send + Sync>>,
    _subscriptions: Vec<Subscription>,
}

impl SearchAppView {
    pub fn new(
        initial_query: Option<String>,
        folder_scope: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_q = initial_query.unwrap_or_default();
        let init_scope = folder_scope
            .as_deref()
            .and_then(normalize_folder_scope_path);

        let query_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(
                i18n::tr_zh_str(SEARCH_CATEGORIES[0].placeholder_hint),
            );
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh_str("输入新名称…")));
        let prop_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "过滤 48+ 扩展属性或输入任意 System.* 规范名（如 System.Author）…",
            ))
        });
        let pin_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedNamePlaceholder",
                "例如：项目设计稿 / 最近日志…",
                "e.g. Monthly reports, Project docs...",
            ))
        });
        let pin_query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedQueryPlaceholder",
                "例如：*.psd 或 content:合同（可留空）",
                "e.g. *.psd or content:contract (optional)",
            ))
        });
        let pin_folder_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.pinnedFolderPlaceholder",
                "例如：D:\\Work（可留空全盘）",
                "e.g. D:\\Work (leave blank for all drives)",
            ))
        });
        let custom_fmt_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or_str(
                "search.formatInputPlaceholder",
                "逗号或空格批量添加后缀，如 ps1, ch, log2…",
                "Comma or space separated extensions, e.g. ps1, ch, log2...",
            ))
        });
        let bm_folder_exclude_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "输入书签文件夹名，如 书签栏/工作 或 Edge:临时",
            ))
        });
        let excl_folder_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh_str(
                "输入或粘贴目录路径后按回车添加排除，如 D:\\Temp",
            ))
        });
        let web_eng_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh_str("例如：NPM / DeepSeek / 内网 Wiki"))
        });
        let web_eng_kw_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh_str("如 npm / ds")));
        let web_eng_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://example.com/search?q={query}")
        });

        let async_queue = Arc::new(Mutex::new(VecDeque::new()));
        let mut subs = Vec::new();
        let search_win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();

        // 1. 全量键盘快捷键拦截管线（精确优先级，绝不干扰输入法或选区复制）
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != search_win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            let Some(ent) = weak_self.upgrade() else {
                return;
            };
            let mut handled = false;
            ent.update(cx, |view, cx| {
                handled = view.handle_intercepted_keystroke(
                    key,
                    mods.control,
                    mods.alt,
                    mods.shift,
                    mods.platform,
                    window,
                    cx,
                );
            });
            if handled {
                cx.stop_propagation();
            }
        }));

        // 2. 窗口拖拽/缩放实时记忆（220ms 防抖异步落盘，0 掉帧且绝不漏记任何拖拽与尺寸修改）
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            if crate::window_shell::sync_color_profile_for_window_title(SEARCH_WINDOW_TITLE) {
                crate::theme_bridge::apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                cx.notify();
            }
            if !this.window_visible || !this.placement_ready {
                return;
            }
            this.placement_save_epoch = this.placement_save_epoch.wrapping_add(1);
            let epoch = this.placement_save_epoch;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let should_save = weak
                    .read_with(cx, |this, _| {
                        this.window_visible
                            && this.placement_ready
                            && this.placement_save_epoch == epoch
                    })
                    .unwrap_or(false);
                if should_save {
                    save_search_window_placement(SEARCH_WINDOW_TITLE);
                }
            })
            .detach();
        }));

        // 2b. 拦截标题栏 × / Alt+F4 关闭：先持久化最新位置尺寸再温和隐藏（热复用 0ms 秒开 + 100% 保留坐标）
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(ent) = weak_close.upgrade() {
                ent.update(cx, |this, cx| {
                    this.dismiss_search_window(window, cx);
                });
                return false;
            }
            true
        });

        // 2c. 失焦自动隐藏（遵守 hideOnBlur && !pinned，且放行 450ms 冷启/热呼聚焦过渡期防止误杀刚呼出的窗口）
        let weak_blur = cx.entity().downgrade();
        subs.push(cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                this.window_visible = true;
                return;
            }
            // 仅在位置已恢复落定且窗口仍可见时保存，严防冷启/隐藏过渡期覆写用户记忆坐标
            if this.window_visible && this.placement_ready {
                save_search_window_placement(SEARCH_WINDOW_TITLE);
            }
            // 防卡死安全闸：窗口失焦（Alt+Tab / UAC / 系统弹窗打断 WM_CAPTURECHANGED）时
            // 必须无条件释放一切进行中的鼠标拖拽遮罩，防止切回搜索窗后界面被透明 scrim 永久锁死！
            let had_active_drag = this.vscroll_drag.is_some()
                || this.hscroll_drag.is_some()
                || this.column_resize_drag.is_some()
                || this.column_reorder_drag.is_some()
                || this.cat_reorder_drag.is_some()
                || this.result_order_drag.is_some();
            if had_active_drag {
                this.vscroll_drag = None;
                this.hscroll_drag = None;
                this.column_resize_drag = None;
                this.column_reorder_drag = None;
                this.cat_reorder_drag = None;
                this.result_order_drag = None;
                this.viewport_page_throttle_pending = false;
                cx.notify();
            }
            if this.window_visible
                && this.shown_at.elapsed() >= Duration::from_millis(450)
                && this.settings.hide_on_blur
                && !this.pinned
                && !had_active_drag
                && this.rename_modal.is_none()
                && this.context_menu.is_none()
                && this.column_menu.is_none()
                && this.cat_context_menu.is_none()
                && this.column_manager_modal.is_none()
                && this.property_picker_modal.is_none()
                && this.pinned_editor_modal.is_none()
                && !this.pinned_popover_open
                && !this.prefs_drawer_open
                && !is_foreground_exempt_from_search_blur()
            {
                let _ = weak_blur.upgrade();
                this.dismiss_search_window(window, cx);
            }
        }));

        // 3. 搜索输入框变更与回车监听
        subs.push(cx.subscribe_in(
            &query_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.query {
                        // 网页搜索引擎前缀触发（如 `bi ` / `g ` / `bd 关键词` / `gh:gpui`）
                        if this.active_web_engine_id.is_none()
                            && this.category == "all"
                            && this.folder_scope.is_none()
                        {
                            if let Some((eng, rest)) =
                                detect_web_engine_trigger(&next, &this.settings.web_search)
                            {
                                let eid = eng.id.clone();
                                this.active_web_engine_id = Some(eid);
                                this.query = rest.clone();
                                this.selected_idx = None;
                                this.history_dropdown_open = false;
                                this.pinned_popover_open = false;
                                this.web_quick_picker_open = false;
                                state.update(cx, |st, cx| {
                                    st.set_value(rest, window, cx);
                                });
                                this.trigger_search(cx);
                                return;
                            }
                        }
                        this.query = next;
                        this.selected_idx = None;
                        this.syntax_completion_idx = 0;
                        this.syntax_completion_dismissed_query.clear();
                        this.history_dropdown_open = false;
                        this.pinned_popover_open = false;
                        this.web_quick_picker_open = false;
                        this.context_menu = None;
                        this.column_menu = None;
                        this.cat_context_menu = None;
                        // 双向分类前缀联动：手动输入 `cmd:`/`content:`/`pic:`/`doc:` 等显式前缀时自动同步对应分类胶囊
                        if this.active_web_engine_id.is_none() {
                            if let Some(detected_cat) = detect_explicit_category_from_query(&this.query) {
                                if detected_cat != "all" && this.category != detected_cat {
                                    this.category = detected_cat;
                                }
                            }
                        }
                        // 实时解析 `sort:<col>` 排序指令令牌
                        if let Some((sf, sd)) = extract_sort_directive_from_query(&this.query) {
                            if this.settings.sort_field != sf || this.settings.sort_direction != sd {
                                this.settings.sort_field = sf;
                                this.settings.sort_direction = sd;
                            }
                        }
                        this.schedule_debounced_search(cx);
                        this.schedule_auto_record_history(cx);
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.handle_enter_primary(false, window, cx);
                }
                _ => {}
            },
        ));

        // 4. 重命名输入框回车确认
        subs.push(cx.subscribe_in(
            &rename_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm_rename(window, cx);
                }
            },
        ));

        // 5. 扩展属性选择器过滤输入监听
        subs.push(cx.subscribe_in(
            &prop_search_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    if let Some(ref mut modal) = this.property_picker_modal {
                        modal.filter_text = state.read(cx).value().to_string();
                        cx.notify();
                    }
                }
            },
        ));

        // 6. 全文自定义后缀输入框回车添加
        subs.push(cx.subscribe_in(
            &custom_fmt_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_custom_content_format_from_input(window, cx);
                }
            },
        ));

        // 7. 书签排除目录输入框回车添加
        subs.push(cx.subscribe_in(
            &bm_folder_exclude_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_excluded_bookmark_folder_from_input(window, cx);
                }
            },
        ));

        // 8. 自定义排除目录输入框回车添加
        subs.push(cx.subscribe_in(
            &excl_folder_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_excluded_folder_from_input(window, cx);
                }
            },
        ));

        query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });

        let calc_initial = eval_quick_calculator(&init_q);
        let init_highlights = extract_highlight_keywords(&init_q);
        let mut view = Self {
            dark,
            accent,
            surface_material: crate::theme_bridge::current_surface_material(),
            query: init_q,
            folder_scope: init_scope,
            search_mode: "name",
            category: "all",
            content_sub_scope: None,
            pinned: false,
            window_visible: true,
            shown_at: Instant::now(),
            hidden_at: None,
            warm_trimmed_after_hide: false,
            placement_ready: false,
            placement_save_epoch: 0,
            inspector_open: false,
            active_web_engine_id: None,
            web_quick_picker_open: false,
            web_engine_editor: None,
            syntax_help_open: false,
            syntax_tab: "all",
            prefs_drawer_open: std::env::args().any(|a| a == "--search-prefs"),
            prefs_active_tab: "view",
            prefs_expanded_format_cats: HashSet::new(),
            syntax_completion_idx: 0,
            syntax_completion_dismissed_query: String::new(),
            history_dropdown_open: false,
            history_active_idx: 0,
            pinned_popover_open: false,
            pinned_editor_modal: None,
            context_menu: None,
            context_menu_active_idx: 0,
            rename_modal: None,
            column_manager_modal: None,
            property_picker_modal: None,
            columns_config: SearchColumnsConfig::load_from_default_path(),
            column_menu: None,
            column_resize_drag: None,
            column_reorder_drag: None,
            last_resolved_widths: HashMap::new(),
            viewport: VirtualViewportStore::default(),
            vscroll_row_pos: 0.0,
            var_vscroll_px: 0.0,
            last_var_prefix_tops: Vec::new(),
            vscroll_drag: None,
            hscroll_px: 0.0,
            hscroll_drag: None,
            table_body_hovered: false,
            vscroll_gutter_hovered: false,
            hscroll_gutter_hovered: false,
            measured_table_h: Arc::new(AtomicU32::new(0)),
            measured_table_x: Arc::new(AtomicU32::new(0)),
            measured_table_y: Arc::new(AtomicU32::new(0)),
            measured_vtrack_y: Arc::new(AtomicU32::new(0)),
            measured_vtrack_h: Arc::new(AtomicU32::new(0)),
            measured_htrack_x: Arc::new(AtomicU32::new(0)),
            measured_htrack_w: Arc::new(AtomicU32::new(0)),
            last_available_table_w: 800.0,
            last_max_hscroll_px: 0.0,
            estimated_table_h: 420.0,
            viewport_page_throttle_pending: false,
            last_drag_page_fetch: None,
            cat_scroll_x: 0.0,
            cat_reorder_drag: None,
            result_order_drag: None,
            cat_context_menu: None,
            measured_cat_x: Arc::new(AtomicU32::new(0)),
            measured_cat_y: Arc::new(AtomicU32::new(0)),
            prop_cache: ViewportPropertyCache::default(),
            selected_idx: None,
            elapsed_ms: 0,
            total_indexed: 0,
            searching: false,
            service_initializing: false,
            rebuilding_index: false,
            query_seq: 0,
            debounce_seq: 0,
            cancel_heal_budget_seq: 0,
            history_record_seq: 0,
            main_query_arrived_for_seq: 0,
            progressive_scan: None,
            content_scan_paused: None,
            scan_progress: None,
            last_excluded_undo_path: None,
            error_banner: None,
            action_notice: None,
            calc_result: calc_initial,
            calc_copied_until: None,
            calc_copied_label: None,
            results: Vec::new(),
            highlight_keywords: init_highlights,
            settings: SearchUserSettings::default(),
            db_stats: DbStatsInfo::default(),
            search_history: Vec::new(),
            drives: Vec::new(),
            last_recorded_query: String::new(),
            last_index_generation: None,
            last_live_refresh_at: Instant::now(),
            icon_cache: HashMap::new(),
            icon_cache_lru: VecDeque::new(),
            icon_in_flight: HashSet::new(),
            async_queue,
            pump_active: false,
            query_input,
            rename_input,
            prop_search_input,
            pin_name_input,
            pin_query_input,
            pin_folder_input,
            custom_fmt_input,
            bm_folder_exclude_input,
            excl_folder_input,
            web_eng_name_input,
            web_eng_kw_input,
            web_eng_url_input,
            list_scroll_handle: ScrollHandle::new(),
            prefs_scroll_handle: ScrollHandle::new(),
            last_locale_code: i18n::locale_code(),
            on_hidden_callback: None,
            _subscriptions: subs,
        };

        notify_search_shown_and_warmup();
        view.sync_input_placeholder(window, cx);
        view.fetch_remote_settings(true, cx);
        view.fetch_pinned_state(cx);
        view.fetch_search_history(cx);
        view.fetch_db_stats(cx);
        view.fetch_system_drives(cx);
        view.start_live_watch_loop(cx);
        view.trigger_search(cx);
        // 独立预览模式兜底：若外部宿主未显式调用 mark_placement_restored，350ms 后自动解锁位置记忆
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = weak.update(cx, |this, _| {
                this.placement_ready = true;
            });
        })
        .detach();
        view
    }

    // ── 对外约定公共接口（100% 兼容 main.rs）────────────────────────────────

    pub fn mark_placement_restoring(&mut self) {
        self.placement_ready = false;
    }

    pub fn mark_placement_restored(&mut self) {
        self.placement_ready = true;
    }

    pub fn is_visible_and_active_toggle_candidate(&self) -> bool {
        self.window_visible && self.shown_at.elapsed() <= Duration::from_millis(900)
    }

    pub fn refocus_query_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let should_select_all = !self.query.is_empty();
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
            if should_select_all {
                st.select_all(window, cx);
            }
        });
    }

    /// 全局搜索热键在搜索窗口已处于当前虚拟桌面前台时二次按下的语义仲裁：
    /// - 若用户明确选中了某条结果行（`selected_idx == Some(idx)`）-> 触发 QuickLook 快速预览并返回 `true`（保持搜索窗开启）
    /// - 若未选中任何结果行（`selected_idx == None`）-> 返回 `false`，由宿主保存窗口位置并关闭/隐藏搜索窗口！
    pub fn handle_search_hotkey_when_foreground(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(idx) = self.selected_idx {
            if let Some(hit) = self.hit_cloned(idx) {
                self.quick_look_hit(&hit, true, cx);
                return true;
            }
        }
        false
    }

    pub fn focus_and_apply_query(
        &mut self,
        initial_query: Option<String>,
        scope_already_triggered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_visible = true;
        self.shown_at = Instant::now();
        self.hidden_at = None;
        self.warm_trimmed_after_hide = false;
        self.selected_idx = None;
        self.context_menu = None;
        self.column_menu = None;
        self.column_resize_drag = None;
        self.column_reorder_drag = None;
        self.cat_reorder_drag = None;
        self.result_order_drag = None;
        self.cat_context_menu = None;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        notify_search_shown_and_warmup();
        self.fetch_remote_settings(false, cx);
        self.fetch_pinned_state(cx);
        self.fetch_db_stats(cx);
        self.fetch_search_history(cx);

        if let Some(q) = initial_query {
            if !q.is_empty() {
                self.query = q.clone();
                self.query_input.update(cx, |st, cx| {
                    st.set_value(q, window, cx);
                });
                self.trigger_search(cx);
            }
        } else if self.settings.clear_query_on_show && !self.query.is_empty() {
            self.query.clear();
            self.query_input.update(cx, |st, cx| {
                st.set_value(String::new(), window, cx);
            });
            self.trigger_search(cx);
        } else if !scope_already_triggered
            && !self.has_any_rows()
            && (self.settings.empty_query_show_all
                || !self.query.trim().is_empty()
                || self.folder_scope.is_some())
        {
            // 隐藏释放会话缓冲后，再次呼出搜索无缝恢复全量/当前检索视图
            self.trigger_search(cx);
        } else if !scope_already_triggered
            && (!self.query.trim().is_empty()
                || self.folder_scope.is_some()
                || self.settings.empty_query_show_all)
        {
            // 温和同步增量变动
            if is_ipc_connected() {
                call_rpc_fire_and_forget("search", "search.sync", json!({}));
            }
        }
        self.sync_input_placeholder(window, cx);
        let should_select_all = !self.query.is_empty();
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
            if should_select_all {
                st.select_all(window, cx);
            }
        });
        cx.notify();
    }

    /// 同步活动目录作用域胶囊（仅当目标目录与当前不同时刷新重搜，返回是否已触发重搜）
    pub fn apply_folder_scope(
        &mut self,
        folder_scope: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let normalized = folder_scope
            .as_deref()
            .and_then(normalize_folder_scope_path);
        if self.folder_scope == normalized {
            return false;
        }
        self.folder_scope = normalized;
        if self.folder_scope.is_some()
            && (self.category == "app" || self.category == "bookmark" || self.category == "system")
        {
            self.category = "all";
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
        cx.notify();
        true
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        self.icon_cache.clear();
        self.icon_cache.shrink_to_fit();
        self.icon_cache_lru.clear();
        self.icon_cache_lru.shrink_to_fit();
        self.prop_cache.clear_all();
        if !self.window_visible {
            self.close_active_viewport_session();
            self.results.clear();
            self.results.shrink_to_fit();
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
            self.hscroll_px = 0.0;
        }
        cx.notify();
    }

    fn insert_icon_cache_lru(&mut self, key: String, img_opt: Option<Arc<Image>>) {
        if self.icon_cache.contains_key(&key) {
            self.icon_cache_lru.retain(|k| k != &key);
        } else {
            while self.icon_cache.len() >= ICON_CACHE_MAX_ENTRIES {
                let Some(evict_k) = self.icon_cache_lru.pop_front() else {
                    break;
                };
                self.icon_cache.remove(&evict_k);
            }
        }
        self.icon_cache_lru.push_back(key.clone());
        self.icon_cache.insert(key, img_opt);
    }

    /// L0 隐藏 30s 后温瘦身：保留首屏前 24 条结果与 Top-64 热点图标，兼顾再次呼出 0 闪烁与低堆内存占用
    fn trim_warm_hidden_caches(&mut self, cx: &mut Context<Self>) {
        self.warm_trimmed_after_hide = true;
        while self.icon_cache_lru.len() > SEARCH_WARM_KEEP_ICONS {
            if let Some(evict_k) = self.icon_cache_lru.pop_front() {
                self.icon_cache.remove(&evict_k);
            }
        }
        self.icon_cache.shrink_to_fit();
        self.icon_cache_lru.shrink_to_fit();
        self.prop_cache.trim_to(SEARCH_WARM_KEEP_ICONS);
        if self.results.len() > SEARCH_WARM_KEEP_RESULTS {
            self.results.truncate(SEARCH_WARM_KEEP_RESULTS);
            self.results.shrink_to_fit();
            if self.selected_idx.is_some_and(|i| i >= self.results.len()) {
                self.selected_idx = None;
            }
        }
        cx.notify();
    }

    /// 注入宿主窗口隐藏状态同步回调（失焦、ESC、标题栏 × 或 toggle 隐藏时同步更新宿主权威逻辑态与 epoch）
    pub fn set_on_hidden_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.on_hidden_callback = Some(cb);
    }

    fn mark_window_hidden_state(&mut self, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_hidden_callback {
            cb();
        }
        if self.window_visible && self.placement_ready {
            save_search_window_placement(SEARCH_WINDOW_TITLE);
        }
        self.window_visible = false;
        self.hidden_at = Some(Instant::now());
        self.warm_trimmed_after_hide = false;
        self.context_menu = None;
        self.column_menu = None;
        self.column_resize_drag = None;
        self.column_reorder_drag = None;
        self.cat_reorder_drag = None;
        self.result_order_drag = None;
        self.cat_context_menu = None;
        self.vscroll_drag = None;
        self.hscroll_drag = None;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.rename_modal = None;
        self.column_manager_modal = None;
        self.property_picker_modal = None;
        self.pinned_editor_modal = None;
        self.stop_active_search(cx);
        // 仅关闭服务端分页会话（不 0ms 暴清图标与首屏前 24 条结果，连续高频 Alt+Space 零闪烁；30s 后由温瘦身回收）
        self.close_active_viewport_session();
        if self.results.len() > SEARCH_WARM_KEEP_RESULTS {
            self.results.truncate(SEARCH_WARM_KEEP_RESULTS);
            self.results.shrink_to_fit();
            if self.selected_idx.is_some_and(|i| i >= self.results.len()) {
                self.selected_idx = None;
            }
        }
        self.vscroll_row_pos = 0.0;
        self.var_vscroll_px = 0.0;
        self.hscroll_px = 0.0;
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.windowHidden", json!({}));
        }
    }

    pub fn on_hidden_by_toggle(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.mark_window_hidden_state(cx);
    }

    // ── 统一行访问器与全规模虚拟视口按需分页拉取（SSOT）───────────────────────

    #[inline]
    pub(super) fn total_row_count(&self) -> usize {
        if self.viewport.active {
            self.viewport.total_len()
        } else {
            self.results.len()
        }
    }

    #[inline]
    pub(super) fn has_any_rows(&self) -> bool {
        self.total_row_count() > 0
    }

    #[inline]
    pub(super) fn hit_at(&self, idx: usize) -> Option<&SearchHit> {
        if self.viewport.active {
            self.viewport.get(idx)
        } else {
            self.results.get(idx)
        }
    }

    #[inline]
    pub(super) fn hit_cloned(&self, idx: usize) -> Option<SearchHit> {
        self.hit_at(idx).cloned()
    }

    /// 物理轨道实测高度唯一事实源（优先读右侧 `search-vscroll-track` 真实高度，次选 `body_viewport` 实测高，兜底估算高）
    pub(super) fn effective_vscroll_track_height(&self) -> f32 {
        let track_h = f32::from_bits(self.measured_vtrack_h.load(AtomicOrdering::Relaxed));
        if track_h.is_finite() && track_h >= 64.0 {
            return track_h;
        }
        let body_h = f32::from_bits(self.measured_table_h.load(AtomicOrdering::Relaxed));
        if body_h.is_finite() && body_h >= 64.0 {
            body_h
        } else {
            self.estimated_table_h.max(120.0)
        }
    }

    pub(super) fn effective_table_content_height(&self) -> f32 {
        (self.effective_vscroll_track_height() - TABLE_BODY_PAD_Y * 2.0).max(60.0)
    }

    pub(super) fn collect_sample_hits_for_autofit(&self, max_items: usize) -> Vec<SearchHit> {
        if self.viewport.active {
            self.viewport.collect_sample_hits(max_items)
        } else {
            self.results.iter().take(max_items).cloned().collect()
        }
    }

    fn close_active_viewport_session(&mut self) {
        let sid = self.viewport.session_id;
        self.viewport.reset();
        self.viewport_page_throttle_pending = false;
        if sid != 0 && is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.closeViewport", json!({ "sessionId": sid }));
        }
    }

    pub(super) fn ensure_viewport_pages_loaded(
        &mut self,
        row_range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.viewport.active || self.viewport.session_id == 0 || !is_ipc_connected() {
            return;
        }
        let now = Instant::now();
        // 自动回收超期滞留的在途页，确保任何瞬态 RPC 抖动都不会留下永久空白骨架行
        self.viewport.prune_expired_in_flight(now);
        let missing = self.viewport.missing_pages_for_range(row_range);
        if missing.is_empty() {
            return;
        }

        // 高速拖拽滚动条时采用 45ms 前缘+后缘节流（而非完全阻断拉页！），
        // 拖拽过程中实时 20Hz 铺出真实数据，松手立刻 0ms 补全当前视口，彻底告别整屏空白。
        if self.vscroll_drag.is_some() {
            let within_cooldown = self
                .last_drag_page_fetch
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(45));
            if within_cooldown {
                if !self.viewport_page_throttle_pending {
                    self.viewport_page_throttle_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(45))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            view.viewport_page_throttle_pending = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
                return;
            }
            self.last_drag_page_fetch = Some(now);
        }

        let seq = self.query_seq;
        let sid = self.viewport.session_id;
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        let batch_cap = if self.vscroll_drag.is_some() { 2 } else { 4 };
        for page_idx in missing.into_iter().take(batch_cap) {
            self.viewport.pages_in_flight.insert(page_idx, now);
            let offset = page_idx.saturating_mul(VIEWPORT_PAGE_SIZE);
            let q_slot = q.clone();
            call_rpc(
                "search",
                "search.fetchViewportPage",
                json!({
                    "sessionId": sid,
                    "offset": offset,
                    "limit": VIEWPORT_PAGE_SIZE,
                }),
                move |val| {
                    let stale = val.get("stale").and_then(Value::as_bool).unwrap_or(false)
                        || !val.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let total_matched = parse_u64_field(&val, "totalMatched") as usize;
                    let items: Vec<SearchHit> = val
                        .get("results")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
                        .unwrap_or_default();
                    Self::push_async(
                        &q_slot,
                        AsyncUiUpdate::ViewportPageLoaded {
                            seq,
                            session_id: sid,
                            page_idx,
                            total_matched,
                            items,
                            stale,
                        },
                    );
                },
            );
        }
    }

    fn ensure_row_visible_vscroll(&mut self, target_row: usize) {
        let total = self.total_row_count();
        if total == 0 {
            self.vscroll_row_pos = 0.0;
            return;
        }
        let row_stride = table_row_stride(self.settings.density) as f64;
        let vp_rows = ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
        let max_top = ((total as f64) - vp_rows).max(0.0);
        let row_f = target_row as f64;
        if row_f < self.vscroll_row_pos {
            self.vscroll_row_pos = row_f.clamp(0.0, max_top);
        } else if row_f + 1.0 > self.vscroll_row_pos + vp_rows {
            self.vscroll_row_pos = (row_f + 1.0 - vp_rows).clamp(0.0, max_top);
        }
    }

    pub fn handle_host_event(
        &mut self,
        event: &str,
        payload: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            "search:settingsChanged" => {
                if let Some(ps) = payload.get("previewShortcut").and_then(Value::as_str) {
                    self.settings.preview_shortcut = ps.trim().to_string();
                }
                self.fetch_remote_settings(false, cx);
                cx.notify();
            }
            "tools3000:setFolderScope" => {
                let raw = payload
                    .get("path")
                    .or_else(|| payload.get("folderScope"))
                    .or_else(|| payload.get("folderPath"))
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| payload.as_str().map(String::from));
                self.apply_folder_scope(raw, window, cx);
            }
            "tools3000:focusSearch" => {
                self.focus_and_apply_query(None, false, window, cx);
            }
            "tools3000:searchWindowHidden" => {
                self.on_hidden_by_toggle(window, cx);
            }
            "tools3000:triggerQuickLook" => {
                self.quick_look_selected(true, cx);
            }
            "tools3000:syncQuickLook" => {
                self.quick_look_selected(false, cx);
            }
            "tools3000:stepQuickLook" => {
                let delta = payload
                    .as_i64()
                    .or_else(|| payload.get("delta").and_then(Value::as_i64))
                    .unwrap_or(1);
                if self.has_any_rows() {
                    let step = if delta < 0 { -1isize } else { 1isize };
                    self.move_selection_wrapped(step, cx);
                    self.quick_look_selected(false, cx);
                }
            }
            _ => {}
        }
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mat = crate::theme_bridge::current_surface_material();
        if self.dark == dark && self.accent == accent && self.surface_material == mat {
            return;
        }
        self.dark = dark;
        self.accent = accent.clone();
        self.surface_material = mat;
        apply_gpui_theme(dark, &accent, Some(window), cx);
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(dark),
            accent: Some(accent),
            surface_material: Some(mat.as_str().to_string()),
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: crate::theme_bridge::SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        cx.notify();
    }

    // ── 异步队列推送与按需唤醒泵 ─────────────────────────────────────────────

    fn push_async(queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>, msg: AsyncUiUpdate) {
        if let Ok(mut q) = queue.lock() {
            q.push_back(msg);
        }
    }

    fn ensure_async_pump(&mut self, cx: &mut Context<Self>) {
        if self.pump_active {
            return;
        }
        self.pump_active = true;
        cx.spawn(async move |this, cx| {
            let mut idle_ticks = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let mut had_work = false;
                let mut keep_running = false;
                let ok = this
                    .update(cx, |view, cx| {
                        had_work = view.drain_async_updates(cx);
                        if let Some(until) = view.calc_copied_until {
                            if Instant::now() >= until {
                                view.calc_copied_until = None;
                                view.calc_copied_label = None;
                                had_work = true;
                            } else {
                                keep_running = true;
                            }
                        }
                        if view.searching
                            || view.service_initializing
                            || view.progressive_scan.is_some()
                            || !view.icon_in_flight.is_empty()
                            || !view.viewport.pages_in_flight.is_empty()
                        {
                            keep_running = true;
                        }
                        if had_work {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if had_work || keep_running {
                    idle_ticks = 0;
                } else {
                    idle_ticks += 1;
                    // 空闲 1.6s 后自动休眠泵，保持 0% 后台 CPU
                    if idle_ticks >= 80 {
                        let _ = this.update(cx, |view, _| {
                            view.pump_active = false;
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn drain_async_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let drained: Vec<AsyncUiUpdate> = {
            let Ok(mut q) = self.async_queue.lock() else {
                return false;
            };
            if q.is_empty() {
                return false;
            }
            q.drain(..).collect()
        };

        let mut need_icon_prefetch = false;
        let mut next_progressive_slice: Option<(u64, String, &'static str, u64, u64, usize)> = None;
        let mut need_cold_retry_seq: Option<u64> = None;
        let mut need_cancel_heal_seq: Option<u64> = None;

        for msg in drained {
            match msg {
                AsyncUiUpdate::SettingsLoaded {
                    payload,
                    is_initial,
                } => {
                    let prev_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    self.apply_remote_settings_payload(&payload, is_initial);
                    let next_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    if !is_initial {
                        if !self.settings.web_search.enabled {
                            self.active_web_engine_id = None;
                        }
                        if prev_snap.icon_style != next_snap.icon_style
                            && self.settings.icon_style == "native"
                        {
                            need_icon_prefetch = true;
                        }
                        if prev_snap.needs_requery(&next_snap)
                            && (!self.query.trim().is_empty()
                                || self.has_any_rows()
                                || self.settings.empty_query_show_all)
                        {
                            self.trigger_search_internal(None, false, cx);
                        } else if prev_snap.needs_redraw(&next_snap) {
                            cx.notify();
                        }
                    }
                }
                AsyncUiUpdate::PinnedLoaded(p) => {
                    self.pinned = p;
                    apply_local_window_topmost(p);
                }
                AsyncUiUpdate::DbStatsLoaded(val) => {
                    self.apply_db_stats_payload(&val);
                }
                AsyncUiUpdate::HistoryLoaded(items) => {
                    self.search_history = items;
                }
                AsyncUiUpdate::DrivesLoaded(drives) => {
                    self.drives = drives;
                }
                AsyncUiUpdate::LocalInstantResults {
                    seq,
                    hits,
                    elapsed_ms,
                } => {
                    // 仅当主查询尚未返回时，用 0ms 本地瞬搜填充首屏消除空白转圈
                    if seq == self.query_seq
                        && self.main_query_arrived_for_seq < seq
                        && !hits.is_empty()
                    {
                        self.viewport.reset();
                        self.results = hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(sel) = self.selected_idx {
                            if sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        }
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::ViewportOpened {
                    seq,
                    session_id,
                    session_mode,
                    total_matched,
                    total_indexed,
                    pinned_hits,
                    first_page,
                    elapsed_ms,
                    initializing,
                    busy,
                    error,
                    silent,
                } => {
                    if seq < self.query_seq {
                        continue;
                    }
                    self.main_query_arrived_for_seq = seq;
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if initializing || busy {
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !pinned_hits.is_empty() && !self.has_any_rows() {
                            self.viewport.reset();
                            self.results = pinned_hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }
                    self.service_initializing = false;
                    self.searching = false;
                    self.scan_progress = None;
                    self.progressive_scan = None;
                    self.content_scan_paused = None;
                    self.error_banner = error;
                    self.results.clear();
                    self.elapsed_ms = elapsed_ms;

                    // 离线前缀（app:/b:/cmd:）全量在 page 0，按前端当前列排序对齐
                    let mut initial_page = first_page;
                    if session_id == 0 && !initial_page.is_empty() {
                        sort_hits(
                            &mut initial_page,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                    }
                    self.viewport.install_open(
                        session_id,
                        session_mode,
                        total_matched,
                        pinned_hits,
                        initial_page,
                    );
                    let total_now = self.total_row_count();
                    if !silent {
                        self.selected_idx = None;
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                    } else if total_now == 0 {
                        self.selected_idx = None;
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                    } else {
                        if let Some(sel) = self.selected_idx {
                            if sel >= total_now {
                                self.selected_idx = Some(total_now - 1);
                            }
                        }
                        // 静默重开会话后若用户当前滚动位置不在第 0 页，立即预拉当前视口所在页，避免闪现空白骨架
                        let row_stride = table_row_stride(self.settings.density) as f64;
                        let vp_rows =
                            ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                        let max_top = ((total_now as f64) - vp_rows).max(0.0);
                        if self.vscroll_row_pos > max_top {
                            self.vscroll_row_pos = max_top;
                        }
                        let first_vis = self.vscroll_row_pos.floor() as usize;
                        let end_vis = first_vis
                            .saturating_add((vp_rows.ceil() as usize) + 2)
                            .min(total_now);
                        if first_vis >= VIEWPORT_PAGE_SIZE && first_vis < end_vis {
                            self.ensure_viewport_pages_loaded(first_vis..end_vis, cx);
                        }
                    }
                    need_icon_prefetch = true;
                }
                AsyncUiUpdate::ViewportPageLoaded {
                    seq,
                    session_id,
                    page_idx,
                    total_matched,
                    items,
                    stale,
                } => {
                    // 即使 query_seq 已被后台静默刷新推进，若仍是当前活跃 session 的滞留页回包，也务必释放 in-flight 占位
                    if !self.viewport.active || self.viewport.session_id != session_id {
                        continue;
                    }
                    if seq != self.query_seq {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        continue;
                    }
                    if stale {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    if total_matched > 0 {
                        self.viewport.tighten_service_total(total_matched);
                    }
                    let outcome = self.viewport.insert_page(page_idx, items);
                    if outcome == ViewportPageInsertOutcome::UnexpectedEmptyNonTail {
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    // Bug #1 尾页精确收紧后同步钳位滚动位置与选中行，杜绝末尾灰色骨架占位
                    let total_now = self.total_row_count();
                    if let Some(sel) = self.selected_idx {
                        if total_now == 0 {
                            self.selected_idx = None;
                        } else if sel >= total_now {
                            self.selected_idx = Some(total_now - 1);
                        }
                    }
                    let row_stride = table_row_stride(self.settings.density) as f64;
                    let vp_rows =
                        ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                    let max_top = ((total_now as f64) - vp_rows).max(0.0);
                    if self.vscroll_row_pos > max_top {
                        self.vscroll_row_pos = max_top;
                    }
                    need_icon_prefetch = true;
                }
                AsyncUiUpdate::QueryResults {
                    seq,
                    hits,
                    elapsed_ms,
                    total_indexed,
                    initializing,
                    busy,
                    error,
                    has_more,
                    next_cursor,
                    plan_id,
                    total_candidates,
                    progressive_slice,
                    silent,
                } => {
                    if seq < self.query_seq {
                        continue;
                    }
                    self.main_query_arrived_for_seq = seq;
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }

                    if initializing || busy {
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !hits.is_empty() && self.results.is_empty() {
                            self.results = hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }

                    self.service_initializing = false;
                    self.error_banner = error;

                    if progressive_slice {
                        if let Some(ref mut ps) = self.progressive_scan {
                            if ps.seq == seq {
                                ps.accumulated_ms = ps.accumulated_ms.saturating_add(elapsed_ms);
                                if plan_id > 0 {
                                    ps.plan_id = plan_id;
                                }
                                if total_candidates > 0 {
                                    ps.total_candidates = total_candidates;
                                }
                                let mut added = 0usize;
                                for h in hits {
                                    let dedup_key = h.path.replace('/', "\\").to_lowercase();
                                    if ps.seen_paths.insert(dedup_key) {
                                        self.results.push(h);
                                        added += 1;
                                    }
                                }
                                if added > 0 {
                                    if self.settings.sort_field == "relevance" {
                                        sort_progressive_content_hits(&mut self.results);
                                    } else {
                                        sort_hits(
                                            &mut self.results,
                                            &self.settings.sort_field,
                                            self.settings.sort_direction,
                                            &self.prop_cache,
                                        );
                                    }
                                    need_icon_prefetch = true;
                                }
                                self.elapsed_ms = ps.accumulated_ms;
                                let hit_time_budget = ps.accumulated_ms >= 20_000;
                                let hit_candidate_budget = next_cursor >= 30_000;
                                let should_continue = has_more
                                    && next_cursor > ps.cursor
                                    && self.results.len() < ps.target_limit
                                    && !hit_time_budget
                                    && !hit_candidate_budget;
                                ps.cursor = next_cursor;
                                if should_continue {
                                    self.searching = true;
                                    self.content_scan_paused = None;
                                    if ps.total_candidates > 0 {
                                        self.scan_progress = Some((
                                            ps.cursor.min(ps.total_candidates),
                                            ps.total_candidates,
                                        ));
                                    }
                                    next_progressive_slice = Some((
                                        ps.seq,
                                        ps.backend_query.clone(),
                                        ps.mode,
                                        ps.cursor,
                                        ps.plan_id,
                                        ps.target_limit.saturating_sub(self.results.len()).max(1),
                                    ));
                                } else {
                                    self.searching = false;
                                    self.scan_progress = None;
                                    // 若仍有更多候选文件但触达单轮时间/数量软预算 -> 转为非阻断暂停态，支持一键「继续深扫」
                                    if has_more
                                        && next_cursor > 0
                                        && self.results.len() < ps.target_limit
                                        && (hit_time_budget || hit_candidate_budget)
                                    {
                                        self.content_scan_paused = Some(ContentScanPausedState {
                                            scanned: ps.cursor.min(ps.total_candidates.max(ps.cursor)),
                                            total: ps.total_candidates.max(ps.cursor),
                                            reason: if hit_time_budget {
                                                i18n::tr_zh_str("本轮扫描耗时已达 20s")
                                            } else {
                                                i18n::tr_zh_str("已深度扫描 3 万候选文件")
                                            },
                                            next_cursor: ps.cursor as usize,
                                            plan_id: ps.plan_id,
                                        });
                                    } else {
                                        self.progressive_scan = None;
                                        self.content_scan_paused = None;
                                    }
                                }
                            }
                        } else {
                            self.searching = false;
                            self.scan_progress = None;
                        }
                    } else {
                        self.searching = false;
                        self.scan_progress = None;
                        self.progressive_scan = None;
                        self.content_scan_paused = None;
                        let mut sorted_hits = hits;
                        sort_hits(
                            &mut sorted_hits,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                        let prev_selected_path = if silent {
                            self.selected_idx
                                .and_then(|i| self.results.get(i))
                                .map(|h| h.path.clone())
                        } else {
                            None
                        };
                        self.results = sorted_hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(prev_path) = prev_selected_path {
                            self.selected_idx =
                                self.results.iter().position(|h| h.path == prev_path);
                        } else if !silent {
                            self.selected_idx = None;
                        } else if let Some(sel) = self.selected_idx {
                            if sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        }
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::QueryCancelled { seq } => {
                    // 仅当被取消的是当前最新活跃代际时才接管收尾与单次自愈，绝不让转圈态永久挂死
                    if seq == self.query_seq && (self.searching || self.progressive_scan.is_some()) {
                        self.searching = false;
                        self.service_initializing = false;
                        self.progressive_scan = None;
                        self.scan_progress = None;
                        let has_active_intent = !self.query.trim().is_empty()
                            || self.folder_scope.is_some()
                            || self.settings.empty_query_show_all;
                        if has_active_intent && self.cancel_heal_budget_seq != seq {
                            self.cancel_heal_budget_seq = seq;
                            need_cancel_heal_seq = Some(seq);
                        }
                    }
                }
                AsyncUiUpdate::IconsLoaded(entries) => {
                    for (k, img_opt) in entries {
                        self.icon_in_flight.remove(&k);
                        self.insert_icon_cache_lru(k, img_opt);
                    }
                }
                AsyncUiUpdate::IndexGeneration {
                    running,
                    ready,
                    generation,
                    total_indexed,
                } => {
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if running && ready {
                        let prev = self.last_index_generation;
                        self.last_index_generation = Some(generation);
                        if let Some(p) = prev {
                            // 当用户正在向下翻阅列表、拖拽滚动条或已选中条目时，绝不静默重开服务端会话抽走脚下分页！
                            let user_browsing_deep = self.vscroll_row_pos > 1.0
                                || self.vscroll_drag.is_some()
                                || self.selected_idx.is_some();
                            let is_large_viewport = self.viewport.active
                                && self.viewport.service_total > 10_000;
                            let min_interval = if is_large_viewport {
                                Duration::from_secs(30)
                            } else {
                                Duration::from_secs(6)
                            };
                            let throttle_ok = !user_browsing_deep
                                && self.last_live_refresh_at.elapsed() >= min_interval;
                            if p != generation
                                && throttle_ok
                                && self.window_visible
                                && self.settings.live_refresh_enabled
                                && (!self.query.trim().is_empty()
                                    || self.settings.empty_query_show_all
                                    || self.category != "all")
                                && !self.searching
                                && !self.service_initializing
                                && !is_effective_content_search(
                                    &self.query,
                                    self.category,
                                    self.search_mode,
                                )
                                && !is_local_only_prefix_query(&self.query, self.category)
                            {
                                self.last_live_refresh_at = Instant::now();
                                self.trigger_search_internal(None, true, cx);
                            }
                        }
                    }
                }
                AsyncUiUpdate::RenameFinished {
                    old_path,
                    ok,
                    new_path,
                    new_name,
                    error,
                } => {
                    if ok {
                        if let Some(np) = new_path {
                            let apply_rename = |hit: &mut SearchHit| {
                                hit.name = new_name.clone();
                                hit.path = np.clone();
                                let pb = PathBuf::from(&np);
                                hit.parent_dir = pb
                                    .parent()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                if !hit.is_dir {
                                    hit.ext_label = pb
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .map(|e| e.to_ascii_uppercase())
                                        .unwrap_or_else(|| "FILE".into());
                                    hit.category = visual_category_for_ext(&hit.name, false);
                                }
                            };
                            for hit in &mut self.results {
                                if hit.path == old_path {
                                    apply_rename(hit);
                                    break;
                                }
                            }
                            self.viewport.update_path_in_cache(&old_path, apply_rename);
                        }
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已重命名为：{{name}}",
                            &[("name", new_name.as_str())],
                        ));
                    } else {
                        let fallback_err = i18n::tr_zh_str("请检查文件占用");
                        let detail =
                            friendly_backend_error(error.as_deref().unwrap_or(fallback_err.as_str()));
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "重命名失败：{{detail}}",
                            &[("detail", detail.as_str())],
                        ));
                    }
                }
                AsyncUiUpdate::PropertiesBatchLoaded {
                    gen: _gen,
                    paths,
                    props,
                    values,
                } => {
                    self.prop_cache.finish_in_flight_batch(&paths, &props);
                    self.prop_cache.insert_batch(values, &paths, &props);
                }
                AsyncUiUpdate::PinnedBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已选择限定目录：{{path}}",
                            &[("path", norm.as_str())],
                        ));
                    }
                    // 由于此处无 &mut Window，将在下次 render 前同步到待填入字段
                    self.last_excluded_undo_path = None;
                    // 复用临时字段通过 render 写入 InputState（安全零 panic）
                    let picked = normalize_folder_scope_path(&dir).unwrap_or(dir);
                    if self.pinned_editor_modal.is_some() {
                        // 用剪贴/队列或专用字段同步；这里直接走 async_queue 专有状态在 render(window) 消费
                        self.action_notice = Some(format!("__PIN_FOLDER_PICKED__:{picked}"));
                    }
                }
                AsyncUiUpdate::ExcludeBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        if !self
                            .settings
                            .custom_excluded_paths
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&norm))
                        {
                            if self.settings.custom_excluded_paths.len() < EXCLUDED_PATHS_MAX_ITEMS
                            {
                                self.settings.custom_excluded_paths.push(norm.clone());
                                self.save_settings_patch(json!({
                                    "customExcludedPaths": self.settings.custom_excluded_paths
                                }));
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已添加排除目录：{{path}}",
                                    &[("path", norm.as_str())],
                                ));
                                self.trigger_search(cx);
                            } else {
                                let max_s = EXCLUDED_PATHS_MAX_ITEMS.to_string();
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "最多支持添加 {{max}} 条自定义排除目录",
                                    &[("max", max_s.as_str())],
                                ));
                            }
                        }
                    }
                }
                AsyncUiUpdate::ActionNotice(note) => {
                    self.rebuilding_index = false;
                    self.action_notice = Some(note);
                }
            }
        }

        if need_icon_prefetch {
            self.prefetch_visible_native_icons(cx);
        }
        if let Some((seq, backend_q, mode, cursor, plan_id, remaining)) = next_progressive_slice {
            self.dispatch_progressive_slice(seq, backend_q, mode, cursor, plan_id, remaining, cx);
        }
        if let Some(retry_seq) = need_cold_retry_seq {
            self.schedule_cold_start_retry(retry_seq, cx);
        }
        if let Some(heal_seq) = need_cancel_heal_seq {
            self.schedule_cancel_self_heal(heal_seq, cx);
        }
        true
    }

    // ── 远程配置、统计、历史、驱动器、Live Watch 拉取 ────────────────────────

    fn fetch_remote_settings(&mut self, is_initial: bool, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getSettings", json!({}), move |val| {
            Self::push_async(
                &q,
                AsyncUiUpdate::SettingsLoaded {
                    payload: val,
                    is_initial,
                },
            );
        });
    }

    fn apply_remote_settings_payload(&mut self, val: &Value, is_initial: bool) {
        if !val.is_object() {
            return;
        }
        let prev_default_mode = self.settings.default_search_mode.clone();
        let prev_default_category = self.settings.default_category.clone();
        apply_remote_settings_to_struct(&mut self.settings, val);

        if is_initial {
            self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
            if let Some(spec) = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == self.settings.default_category.as_str())
            {
                self.category = spec.id;
            }
        } else {
            if self.settings.default_search_mode != prev_default_mode {
                self.search_mode =
                    canonical_backend_search_mode(&self.settings.default_search_mode);
            } else if self.search_mode == "both" && self.settings.default_search_mode == "name" {
                // 同步一次性迁移后的极速默认模式
                self.search_mode = "name";
            }
            if self.settings.default_category != prev_default_category {
                if let Some(spec) = SEARCH_CATEGORIES
                    .iter()
                    .find(|c| c.id == self.settings.default_category.as_str())
                {
                    self.category = spec.id;
                }
            }
        }
    }

    fn fetch_pinned_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.isPinned", json!({}), move |val| {
            if let Some(pinned) = val.get("pinned").and_then(Value::as_bool) {
                Self::push_async(&q, AsyncUiUpdate::PinnedLoaded(pinned));
            }
        });
    }

    fn fetch_db_stats(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDbStats", json!({}), move |val| {
            Self::push_async(&q, AsyncUiUpdate::DbStatsLoaded(val));
        });
    }

    fn apply_db_stats_payload(&mut self, val: &Value) {
        if !val.is_object() {
            return;
        }
        let total = parse_u64_field(val, "totalRecords")
            .max(parse_u64_field(val, "totalFiles"))
            .max(parse_u64_field(val, "totalIndexedFiles"));
        if total > 0 {
            self.db_stats.total_records = total;
            self.total_indexed = total;
        }
        let vol = parse_u64_field(val, "volumeCount");
        if vol > 0 {
            self.db_stats.volume_count = vol;
        }
        self.db_stats.indexing = val
            .get("indexing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.db_stats.rebuild_in_progress = val
            .get("rebuildInProgress")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.db_stats.phase = val
            .get("phase")
            .and_then(Value::as_str)
            .unwrap_or("idle")
            .to_string();
        self.db_stats.current_drive = val
            .get("currentDrive")
            .or_else(|| val.get("activeDrive"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.db_stats.scanned_records = parse_u64_field(val, "scannedRecords");
        self.db_stats.estimated_records = parse_u64_field(val, "estimatedRecords");
        self.db_stats.progress_percent = val
            .get("progressPercent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let db_sz = parse_u64_field(val, "dbSize")
            .max(parse_u64_field(val, "snapshotSize"))
            .max(parse_u64_field(val, "indexSizeBytes"));
        if db_sz > 0 {
            self.db_stats.db_size_bytes = db_sz;
        }
    }

    fn fetch_search_history(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.getSearchHistory",
            json!({ "limit": SEARCH_HISTORY_MAX_ITEMS }),
            move |val| {
                let Some(arr) = val.get("history").and_then(Value::as_array) else {
                    return;
                };
                let mut items: Vec<SearchHistoryItem> = arr
                    .iter()
                    .filter_map(|item| {
                        let term = item
                            .get("search")
                            .or_else(|| item.get("query"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
                        let count = parse_u64_field(item, "searchCount").max(1);
                        let date = parse_u64_field(item, "lastSearchDate");
                        Some(SearchHistoryItem {
                            search: term,
                            search_count: count,
                            last_search_date: date,
                        })
                    })
                    .collect();
                if items.iter().any(|it| it.last_search_date > 0) {
                    items.sort_by(|a, b| {
                        b.last_search_date
                            .cmp(&a.last_search_date)
                            .then_with(|| b.search_count.cmp(&a.search_count))
                    });
                }
                items.truncate(SEARCH_HISTORY_MAX_ITEMS);
                Self::push_async(&q, AsyncUiUpdate::HistoryLoaded(items));
            },
        );
    }

    fn fetch_system_drives(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDrives", json!({}), move |val| {
            let arr = val
                .as_array()
                .or_else(|| val.get("drives").and_then(Value::as_array));
            let Some(arr) = arr else {
                return;
            };
            let drives: Vec<DriveInfo> = arr
                .iter()
                .filter_map(|d| {
                    let letter = d
                        .get("letter")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_ascii_uppercase();
                    if letter.is_empty() {
                        return None;
                    }
                    Some(DriveInfo {
                        letter,
                        volume_label: d
                            .get("volumeLabel")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        file_system: d
                            .get("fileSystem")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        total_bytes: parse_u64_field(d, "totalBytes"),
                        free_bytes: parse_u64_field(d, "freeBytes"),
                    })
                })
                .collect();
            Self::push_async(&q, AsyncUiUpdate::DrivesLoaded(drives));
        });
    }

    fn start_live_watch_loop(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(LIVE_WATCH_INTERVAL_MS))
                    .await;
                let mut should_poll = false;
                let mut queue_opt = None;
                let ok = this
                    .update(cx, |view, cx| {
                        let visible =
                            view.window_visible && is_own_window_visible(SEARCH_WINDOW_TITLE);
                        if !visible && !view.warm_trimmed_after_hide {
                            if let Some(since) = view.hidden_at {
                                if since.elapsed() >= Duration::from_secs(SEARCH_HIDE_WARM_TRIM_SECS) {
                                    view.trim_warm_hidden_caches(cx);
                                }
                            }
                        }
                        if visible
                            && view.settings.live_refresh_enabled
                            && (!view.query.trim().is_empty()
                                || view.settings.empty_query_show_all)
                            && !view.searching
                            && !view.service_initializing
                            && view.context_menu.is_none()
                            && view.rename_modal.is_none()
                            && !is_effective_content_search(
                                &view.query,
                                view.category,
                                view.search_mode,
                            )
                            && !is_local_only_prefix_query(&view.query, view.category)
                        {
                            should_poll = true;
                            queue_opt = Some(view.async_queue.clone());
                            view.ensure_async_pump(cx);
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if should_poll {
                    if let Some(q) = queue_opt {
                        call_rpc("search", "search.getIndexGeneration", json!({}), move |val| {
                            let running =
                                val.get("running").and_then(Value::as_bool).unwrap_or(false);
                            let ready = val.get("ready").and_then(Value::as_bool).unwrap_or(false);
                            let generation = parse_u64_field(&val, "indexGeneration");
                            let total_indexed = parse_u64_field(&val, "totalIndexedFiles");
                            Self::push_async(
                                &q,
                                AsyncUiUpdate::IndexGeneration {
                                    running,
                                    ready,
                                    generation,
                                    total_indexed,
                                },
                            );
                        });
                    }
                }
            }
        })
        .detach();
    }

    // ── 图标微批拉取 (search.batchGetIcons) ──────────────────────────────────

    fn prefetch_visible_native_icons(&mut self, cx: &mut Context<Self>) {
        let start = self.vscroll_row_pos.floor() as usize;
        let end = start.saturating_add(ICON_BATCH_MAX_ITEMS).min(self.total_row_count());
        self.prefetch_native_icons_for_range(start..end, cx);
    }

    pub(super) fn prefetch_native_icons_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let total_rows = self.total_row_count();
        if !is_ipc_connected() || self.settings.icon_style != "native" || total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(8);
        let end = range.end.saturating_add(12).min(total_rows);
        if start >= end {
            return;
        }
        let mut batch = Vec::new();
        let mut requested_keys = Vec::new();
        for idx in start..end {
            if batch.len() >= ICON_BATCH_MAX_ITEMS {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            let key = &hit.icon_cache_key;
            if self.icon_cache.contains_key(key)
                || self.icon_in_flight.contains(key)
                || requested_keys.contains(key)
            {
                continue;
            }
            requested_keys.push(key.clone());
            let mut item = json!({
                "key": key,
                "ext": hit.icon_ext,
                "isDirectory": hit.is_dir,
                "resultType": hit.result_type,
            });
            if let Some(ref p) = hit.icon_request_path {
                item["path"] = json!(p);
            }
            if let Some(ref bs) = hit.browser_source {
                item["browserSource"] = json!(bs);
            }
            batch.push(item);
        }
        if batch.is_empty() {
            return;
        }
        for k in &requested_keys {
            self.icon_in_flight.insert(k.clone());
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetIcons",
            json!({ "items": batch }),
            move |val| {
                let mut decoded = Vec::new();
                if let Some(icons_obj) = val.get("icons").and_then(Value::as_object) {
                    for k in &requested_keys {
                        if let Some(raw_uri) = icons_obj.get(k).and_then(Value::as_str) {
                            decoded.push((k.clone(), decode_icon_data_uri(raw_uri)));
                        } else {
                            decoded.push((k.clone(), None));
                        }
                    }
                } else {
                    for k in requested_keys {
                        decoded.push((k, None));
                    }
                }
                Self::push_async(&q, AsyncUiUpdate::IconsLoaded(decoded));
            },
        );
    }

    // ── 48+ Windows Shell 扩展属性视口惰性微批拉取 (search.batchGetProperties) ──

    pub(super) fn prefetch_extended_properties_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let active_props = self.columns_config.active_backend_property_ids();
        if active_props.is_empty() {
            return;
        }
        let total_rows = self.total_row_count();
        if total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(4);
        let end = range.end.saturating_add(8).min(total_rows);
        let mut items_json = Vec::new();
        let mut req_paths = Vec::new();
        for idx in start..end {
            if items_json.len() >= PROPERTY_BATCH_MAX_FILES {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            if hit.result_type != "file" && hit.result_type != "app" {
                continue;
            }
            let needs_any = active_props
                .iter()
                .any(|p| !self.prop_cache.is_cached_or_in_flight(&hit.path, p));
            if !needs_any {
                continue;
            }
            req_paths.push(hit.path.clone());
            items_json.push(json!({
                "path": hit.path,
                "isDirectory": hit.is_dir,
                "size": hit.size_bytes,
                "lastWriteTime": hit.last_write_time,
            }));
        }
        if items_json.is_empty() {
            return;
        }
        for p in &req_paths {
            for prop in &active_props {
                self.prop_cache.mark_in_flight(p, prop);
            }
        }
        self.prop_cache.request_gen = self.prop_cache.request_gen.wrapping_add(1);
        let gen = self.prop_cache.request_gen;
        let q = self.async_queue.clone();
        let props_clone = active_props.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetProperties",
            json!({
                "requestGen": gen,
                "properties": active_props,
                "items": items_json,
            }),
            move |val| {
                let mut parsed: HashMap<String, HashMap<String, PropertyCellValue>> =
                    HashMap::new();
                if let Some(vals_obj) = val.get("values").and_then(Value::as_object) {
                    for (path_k, prop_map_val) in vals_obj {
                        let Some(pm) = prop_map_val.as_object() else {
                            continue;
                        };
                        let mut cell_map = HashMap::new();
                        for (pid, cv) in pm {
                            if let Some(co) = cv.as_object() {
                                let d = co
                                    .get("d")
                                    .or_else(|| co.get("display"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let n = co.get("n").or_else(|| co.get("num")).and_then(Value::as_f64);
                                cell_map.insert(pid.clone(), PropertyCellValue { display: d, sort_number: n });
                            } else if let Some(s) = cv.as_str() {
                                cell_map.insert(
                                    pid.clone(),
                                    PropertyCellValue {
                                        display: s.to_string(),
                                        sort_number: None,
                                    },
                                );
                            }
                        }
                        parsed.insert(path_k.clone(), cell_map);
                    }
                }
                Self::push_async(
                    &q,
                    AsyncUiUpdate::PropertiesBatchLoaded {
                        gen,
                        paths: req_paths,
                        props: props_clone,
                        values: parsed,
                    },
                );
            },
        );
    }

    // ── 核心检索引擎（0ms 瞬搜快轨 + 渐进流式全文 + 冷启动自动重试）────────────

    fn build_query_payload(
        &self,
        backend_query: &str,
        mode: &str,
        limit: u64,
        progressive: bool,
        cursor: u64,
        plan_id: u64,
    ) -> Value {
        let mut excludes: Vec<String> = Vec::new();
        if self.settings.exclude_git_and_modules {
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
        for custom in &self.settings.custom_excluded_paths {
            if !custom.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(custom)) {
                excludes.push(custom.clone());
            }
        }

        let effective_match_path =
            self.settings.match_path || query_requests_path_match(backend_query);

        let mut payload = json!({
            "query": backend_query,
            "queryId": self.query_seq,
            "searchMode": mode,
            "pinyinEnabled": self.settings.pinyin_enabled,
            "matchPath": effective_match_path,
            "caseSensitive": self.settings.case_sensitive,
            "excludeHidden": self.settings.exclude_hidden,
            "excludeSystem": self.settings.exclude_system,
            "rankingProfile": self.settings.ranking_profile,
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": self.settings.disabled_result_types,
            "enableAppsAndCommands": self.settings.enable_apps_and_commands,
            "includeBookmarks": self.settings.include_bookmarks,
            "limit": limit,
        });
        if !self.settings.enabled_drives.is_empty() {
            payload["drives"] = json!(self.settings.enabled_drives);
        }
        if !excludes.is_empty() {
            payload["excludes"] = json!(excludes);
        }
        if !self.settings.custom_content_formats.is_empty() {
            payload["contentCustomExts"] = json!(self.settings.custom_content_formats);
        }
        if !self.settings.disabled_content_formats.is_empty() {
            payload["contentDisabledExts"] = json!(self.settings.disabled_content_formats);
        }
        if progressive {
            payload["progressive"] = json!(true);
            payload["cursor"] = json!(cursor);
            if plan_id > 0 {
                payload["planId"] = json!(plan_id);
            }
        }
        payload
    }

    fn effective_result_limit_for_mode(&self, is_content: bool) -> u64 {
        if is_content {
            if self.settings.max_results == 0 {
                DEFAULT_CONTENT_QUERY_LIMIT
            } else {
                self.settings.max_results.clamp(20, 2000)
            }
        } else if self.settings.max_results == 0 {
            // 传 0 由 C++ SearchPlugin 自动放开至 Everything 级 10,000 条（配 GPUI uniform_list O(1) 虚拟化零卡顿）
            0
        } else {
            self.settings.max_results.clamp(20, DEFAULT_UNLIMITED_QUERY_LIMIT)
        }
    }

    fn stop_active_search(&mut self, cx: &mut Context<Self>) {
        let was_running = self.searching || self.progressive_scan.is_some();
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        self.query_seq = self.query_seq.wrapping_add(1);
        self.searching = false;
        self.service_initializing = false;
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;
        if was_running && is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }
        cx.notify();
    }

    fn schedule_debounced_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        // 计算器与高亮词 0ms 瞬时响应，绝不等待防抖
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        let backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        let delay_ms = resolve_search_debounce_ms(&backend_q, self.category, mode);
        if delay_ms == 0 {
            self.trigger_search(cx);
            return;
        }

        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        let my_debounce = self.debounce_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.debounce_seq == my_debounce {
                    view.trigger_search(cx);
                }
            });
        })
        .detach();
    }

    fn schedule_cancel_self_heal(&mut self, cancelled_seq: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(45))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq == cancelled_seq
                    && view.window_visible
                    && (!view.query.trim().is_empty()
                        || view.folder_scope.is_some()
                        || view.settings.empty_query_show_all)
                {
                    view.trigger_search_internal(None, false, cx);
                }
            });
        })
        .detach();
    }

    fn build_viewport_open_payload(&self, backend_query: &str) -> Value {
        compose_viewport_open_payload(&self.settings, self.query_seq, backend_query)
    }

    fn trigger_search(&mut self, cx: &mut Context<Self>) {
        self.trigger_search_internal(None, false, cx);
    }

    fn trigger_search_internal(
        &mut self,
        retry_started: Option<Instant>,
        silent: bool,
        cx: &mut Context<Self>,
    ) {
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        // 处于显式网页搜索引擎胶囊态时跳过本地文件服务查询，零磁盘/管道开销
        if self.active_web_engine_id.is_some() {
            self.searching = false;
            self.progressive_scan = None;
            self.content_scan_paused = None;
            self.scan_progress = None;
            self.calc_result = None;
            self.error_banner = None;
            cx.notify();
            return;
        }
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let was_running = self.searching || self.progressive_scan.is_some();
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        self.query_seq = self.query_seq.wrapping_add(1);
        let my_seq = self.query_seq;
        if retry_started.is_none() && !silent {
            self.action_notice = None;
        }

        let mut backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        // 显式点选任意文件分类标签（文档/图片/代码/视频/音频/压缩包/文件夹）时始终列出该分类全量文件，
        // 即使关闭「空输入显示全盘文件」也能点击分类即见完整列表
        if backend_q.is_empty()
            && self.folder_scope.is_none()
            && self.category != "all"
            && self.category != "content"
        {
            if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == self.category) {
                if !spec.prefix.is_empty() {
                    backend_q = spec.prefix.to_string();
                }
            }
        }

        let is_content = is_effective_content_search(&backend_q, self.category, mode);
        let empty_browse_enabled =
            backend_q.is_empty() && !is_content && self.settings.empty_query_show_all;
        let next_will_query_service = !backend_q.is_empty() || empty_browse_enabled;

        // 仅在真正清空回经典首页且此前有在途查询时发送显式 search.cancel；
        // 非空或全量浏览新查询交由服务端 issueServerEpoch 原子顶替旧查询，杜绝 detached cancel 竞态误杀！
        if should_dispatch_explicit_cancel_before_query(was_running, !next_will_query_service)
            && retry_started.is_none()
            && is_ipc_connected()
        {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }

        if is_ipc_connected() {
            if !next_will_query_service {
                self.close_active_viewport_session();
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                cx.notify();
                return;
            }

            if !silent {
                self.searching = true;
            }
            if retry_started.is_some() {
                self.service_initializing = true;
                self.error_banner = None;
            }

            let limit = self.effective_result_limit_for_mode(is_content);

            // 1. 0ms 瞬搜快轨：常规非全文、无文件夹限定且长度 >= 2 时并发秒出本地高置信应用/书签
            if !silent
                && !is_content
                && self.folder_scope.is_none()
                && self.category == "all"
                && !has_search_scope_prefix(&q)
                && q.chars().count() >= 2
            {
                let q_slot = self.async_queue.clone();
                let raw_q = q.clone();
                call_rpc(
                    "search",
                    "search.queryLocalInstant",
                    json!({
                        "query": raw_q,
                        "rankingProfile": self.settings.ranking_profile,
                        "resultTypeOrder": self.settings.result_type_order,
                        "disabledResultTypes": self.settings.disabled_result_types,
                        "enableAppsAndCommands": self.settings.enable_apps_and_commands,
                        "includeBookmarks": self.settings.include_bookmarks,
                    }),
                    move |val| {
                        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
                        let hits: Vec<SearchHit> = val
                            .get("results")
                            .and_then(Value::as_array)
                            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
                            .unwrap_or_default();
                        if !hits.is_empty() {
                            Self::push_async(
                                &q_slot,
                                AsyncUiUpdate::LocalInstantResults {
                                    seq: my_seq,
                                    hits,
                                    elapsed_ms,
                                },
                            );
                        }
                    },
                );
            }

            // 2. 主检索引擎路由：全文/混合走渐进流式 search.query；文件名与空输入全盘浏览走全规模自适应虚拟视口 search.openViewport
            if is_content {
                self.close_active_viewport_session();
                self.results.clear();
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                self.progressive_scan = Some(ProgressiveScanState {
                    seq: my_seq,
                    backend_query: backend_q.clone(),
                    mode,
                    cursor: 0,
                    plan_id: 0,
                    total_candidates: 0,
                    accumulated_ms: 0,
                    target_limit: limit as usize,
                    seen_paths: HashSet::new(),
                });
                self.dispatch_progressive_slice(
                    my_seq,
                    backend_q,
                    mode,
                    0,
                    0,
                    limit as usize,
                    cx,
                );
            } else {
                let payload = self.build_viewport_open_payload(&backend_q);
                let q_slot = self.async_queue.clone();
                self.ensure_async_pump(cx);
                call_rpc("search", "search.openViewport", payload, move |val| {
                    Self::handle_viewport_open_rpc_response(val, my_seq, silent, &q_slot);
                });
            }
            cx.notify();
        } else {
            self.viewport.reset();
            let started = Instant::now();
            self.searching = false;
            self.service_initializing = false;
            if q.is_empty() && self.folder_scope.is_none() {
                self.results.clear();
            } else {
                let mut hits = standalone_local_scan(
                    &q,
                    self.folder_scope.as_deref(),
                    self.category,
                    if self.settings.max_results == 0 {
                        1000
                    } else {
                        self.settings.max_results.clamp(20, 2000) as usize
                    },
                );
                sort_hits(
                    &mut hits,
                    &self.settings.sort_field,
                    self.settings.sort_direction,
                    &self.prop_cache,
                );
                self.results = hits;
            }
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
            cx.notify();
        }
    }

    fn handle_viewport_open_rpc_response(
        val: Value,
        seq: u64,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = val
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);
        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };
        let session_id = parse_u64_field(&val, "sessionId");
        let session_mode = val
            .get("sessionMode")
            .and_then(Value::as_str)
            .unwrap_or("sorted_4b")
            .to_string();
        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));
        let pinned_hits: Vec<SearchHit> = val
            .get("pinnedResults")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let first_page: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let total_matched = parse_u64_field(&val, "totalMatched") as usize;
        let effective_total = if total_matched == 0 && !first_page.is_empty() {
            first_page.len()
        } else {
            total_matched
        };

        Self::push_async(
            queue,
            AsyncUiUpdate::ViewportOpened {
                seq,
                session_id,
                session_mode,
                total_matched: effective_total,
                total_indexed,
                pinned_hits,
                first_page,
                elapsed_ms,
                initializing,
                busy,
                error: friendly_err,
                silent,
            },
        );
    }

    fn dispatch_progressive_slice(
        &mut self,
        seq: u64,
        backend_query: String,
        mode: &'static str,
        cursor: u64,
        plan_id: u64,
        remaining_limit: usize,
        cx: &mut Context<Self>,
    ) {
        let payload = self.build_query_payload(
            &backend_query,
            mode,
            remaining_limit.max(1) as u64,
            true,
            cursor,
            plan_id,
        );
        let q_slot = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.query", payload, move |val| {
            Self::handle_query_rpc_response(val, seq, true, false, &q_slot);
        });
    }

    fn handle_query_rpc_response(
        val: Value,
        seq: u64,
        progressive_slice: bool,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = val
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);

        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };

        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));

        // 100% 信任后端分类前缀过滤结果，绝不做会静默丢弃 .wps/.ofd/.vue/.lua 等合法文件的前端二次过滤！
        let hits: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();

        let has_more = val
            .get("hasMore")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let next_cursor = parse_u64_field(&val, "nextCursor");
        let plan_id = parse_u64_field(&val, "planId");
        let total_candidates = parse_u64_field(&val, "totalCandidates");

        Self::push_async(
            queue,
            AsyncUiUpdate::QueryResults {
                seq,
                hits,
                elapsed_ms,
                total_indexed,
                initializing,
                busy,
                error: friendly_err,
                has_more,
                next_cursor,
                plan_id,
                total_candidates,
                progressive_slice,
                silent,
            },
        );
    }

    fn schedule_cold_start_retry(&mut self, retry_seq: u64, cx: &mut Context<Self>) {
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COLD_START_RETRY_INTERVAL_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq != retry_seq {
                    return;
                }
                if started.elapsed() < Duration::from_secs(COLD_START_RETRY_MAX_SECS) {
                    view.trigger_search_internal(Some(started), false, cx);
                } else {
                    view.service_initializing = false;
                    view.searching = false;
                    view.error_banner =
                        Some(i18n::tr_zh_str("全盘索引服务首次建库耗时较长，请稍后重试"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── 搜索历史自动沉淀与操作 ──────────────────────────────────────────────

    fn schedule_auto_record_history(&mut self, cx: &mut Context<Self>) {
        let term = self.query.trim().to_string();
        if !is_recordable_search_query(&term) {
            return;
        }
        self.history_record_seq = self.history_record_seq.wrapping_add(1);
        let ticket = self.history_record_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_HISTORY_AUTO_RECORD_DELAY_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.history_record_seq == ticket && view.query.trim() == term {
                    view.record_search_history(&term, cx);
                }
            });
        })
        .detach();
    }

    fn record_search_history(&mut self, raw_term: &str, cx: &mut Context<Self>) {
        let trimmed = raw_term.trim();
        if !is_recordable_search_query(trimmed) {
            return;
        }
        if self.last_recorded_query.eq_ignore_ascii_case(trimmed) {
            return;
        }
        self.last_recorded_query = trimmed.to_string();
        let lower = trimmed.to_lowercase();
        let prev_count = self
            .search_history
            .iter()
            .find(|h| h.search.to_lowercase() == lower)
            .map(|h| h.search_count)
            .unwrap_or(0);
        self.search_history
            .retain(|h| h.search.to_lowercase() != lower);
        self.search_history.insert(
            0,
            SearchHistoryItem {
                search: trimmed.to_string(),
                search_count: prev_count + 1,
                last_search_date: 0,
            },
        );
        self.search_history.truncate(SEARCH_HISTORY_MAX_ITEMS);

        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.recordSearch",
                json!({ "query": trimmed, "search": trimmed }),
            );
        }
        cx.notify();
    }

    fn remove_history_item(&mut self, term: &str, cx: &mut Context<Self>) {
        let lower = term.trim().to_lowercase();
        self.search_history
            .retain(|h| h.search.trim().to_lowercase() != lower);
        if self.last_recorded_query.to_lowercase() == lower {
            self.last_recorded_query.clear();
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.removeSearchHistory",
                json!({ "search": term, "query": term }),
            );
        }
        cx.notify();
    }

    fn clear_all_history(&mut self, cx: &mut Context<Self>) {
        self.search_history.clear();
        self.last_recorded_query.clear();
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.clearSearchHistory", json!({}));
        }
        self.action_notice = Some(i18n::tr_zh_str("已清空最近搜索历史"));
        cx.notify();
    }

    // ── 固定常用搜索 (Pinned Searches) ───────────────────────────────────────

    fn is_current_search_pinned(&self) -> bool {
        let q = self.query.trim();
        if q.is_empty() && self.folder_scope.is_none() {
            return false;
        }
        self.settings.pinned_searches.iter().any(|p| {
            p.query.eq_ignore_ascii_case(q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        })
    }

    fn toggle_pin_current_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        if q.is_empty() && self.folder_scope.is_none() {
            self.action_notice = Some(i18n::tr_zh_str("请先输入关键词或限定目录后再固定搜索"));
            cx.notify();
            return;
        }
        if let Some(pos) = self.settings.pinned_searches.iter().position(|p| {
            p.query.eq_ignore_ascii_case(&q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        }) {
            let removed = self.settings.pinned_searches.remove(pos);
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已取消固定搜索：{{name}}",
                &[("name", removed.name.as_str())],
            ));
        } else {
            let label = if !q.is_empty() {
                q.clone()
            } else {
                self.folder_scope
                    .as_deref()
                    .map(folder_scope_display_label)
                    .unwrap_or_else(|| i18n::tr_zh_str("常用搜索"))
            };
            let id = format!(
                "pin-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            self.settings.pinned_searches.insert(
                0,
                PinnedSearchItem {
                    id,
                    name: label.clone(),
                    query: q,
                    folder_scope: self.folder_scope.clone(),
                    category: if self.category == "all" {
                        None
                    } else {
                        Some(self.category.to_string())
                    },
                    search_mode: if self.search_mode == "name" {
                        None
                    } else {
                        Some(self.search_mode.to_string())
                    },
                },
            );
            self.settings.pinned_searches.truncate(24);
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已固定常用搜索：{{name}}",
                &[("name", label.as_str())],
            ));
        }
        cx.notify();
    }

    pub(super) fn apply_pinned_search(
        &mut self,
        item: &PinnedSearchItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folder_scope = item.folder_scope.clone();
        self.search_mode = canonical_backend_search_mode(
            item.search_mode.as_deref().unwrap_or("name"),
        );
        self.category = item
            .category
            .as_deref()
            .and_then(|cid| SEARCH_CATEGORIES.iter().find(|c| c.id == cid).map(|c| c.id))
            .unwrap_or("all");
        self.content_sub_scope = None;
        self.query = item.query.clone();
        let q_val = item.query.clone();
        self.query_input.update(cx, |st, cx| {
            st.set_value(q_val, window, cx);
            st.focus(window, cx);
        });
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    pub(super) fn save_settings_patch(&self, patch: Value) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.saveSettings", patch);
        }
    }

    // ── 窗口隐藏/置顶/占位符/导航辅助 ────────────────────────────────────────

    fn dismiss_search_window(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.mark_window_hidden_state(cx);
        // 统一先温和隐藏（保留热 SwapChain 供连续呼出 0ms 瞬弹），超时由 memory_governor 按 SSD 180s / HDD 600s 自动回收；
        // 若用户开启「搜索窗口常驻秒开」，memory_governor 永不销毁。
        hide_own_window_by_title(SEARCH_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.syncSearchState",
                json!({ "visible": false, "hwnd": 0 }),
            );
        }
    }

    fn sync_input_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if let Some(ref scope) = self.folder_scope {
            let dir_lbl = folder_scope_display_label(scope);
            i18n::tr_zh_fmt_str(
                "在「{{dir}}」目录中搜索文件或内容（空输入按退格键退出目录限定）",
                &[("dir", dir_lbl.as_str())],
            )
        } else if self.search_mode == "content" {
            i18n::tr_zh_str("全文内容穿透搜索（支持代码、Office、WPS、PDF 与配置文件）")
        } else if self.search_mode == "both" {
            i18n::tr_zh_str("智能混合搜索（文件名 + 全文正文同步检索）")
        } else {
            let hint = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == self.category)
                .map(|c| c.placeholder_hint)
                .unwrap_or(SEARCH_CATEGORIES[0].placeholder_hint);
            i18n::tr_zh_str(hint)
        };
        self.query_input.update(cx, |st, cx| {
            st.set_placeholder(placeholder, window, cx);
        });
    }

    fn sync_all_input_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_input_placeholder(window, cx);
        self.rename_input
            .update(cx, |st, cx| st.set_placeholder(i18n::tr_zh_str("输入新名称…"), window, cx));
        self.prop_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("过滤 48+ 扩展属性或输入任意 System.* 规范名（如 System.Author）…"),
                window,
                cx,
            );
        });
        self.pin_name_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedNamePlaceholder",
                    "例如：项目设计稿 / 最近日志…",
                    "e.g. Monthly reports, Project docs...",
                ),
                window,
                cx,
            );
        });
        self.pin_query_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedQueryPlaceholder",
                    "例如：*.psd 或 content:合同（可留空）",
                    "e.g. *.psd or content:contract (optional)",
                ),
                window,
                cx,
            );
        });
        self.pin_folder_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedFolderPlaceholder",
                    "例如：D:\\Work（可留空全盘）",
                    "e.g. D:\\Work (leave blank for all drives)",
                ),
                window,
                cx,
            );
        });
        self.custom_fmt_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.formatInputPlaceholder",
                    "逗号或空格批量添加后缀，如 ps1, ch, log2…",
                    "Comma or space separated extensions, e.g. ps1, ch, log2...",
                ),
                window,
                cx,
            );
        });
        self.bm_folder_exclude_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("输入书签文件夹名，如 书签栏/工作 或 Edge:临时"),
                window,
                cx,
            );
        });
        self.excl_folder_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("输入或粘贴目录路径后按回车添加排除，如 D:\\Temp"),
                window,
                cx,
            );
        });
        self.web_eng_name_input.update(cx, |st, cx| {
            st.set_placeholder(i18n::tr_zh_str("例如：NPM / DeepSeek / 内网 Wiki"), window, cx);
        });
        self.web_eng_kw_input
            .update(cx, |st, cx| st.set_placeholder(i18n::tr_zh_str("如 npm / ds"), window, cx));
    }

    fn ordered_categories(&self) -> Vec<CategorySpec> {
        let mut out = Vec::with_capacity(SEARCH_CATEGORIES.len());
        for cid in &self.settings.category_order {
            if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == cid.as_str()) {
                out.push(*spec);
            }
        }
        for spec in SEARCH_CATEGORIES {
            if !out.iter().any(|c| c.id == spec.id) {
                out.push(*spec);
            }
        }
        out
    }

    fn set_search_mode(&mut self, mode: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_mode == mode {
            return;
        }
        self.search_mode = mode;
        self.settings.default_search_mode = mode.to_string();
        self.save_settings_patch(json!({
            "defaultSearchMode": mode,
            "uiPreferences": { "searchMode": mode }
        }));
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    pub(super) fn set_category(
        &mut self,
        cat: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_cat = self.category;
        // 若从「文档」或「代码」直切「全文」，保留子范围（如「全文 · 文档」）
        if cat == "content" {
            if prev_cat == "doc" || prev_cat == "code" {
                self.content_sub_scope = Some(prev_cat);
            } else if prev_cat != "content" {
                self.content_sub_scope = None;
            }
        } else {
            self.content_sub_scope = None;
        }

        // 剥离输入开头的旧分类前缀（避免 `cmd:` 切到 `doc` 时残留 `cmd:`）
        let cleaned = strip_leading_category_prefix(&self.query);
        if cleaned != self.query {
            self.query = cleaned.clone();
            self.query_input.update(cx, |st, cx| {
                st.set_value(cleaned, window, cx);
            });
        }

        self.category = cat;
        self.selected_idx = None;
        if (cat == "app" || cat == "bookmark" || cat == "system") && self.folder_scope.is_some() {
            self.folder_scope = None;
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    fn effective_action_idx(&self) -> Option<usize> {
        if let Some(sel) = self.selected_idx {
            Some(sel)
        } else if self.has_any_rows() {
            Some(0)
        } else {
            None
        }
    }

    fn move_selection_wrapped(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.total_row_count();
        if len == 0 {
            self.selected_idx = None;
            return;
        }
        match self.selected_idx {
            None => {
                let next = if delta >= 0 { 0 } else { len - 1 };
                self.selected_idx = Some(next);
                self.ensure_row_visible_vscroll(next);
                self.list_scroll_handle.scroll_to_item(next);
            }
            Some(0) if delta < 0 => {
                // 在第 0 行按 ↑ 温和退回“无选中态”，此时再次按 Alt+Space 可直接关闭搜索窗
                self.selected_idx = None;
            }
            Some(cur) => {
                let next = ((cur as isize + delta).rem_euclid(len as isize)) as usize;
                self.selected_idx = Some(next);
                self.ensure_row_visible_vscroll(next);
                self.list_scroll_handle.scroll_to_item(next);
            }
        }
        cx.notify();
    }

    fn move_selection_clamped(&mut self, target: usize, cx: &mut Context<Self>) {
        let len = self.total_row_count();
        if len == 0 {
            self.selected_idx = None;
            return;
        }
        let next = target.min(len - 1);
        self.selected_idx = Some(next);
        self.ensure_row_visible_vscroll(next);
        self.list_scroll_handle.scroll_to_item(next);
        cx.notify();
    }

    fn toggle_pinned(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let next = self.pinned;
        apply_local_window_topmost(next);
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.setPinned", json!({ "pinned": next }));
        }
        self.action_notice = Some(if next {
            i18n::tr_zh_str("搜索窗口已置顶")
        } else {
            i18n::tr_zh_str("已取消搜索窗口置顶")
        });
        cx.notify();
    }

    fn toggle_live_refresh(&mut self, cx: &mut Context<Self>) {
        self.settings.live_refresh_enabled = !self.settings.live_refresh_enabled;
        let next = self.settings.live_refresh_enabled;
        if next {
            self.last_index_generation = None;
        }
        self.save_settings_patch(json!({ "liveRefreshEnabled": next }));
        self.action_notice = Some(if next {
            i18n::tr_zh_str("已开启 Live Watch 实时变动监控")
        } else {
            i18n::tr_zh_str("已暂停 Live Watch 实时监控")
        });
        cx.notify();
    }

    fn rebuild_index(&mut self, cx: &mut Context<Self>) {
        if self.rebuilding_index || self.db_stats.rebuild_in_progress {
            self.action_notice = Some(i18n::tr_zh_str("全盘索引正在后台重建中，请稍候…"));
            cx.notify();
            return;
        }
        if !is_ipc_connected() {
            self.action_notice = Some(i18n::tr_zh_str("重建索引需联机主引擎运行"));
            cx.notify();
            return;
        }
        self.rebuilding_index = true;
        self.action_notice = Some(i18n::tr_zh_str("已触发全盘索引后台重建…"));
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.rebuildIndex", json!({}), move |_| {
            Self::push_async(
                &q,
                AsyncUiUpdate::ActionNotice(i18n::tr_zh_str(
                    "全盘索引重建指令已受理，完成后自动刷新",
                )),
            );
        });
        self.fetch_db_stats(cx);
        cx.notify();
    }

    pub(super) fn rebuild_search_index(&mut self, cx: &mut Context<Self>) {
        self.rebuild_index(cx);
    }

    pub(super) fn active_syntax_completion(&self) -> Option<SyntaxCompletionState> {
        if self.syntax_help_open
            || self.history_dropdown_open
            || self.prefs_drawer_open
            || self.pinned_popover_open
            || self.query == self.syntax_completion_dismissed_query
        {
            return None;
        }
        compute_syntax_completions(&self.query)
    }

    pub(super) fn apply_syntax_completion_item(
        &mut self,
        state: &SyntaxCompletionState,
        item: &SyntaxCompletionItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = apply_syntax_completion_to_query(&self.query, state, item);
        self.query = next.clone();
        self.syntax_completion_idx = 0;
        self.syntax_completion_dismissed_query.clear();
        self.selected_idx = None;
        self.query_input.update(cx, |st, cx| {
            st.set_value(next, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    pub(super) fn toggle_excluded_bookmark_browser(&mut self, browser: &str, cx: &mut Context<Self>) {
        let trimmed = browser.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(pos) = self
            .settings
            .excluded_bookmark_browsers
            .iter()
            .position(|b| b.eq_ignore_ascii_case(trimmed))
        {
            self.settings.excluded_bookmark_browsers.remove(pos);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已恢复显示「{{name}}」书签",
                &[("name", trimmed)],
            ));
        } else {
            self.settings.excluded_bookmark_browsers.push(trimmed.to_string());
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已隐藏来自「{{name}}」的书签（可在设置→书签来源恢复）",
                &[("name", trimmed)],
            ));
        }
        self.save_settings_patch(json!({
            "excludedBookmarkBrowsers": self.settings.excluded_bookmark_browsers
        }));
        self.trigger_search(cx);
    }

    pub(super) fn exclude_bookmark_folder_rule(&mut self, rule: String, cx: &mut Context<Self>) {
        let trimmed = rule.trim().trim_matches('/').trim_matches('\\').to_string();
        if trimmed.is_empty() {
            return;
        }
        if !self
            .settings
            .excluded_bookmark_folders
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&trimmed))
        {
            self.settings.excluded_bookmark_folders.push(trimmed.clone());
            self.save_settings_patch(json!({
                "excludedBookmarkFolders": self.settings.excluded_bookmark_folders
            }));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已排除书签文件夹「{{name}}」（可在设置→书签来源恢复）",
                &[("name", trimmed.as_str())],
            ));
            self.trigger_search(cx);
        } else {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "书签文件夹「{{name}}」已在排除列表中",
                &[("name", trimmed.as_str())],
            ));
            cx.notify();
        }
    }

    pub(super) fn add_excluded_bookmark_folder_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.bm_folder_exclude_input.read(cx).value().to_string();
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.bm_folder_exclude_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.exclude_bookmark_folder_rule(trimmed, cx);
    }

    pub(super) fn remove_excluded_bookmark_folder(&mut self, rule: &str, cx: &mut Context<Self>) {
        let before = self.settings.excluded_bookmark_folders.len();
        self.settings
            .excluded_bookmark_folders
            .retain(|x| !x.eq_ignore_ascii_case(rule));
        if self.settings.excluded_bookmark_folders.len() != before {
            self.save_settings_patch(json!({
                "excludedBookmarkFolders": self.settings.excluded_bookmark_folders
            }));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已恢复书签文件夹「{{name}}」",
                &[("name", rule)],
            ));
            self.trigger_search(cx);
        }
    }

    fn apply_syntax_example(
        &mut self,
        syntax: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syntax_help_open = false;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.selected_idx = None;
        self.query = syntax.to_string();
        let val = syntax.to_string();
        self.query_input.update(cx, |st, cx| {
            st.set_value(val, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    /// 3 态列头点击排序：默认方向 -> 反向 -> 恢复相关度默认排序
    pub(super) fn cycle_column_sort(&mut self, field: &str, cx: &mut Context<Self>) {
        let canonical = canonical_sort_field(field);
        if canonical == "relevance" {
            self.reset_sort_to_relevance(cx);
            return;
        }
        let default_dir = default_sort_direction_for_field(&canonical);
        if self.settings.sort_field == canonical {
            if self.settings.sort_direction == default_dir {
                self.settings.sort_direction = if default_dir == "desc" { "asc" } else { "desc" };
            } else {
                // 第 3 次点击恢复默认相关度排序！
                self.reset_sort_to_relevance(cx);
                return;
            }
        } else {
            self.settings.sort_field = canonical;
            self.settings.sort_direction = default_dir;
        }
        self.apply_sort_change(cx);
    }

    pub(super) fn reset_sort_to_relevance(&mut self, cx: &mut Context<Self>) {
        if self.settings.sort_field == "relevance" {
            return;
        }
        self.settings.sort_field = "relevance".into();
        self.settings.sort_direction = "desc";
        self.apply_sort_change(cx);
    }

    fn apply_sort_change(&mut self, cx: &mut Context<Self>) {
        self.save_settings_patch(json!({
            "uiPreferences": {
                "sortField": self.settings.sort_field,
                "sortDirection": self.settings.sort_direction,
            }
        }));
        if self.viewport.active
            && self.viewport.session_id != 0
            && is_ipc_connected()
            && is_server_sortable_field(&self.settings.sort_field)
        {
            // 服务端全量全局排序（对全部几百万/千万条记录排序，而非仅排本地缓存页）
            self.trigger_search(cx);
            return;
        }
        if self.viewport.active && self.viewport.session_id == 0 {
            if let Some(page0) = self.viewport.pages.get_mut(&0) {
                sort_hits(
                    page0,
                    &self.settings.sort_field,
                    self.settings.sort_direction,
                    &self.prop_cache,
                );
            }
        } else {
            sort_hits(
                &mut self.results,
                &self.settings.sort_field,
                self.settings.sort_direction,
                &self.prop_cache,
            );
        }
        self.selected_idx = None;
        self.vscroll_row_pos = 0.0;
        self.var_vscroll_px = 0.0;
        cx.notify();
    }

    pub(super) fn set_density(&mut self, density: &'static str, cx: &mut Context<Self>) {
        self.settings.density = density;
        self.save_settings_patch(json!({
            "uiPreferences": { "density": density }
        }));
        cx.notify();
    }

    pub(super) fn toggle_window_maximize(&mut self, cx: &mut Context<Self>) {
        // 严格采用异步 ShowWindowAsync，绝不在持 AppCell 锁栈内同步触发 WM_SIZE 导致 SwapChain 变形！
        let now_max = toggle_own_window_maximized(SEARCH_WINDOW_TITLE);
        self.action_notice = Some(if now_max {
            i18n::tr_zh_str("已铺满当前显示器工作区 (再按 F11 还原)")
        } else {
            i18n::tr_zh_str("已还原搜索窗口尺寸")
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            save_search_window_placement(SEARCH_WINDOW_TITLE);
            let _ = weak.update(cx, |_this, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// 异步重置搜索窗口尺寸与位置至当前显示器自适应黄金比例（避免同步 SetWindowPos 重入吞 WM_SIZE）
    pub(super) fn reset_search_window_placement_async(&mut self, cx: &mut Context<Self>) {
        self.action_notice = Some(i18n::tr_zh_str("已重置为当前显示器自适应舒适尺寸并居中"));
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            crate::window_shell::reset_search_window_placement(SEARCH_WINDOW_TITLE);
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = weak.update(cx, |_this, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    pub(super) fn add_excluded_folder_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.excl_folder_input.read(cx).value().to_string();
        let clean = raw
            .trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/'])
            .to_string();
        if clean.is_empty() {
            return;
        }
        if self.settings.custom_excluded_paths.len() >= super::search_view::search_overlays::EXCLUDED_PATHS_MAX_ITEMS {
            let max_s = EXCLUDED_PATHS_MAX_ITEMS.to_string();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已达到自定义排除目录上限 ({{max}} 条)",
                &[("max", max_s.as_str())],
            ));
            cx.notify();
            return;
        }
        if !self
            .settings
            .custom_excluded_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&clean))
        {
            self.settings.custom_excluded_paths.push(clean.clone());
            self.save_settings_patch(json!({
                "customExcludedPaths": self.settings.custom_excluded_paths
            }));
            self.excl_folder_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已添加排除目录：{{path}}",
                &[("path", clean.as_str())],
            ));
            self.trigger_search(cx);
        } else {
            self.excl_folder_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.action_notice = Some(i18n::tr_zh_str("该目录已在排除列表中"));
            cx.notify();
        }
    }

    pub(super) fn toggle_content_format_category(
        &mut self,
        exts: &[&str],
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        if enable {
            self.settings.disabled_content_formats.retain(|d| {
                !exts.iter().any(|e| d.eq_ignore_ascii_case(e))
            });
        } else {
            for &ext in exts {
                if !self
                    .settings
                    .disabled_content_formats
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(ext))
                {
                    self.settings.disabled_content_formats.push(ext.to_string());
                }
            }
        }
        self.save_settings_patch(json!({
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "disabledContentFormats": self.settings.disabled_content_formats
            }
        }));
        cx.notify();
    }

    pub(super) fn apply_name_path_width_preset(
        &mut self,
        name_w: f32,
        path_w: f32,
        cx: &mut Context<Self>,
    ) {
        self.columns_config
            .set_col_width(TableColId::Builtin(search_table::SearchColumn::Name), name_w);
        self.columns_config
            .set_col_width(TableColId::Builtin(search_table::SearchColumn::Path), path_w);
        self.columns_config.save_to_default_path();
        cx.notify();
    }

    pub(super) fn select_all_drives(&mut self, cx: &mut Context<Self>) {
        self.settings.enabled_drives.clear();
        self.save_settings_patch(json!({ "enabledDrives": "" }));
        self.trigger_search(cx);
    }

    pub(super) fn deselect_all_drives_except_first(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.drives.first() {
            self.settings.enabled_drives = vec![first.letter.clone()];
            let csv = self.settings.enabled_drives.join(",");
            self.save_settings_patch(json!({ "enabledDrives": csv }));
            self.trigger_search(cx);
        }
    }

    pub(super) fn resume_paused_content_scan(&mut self, cx: &mut Context<Self>) {
        let Some(paused) = self.content_scan_paused.take() else {
            return;
        };
        let Some(ref mut ps) = self.progressive_scan else {
            cx.notify();
            return;
        };
        ps.accumulated_ms = 0;
        ps.cursor = paused.next_cursor as u64;
        if paused.plan_id > 0 {
            ps.plan_id = paused.plan_id;
        }
        let seq = ps.seq;
        let bq = ps.backend_query.clone();
        let mode = ps.mode;
        let cursor = ps.cursor;
        let plan_id = ps.plan_id;
        let remaining = ps.target_limit.saturating_sub(self.results.len()).max(1);
        self.searching = true;
        self.dispatch_progressive_slice(seq, bq, mode, cursor, plan_id, remaining, cx);
        cx.notify();
    }

    pub(super) fn undo_last_excluded_folder(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.last_excluded_undo_path.take() else {
            return;
        };
        self.remove_excluded_folder(&path, cx);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已撤销排除目录：{{path}}",
            &[("path", path.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn remove_excluded_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let before = self.settings.custom_excluded_paths.len();
        self.settings
            .custom_excluded_paths
            .retain(|p| !p.eq_ignore_ascii_case(path));
        if self.settings.custom_excluded_paths.len() != before {
            self.save_settings_patch(json!({
                "customExcludedPaths": self.settings.custom_excluded_paths
            }));
            self.trigger_search(cx);
        }
    }

    pub(super) fn toggle_content_format(&mut self, ext: &str, cx: &mut Context<Self>) {
        let low = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if low.is_empty() {
            return;
        }
        if let Some(pos) = self
            .settings
            .disabled_content_formats
            .iter()
            .position(|e| e.eq_ignore_ascii_case(&low))
        {
            self.settings.disabled_content_formats.remove(pos);
        } else {
            self.settings.disabled_content_formats.push(low);
        }
        self.save_settings_patch(json!({
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "disabledContentFormats": self.settings.disabled_content_formats
            }
        }));
        cx.notify();
    }

    pub(super) fn add_custom_content_format_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.custom_fmt_input.read(cx).value().to_string();
        let (added, disabled_changed) = add_custom_content_formats(
            &mut self.settings.custom_content_formats,
            &mut self.settings.disabled_content_formats,
            &raw,
        );
        if added > 0 || disabled_changed {
            self.custom_fmt_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.save_settings_patch(json!({
                "customContentFormats": self.settings.custom_content_formats,
                "disabledContentFormats": self.settings.disabled_content_formats,
                "uiPreferences": {
                    "customContentFormats": self.settings.custom_content_formats,
                    "disabledContentFormats": self.settings.disabled_content_formats,
                }
            }));
            if added > 0 {
                let added_s = added.to_string();
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已添加 {{count}} 个自定义全文检索后缀",
                    &[("count", added_s.as_str())],
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn remove_custom_content_format(&mut self, ext: &str, cx: &mut Context<Self>) {
        remove_custom_content_format_entry(
            &mut self.settings.custom_content_formats,
            &mut self.settings.disabled_content_formats,
            ext,
        );
        self.save_settings_patch(json!({
            "customContentFormats": self.settings.custom_content_formats,
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "customContentFormats": self.settings.custom_content_formats,
                "disabledContentFormats": self.settings.disabled_content_formats,
            }
        }));
        cx.notify();
    }

    pub(super) fn reset_all_view_preferences(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_mode = "name";
        self.settings.default_search_mode = "name".into();
        self.settings.ranking_profile = "balanced_frecency".into();
        self.settings.result_type_order = default_result_type_order();
        self.settings.disabled_result_types.clear();
        self.settings.density = "standard";
        self.settings.icon_style = "native".into();
        self.settings.empty_query_show_all = true;
        self.settings.show_inline_snippets = true;
        self.settings.show_pinned_on_empty = false;
        self.settings.show_history_on_empty = false;
        self.settings.exclude_git_and_modules = true;
        self.settings.exclude_hidden = false;
        self.settings.exclude_system = false;
        self.settings.pinyin_enabled = true;
        self.settings.case_sensitive = false;
        self.settings.match_path = false;
        self.settings.auto_scope_active_folder = false;
        self.settings.hide_on_open = false;
        self.settings.enable_apps_and_commands = true;
        self.settings.include_bookmarks = true;
        self.settings.web_search.enabled = true;
        self.settings.web_search.show_in_results = true;
        self.settings.enabled_drives.clear();
        self.settings.sort_field = "relevance".into();
        self.settings.sort_direction = "desc";
        self.columns_config.reset_to_default();
        self.columns_config.save_to_default_path();
        self.reset_category_order(cx);
        self.save_settings_patch(json!({
            "defaultSearchMode": "name",
            "rankingProfile": "balanced_frecency",
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": [],
            "iconStyle": "native",
            "excludeHidden": false,
            "excludeSystem": false,
            "pinyinEnabled": true,
            "caseSensitive": false,
            "matchPath": false,
            "autoScopeActiveFolder": false,
            "hideOnOpen": false,
            "enableAppsAndCommands": true,
            "includeBookmarks": true,
            "webSearch": self.settings.web_search.to_json(),
            "enabledDrives": "",
            "uiPreferences": {
                "searchMode": "name",
                "density": "standard",
                "emptyQueryShowAll": true,
                "showInlineSnippets": true,
                "showPinnedOnEmpty": false,
                "showHistoryOnEmpty": false,
                "excludeGitAndModules": true,
                "sortField": "relevance",
                "sortDirection": "desc",
            }
        }));
        self.sync_input_placeholder(window, cx);
        self.action_notice = Some(i18n::tr_zh_str(
            "已恢复全部视图、列布局与检索偏好至出厂默认",
        ));
        self.trigger_search(cx);
    }

    pub(super) fn toggle_drive_filter(&mut self, letter: &str, cx: &mut Context<Self>) {
        let all_drives: Vec<String> = self.drives.iter().map(|d| d.letter.clone()).collect();
        match toggle_drive_selection(&self.settings.enabled_drives, &all_drives, letter) {
            Ok(next) => {
                self.settings.enabled_drives = next;
                let drives_csv = self.settings.enabled_drives.join(",");
                self.save_settings_patch(json!({ "enabledDrives": drives_csv }));
                self.trigger_search(cx);
            }
            Err(notice) => {
                self.action_notice = Some(i18n::tr_zh_str(notice));
                cx.notify();
            }
        }
    }

    // ── 核心文件操作（15 项右键能力 + CSV 导出 + 重命名）────────────────────

    fn copy_text(&mut self, text: String, notice: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.action_notice = Some(notice);
        cx.notify();
    }

    fn copy_calc_result(&mut self, copy_equation: bool, cx: &mut Context<Self>) -> bool {
        let Some(calc) = self.calc_result.clone() else {
            return false;
        };
        let (val, note, badge) = if copy_equation {
            (
                calc.equation_text.clone(),
                i18n::tr_zh_fmt_str(
                    "已复制完整等式：{{eq}}",
                    &[("eq", calc.equation_text.as_str())],
                ),
                i18n::tr_zh_str("已复制等式"),
            )
        } else {
            (
                calc.copy_value.clone(),
                i18n::tr_zh_fmt_str(
                    "已复制计算结果：{{val}}",
                    &[("val", calc.display_value.as_str())],
                ),
                i18n::tr_zh_str("已复制"),
            )
        };
        cx.write_to_clipboard(ClipboardItem::new_string(val));
        self.calc_copied_until = Some(Instant::now() + Duration::from_millis(1800));
        self.calc_copied_label = Some(badge);
        self.action_notice = Some(note);
        self.ensure_async_pump(cx);
        cx.notify();
        true
    }

    fn handle_enter_primary(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 显式搜索引擎胶囊态（如 `bi ` / `g ` / `bd `）：按 Enter 立即在浏览器中打开对应搜索
        if let Some(eid) = self.active_web_engine_id.clone() {
            let q = self.query.clone();
            self.open_web_search_with_engine(Some(&eid), &q, window, cx);
            return;
        }
        if shift && self.calc_result.is_some() {
            self.copy_calc_result(true, cx);
            return;
        }
        if shift && self.settings.web_search.enabled && !self.query.trim().is_empty() {
            let q = self.query.clone();
            self.open_web_search_with_engine(None, &q, window, cx);
            return;
        }
        if let Some(calc) = &self.calc_result {
            if calc.explicit_equals {
                self.copy_calc_result(false, cx);
                return;
            }
        }
        if self.has_any_rows() {
            self.open_selected(false, window, cx);
            return;
        }
        if self.calc_result.is_some() {
            self.copy_calc_result(false, cx);
            return;
        }
        // 0 命中时，按需一次性切至「全文」分类穿透正文（绝不篡改持久化的默认检索模式！）
        let q = self.query.trim().to_string();
        if !q.is_empty()
            && !self.searching
            && !is_effective_content_search(&q, self.category, self.search_mode)
            && !is_local_only_prefix_query(&q, self.category)
        {
            self.action_notice =
                Some(i18n::tr_zh_str("文件名未命中，已按需切入「全文」穿透检索…"));
            self.set_category("content", window, cx);
        }
    }

    fn maybe_hide_after_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.hide_on_open && !self.pinned {
            self.dismiss_search_window(window, cx);
        }
    }

    fn open_hit(
        &mut self,
        hit: SearchHit,
        reveal_in_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let q_snap = self.query.clone();
        self.record_search_history(&q_snap, cx);
        for item in &mut self.results {
            if item.path == hit.path {
                item.run_count = item.run_count.saturating_add(1);
                break;
            }
        }
        self.viewport.update_path_in_cache(&hit.path, |item| {
            item.run_count = item.run_count.saturating_add(1);
        });

        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            let method = if reveal_in_folder {
                "search.openFolder"
            } else {
                "search.openFile"
            };
            call_rpc_fire_and_forget(
                "search",
                method,
                json!({
                    "path": hit.path,
                    "filepath": hit.path,
                    "resultType": hit.result_type,
                }),
            );
            self.action_notice = Some(if reveal_in_folder {
                i18n::tr_zh_fmt_str("已在资源管理器定位：{{name}}", &[("name", hit.name.as_str())])
            } else {
                i18n::tr_zh_fmt_str("已打开：{{name}}", &[("name", hit.name.as_str())])
            });
            self.maybe_hide_after_open(window, cx);
            cx.notify();
            return;
        }

        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已在资源管理器定位：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        }
        self.maybe_hide_after_open(window, cx);
        cx.notify();
    }

    fn open_selected(&mut self, reveal_in_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit(hit, reveal_in_folder, window, cx);
    }

    fn copy_hit_path(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        let text = if hit.result_type == "command" {
            hit.command_hint
                .clone()
                .unwrap_or_else(|| hit.path.clone())
        } else {
            hit.path.clone()
        };
        let label = match hit.result_type.as_str() {
            "bookmark" => i18n::tr_zh_str("已复制书签链接到剪贴板"),
            "command" => i18n::tr_zh_str("已复制系统命令到剪贴板"),
            _ => i18n::tr_zh_str("已复制完整路径到剪贴板"),
        };
        self.copy_text(text, label, cx);
    }

    fn copy_selected_path(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.copy_hit_path(&hit, cx);
    }

    fn copy_hit_file_entity(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.result_type == "bookmark" || hit.result_type == "command" || !is_ipc_connected() {
            self.copy_hit_path(hit, cx);
            return;
        }
        call_rpc_fire_and_forget(
            "search",
            "search.copyFile",
            json!({ "path": hit.path, "filepath": hit.path }),
        );
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已复制文件实体：{{name}}",
            &[("name", hit.name.as_str())],
        ));
        cx.notify();
    }

    fn copy_selected_file_entity(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.copy_hit_file_entity(&hit, cx);
    }

    fn quick_look_hit(&mut self, hit: &SearchHit, toggle: bool, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            let payload = if toggle {
                json!({ "path": hit.path })
            } else {
                json!({ "path": hit.path, "toggle": false })
            };
            call_rpc_fire_and_forget("search", "search.quickLook", payload);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已唤起 QuickLook 预览：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("QuickLook 预览需联机主引擎运行"));
        }
        cx.notify();
    }

    fn quick_look_selected(&mut self, toggle: bool, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.quick_look_hit(&hit, toggle, cx);
    }

    fn open_hit_as_admin(&mut self, hit: SearchHit, window: &mut Window, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            call_rpc_fire_and_forget(
                "search",
                "search.openFileAsAdmin",
                json!({ "path": hit.path, "filepath": hit.path, "resultType": hit.result_type }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已请求以管理员运行：{{name}}",
                &[("name", hit.name.as_str())],
            ));
            self.maybe_hide_after_open(window, cx);
        } else {
            self.action_notice = Some(i18n::tr_zh_str("管理员运行需联机主引擎执行"));
        }
        cx.notify();
    }

    fn open_selected_as_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit_as_admin(hit, window, cx);
    }

    fn open_hit_with_notepad(
        &mut self,
        hit: SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            call_rpc_fire_and_forget(
                "search",
                "search.openWithNotepad",
                json!({ "path": hit.path, "filepath": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已用记事本打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
            self.maybe_hide_after_open(window, cx);
        } else {
            let _ = std::process::Command::new("notepad.exe")
                .arg(&hit.path)
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已用记事本打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        }
        cx.notify();
    }

    fn open_selected_with_notepad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit_with_notepad(hit, window, cx);
    }

    fn show_hit_properties(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.showFileProperties",
                json!({ "path": hit.path, "filepath": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开属性窗口：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("查看文件属性需联机主引擎运行"));
        }
        cx.notify();
    }

    fn show_selected_properties(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.show_hit_properties(&hit, cx);
    }

    fn open_hit_file_locksmith(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "system.openFileLocksmith",
                json!({ "path": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开文件占用诊断：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("文件占用解锁需联机主引擎运行"));
        }
        cx.notify();
    }

    fn show_hit_shell_context_menu(
        &mut self,
        hit: &SearchHit,
        extended: bool,
        cx: &mut Context<Self>,
    ) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.showShellContextMenu",
                json!({
                    "path": hit.path,
                    "filepath": hit.path,
                    "x": -1,
                    "y": -1,
                    "extended": extended,
                }),
            );
        } else {
            self.action_notice = Some(i18n::tr_zh_str("Windows 原生右键菜单需联机主引擎运行"));
            cx.notify();
        }
    }

    fn exclude_hit_folder(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        let raw_dir = if hit.is_dir {
            hit.path.as_str()
        } else {
            hit.parent_dir.as_str()
        };
        let Some(folder) = normalize_folder_scope_path(raw_dir) else {
            return;
        };
        if self
            .settings
            .custom_excluded_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&folder))
        {
            self.action_notice = Some(i18n::tr_zh_str("该目录已在自定义排除列表中"));
            cx.notify();
            return;
        }
        self.settings.custom_excluded_paths.push(folder.clone());
        self.save_settings_patch(json!({
            "customExcludedPaths": self.settings.custom_excluded_paths
        }));
        let prefix_lower = if folder.ends_with('\\') {
            folder.to_lowercase()
        } else {
            format!("{}\\", folder.to_lowercase())
        };
        let exact_lower = folder.to_lowercase();
        self.results.retain(|item| {
            let norm = item.path.replace('/', "\\").to_lowercase();
            norm != exact_lower && !norm.starts_with(&prefix_lower)
        });
        if let Some(sel) = self.selected_idx {
            if sel >= self.total_row_count() {
                self.selected_idx = None;
            }
        }
        self.last_excluded_undo_path = Some(folder.clone());
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已从搜索中排除目录：{{path}}",
            &[("path", folder.as_str())],
        ));
        if self.viewport.active {
            self.trigger_search_internal(None, true, cx);
        } else {
            cx.notify();
        }
    }

    fn pin_hit_image(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.is_dir || !is_pinnable_image_name(&hit.name) {
            self.action_notice = Some(i18n::tr_zh_str("仅图片文件支持一键桌面贴图"));
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "capture.pinImageFile",
                json!({ "path": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已将图片贴至桌面：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("一键贴图需联机主引擎运行"));
        }
        cx.notify();
    }

    fn pin_selected_image(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.pin_hit_image(&hit, cx);
    }

    fn start_rename_hit(&mut self, hit: SearchHit, window: &mut Window, cx: &mut Context<Self>) {
        if hit.result_type != "file" {
            self.action_notice = Some(i18n::tr_zh_str("仅磁盘文件或文件夹支持重命名"));
            cx.notify();
            return;
        }
        self.context_menu = None;
        let orig_name = hit.name.clone();
        // 对齐资源管理器 F2 体验：文件仅选中主文件名（不含后缀），文件夹全选
        let stem_end = if !hit.is_dir {
            orig_name
                .rfind('.')
                .filter(|&dot| dot > 0)
                .unwrap_or(orig_name.len())
        } else {
            orig_name.len()
        };
        self.rename_modal = Some(RenameModalState { hit });
        self.rename_input.update(cx, |st, cx| {
            st.set_value(orig_name, window, cx);
            st.focus(window, cx);
            if stem_end > 0 {
                st.set_selections(vec![(0..stem_end, false)], cx);
            }
        });
        cx.notify();
    }

    fn start_rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.start_rename_hit(hit, window, cx);
    }

    fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.rename_modal.clone() else {
            return;
        };
        let new_name = self.rename_input.read(cx).value().trim().to_string();
        if new_name.is_empty() || new_name == modal.hit.name {
            self.rename_modal = None;
            self.query_input.update(cx, |st, cx| st.focus(window, cx));
            cx.notify();
            return;
        }
        if new_name
            .chars()
            .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        {
            self.action_notice = Some(i18n::tr_zh_str("文件名不能包含 \\ / : * ? \" < > |"));
            cx.notify();
            return;
        }
        self.rename_modal = None;
        self.query_input.update(cx, |st, cx| st.focus(window, cx));

        let old_path = modal.hit.path.clone();
        if is_ipc_connected() {
            let q = self.async_queue.clone();
            let nn_clone = new_name.clone();
            self.ensure_async_pump(cx);
            call_rpc(
                "search",
                "search.renamePath",
                json!({
                    "oldPath": old_path,
                    "path": old_path,
                    "newName": new_name,
                }),
                move |val| {
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let new_path = val
                        .get("newPath")
                        .and_then(Value::as_str)
                        .map(String::from);
                    let err = val.get("error").and_then(Value::as_str).map(String::from);
                    Self::push_async(
                        &q,
                        AsyncUiUpdate::RenameFinished {
                            old_path,
                            ok,
                            new_path,
                            new_name: nn_clone,
                            error: err,
                        },
                    );
                },
            );
        } else {
            let pb = PathBuf::from(&old_path);
            if let Some(parent) = pb.parent() {
                let target = parent.join(&new_name);
                match std::fs::rename(&pb, &target) {
                    Ok(()) => {
                        let np = target.to_string_lossy().to_string();
                        for hit in &mut self.results {
                            if hit.path == old_path {
                                hit.name = new_name.clone();
                                hit.path = np;
                                break;
                            }
                        }
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已重命名为：{{name}}",
                            &[("name", new_name.as_str())],
                        ));
                    }
                    Err(e) => {
                        let err_s = e.to_string();
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "重命名失败：{{detail}}",
                            &[("detail", err_s.as_str())],
                        ));
                    }
                }
            }
        }
        cx.notify();
    }

    fn export_results_csv(&mut self, cx: &mut Context<Self>) {
        let export_hits: Vec<SearchHit> = if self.viewport.active {
            self.viewport.collect_sample_hits(10_000)
        } else {
            self.results.clone()
        };
        if export_hits.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("当前没有可导出的搜索结果"));
            cx.notify();
            return;
        }
        let base_dir = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("Tools3000")
            .join("exports");
        if let Err(e) = std::fs::create_dir_all(&base_dir) {
            let err_s = e.to_string();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "创建导出目录失败：{{detail}}",
                &[("detail", err_s.as_str())],
            ));
            cx.notify();
            return;
        }
        let ts = current_local_timestamp_compact();
        let file_path = base_dir.join(format!("Tools3000_Search_Export_{ts}.csv"));
        let csv_data = build_results_csv_utf8_bom(
            &export_hits,
            &self.columns_config.visible,
            &self.prop_cache,
        );
        match std::fs::write(&file_path, csv_data.as_bytes()) {
            Ok(()) => {
                let path_str = file_path.to_string_lossy().to_string();
                let count = export_hits.len();
                let total = self.total_row_count();
                if is_ipc_connected() {
                    call_rpc_fire_and_forget(
                        "search",
                        "search.openFolder",
                        json!({ "path": path_str, "filepath": path_str }),
                    );
                } else {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(format!("/select,{path_str}"))
                        .spawn();
                }
                let count_s = count.to_string();
                let total_s = format_thousands_u64(total as u64);
                self.action_notice = Some(if total > count {
                    i18n::tr_zh_fmt_str(
                        "已导出当前已载入的 {{count}} 条结果（共 {{total}} 项）至 CSV 并定位目录",
                        &[("count", count_s.as_str()), ("total", total_s.as_str())],
                    )
                } else {
                    i18n::tr_zh_fmt_str(
                        "已导出 {{count}} 条结果至 CSV 并定位目录",
                        &[("count", count_s.as_str())],
                    )
                });
            }
            Err(e) => {
                let err_s = e.to_string();
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "导出 CSV 失败：{{detail}}",
                    &[("detail", err_s.as_str())],
                ));
            }
        }
        cx.notify();
    }

    fn open_context_menu_for_hit(
        &mut self,
        idx: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.selected_idx = Some(idx);
        self.context_menu_active_idx = 0;
        // Shift+右键 直呼 Windows 原生 Shell 右键菜单
        if ev.modifiers.shift && (hit.result_type == "file" || hit.result_type == "app") {
            self.context_menu = None;
            self.show_hit_shell_context_menu(&hit, true, cx);
            cx.notify();
            return;
        }
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let raw_x: f32 = ev.position.x.into();
        let raw_y: f32 = ev.position.y.into();
        let menu_w = 268.0f32;
        let menu_h = 420.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);
        self.history_dropdown_open = false;
        self.column_menu = None;
        self.context_menu = Some(ContextMenuState {
            x: clamped_x,
            y: clamped_y,
            hit,
        });
        cx.notify();
    }

    // ── 全量快捷键拦截分发器 ─────────────────────────────────────────────────

    fn handle_intercepted_keystroke(
        &mut self,
        key: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // 0. 绝对兜底防御：任何 Alt+Space（连按/长按残余或独立模式直达）绝不允许作为空格字符落入搜索输入框！
        if alt && !ctrl && !shift && !platform && (key.eq_ignore_ascii_case("space") || key == " ")
        {
            return true;
        }

        let query_focused = self.query_input.read(cx).focus_handle(cx).is_focused(window);

        // 1. Escape 最高优先级逐层退栈（覆盖所有模态窗、拖拽、右键菜单、抽屉与芯片）
        if should_dismiss_on_escape(key, ctrl, alt, platform) {
            if self.vscroll_drag.is_some() || self.hscroll_drag.is_some() {
                self.finish_vscroll_drag(cx);
                self.finish_hscroll_drag(cx);
                return true;
            }
            if self.property_picker_modal.is_some() {
                self.property_picker_modal = None;
                cx.notify();
                return true;
            }
            if self.column_manager_modal.is_some() {
                self.column_manager_modal = None;
                cx.notify();
                return true;
            }
            if self.pinned_editor_modal.is_some() {
                self.pinned_editor_modal = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.pinned_popover_open {
                self.pinned_popover_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_reorder_drag.is_some() {
                self.cancel_column_reorder(cx);
                return true;
            }
            if self.cat_reorder_drag.is_some() {
                self.cancel_category_drag(cx);
                return true;
            }
            if self.result_order_drag.is_some() {
                self.cancel_result_order_drag(cx);
                return true;
            }
            if self.cat_context_menu.is_some() {
                self.cat_context_menu = None;
                cx.notify();
                return true;
            }
            if self.web_quick_picker_open {
                self.web_quick_picker_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.web_engine_editor.is_some() {
                self.web_engine_editor = None;
                cx.notify();
                return true;
            }
            if self.prefs_drawer_open {
                self.prefs_drawer_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.syntax_help_open {
                self.syntax_help_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.history_dropdown_open {
                self.history_dropdown_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_resize_drag.is_some() {
                self.column_resize_drag = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_menu.is_some() {
                self.column_menu = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.context_menu.is_some() {
                self.context_menu = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.rename_modal.is_some() {
                self.rename_modal = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.active_syntax_completion().is_some() {
                self.syntax_completion_dismissed_query = self.query.clone();
                cx.notify();
                return true;
            }
            if !self.query.is_empty() {
                self.query.clear();
                self.selected_idx = None;
                self.query_input.update(cx, |st, cx| {
                    st.set_value(String::new(), window, cx);
                    st.focus(window, cx);
                });
                self.trigger_search(cx);
                return true;
            }
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.category != "all" {
                self.set_category("all", window, cx);
                return true;
            }
            if self.folder_scope.is_some() {
                self.apply_folder_scope(None, window, cx);
                return true;
            }
            self.dismiss_search_window(window, cx);
            return true;
        }

        // 模态弹窗打开时屏蔽主列表快捷键（Esc 已在上方处理）
        if self.rename_modal.is_some()
            || self.column_manager_modal.is_some()
            || self.property_picker_modal.is_some()
            || self.pinned_editor_modal.is_some()
        {
            return false;
        }

        // F11 切换工作区铺满最大化 / 还原并记住窗口状态
        if !ctrl && !alt && !shift && !platform && key.eq_ignore_ascii_case("f11") {
            self.toggle_window_maximize(cx);
            return true;
        }

        // 历史下拉键盘导航（↑/↓ 选择，Enter 应用并重置分类）
        if self.history_dropdown_open {
            let filtered = self.filtered_history_items();
            if !filtered.is_empty() && !ctrl && !alt && !shift {
                if key.eq_ignore_ascii_case("down") {
                    self.history_active_idx = (self.history_active_idx + 1) % filtered.len();
                    cx.notify();
                    return true;
                } else if key.eq_ignore_ascii_case("up") {
                    self.history_active_idx = if self.history_active_idx == 0 {
                        filtered.len() - 1
                    } else {
                        self.history_active_idx - 1
                    };
                    cx.notify();
                    return true;
                } else if key.eq_ignore_ascii_case("enter") {
                    let chosen = filtered[self.history_active_idx.min(filtered.len() - 1)]
                        .search
                        .clone();
                    self.category = "all";
                    self.content_sub_scope = None;
                    self.apply_syntax_example(&chosen, window, cx);
                    return true;
                }
            }
        }

        // 2. Alt+Down / Ctrl+H 历史下拉切换
        if (alt && !ctrl && !shift && key.eq_ignore_ascii_case("down"))
            || (ctrl && !alt && !shift && key.eq_ignore_ascii_case("h"))
        {
            self.history_dropdown_open = !self.history_dropdown_open;
            self.history_active_idx = 0;
            if self.history_dropdown_open {
                self.prefs_drawer_open = false;
                self.syntax_help_open = false;
                self.pinned_popover_open = false;
                self.context_menu = None;
                self.column_menu = None;
                self.fetch_search_history(cx);
            }
            cx.notify();
            return true;
        }

        // 右键菜单、列选择菜单、固定浮卡或抽屉打开时屏蔽后台列表热键穿透
        if self.context_menu.is_some()
            || self.column_menu.is_some()
            || self.cat_context_menu.is_some()
            || self.pinned_popover_open
            || self.prefs_drawer_open
            || self.syntax_help_open
        {
            return false;
        }

        // 3. 光标位于输入框位置 0（且无选区）按 Backspace 清除作用域芯片（分类 -> 目录）
        if key.eq_ignore_ascii_case("backspace")
            && !ctrl
            && !alt
            && !shift
            && query_focused
            && {
                let st = self.query_input.read(cx);
                st.cursor() == 0 && st.selected_range().is_empty()
            }
        {
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.category != "all" {
                self.set_category("all", window, cx);
                return true;
            }
            if self.folder_scope.is_some() {
                self.apply_folder_scope(None, window, cx);
                return true;
            }
        }

        // 3b. Ctrl+Shift+D / N / S 快速按修改日期 / 名称 / 大小排序
        if ctrl && shift && !alt && !platform {
            if key.eq_ignore_ascii_case("d") {
                self.cycle_column_sort("modified", cx);
                return true;
            }
            if key.eq_ignore_ascii_case("n") {
                self.cycle_column_sort("name", cx);
                return true;
            }
            if key.eq_ignore_ascii_case("s") {
                self.cycle_column_sort("size", cx);
                return true;
            }
        }

        // 3c. Shift+F10 / ContextMenu 键盘呼出选中行右键菜单
        if ((shift && !ctrl && !alt && key.eq_ignore_ascii_case("f10"))
            || key.eq_ignore_ascii_case("contextmenu"))
            && self.has_any_rows()
        {
            if let Some(idx) = self.effective_action_idx() {
                if let Some(hit) = self.hit_cloned(idx) {
                    self.selected_idx = Some(idx);
                    self.context_menu_active_idx = 0;
                    self.history_dropdown_open = false;
                    self.column_menu = None;
                    self.context_menu = Some(ContextMenuState {
                        x: 240.0,
                        y: 168.0,
                        hit,
                    });
                    cx.notify();
                    return true;
                }
            }
        }

        // 4. F5 / Ctrl+R 重建索引
        if key.eq_ignore_ascii_case("f5")
            || (ctrl && !alt && !shift && key.eq_ignore_ascii_case("r"))
        {
            self.rebuild_index(cx);
            return true;
        }

        // 5. Ctrl+P 置顶窗口
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("p") {
            self.toggle_pinned(cx);
            return true;
        }

        // 6. Ctrl+E 导出 CSV
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("e") {
            self.export_results_csv(cx);
            return true;
        }

        // 7. Ctrl+T 图片贴图到桌面
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("t") {
            self.pin_selected_image(cx);
            return true;
        }

        // 8. F2 重命名选中项
        if !ctrl && !alt && !shift && key.eq_ignore_ascii_case("f2") {
            self.start_rename_selected(window, cx);
            return true;
        }

        // 9. Tab / Shift+Tab：优先接受/轮选智能语法补全，否则切换分类
        if !ctrl && !alt && !platform && key.eq_ignore_ascii_case("tab") {
            if query_focused {
                if let Some(comp) = self.active_syntax_completion() {
                    if !comp.items.is_empty() {
                        if shift {
                            self.syntax_completion_idx =
                                (self.syntax_completion_idx + 1) % comp.items.len();
                            cx.notify();
                        } else {
                            let idx = self
                                .syntax_completion_idx
                                .min(comp.items.len().saturating_sub(1));
                            let item = comp.items[idx].clone();
                            self.apply_syntax_completion_item(&comp, &item, window, cx);
                        }
                        return true;
                    }
                }
            }
            let cats = self.ordered_categories();
            if !cats.is_empty() {
                let curr = cats
                    .iter()
                    .position(|c| c.id == self.category)
                    .unwrap_or(0);
                let delta: isize = if shift { -1 } else { 1 };
                let next_idx =
                    ((curr as isize + delta).rem_euclid(cats.len() as isize)) as usize;
                self.set_category(cats[next_idx].id, window, cx);
            }
            return true;
        }

        // 10. Alt+1..9 直切分类
        if alt && !ctrl && !shift && key.len() == 1 {
            if let Some(d) = key.chars().next().and_then(|c| c.to_digit(10)) {
                if (1..=9).contains(&d) {
                    let cats = self.ordered_categories();
                    if let Some(spec) = cats.get((d - 1) as usize) {
                        self.set_category(spec.id, window, cx);
                        return true;
                    }
                }
            }
        }

        // 11. QuickLook 预览（严格遵守用户自定义 previewShortcut，不再硬编码抢占 Alt+P；列表聚焦时支持单按 Space）
        let is_preview_hk =
            matches_preview_shortcut(&self.settings.preview_shortcut, key, ctrl, alt, shift);
        let is_list_space =
            !query_focused && !ctrl && !alt && !shift && (key == "space" || key == " ");
        if is_preview_hk || is_list_space {
            if self.has_any_rows() {
                self.quick_look_selected(true, cx);
                return true;
            }
        }

        // 12. 列表导航：ArrowDown 从无选中态进入第 0 行，ArrowUp 在第 0 行退回无选中态；PageUp/Down/Home/End 支持千万级行
        if !ctrl && !alt && !shift {
            let total_rows = self.total_row_count();
            if key.eq_ignore_ascii_case("down") {
                if total_rows > 0 {
                    self.move_selection_wrapped(1, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("up") {
                if total_rows > 0 {
                    self.move_selection_wrapped(-1, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("pagedown") {
                if total_rows > 0 {
                    let target = self.selected_idx.unwrap_or(0).saturating_add(10);
                    self.move_selection_clamped(target, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("pageup") {
                if total_rows > 0 {
                    let target = self.selected_idx.unwrap_or(0).saturating_sub(10);
                    self.move_selection_clamped(target, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("home") && (!query_focused || self.query.is_empty())
            {
                if total_rows > 0 {
                    self.move_selection_clamped(0, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("end") && (!query_focused || self.query.is_empty())
            {
                if total_rows > 0 {
                    self.move_selection_clamped(total_rows - 1, cx);
                    return true;
                }
            }
        }

        // 13. Enter 组合键家族
        if key.eq_ignore_ascii_case("enter") {
            if ctrl && shift && !alt {
                self.open_selected_as_admin(window, cx);
                return true;
            }
            if ctrl && !alt && !shift {
                self.open_selected(true, window, cx);
                return true;
            }
            if alt && !ctrl && !shift {
                self.show_selected_properties(cx);
                return true;
            }
            if shift && !ctrl && !alt {
                if self.calc_result.is_some() && self.active_web_engine_id.is_none() {
                    self.copy_calc_result(true, cx);
                    return true;
                }
                if self.settings.web_search.enabled && !self.query.trim().is_empty() {
                    let q = self.query.clone();
                    let eid = self.active_web_engine_id.clone();
                    self.open_web_search_with_engine(eid.as_deref(), &q, window, cx);
                    return true;
                }
            }
        }

        // 14. Ctrl+Shift+C 复制完整路径；Ctrl+C 无输入选区时复制文件实体
        if ctrl && !alt && key.eq_ignore_ascii_case("c") {
            if shift {
                if self.has_any_rows() {
                    self.copy_selected_path(cx);
                    return true;
                }
            } else {
                let has_input_selection = query_focused
                    && !self.query_input.read(cx).selected_range().is_empty();
                if !has_input_selection && self.has_any_rows() {
                    self.copy_selected_file_entity(cx);
                    return true;
                }
            }
        }

        false
    }

    fn handle_key_down(&mut self, _ev: &KeyDownEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        // 核心键盘导航均由窗口级 intercept_keystrokes 统一闭环处理
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// UI 渲染子组件与 Render 实现 (Quiet Precision 静谧精密纸张美学 · 0 Emoji)
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    pub(super) fn render_hit_icon(
        &self,
        hit: &SearchHit,
        box_px: f32,
        icon_px: f32,
        pal: GpuiPalette,
    ) -> gpui_kit::AnyElement {
        if hit.result_type == "command" {
            let icon_name = match hit
                .icon_hint
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("sliders") | Some("sliders-horizontal") => "sliders-horizontal",
                Some("settings") => "settings",
                Some("cpu") => "cpu",
                Some("network") => "network",
                Some("wrench") => "wrench",
                Some("activity") => "activity",
                Some("harddrive") | Some("hard-drive") => "hard-drive",
                Some("filetext") | Some("file-text") => "file-text",
                Some("shield") => "shield",
                Some("monitor") => "monitor",
                Some("bluetooth") => "bluetooth",
                Some("wifi") => "wifi",
                Some("volume") | Some("volume-2") => "volume-2",
                Some("bell") => "bell",
                Some("battery") | Some("battery-charging") => "battery-charging",
                Some("palette") => "palette",
                Some("lock") => "lock",
                Some("globe") => "globe",
                Some("keyboard") => "keyboard",
                Some("mouse") => "mouse",
                Some("printer") => "printer",
                Some("gamepad") | Some("gamepad-2") => "gamepad-2",
                Some("eye") => "eye",
                Some("user") => "user",
                Some("clock") => "clock",
                Some("smartphone") => "smartphone",
                Some("camera") => "camera",
                Some("sparkles") => "sparkles",
                Some("layout") | Some("layout-grid") => "layout-grid",
                Some("terminal") => "terminal",
                Some("disc") => "disc",
                _ => {
                    if hit.is_system_setting {
                        "settings"
                    } else {
                        "terminal"
                    }
                }
            };
            let tint = if hit.is_system_setting {
                if pal.dark { 0x60A5FA } else { 0x2563EB }
            } else if pal.dark {
                0xFBBF24
            } else {
                0xD97706
            };
            return svg_squircle(icon_name, tint, pal.dark, box_px, icon_px).into_any_element();
        }
        if self.settings.icon_style == "native" {
            if let Some(Some(arc_img)) = self.icon_cache.get(&hit.icon_cache_key) {
                let img_px = if box_px <= 22.0 {
                    (box_px - 2.0).max(16.0)
                } else {
                    (box_px - 4.0).max(16.0)
                };
                return div()
                    .size(px(box_px))
                    .rounded(px(if box_px <= 22.0 { 4.0 } else { R_CONTROL }))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(ImageSource::Image(arc_img.clone()))
                            .size(px(img_px))
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element();
            }
        }
        let (ic, tint, _) = visual_for_category(hit.category, pal.dark);
        svg_squircle(ic, tint, pal.dark, box_px, icon_px).into_any_element()
    }

    fn render_calculator_banner(
        &self,
        calc: &CalcResult,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_primary = !self.has_any_rows() || calc.explicit_equals;
        let kind_label = match calc.kind {
            CalcKind::Radix => i18n::tr_zh("进制换算"),
            CalcKind::Unit => i18n::tr_zh("单位换算"),
            CalcKind::Arithmetic => i18n::tr_zh("实时计算"),
        };
        let is_copied = self
            .calc_copied_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let copied_btn_label = self
            .calc_copied_label
            .clone()
            .unwrap_or_else(|| i18n::tr_zh_str("已复制"));

        v_flex()
            .p(px(11.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if is_primary {
                pal.border_strong
            } else {
                pal.border_subtle
            })
            .gap(px(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(32.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("calculator", 16.0).text_color(pal.accent_text),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .truncate()
                                                    .child(ltr_isolate(&calc.expression)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(kind_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_DISPLAY))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(ltr_isolate(&format!("= {}", calc.display_value))),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                Button::new("calc-copy-main")
                                    .when(is_primary && !is_copied, |b| b.primary())
                                    .when(!is_primary || is_copied, |b| b.outline())
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(12.0))
                                    .icon(t3k_btn_icon(if is_copied { "check" } else { "copy" }))
                                    .label(if is_copied {
                                        copied_btn_label
                                    } else if is_primary {
                                        i18n::tr_zh_str("回车复制")
                                    } else {
                                        i18n::tr_zh_str("复制结果")
                                    })
                                    .on_click(cx.listener(
                                        move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                                            this.copy_calc_result(ev.modifiers().shift, cx);
                                        },
                                    )),
                            ),
                    ),
            )
            .when_some(calc.bases.clone(), |col, bases| {
                let items = [("DEC", bases.dec), ("HEX", bases.hex), ("BIN", bases.bin)];
                col.child(
                    h_dir()
                        .gap(px(6.0))
                        .flex_wrap()
                        .children(items.into_iter().map(|(tag, val)| {
                            let val_copy = val.clone();
                            h_dir()
                                .id(SharedString::from(format!("calc-base-{tag}")))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(6.0))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text(
                                        val_copy.clone(),
                                        i18n::tr_zh_fmt_str(
                                            "已复制 {{tag}}：{{val}}",
                                            &[("tag", tag), ("val", val_copy.as_str())],
                                        ),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(tag),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(ltr_isolate(&val)),
                                )
                        })),
                )
            })
    }

    /// 独立居中微晶浮窗：全量 5 分类检索语法速查（彻底脱离主文档流，绝不被结果区或状态栏遮挡）
    fn render_syntax_help_modal(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let filtered: Vec<&SyntaxGuideItem> = SYNTAX_GUIDE_ITEMS
            .iter()
            .filter(|it| self.syntax_tab == "all" || it.tab == self.syntax_tab)
            .collect();
        let total_items = SYNTAX_GUIDE_ITEMS.len();
        let filtered_rows = (filtered.len() + 1) / 2;

        let card_w = (vp_w - 48.0).clamp(480.0, 780.0);
        let max_card_h = (vp_h - 72.0).clamp(260.0, 560.0);
        let max_list_h = (max_card_h - 102.0).max(140.0);
        let natural_list_h = (filtered_rows as f32 * 53.0 + 6.0).max(60.0);
        let list_h = natural_list_h.min(max_list_h);

        let mut grid = v_flex().gap(px(5.0)).w_full().pr(px(6.0));
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = h_dir().gap(px(6.0)).w_full();
            for (col_idx, item) in pair.iter().enumerate() {
                let example = item.example;
                let desc_i18n = i18n::tr_zh(item.desc);
                let desc_tip = desc_i18n.clone();
                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("syn-{row_idx}-{col_idx}")))
                        .flex_1()
                        .min_w_0()
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(if item.highlight {
                            pal.accent_border
                        } else {
                            pal.border_hairline
                        })
                        .gap(px(8.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(desc_tip.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_syntax_example(example, window, cx);
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(px(2.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.control_track)
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh(item.group)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .text_start_dir()
                                                .truncate()
                                                .child(ltr_isolate(item.example)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .truncate()
                                        .child(desc_i18n),
                                ),
                        )
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.0)
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                        ),
                );
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }

        div()
            .id("search-syntax-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.0))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.syntax_help_open = false;
                    this.query_input.update(cx, |st, cx| st.focus(window, cx));
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-syntax-modal-card")
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .p(px(14.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 14.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "检索语法速查（{{count}} 条 · 点击示例一键填入）",
                                                &[("count", &total_items.to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("close-syntax-help")
                                    .ghost()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(7.0))
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.syntax_help_open = false;
                                        this.query_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(4.0))
                            .flex_wrap()
                            .children(SYNTAX_TABS.iter().map(|(tid, tlabel)| {
                                let active = self.syntax_tab == *tid;
                                let target = *tid;
                                let tab_text = if *tid == "all" {
                                    format!("{} ({})", i18n::t("common.all"), total_items)
                                } else {
                                    i18n::tr_zh_str(tlabel)
                                };
                                div()
                                    .id(SharedString::from(format!("syn-tab-{tid}")))
                                    .h(px(25.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.syntax_tab = target;
                                        cx.notify();
                                    }))
                                    .child(tab_text)
                            })),
                    )
                    .child(
                        div()
                            .id("search-syntax-scroll")
                            .w_full()
                            .h(px(list_h))
                            .overflow_hidden()
                            .child(div().size_full().overflow_y_scrollbar().child(grid)),
                    ),
            )
    }

    /// 历史搜索实时过滤（随当前输入框关键字过滤，支持键盘 ↑/↓/Enter 选择）
    fn filtered_history_items(&self) -> Vec<SearchHistoryItem> {
        let kw = self.query.trim().to_lowercase();
        if kw.is_empty() {
            return self.search_history.clone();
        }
        self.search_history
            .iter()
            .filter(|h| h.search.to_lowercase().contains(&kw))
            .cloned()
            .collect()
    }

    /// 历史搜索顶层浮卡 (Alt+Down / Ctrl+H · 实时过滤 + 键盘导航 + 绝不挤占或被结果区遮挡)
    fn render_history_popover_overlay(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let filtered = self.filtered_history_items();
        let active_idx = self.history_active_idx.min(filtered.len().saturating_sub(1));
        let card_w = (vp_w - 36.0).clamp(360.0, 620.0);
        let max_card_h = (vp_h - 110.0).clamp(160.0, 320.0);
        let max_body_h = (max_card_h - 56.0).max(80.0);

        div()
            .id("search-hist-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.history_dropdown_open = false;
                    this.query_input.update(cx, |st, cx| st.focus(window, cx));
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-hist-popover-card")
                    .absolute()
                    .top(px(86.0))
                    .when(!rtl, |d| d.left(px(14.0)))
                    .when(rtl, |d| d.right(px(14.0)))
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .p(px(12.0))
                    .gap(px(8.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("history", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(i18n::tr_zh_fmt(
                                                "最近搜索历史 ({{count}} 条 · ↑/↓ 选择 · Enter 填入)",
                                                &[("count", &filtered.len().to_string())],
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .when(!self.search_history.is_empty(), |row| {
                                        row.child(
                                            Button::new("hist-drop-clear")
                                                .ghost()
                                                .h(px(BTN_H_COMPACT))
                                                .px(px(8.0))
                                                .icon(t3k_btn_icon("trash-2"))
                                                .label(i18n::t("common.clear"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.clear_all_history(cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("hist-drop-close")
                                            .ghost()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(7.0))
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.history_dropdown_open = false;
                                                this.query_input
                                                    .update(cx, |st, cx| st.focus(window, cx));
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(if filtered.is_empty() {
                        div()
                            .w_full()
                            .min_w_0()
                            .py(px(10.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh(
                                "暂无匹配的搜索历史，输入关键词停留 1.3 秒或回车执行后自动沉淀",
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .id("search-hist-scroll")
                            .w_full()
                            .max_h(px(max_body_h))
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .w_full()
                                    .max_h(px(max_body_h))
                                    .overflow_y_scrollbar()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(filtered.into_iter().enumerate().map(|(i, h)| {
                                        let is_act = i == active_idx;
                                        let term_apply = h.search.clone();
                                        let term_del = h.search.clone();
                                        h_dir()
                                            .id(SharedString::from(format!("hdrop-{i}")))
                                            .h(px(26.0))
                                            .max_w(px(280.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(if is_act {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if is_act {
                                                pal.accent_border
                                            } else {
                                                pal.border_hairline
                                            })
                                            .gap(px(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.category = "all";
                                                this.content_sub_scope = None;
                                                this.apply_syntax_example(&term_apply, window, cx);
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_act {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(h.search.clone()),
                                            )
                                            .when(h.search_count > 1, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(4.5))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(ltr_isolate(&format!("×{}", h.search_count))),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "hdrop-del-{i}"
                                                    )))
                                                    .flex_shrink_0()
                                                    .size(px(18.0))
                                                    .rounded(px(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| {
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_history_item(&term_del, cx);
                                                    }))
                                                    .child(
                                                        lucide_svg("x", 11.0)
                                                            .text_color(pal.text_muted),
                                                    ),
                                            )
                                    })),
                            )
                            .into_any_element()
                    }),
            )
    }

    /// 空态首页 3 件套（消灭左右空框，单栏全宽舒展：固定常用搜索 + 最近历史气泡 + 就绪与 6 枚语法芯片）
    fn render_empty_home_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let ipc_online = is_ipc_connected();
        let total_files = self.total_indexed.max(self.db_stats.total_records);
        let is_building = self.db_stats.indexing
            || self.db_stats.rebuild_in_progress
            || (!self.db_stats.phase.is_empty() && self.db_stats.phase != "idle");

        let ready_subtitle = if !ipc_online {
            i18n::tr_zh("离线本地目录预览模式（经 Tools3000.exe 启动即可解锁全盘百万级 MFT 毫秒检索）")
        } else if is_building {
            let phase_txt = localize_index_phase(&self.db_stats.phase);
            if self.db_stats.current_drive.is_empty() {
                i18n::tr_zh_fmt("全盘 MFT 索引{{phase}}", &[("phase", phase_txt.as_str())])
            } else {
                i18n::tr_zh_fmt(
                    "全盘 MFT 索引{{phase}} · 扫描 {{drive}} 盘",
                    &[
                        ("phase", phase_txt.as_str()),
                        ("drive", self.db_stats.current_drive.as_str()),
                    ],
                )
            }
        } else if total_files > 0 {
            let cnt_s = format_thousands_u64(total_files);
            i18n::tr_zh_fmt(
                "全盘 MFT 实时索引已就绪 · 已收录 {{count}} 项文件与目录（按 Enter 或点击下方快捷标签秒搜）",
                &[("count", cnt_s.as_str())],
            )
        } else {
            i18n::tr_zh("全盘实时索引就绪 · 支持拼音首字母、跨目录斜杠路径、全文穿透与离线科学计算")
        };

        let show_pinned = self.settings.show_pinned_on_empty;
        let show_history = self.settings.show_history_on_empty;

        v_flex()
            .size_full()
            .p(px(18.0))
            .gap(px(16.0))
            // 1. 固定常用搜索卡片区 (Pinned Searches — 默认隐藏，由用户按需开启；顶栏星标浮卡始终可用)
            .when(show_pinned, |root| {
                root.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("star", 13.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t("search.pinnedSearchesTitle")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("输入关键词后点顶栏星标即可固定")),
                                ),
                        )
                        .child(if self.settings.pinned_searches.is_empty() {
                            h_dir()
                                .px(px(12.0))
                                .py(px(10.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("bookmark", 14.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .text_start_dir()
                                        .child(i18n::tr_zh(
                                            "暂无固定搜索卡片 — 可将高频项目目录、扩展名或全文查询一键固定在此，秒级还原",
                                        )),
                                )
                                .into_any_element()
                        } else {
                            let mut grid = v_flex().gap(px(8.0)).w_full();
                            for (row_idx, chunk) in self.settings.pinned_searches.chunks(3).enumerate() {
                                let mut row = h_dir().gap(px(8.0)).w_full();
                                for (col_idx, item) in chunk.iter().enumerate() {
                                    let item_clone = item.clone();
                                    let del_id = item.id.clone();
                                    let sub_meta = {
                                        let mut parts = Vec::new();
                                        if let Some(ref fs) = item.folder_scope {
                                            parts.push(ltr_isolate(&folder_scope_display_label(fs)).to_string());
                                        }
                                        if let Some(ref cat) = item.category {
                                            if let Some(spec) =
                                                SEARCH_CATEGORIES.iter().find(|c| c.id == cat.as_str())
                                            {
                                                parts.push(localized_category_label(spec.id, spec.label).to_string());
                                            }
                                        }
                                        if let Some(ref m) = item.search_mode {
                                            let ml = match m.as_str() {
                                                "content" => i18n::tr_zh_str("全文"),
                                                "both" => i18n::tr_zh_str("混合"),
                                                _ => i18n::t_str("search.pinnedModeName"),
                                            };
                                            parts.push(ml);
                                        }
                                        parts.join(" · ")
                                    };
                                    row = row.child(
                                        h_dir()
                                            .id(SharedString::from(format!("pin-card-{row_idx}-{col_idx}")))
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(11.0))
                                            .py(px(9.0))
                                            .rounded(px(R_CARD))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .gap(px(8.0))
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.apply_pinned_search(&item_clone, window, cx);
                                            }))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .text_start_dir()
                                                            .truncate()
                                                            .child(item.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .text_start_dir()
                                                            .truncate()
                                                            .child(if sub_meta.is_empty() {
                                                                item.query.clone()
                                                            } else if item.query.is_empty() {
                                                                sub_meta
                                                            } else {
                                                                format!("{} · {}", item.query, sub_meta)
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "pin-del-{row_idx}-{col_idx}"
                                                    )))
                                                    .size(px(20.0))
                                                    .rounded(px(R_CHIP))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_pinned_search(&del_id, cx);
                                                    }))
                                                    .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                            ),
                                    );
                                }
                                for _ in chunk.len()..3 {
                                    row = row.child(div().flex_1());
                                }
                                grid = grid.child(row);
                            }
                            grid.into_any_element()
                        }),
                )
                .child(flat_divider(pal))
            })
            // 2. 最近搜索历史气泡条 (Search History — 默认隐藏，由用户按需开启；顶栏时钟浮卡随时可用)
            .when(show_history, |root| {
                root.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("history", 13.5).text_color(pal.text_secondary))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh("最近搜索历史")),
                                        ),
                                )
                                .when(!self.search_history.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .id("home-clear-history")
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(R_CHIP))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_all_history(cx);
                                            }))
                                            .child(i18n::tr_zh("清空历史")),
                                    )
                                }),
                        )
                        .child(if self.search_history.is_empty() {
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .text_start_dir()
                                .child(i18n::tr_zh(
                                    "暂无历史记录 · 键入关键词停顿 1.3s 或回车打开结果将自动记入",
                                ))
                                .into_any_element()
                        } else {
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(self.search_history.iter().enumerate().map(|(i, h)| {
                                    let term_apply = h.search.clone();
                                    let term_del = h.search.clone();
                                    h_dir()
                                        .id(SharedString::from(format!("home-hist-{i}")))
                                        .h(px(27.0))
                                        .px(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(5.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_syntax_example(&term_apply, window, cx);
                                        }))
                                        .child(lucide_svg("clock", 12.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(h.search.clone()),
                                        )
                                        .when(h.search_count > 1, |r| {
                                            r.child(
                                                div()
                                                    .px(px(4.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(&format!("×{}", h.search_count))),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("home-hist-del-{i}")))
                                                .size(px(18.0))
                                                .rounded(px(R_CHIP))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_history_item(&term_del, cx);
                                                }))
                                                .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                                        )
                                }))
                                .into_any_element()
                        }),
                )
                .child(flat_divider(pal))
            })
            // 3. 就绪统计与 6 枚一键填入快捷语法示例芯片
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("zap", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("快捷检索示例")),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .truncate()
                                    .child(ready_subtitle),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(HOME_QUICK_EXAMPLES.iter().enumerate().map(|(i, (ex, desc))| {
                                let syntax = *ex;
                                h_dir()
                                    .id(SharedString::from(format!("home-ex-{i}")))
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .gap(px(6.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_syntax_example(syntax, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(ltr_isolate(ex)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(desc)),
                                    )
                            })),
                    ),
            )
            // 极简可发现性提示条：当默认隐藏了固定搜索或搜索历史时，零占用提供一键浮卡直达与设置自定义入口
            .when(!show_pinned || !show_history, |root| {
                root.child(
                    h_dir()
                        .pt(px(2.0))
                        .gap(px(8.0))
                        .items_center()
                        .flex_wrap()
                        .when(!show_pinned, |row| {
                            row.child(
                                h_dir()
                                    .id("home-quick-open-pinned")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .gap(px(5.0))
                                    .rounded(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.history_dropdown_open = false;
                                        this.prefs_drawer_open = false;
                                        this.pinned_popover_open = true;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("star", 11.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("固定搜索")),
                                    ),
                            )
                        })
                        .when(!show_history, |row| {
                            row.child(
                                h_dir()
                                    .id("home-quick-open-history")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .gap(px(5.0))
                                    .rounded(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_popover_open = false;
                                        this.prefs_drawer_open = false;
                                        this.history_dropdown_open = true;
                                        this.fetch_search_history(cx);
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("history", 11.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("搜索历史")),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .id("home-quick-custom-display")
                                .h(px(24.0))
                                .px(px(7.0))
                                .gap(px(4.5))
                                .rounded(px(5.0))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pinned_popover_open = false;
                                    this.history_dropdown_open = false;
                                    this.prefs_active_tab = "view";
                                    this.prefs_drawer_open = true;
                                    this.prefs_scroll_handle.set_offset(gpui_kit::point(px(0.0), px(0.0)));
                                    cx.notify();
                                }))
                                .child(lucide_svg("sliders-horizontal", 11.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("自定义首页显示")),
                                ),
                        ),
                )
            })
            .overflow_y_scrollbar()
    }

    /// 15 项完整右键上下文菜单浮层
    fn render_context_menu_overlay(
        &self,
        menu: &ContextMenuState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hit = menu.hit.clone();
        let is_file = hit.result_type == "file";
        let is_app = hit.result_type == "app";
        let is_cmd = hit.result_type == "command";
        let is_bm = hit.result_type == "bookmark";
        let is_disk = is_file || is_app;
        let is_img = is_file && !hit.is_dir && is_pinnable_image_name(&hit.name);
        let can_admin = can_run_as_admin_hit(&hit);

        let open_label = if is_cmd {
            i18n::tr_zh("运行系统命令")
        } else if is_app {
            i18n::tr_zh("启动应用程序")
        } else if is_bm {
            i18n::tr_zh("在浏览器中打开")
        } else if hit.is_dir {
            i18n::tr_zh("打开文件夹")
        } else {
            i18n::tr_zh("打开文件")
        };

        let copy_path_label = if is_cmd {
            i18n::tr_zh("复制命令文本")
        } else if is_bm {
            i18n::tr_zh("复制书签链接")
        } else {
            i18n::tr_zh("复制完整路径")
        };

        let menu_row = |id: &'static str, icon: &'static str, label: SharedString, shortcut: &str| {
            let tip_label = label.clone();
            h_dir()
                .id(id)
                .w_full()
                .h(px(28.0))
                .px(px(9.0))
                .rounded(px(R_CONTROL))
                .gap(px(8.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(pal.wash_strong))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip_label.clone()).build(w, cx)
                })
                .child(
                    h_dir()
                        .flex_1()
                        .gap(px(8.0))
                        .items_center()
                        .min_w_0()
                        .child(lucide_svg(icon, 13.5).text_color(pal.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .truncate()
                                .child(label),
                        ),
                )
                .when(!shortcut.is_empty(), |r| {
                    r.child(div().flex_shrink_0().child(menu_shortcut_hint(shortcut, pal)))
                })
        };

        let h1 = hit.clone();
        let h2 = hit.clone();
        let h3 = hit.clone();
        let h4 = hit.clone();
        let h5 = hit.clone();
        let h6 = hit.clone();
        let h7 = hit.clone();
        let h8 = hit.clone();
        let h9 = hit.clone();
        let h10 = hit.clone();
        let h11 = hit.clone();
        let h12 = hit.clone();
        let h13 = hit.clone();
        let h14 = hit.clone();
        let h15 = hit.clone();
        let preview_hk = self.settings.preview_shortcut.clone();

        div()
            .id("search-ctx-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("search-ctx-menu-card")
                    .absolute()
                    .left(px(menu.x))
                    .top(px(menu.y))
                    .min_w(px(268.0))
                    .max_w(px(340.0))
                    .p(px(5.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .gap(px(2.0))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // 头部文件名
                    .child(
                        div()
                            .px(px(9.0))
                            .py(px(5.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .truncate()
                            .child(hit.name.clone()),
                    )
                    .child(flat_divider(pal))
                    // 1. 打开
                    .child(
                        menu_row("ctx-open", "external-link", open_label, "Enter").on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_hit(h1.clone(), false, window, cx);
                            }),
                        ),
                    )
                    // 2. 打开所在文件夹
                    .when(is_disk, |col| {
                        col.child(
                            menu_row(
                                "ctx-folder",
                                "folder-open",
                                i18n::tr_zh("打开所在文件夹"),
                                "Ctrl+Enter",
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_hit(h2.clone(), true, window, cx);
                            })),
                        )
                    })
                    // 3. QuickLook 快速预览（动态展示用户真实 previewShortcut，无硬编码）
                    .when(is_file && !hit.is_dir, |col| {
                        let hk_label = if preview_hk.trim().is_empty() {
                            "Space".to_string()
                        } else {
                            preview_hk.clone()
                        };
                        col.child(
                            menu_row(
                                "ctx-quicklook",
                                "eye",
                                i18n::tr_zh("QuickLook 快速预览"),
                                &hk_label,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.quick_look_hit(&h3, true, cx);
                            })),
                        )
                    })
                    // 4. 用记事本编辑
                    .when(is_file && !hit.is_dir, |col| {
                        col.child(
                            menu_row("ctx-notepad", "file-text", i18n::tr_zh("用记事本编辑"), "")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.context_menu = None;
                                    this.open_hit_with_notepad(h4.clone(), window, cx);
                                })),
                        )
                    })
                    // 5. 重命名 (F2)
                    .when(is_file, |col| {
                        col.child(
                            menu_row("ctx-rename", "pencil", i18n::tr_zh("重命名"), "F2").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.start_rename_hit(h5.clone(), window, cx);
                                }),
                            ),
                        )
                    })
                    // 6. 查看文件占用与解锁
                    .when(is_file, |col| {
                        col.child(
                            menu_row(
                                "ctx-locksmith",
                                "lock-open",
                                i18n::tr_zh("查看文件占用与解锁"),
                                "",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.open_hit_file_locksmith(&h6, cx);
                            })),
                        )
                    })
                    // 7. 排除所在文件夹
                    .when(is_file, |col| {
                        let ex_lbl = if hit.is_dir {
                            i18n::tr_zh("从搜索中排除此文件夹")
                        } else {
                            i18n::tr_zh("排除所在文件夹")
                        };
                        col.child(
                            menu_row("ctx-exclude", "trash-2", ex_lbl, "").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.exclude_hit_folder(&h7, cx);
                                },
                            )),
                        )
                    })
                    // 7b. 书签精细排除（按书签文件夹 / 按浏览器来源）
                    .when(is_bm, |col| {
                        let bm_folder = hit.bookmark_folder.clone();
                        let bm_browser = hit.browser_source.clone();
                        let bm_browser_for_folder = bm_browser.clone();
                        col.when_some(bm_folder, |c, folder| {
                            let rule = if let Some(ref br) = bm_browser_for_folder {
                                format!("{br}:{folder}")
                            } else {
                                folder.clone()
                            };
                            let lbl = i18n::tr_zh_fmt(
                                "排除书签文件夹「{{folder}}」",
                                &[("folder", folder.as_str())],
                            );
                            c.child(
                                menu_row("ctx-bm-exclude-folder", "folder-minus", lbl, "").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.exclude_bookmark_folder_rule(rule.clone(), cx);
                                    }),
                                ),
                            )
                        })
                        .when_some(bm_browser, |c, browser| {
                            let lbl = i18n::tr_zh_fmt(
                                "隐藏来自「{{browser}}」的全部书签",
                                &[("browser", browser.as_str())],
                            );
                            c.child(
                                menu_row("ctx-bm-exclude-browser", "eye-off", lbl, "").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        if !this
                                            .settings
                                            .excluded_bookmark_browsers
                                            .iter()
                                            .any(|b| b.eq_ignore_ascii_case(&browser))
                                        {
                                            this.toggle_excluded_bookmark_browser(&browser, cx);
                                        }
                                    }),
                                ),
                            )
                        })
                    })
                    // 8. 图片贴图到屏幕
                    .when(is_img, |col| {
                        col.child(
                            menu_row(
                                "ctx-pin-img",
                                "pin",
                                i18n::tr_zh("图片贴图到屏幕"),
                                "Ctrl+T",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.pin_hit_image(&h8, cx);
                            })),
                        )
                    })
                    // 9. 以管理员身份运行
                    .when(can_admin, |col| {
                        col.child(
                            menu_row(
                                "ctx-admin",
                                "shield",
                                i18n::tr_zh("以管理员身份运行"),
                                "Ctrl+Shift+Enter",
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_hit_as_admin(h9.clone(), window, cx);
                            })),
                        )
                    })
                    .child(flat_divider(pal))
                    // 10. 复制文件实体
                    .when(is_disk, |col| {
                        col.child(
                            menu_row(
                                "ctx-copy-file",
                                "clipboard-list",
                                i18n::tr_zh("复制文件实体"),
                                "Ctrl+C",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_hit_file_entity(&h10, cx);
                            })),
                        )
                    })
                    // 11. 复制完整路径
                    .child(
                        menu_row(
                            "ctx-copy-path",
                            "copy",
                            copy_path_label,
                            if is_disk { "Ctrl+Shift+C" } else { "Ctrl+C" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_hit_path(&h11, cx);
                        })),
                    )
                    // 12. 复制文件名
                    .child(
                        menu_row("ctx-copy-name", "file", i18n::tr_zh("复制文件名"), "").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_text(
                                    h12.name.clone(),
                                    i18n::tr_zh_str("已复制文件名到剪贴板"),
                                    cx,
                                );
                            }),
                        ),
                    )
                    // 13. 复制父目录路径
                    .when(is_disk && !hit.parent_dir.is_empty(), |col| {
                        col.child(
                            menu_row(
                                "ctx-copy-parent",
                                "folder",
                                i18n::tr_zh("复制父目录路径"),
                                "",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_text(
                                    h13.parent_dir.clone(),
                                    i18n::tr_zh_str("已复制父目录路径到剪贴板"),
                                    cx,
                                );
                            })),
                        )
                    })
                    // 14 & 15. Windows 原生右键菜单 + 属性
                    .when(is_disk, |col| {
                        let shell_hk = i18n::tr_zh_str("Shift+右键");
                        col.child(flat_divider(pal))
                            .child(
                                menu_row(
                                    "ctx-shell-menu",
                                    "app-window",
                                    i18n::tr_zh("Windows 原生右键菜单"),
                                    &shell_hk,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.show_hit_shell_context_menu(&h14, false, cx);
                                })),
                            )
                            .child(
                                menu_row("ctx-props", "info", i18n::tr_zh("属性"), "Alt+Enter")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.show_hit_properties(&h15, cx);
                                    })),
                            )
                    }),
            )
    }

    /// F2 内嵌重命名居中模态弹窗
    fn render_rename_modal_overlay(
        &self,
        modal: &RenameModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("search-rename-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.rename_modal = None;
                this.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("search-rename-dialog")
                    .w(px(420.0))
                    .p(px(16.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .gap(px(12.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("pencil", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("重命名文件 / 文件夹")),
                                    ),
                            )
                            .child(
                                Button::new("rename-close")
                                    .ghost()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(6.0))
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.rename_modal = None;
                                        this.query_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .truncate()
                            .child(i18n::tr_zh_fmt(
                                "所在位置：{{path}}",
                                &[("path", modal.hit.parent_dir.as_str())],
                            )),
                    )
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_strong)
                            .child(Input::new(&self.rename_input).appearance(false)),
                    )
                    .child(
                        h_dir()
                            .justify_end()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                Button::new("rename-cancel")
                                    .outline()
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(14.0))
                                    .label(i18n::t("common.cancel"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.rename_modal = None;
                                        this.query_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rename-confirm")
                                    .primary()
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(16.0))
                                    .icon(t3k_btn_icon("check"))
                                    .label(i18n::tr_zh("确认重命名"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_rename(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    /// 右侧可折叠 Live Inspector 实时检视区
    fn render_inspector_panel(
        &self,
        selected_hit: Option<SearchHit>,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        v_flex()
            .w(px(312.0))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .rounded(px(R_CARD))
            .bg(pal.paper_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .overflow_hidden()
            .justify_between()
            .when_some(selected_hit, |card, hit| {
                let (_, _, cat_zh) = visual_for_category(hit.category, pal.dark);
                let is_image_file = !hit.is_dir && is_pinnable_image_name(&hit.name);
                let is_disk_item = hit.result_type != "bookmark" && hit.result_type != "command";
                let keywords = self.highlight_keywords.clone();
                card.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        // 精炼文件头
                        .child(
                            v_flex()
                                .flex_shrink_0()
                                .p(px(14.0))
                                .items_center()
                                .gap(px(6.0))
                                .child(self.render_hit_icon(&hit, 38.0, 20.0, pal))
                                .child(
                                    div()
                                        .w_full()
                                        .text_center()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(hit.name.clone()),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .justify_center()
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.control_track)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(ltr_isolate(&hit.ext_label)),
                                        )
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(cat_zh),
                                        )
                                        .when(hit.run_count > 0, |r| {
                                            r.child(
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(i18n::tr_zh_fmt(
                                                        "打开 {{count}} 次",
                                                        &[("count", &hit.run_count.to_string())],
                                                    )),
                                            )
                                        }),
                                ),
                        )
                        .child(flat_divider(pal))
                        // 完整路径、多条全文摘录（最多 5 条，每条 L{line} 点击即复制）与真实时间元信息
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h_0()
                                .p(px(12.0))
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .text_start_dir()
                                                .child(i18n::tr_zh("完整路径")),
                                        )
                                        .child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(render_highlighted_text(
                                                    ltr_isolate(&hit.path).to_string(),
                                                    &keywords,
                                                    pal,
                                                )),
                                        ),
                                )
                                .when(!hit.snippets.is_empty(), |col| {
                                    let snip_count = hit.snippets.len();
                                    col.child(
                                        v_flex()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_fmt(
                                                        "全文命中摘录（{{count}} 条 · 点击行号复制）",
                                                        &[("count", &snip_count.to_string())],
                                                    )),
                                            )
                                            .children(hit.snippets.iter().enumerate().map(
                                                |(si, snip)| {
                                                    let line_copy = snip.line_content.clone();
                                                    let line_no = snip.line_number;
                                                    h_dir()
                                                        .id(SharedString::from(format!(
                                                            "insp-snip-{si}"
                                                        )))
                                                        .relative()
                                                        .px(px(9.0))
                                                        .py(px(6.0))
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.wash)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .gap(px(7.0))
                                                        .items_start()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let ln_s = line_no.to_string();
                                                                this.copy_text(
                                                                    line_copy.clone(),
                                                                    i18n::tr_zh_fmt_str(
                                                                        "已复制第 L{{line}} 行内容",
                                                                        &[("line", ln_s.as_str())],
                                                                    ),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .when(!rtl, |d| d.left(px(0.0)))
                                                                .when(rtl, |d| d.right(px(0.0)))
                                                                .top(px(5.0))
                                                                .bottom(px(5.0))
                                                                .w(px(2.5))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(R_CHIP))
                                                                .bg(pal.accent_soft)
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(ltr_isolate(&format!("L{line_no}"))),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_primary)
                                                                .text_start_dir()
                                                                .child(render_highlighted_text(
                                                                    snip.line_content.clone(),
                                                                    &keywords,
                                                                    pal,
                                                                )),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh("体积")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .text_start_dir()
                                                        .truncate()
                                                        .child(ltr_isolate(&format_size(
                                                            hit.size_bytes,
                                                            hit.is_dir,
                                                            &hit.result_type,
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .child(i18n::tr_zh("修改时间")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .text_start_dir()
                                                        .truncate()
                                                        .child(ltr_isolate(&hit.modified_label)),
                                                ),
                                        ),
                                )
                                .when(hit.created_label != "—", |col| {
                                    col.child(
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh("创建时间")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(&hit.created_label)),
                                            ),
                                    )
                                })
                                .overflow_y_scrollbar(),
                        ),
                )
                // 底部全功能动作矩阵
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .child(flat_divider(pal))
                        .child(
                            v_flex()
                                .p(px(10.0))
                                .gap(px(5.0))
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .child(
                                            Button::new("insp-open")
                                                .primary()
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(10.0))
                                                .icon(t3k_btn_icon("external-link"))
                                                .label(i18n::tr_zh("立即打开"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_selected(false, window, cx);
                                                })),
                                        )
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                Button::new("insp-quicklook")
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(BTN_H_STANDARD))
                                                    .px(px(10.0))
                                                    .icon(t3k_btn_icon("eye"))
                                                    .label(i18n::tr_zh("快速预览"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.quick_look_selected(true, cx);
                                                    })),
                                            )
                                        }),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                Button::new("insp-reveal")
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("folder-open"))
                                                    .label(i18n::tr_zh("定位目录"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_selected(true, window, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("insp-copy-path")
                                                .outline()
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(BTN_H_COMPACT))
                                                .px(px(9.0))
                                                .icon(t3k_btn_icon("copy"))
                                                .label(i18n::tr_zh("复制路径"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.copy_selected_path(cx);
                                                })),
                                        ),
                                )
                                .when(is_disk_item, |col| {
                                    col.child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .child(
                                                Button::new("insp-copy-file")
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("file"))
                                                    .label(i18n::tr_zh("复制文件"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.copy_selected_file_entity(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("insp-rename")
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .label(i18n::tr_zh("重命名"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.start_rename_selected(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .when(!hit.is_dir, |row| {
                                                row.child(
                                                    Button::new("insp-notepad")
                                                        .outline()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .h(px(BTN_H_COMPACT))
                                                        .px(px(9.0))
                                                        .icon(t3k_btn_icon("file-text"))
                                                        .label(i18n::tr_zh("记事本编辑"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_selected_with_notepad(
                                                                    window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            })
                                            .child(
                                                Button::new("insp-props")
                                                    .outline()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("info"))
                                                    .label(i18n::tr_zh("属性"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.show_selected_properties(cx);
                                                    })),
                                            ),
                                    )
                                })
                                .when(is_image_file, |col| {
                                    col.child(
                                        Button::new("insp-pin-image")
                                            .outline()
                                            .w_full()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(10.0))
                                            .icon(t3k_btn_icon("pin"))
                                            .label(i18n::tr_zh("一键贴图到桌面"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pin_selected_image(cx);
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(!self.has_any_rows(), |card| {
                card.items_center().justify_center().p(px(16.0)).child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("compass", 22.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_center()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh(
                                    "选中任意检索结果\n即可检视元信息、全文摘录与快捷动作",
                                )),
                        ),
                )
            })
    }
}

impl Render for SearchAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cur_locale = i18n::locale_code();
        if cur_locale != self.last_locale_code {
            self.last_locale_code = cur_locale;
            self.sync_all_input_placeholders(window, cx);
        }
        let rtl = is_rtl();
        let live_input = self.query_input.read(cx).value().to_string();
        if live_input != self.query {
            self.query = live_input;
            self.selected_idx = None;
            self.trigger_search(cx);
            self.schedule_auto_record_history(cx);
        }
        let _ = self.drain_async_updates(cx);

        // 消费 `search.browseFolder` 异步选中的目录路径并精准回填至固定搜索弹窗输入框
        if let Some(picked) = self
            .action_notice
            .as_deref()
            .and_then(|s| s.strip_prefix("__PIN_FOLDER_PICKED__:"))
            .map(String::from)
        {
            self.pin_folder_input
                .update(cx, |st, cx| st.set_value(picked.clone(), window, cx));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已选定目录：{{path}}",
                &[("path", picked.as_str())],
            ));
        }

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        // 全局统一响应 5 档表面材质（云母轻透 / 深层云母 / 磨砂亚克力 / 纯净瓷纸 / 护眼暖纸）且零重复叠涂
        let canvas_bg = pal.paper_bg;
        let ipc_online = is_ipc_connected();
        let ordered_cats = self.ordered_categories();
        let selected_hit = self.selected_idx.and_then(|i| self.hit_cloned(i));
        let results_len = self.total_row_count();
        let is_empty_home = self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && results_len == 0
            && !self.searching
            && !self.service_initializing
            && self.calc_result.is_none();
        let show_inspector = !is_empty_home && self.inspector_open && results_len > 0;
        let current_pinned = self.is_current_search_pinned();
        let vp_w: f32 = window.viewport_size().width.into();
        let vp_h: f32 = window.viewport_size().height.into();
        let active_syntax_comp = self.active_syntax_completion();
        let drawer_deduction = if active_syntax_comp.is_some() {
            36.0
        } else {
            0.0
        };
        self.estimated_table_h = (vp_h - 158.0 - drawer_deduction).max(160.0);
        let inspector_deduction = if show_inspector { 312.0 + 1.0 } else { 0.0 };
        // 主表格直出全宽（贴窗逻辑末端留出 14px 专属 4 态自适应滚动条槽，绝不重叠最后列文字！）
        let available_table_w = (vp_w - SCROLLBAR_GUTTER_W - inspector_deduction).max(320.0);
        let table_layout = compute_resolved_column_widths(&self.columns_config, available_table_w);
        if !table_layout.overflows_x && self.hscroll_px.abs() > 0.5 {
            self.hscroll_px = 0.0;
        } else if table_layout.overflows_x {
            let max_hx = (table_layout.table_total_width - available_table_w).max(0.0);
            self.hscroll_px = self.hscroll_px.clamp(0.0, max_hx);
        }
        self.last_resolved_widths.clear();
        for (col, w) in &table_layout.columns {
            self.last_resolved_widths.insert(col.clone(), *w);
        }
        let status_dot_color = if self.service_initializing || self.searching {
            pal.accent
        } else if ipc_online {
            pal.success
        } else {
            pal.warning
        };

        let title_icon_btn = |id: &'static str, active: bool| {
            titlebar_clickable(
                div()
                    .id(id)
                    .size(px(BTN_H_COMPACT))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if active {
                        pal.control_active
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        pal.border_strong
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(pal.wash_strong)),
            )
        };

        let selected_footer_str = match (self.selected_idx, selected_hit.as_ref()) {
            (Some(sidx), Some(h)) => {
                let sz = if !h.is_dir && h.size_bytes > 0 {
                    format!(
                        " ({})",
                        ltr_isolate(&format_size(h.size_bytes, h.is_dir, &h.result_type))
                    )
                } else {
                    String::new()
                };
                let idx_s = format_thousands_u64((sidx + 1) as u64);
                let total_s = format_thousands_u64(results_len as u64);
                i18n::tr_zh_fmt_str(
                    " · 选中 {{idx}}/{{total}}{{size}}",
                    &[
                        ("idx", idx_s.as_str()),
                        ("total", total_s.as_str()),
                        ("size", sz.as_str()),
                    ],
                )
            }
            _ => String::new(),
        };
        let row_pos_str = if results_len > 1000 && self.vscroll_row_pos >= 1.0 {
            let top_row = (self.vscroll_row_pos.floor() as usize + 1).min(results_len);
            format!(" · {}", ltr_isolate(&format!("#{}", format_thousands_u64(top_row as u64))))
        } else {
            String::new()
        };

        let total_idx_display = self.total_indexed.max(self.db_stats.total_records);
        let is_empty_all_browse = self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && self.category == "all"
            && self.viewport.active;
        let results_s = format_thousands_u64(results_len as u64);
        let ms_s = self.elapsed_ms.to_string();
        let status_summary_text = if let Some(ref note) = self.action_notice {
            note.clone()
        } else if self.service_initializing {
            i18n::tr_zh_str("索引服务唤醒中 · 就绪后自动呈现全盘文件")
        } else if let Some((scanned, total)) = self.scan_progress {
            let scanned_s = format_thousands_u64(scanned);
            let total_s = format_thousands_u64(total);
            i18n::tr_zh_fmt_str(
                "全文穿透扫描中 · 已匹配 {{count}} 项 · 进度 {{scanned}}/{{total}} · {{ms}} ms",
                &[
                    ("count", results_s.as_str()),
                    ("scanned", scanned_s.as_str()),
                    ("total", total_s.as_str()),
                    ("ms", ms_s.as_str()),
                ],
            )
        } else if self.db_stats.indexing || self.db_stats.rebuild_in_progress {
            let phase_txt = localize_index_phase(&self.db_stats.phase);
            let drv = if self.db_stats.current_drive.is_empty() {
                String::new()
            } else {
                i18n::tr_zh_fmt_str(
                    " {{drive}}盘",
                    &[("drive", self.db_stats.current_drive.as_str())],
                )
            };
            i18n::tr_zh_fmt_str(
                "{{phase}}{{drive}} · {{count}} 项 · {{ms}} ms{{sel}}",
                &[
                    ("phase", phase_txt.as_str()),
                    ("drive", drv.as_str()),
                    ("count", results_s.as_str()),
                    ("ms", ms_s.as_str()),
                    ("sel", selected_footer_str.as_str()),
                ],
            )
        } else if is_empty_all_browse {
            i18n::tr_zh_fmt_str(
                "共 {{count}} 项 · {{ms}} ms{{pos}}{{sel}}",
                &[
                    ("count", results_s.as_str()),
                    ("ms", ms_s.as_str()),
                    ("pos", row_pos_str.as_str()),
                    ("sel", selected_footer_str.as_str()),
                ],
            )
        } else if ipc_online && total_idx_display > 0 {
            let total_s = format_thousands_u64(total_idx_display);
            i18n::tr_zh_fmt_str(
                "命中 {{count}} / {{total}} 项 · {{ms}} ms{{pos}}{{sel}}",
                &[
                    ("count", results_s.as_str()),
                    ("total", total_s.as_str()),
                    ("ms", ms_s.as_str()),
                    ("pos", row_pos_str.as_str()),
                    ("sel", selected_footer_str.as_str()),
                ],
            )
        } else if ipc_online {
            i18n::tr_zh_fmt_str(
                "索引在线 · 命中 {{count}} 项 · {{ms}} ms{{pos}}{{sel}}",
                &[
                    ("count", results_s.as_str()),
                    ("ms", ms_s.as_str()),
                    ("pos", row_pos_str.as_str()),
                    ("sel", selected_footer_str.as_str()),
                ],
            )
        } else {
            i18n::tr_zh_fmt_str(
                "离线预览 · 命中 {{count}} 项 · {{ms}} ms{{sel}}",
                &[
                    ("count", results_s.as_str()),
                    ("ms", ms_s.as_str()),
                    ("sel", selected_footer_str.as_str()),
                ],
            )
        };
        let preview_hk_footer = if self.settings.preview_shortcut.trim().is_empty() {
            "Space".to_string()
        } else {
            self.settings.preview_shortcut.clone()
        };
        let mode_badge_label = match self.search_mode {
            "content" => Some(i18n::tr_zh("仅全文")),
            "both" => Some(i18n::tr_zh("同步扫正文")),
            _ => None,
        };

        v_flex()
            .id("search-root")
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .when(self.column_resize_drag.is_some(), |el| {
                el.cursor_col_resize()
            })
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_column_resize_move(ev, cx);
                this.handle_column_reorder_move(ev, cx);
                this.handle_category_drag_move(ev, cx);
                this.handle_result_order_drag_move(ev, cx);
                this.handle_vscroll_drag_move(ev, cx);
                this.handle_hscroll_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.finish_column_resize(cx);
                    this.finish_column_reorder(cx);
                    this.finish_category_drag(window, cx);
                    this.finish_result_order_drag(cx);
                    this.finish_vscroll_drag(cx);
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.finish_column_resize(cx);
                    this.finish_column_reorder(cx);
                    this.finish_category_drag(window, cx);
                    this.finish_result_order_drag(cx);
                    this.finish_vscroll_drag(cx);
                    this.finish_hscroll_drag(cx);
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极简 36px 可拖动顶栏（移除冗余的「文件名|智能混合|全文内容」分段器，保持绝佳呼吸留白）
            .child(
                TitleBar::new().child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .when(!rtl, |d| d.pr(px(8.0)))
                        .when(rtl, |d| d.pl(px(8.0)))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(px(8.0))
                                .items_center()
                                .child(tools3000_brand_logo(17.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or(
                                            "search.title",
                                            SEARCH_WINDOW_TITLE,
                                            "Tools3000 Search",
                                        )),
                                )
                                .child(div().size(px(6.0)).flex_shrink_0().rounded(px(99.0)).bg(status_dot_color))
                                .when_some(mode_badge_label, |row, ml| {
                                    row.child(
                                        titlebar_clickable(
                                            h_dir()
                                                .id("titlebar-reset-fast-mode")
                                                .flex_shrink_0()
                                                .px(px(6.5))
                                                .py(px(1.0))
                                                .gap(px(4.0))
                                                .items_center()
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .tooltip(|w, cx| {
                                                    gpui_kit::component::tooltip::Tooltip::new(
                                                        i18n::tr_zh(
                                                            "点击切回极速文件名模式（<5ms，按需搜正文）",
                                                        ),
                                                    )
                                                    .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_search_mode("name", window, cx);
                                                    this.action_notice = Some(i18n::tr_zh_str(
                                                        "已切回极速文件名模式（仅显式指定时扫描正文）",
                                                    ));
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .child(ml),
                                                )
                                                .child(
                                                    lucide_svg("x", 10.5)
                                                        .text_color(pal.accent_text),
                                                ),
                                        ),
                                    )
                                }),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.5))
                                .items_center()
                                // 固定常用搜索浮卡（支持一键固定、新建/编辑、浏览目录、排序与删除）
                                .child(
                                    title_icon_btn(
                                        "search-pin-query",
                                        self.pinned_popover_open || current_pinned,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_popover_open = !this.pinned_popover_open;
                                        if this.pinned_popover_open {
                                            this.history_dropdown_open = false;
                                            this.prefs_drawer_open = false;
                                            this.syntax_help_open = false;
                                            this.column_menu = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("star", 13.5).text_color(
                                        if current_pinned || self.pinned_popover_open {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        },
                                    )),
                                )
                                // 搜索历史下拉 (Alt+Down / Ctrl+H)
                                .child(
                                    title_icon_btn(
                                        "search-history-toggle",
                                        self.history_dropdown_open,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.history_dropdown_open = !this.history_dropdown_open;
                                        this.history_active_idx = 0;
                                        if this.history_dropdown_open {
                                            this.prefs_drawer_open = false;
                                            this.syntax_help_open = false;
                                            this.pinned_popover_open = false;
                                            this.column_menu = None;
                                            this.fetch_search_history(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("history", 13.5).text_color(
                                        if self.history_dropdown_open {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        },
                                    )),
                                )
                                // 5-Tab 浮动搜索设置弹窗（零挤压主表：视图 / 网页 / 索引与排除 / 书签来源 / 全文格式）
                                .child(
                                    title_icon_btn("search-prefs-toggle", self.prefs_drawer_open)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs_drawer_open = !this.prefs_drawer_open;
                                            if this.prefs_drawer_open {
                                                this.syntax_help_open = false;
                                                this.history_dropdown_open = false;
                                                this.pinned_popover_open = false;
                                                this.column_menu = None;
                                                this.fetch_remote_settings(false, cx);
                                                this.fetch_system_drives(cx);
                                                this.fetch_db_stats(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("sliders-horizontal", 13.5).text_color(
                                            if self.prefs_drawer_open {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            },
                                        )),
                                )
                                // 语法速查抽屉
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("search-syntax-toggle")
                                            .flex_shrink_0()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if self.syntax_help_open {
                                                pal.control_active
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if self.syntax_help_open {
                                                pal.border_strong
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if self.syntax_help_open {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.syntax_help_open = !this.syntax_help_open;
                                        if this.syntax_help_open {
                                            this.prefs_drawer_open = false;
                                            this.history_dropdown_open = false;
                                            this.pinned_popover_open = false;
                                            this.column_menu = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child("?"),
                                )
                                // 检视栏折叠/展开钮（非空态时显示）
                                .when(!is_empty_home, |row| {
                                    row.child(
                                        title_icon_btn(
                                            "search-inspector-toggle",
                                            self.inspector_open,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.inspector_open = !this.inspector_open;
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg(
                                                if self.inspector_open {
                                                    "panel-left-close"
                                                } else {
                                                    "panel-left-open"
                                                },
                                                13.5,
                                            )
                                            .text_color(pal.text_secondary),
                                        ),
                                    )
                                })
                                // 置顶按钮 (Ctrl+P)
                                .child(
                                    title_icon_btn("search-pin-toggle", self.pinned)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_pinned(cx);
                                        }))
                                        .child(lucide_svg("pin", 13.5).text_color(if self.pinned {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })),
                                )
                                // 深浅主题切换
                                .child(
                                    title_icon_btn("search-toggle-theme", false)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_appearance(
                                                !this.dark,
                                                this.accent.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg(
                                                if self.dark { "sun" } else { "moon" },
                                                13.5,
                                            )
                                            .text_color(pal.text_secondary),
                                        ),
                                ),
                        ),
                ),
            )
            // 2. 全宽无缝 Spotlight 雪白主搜索栏（彻底告别灰框套白框，1:1 对齐旧版图 2 通透呼吸感）
            .child(
                h_dir()
                    .w_full()
                    .h(px(48.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(18.0))
                    .bg(canvas_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline)
                    .child(lucide_svg("search", 17.5).flex_shrink_0().text_color(pal.text_muted))
                    // 显式浏览器搜索引擎胶囊徽标（输入 `bi ` / `g ` / `bd ` / `gh ` 瞬时激活）
                    .when_some(self.active_web_engine(), |row, eng| {
                        let dot_col = crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                        row.child(
                            h_dir()
                                .h(px(26.0))
                                .px(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(5.5))
                                .items_center()
                                .flex_shrink_0()
                                .child(div().size(px(6.5)).rounded(px(99.0)).bg(dot_col))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(eng.name),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-web-eng")
                                        .size(px(18.0))
                                        .rounded(px(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clear_active_web_engine(window, cx);
                                        }))
                                        .child(lucide_svg("x", 11.0).text_color(pal.accent_text)),
                                ),
                        )
                    })
                    // 文件夹作用域芯片 (folderScope)
                    .when_some(self.folder_scope.clone(), |row, scope| {
                        let label = folder_scope_display_label(&scope);
                        row.child(
                            h_dir()
                                .h(px(26.0))
                                .px(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(5.0))
                                .items_center()
                                .flex_shrink_0()
                                .child(lucide_svg("folder", 12.5).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .max_w(px(160.0))
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .truncate()
                                        .child(ltr_isolate(&label)),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-folder")
                                        .size(px(18.0))
                                        .rounded(px(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_folder_scope(None, window, cx);
                                        }))
                                        .child(lucide_svg("x", 11.0).text_color(pal.accent_text)),
                                ),
                        )
                    })
                    // 分类作用域芯片（选中非 all 时呈现，支持「全文 · 文档/代码」子范围）
                    .when(self.category != "all", |row| {
                        let spec = SEARCH_CATEGORIES
                            .iter()
                            .find(|c| c.id == self.category)
                            .copied()
                            .unwrap_or(SEARCH_CATEGORIES[0]);
                        let chip_label = match (self.category, self.content_sub_scope) {
                            ("content", Some("doc")) => i18n::tr_zh("文档内容"),
                            ("content", Some("code")) => i18n::tr_zh("代码内容"),
                            ("content", _) => i18n::t("search.catContent"),
                            _ => localized_category_label(spec.id, spec.label),
                        };
                        let is_content_chip = self.category == "content";
                        row.child(
                            h_dir()
                                .h(px(26.0))
                                .px(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(if is_content_chip {
                                    pal.accent_soft
                                } else {
                                    pal.control_track
                                })
                                .border_1()
                                .border_color(if is_content_chip {
                                    pal.accent_border
                                } else {
                                    pal.border_subtle
                                })
                                .gap(px(5.0))
                                .items_center()
                                .flex_shrink_0()
                                .child(lucide_svg(spec.icon, 12.5).text_color(if is_content_chip {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                }))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_content_chip {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(chip_label),
                                )
                                .child(
                                    div()
                                        .id("chip-clear-cat")
                                        .size(px(18.0))
                                        .rounded(px(R_CHIP))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_category("all", window, cx);
                                        }))
                                        .child(lucide_svg("x", 11.0).text_color(
                                            if is_content_chip {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            },
                                        )),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(crate::typography::TYPE_TITLE))
                            .text_start_dir()
                            .child(
                                Input::new(&self.query_input)
                                    .appearance(false)
                                    .large(),
                            ),
                    )
                    .when(!self.query.is_empty(), |row| {
                        row.child(
                            clear_search_capsule(
                                "search-clear-query",
                                if vp_w >= 540.0 { Some("清空") } else { None },
                                pal,
                            )
                            .flex_shrink_0()
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                    "清空搜索关键词 (Esc)",
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.query.clear();
                                this.query_input.update(cx, |st, cx| {
                                    st.set_value(String::new(), window, cx);
                                    st.focus(window, cx);
                                });
                                this.trigger_search(cx);
                            })),
                        )
                    })
                    // 浏览器网页直搜双段胶囊（一键用默认引擎搜 + 箭头速切任意引擎）
                    .when(self.settings.web_search.enabled, |row| {
                        let def_eng = self
                            .active_web_engine()
                            .or_else(|| self.default_web_engine());
                        let def_label = def_eng
                            .as_ref()
                            .map(|e| e.name.clone())
                            .unwrap_or_else(|| "Bing".into());
                        let has_q = !self.query.trim().is_empty();
                        let q_click = self.query.clone();
                        let eid_click = def_eng.as_ref().map(|e| e.id.clone());
                        row.child(
                            h_dir()
                                .flex_shrink_0()
                                .h(px(26.0))
                                .rounded(px(R_CONTROL))
                                .bg(if self.web_quick_picker_open || self.active_web_engine_id.is_some() {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                })
                                .border_1()
                                .border_color(if self.web_quick_picker_open || self.active_web_engine_id.is_some() {
                                    pal.accent_border
                                } else {
                                    pal.border_subtle
                                })
                                .overflow_hidden()
                                .items_center()
                                .child(
                                    h_dir()
                                        .id("search-web-direct-btn")
                                        .h_full()
                                        .px(px(7.5))
                                        .gap(px(4.5))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip({
                                            let lbl = def_label.clone();
                                            move |w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    i18n::tr_zh_fmt(
                                                        "使用 {{engine}} 在浏览器搜索 (Shift+Enter)",
                                                        &[("engine", lbl.as_str())],
                                                    ),
                                                )
                                                .build(w, cx)
                                            }
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if has_q {
                                                this.open_web_search_with_engine(
                                                    eid_click.as_deref(),
                                                    &q_click,
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                this.web_quick_picker_open = !this.web_quick_picker_open;
                                                cx.notify();
                                            }
                                        }))
                                        .child(lucide_svg("globe", 12.5).text_color(pal.accent_text))
                                        .when(vp_w >= 580.0, |b| {
                                            b.child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(if has_q {
                                                        i18n::tr_zh_fmt(
                                                            "{{engine}} 搜",
                                                            &[("engine", def_label.as_str())],
                                                        )
                                                    } else {
                                                        SharedString::from(def_label.clone())
                                                    }),
                                            )
                                        }),
                                )
                                .child(div().w(px(1.0)).h(px(14.0)).bg(pal.border_hairline))
                                .child(
                                    div()
                                        .id("search-web-picker-trigger")
                                        .h_full()
                                        .px(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.web_quick_picker_open = !this.web_quick_picker_open;
                                            if this.web_quick_picker_open {
                                                this.prefs_drawer_open = false;
                                                this.history_dropdown_open = false;
                                                this.pinned_popover_open = false;
                                                this.syntax_help_open = false;
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("chevron-down", 11.5)
                                                .text_color(pal.text_muted),
                                        ),
                                ),
                        )
                    })
                    .when(self.searching && !self.service_initializing, |row| {
                        row.child(Spinner::new().color(pal.accent))
                    })
                    .when(query_requests_path_match(&self.query), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .px(px(7.0))
                                .py(px(2.5))
                                .rounded(px(R_CHIP))
                                .bg(pal.control_track)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh("路径模式")),
                        )
                    }),
            )
            // 2b. 智能语法补全悬浮提示条（输入 `:` / `dm:` / `dc:` / `size:` / `ext:` / `depth:` / `len:` 实时出现，Tab 填入）
            .when_some(active_syntax_comp, |col, comp| {
                col.child(self.render_syntax_autocomplete_bar(&comp, pal, cx))
            })
            // 3. 12 分类单行拖拽栏 + 右侧排序复位胶囊 / 绿点命中数 / 导出 CSV (N)
            .child(self.render_category_bar_v2(
                &ordered_cats,
                results_len,
                total_idx_display,
                vp_w,
                pal,
                cx,
            ))
            // 4. 实时计算器 / 暖机与错误提示条（语法速查与历史搜索均已升级为顶层独立浮窗，绝不挤占或被结果区遮挡）
            .when_some(self.calc_result.clone(), |col, calc| {
                col.child(div().px(px(14.0)).py(px(6.0)).child(self.render_calculator_banner(&calc, pal, cx)))
            })
            .when(self.service_initializing, |col| {
                col.child(
                    h_dir()
                        .mx(px(14.0))
                        .my(px(5.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(Spinner::new().color(pal.accent))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .child(i18n::tr_zh(
                                            "全盘索引服务正在极速加载，就绪后自动刷新结果…",
                                        )),
                                ),
                        )
                        .child(pulsing_status_pill(
                            "search-warmup-pill",
                            pal.accent,
                            i18n::tr_zh_str("自动重连中"),
                            pal,
                        )),
                )
            })
            .when_some(
                if self.service_initializing {
                    None
                } else {
                    self.error_banner.clone()
                },
                |col, err| {
                    col.child(
                        h_dir()
                            .mx(px(14.0))
                            .my(px(5.0))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3E }))
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .child(err),
                            ),
                    )
                },
            )
            // 5. 全宽无缝纯白主舞台（0 外套框！逻辑末端 14px 4 态自适应滚动条物理贴齐窗口边缘！）
            .child(
                h_dir()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(canvas_bg)
                    .overflow_hidden()
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(
                        if let Some(active_eng) = self.active_web_engine() {
                            self.render_web_search_stage(&active_eng, pal, cx)
                                .into_any_element()
                        } else if is_empty_home {
                            self.render_empty_home_stage(pal, cx).into_any_element()
                        } else if results_len == 0 {
                            let empty_title = if self.service_initializing {
                                i18n::tr_zh("全盘索引服务正在极速加载，就绪后自动刷新结果…")
                            } else if self.searching {
                                i18n::tr_zh("正在极速检索…")
                            } else if self.calc_result.is_some() {
                                i18n::tr_zh("上方已呈现实时计算结果，按 Enter 直接复制")
                            } else if !ipc_online {
                                i18n::tr_zh("离线常用目录未命中（请经 Tools3000.exe 启动以启用全盘 MFT 索引）")
                            } else {
                                i18n::tr_zh(
                                    "本地未命中匹配项 — 可直接按 Shift+Enter 用浏览器网页搜索，或按 Enter 穿透全文内容",
                                )
                            };
                            let show_content_cta = !self.searching
                                && !self.service_initializing
                                && !self.query.trim().is_empty()
                                && self.calc_result.is_none()
                                && !is_effective_content_search(
                                    &self.query,
                                    self.category,
                                    self.search_mode,
                                )
                                && !is_local_only_prefix_query(&self.query, self.category);
                            let show_web_cta = self.settings.web_search.enabled
                                && !self.searching
                                && !self.query.trim().is_empty()
                                && self.calc_result.is_none();
                            let def_web_eng = self.default_web_engine();
                            let quick_web_engines: Vec<WebSearchEngine> = self
                                .settings
                                .web_search
                                .engines
                                .iter()
                                .filter(|e| e.enabled)
                                .take(6)
                                .cloned()
                                .collect();
                            let q_empty = self.query.trim().to_string();
                            v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .px(px(24.0))
                                .gap(px(12.0))
                                .child(if self.service_initializing || self.searching {
                                    Spinner::new().color(pal.accent).into_any_element()
                                } else {
                                    div()
                                        .size(px(38.0))
                                        .rounded(px(R_CARD))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_svg("search", 18.0).text_color(pal.text_muted))
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(empty_title),
                                )
                                .when(show_web_cta || show_content_cta, |col| {
                                    let q_btn = q_empty.clone();
                                    let def_name = def_web_eng
                                        .as_ref()
                                        .map(|e| e.name.clone())
                                        .unwrap_or_else(|| "Bing".into());
                                    let def_id = def_web_eng.as_ref().map(|e| e.id.clone());
                                    col.child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .flex_wrap()
                                            .justify_center()
                                            .when(show_web_cta, |row| {
                                                row.child(
                                                    Button::new("empty-web-search-btn")
                                                        .primary()
                                                        .h(px(BTN_H_STANDARD))
                                                        .px(px(14.0))
                                                        .icon(t3k_btn_icon("globe"))
                                                        .label(i18n::tr_zh_fmt(
                                                            "用 {{engine}} 浏览器搜索 (Shift+Enter)",
                                                            &[("engine", def_name.as_str())],
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_web_search_with_engine(
                                                                    def_id.as_deref(),
                                                                    &q_btn,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            })
                                            .when(show_content_cta, |row| {
                                                row.child(
                                                    Button::new("empty-switch-content")
                                                        .outline()
                                                        .h(px(BTN_H_STANDARD))
                                                        .px(px(14.0))
                                                        .icon(t3k_btn_icon("file-text"))
                                                        .label(i18n::tr_zh("按需穿透全文内容 (Enter)"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.set_category(
                                                                    "content", window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                })
                                .when(show_web_cta && !quick_web_engines.is_empty(), |col| {
                                    col.child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .justify_center()
                                            .children(quick_web_engines.into_iter().enumerate().map(
                                                |(i, eng)| {
                                                    let eid = eng.id.clone();
                                                    let q_go = q_empty.clone();
                                                    let dot_c = crate::theme_bridge::calibrated_rgb(
                                                        engine_brand_hex(&eng.id),
                                                    );
                                                    h_dir()
                                                        .id(SharedString::from(format!(
                                                            "empty-web-chip-{i}"
                                                        )))
                                                        .h(px(26.0))
                                                        .px(px(9.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(pal.wash_strong)
                                                                .border_color(pal.border_strong)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_web_search_with_engine(
                                                                    Some(&eid),
                                                                    &q_go,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .size(px(6.0))
                                                                .rounded(px(99.0))
                                                                .bg(dot_c),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(eng.name),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .into_any_element()
                        } else {
                            let web_top =
                                is_web_prioritized_before_files(&self.settings.result_type_order);
                            let web_strip = if self.category == "all" {
                                self.render_web_result_strip(pal, web_top, cx)
                            } else {
                                None
                            };
                            let (top_strip, bottom_strip) = if web_top {
                                (web_strip, None)
                            } else {
                                (None, web_strip)
                            };
                            v_flex()
                                .size_full()
                                .overflow_hidden()
                                .when_some(top_strip, |col, el| col.child(el))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .child(self.render_results_table(
                                            &table_layout,
                                            available_table_w,
                                            pal,
                                            cx,
                                        )),
                                )
                                .when_some(bottom_strip, |col, el| col.child(el))
                                .into_any_element()
                        },
                    ))
                    // 可折叠逻辑末端 Live Inspector（空态自动隐藏，非空态随用户开关呈现）
                    .when(show_inspector, |row| {
                        row.child(
                            div()
                                .h_full()
                                .border_start_1()
                                .border_color(pal.border_hairline)
                                .child(self.render_inspector_panel(selected_hit, pal, cx)),
                        )
                    }),
            )
            // 6. 非阻断全文深扫暂停横幅 & 右键排除目录一键撤销横幅
            .when_some(self.content_scan_paused.clone(), |col, paused| {
                col.child(self.render_content_paused_banner(&paused, pal, cx))
            })
            .when_some(self.last_excluded_undo_path.clone(), |col, p| {
                col.child(self.render_exclude_undo_banner(&p, pal, cx))
            })
            // 7. 高信息密度可交互底部状态栏（多语言 + RTL 镜像 + 长语种弹性换行防重叠）
            .child(
                desktop_status_bar(pal)
                    .flex_row_dir()
                    .flex_wrap()
                    .h_auto()
                    .min_h(px(28.0))
                    .py(px(3.0))
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .gap(px(6.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().size(px(6.0)).flex_shrink_0().rounded(px(99.0)).bg(status_dot_color))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .truncate()
                                    .child(status_summary_text),
                            )
                            // 一键 F5 刷新重建索引小按钮
                            .child(
                                h_dir()
                                    .id("status-rebuild-btn")
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(R_CHIP))
                                    .gap(px(3.5))
                                    .items_center()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rebuild_index(cx);
                                    }))
                                    .child(lucide_svg("refresh-cw", 11.0).text_color(pal.text_muted))
                                    .child(kbd_cap_compact("F5", pal)),
                            )
                            // Live / 已暂停 实时监控切换胶囊
                            .child(
                                h_dir()
                                    .id("status-live-toggle")
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(R_CHIP))
                                    .gap(px(4.0))
                                    .items_center()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .bg(if self.settings.live_refresh_enabled {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_live_refresh(cx);
                                    }))
                                    .child(
                                        lucide_svg(
                                            if self.settings.live_refresh_enabled {
                                                "play"
                                            } else {
                                                "pause"
                                            },
                                            10.0,
                                        )
                                        .text_color(if self.settings.live_refresh_enabled {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if self.settings.live_refresh_enabled {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(if self.settings.live_refresh_enabled {
                                                i18n::tr_zh("实时")
                                            } else {
                                                i18n::tr_zh("已暂停")
                                            }),
                                    ),
                            )
                            // 全文扫描中「停止 (search.cancel)」按钮
                            .when(self.searching || self.progressive_scan.is_some(), |row| {
                                row.child(
                                    h_dir()
                                        .id("status-stop-scan")
                                        .px(px(7.0))
                                        .py(px(1.0))
                                        .rounded(px(R_CHIP))
                                        .gap(px(3.5))
                                        .items_center()
                                        .flex_shrink_0()
                                        .cursor_pointer()
                                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x36 } else { 0x1A }))
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_active_search(cx);
                                            this.action_notice =
                                                Some(i18n::tr_zh_str("已中止当前检索"));
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("x", 10.5).text_color(pal.danger))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.danger)
                                                .child(i18n::tr_zh("停止")),
                                        ),
                                )
                            }),
                    )
                    // 逻辑末端可点击微操作实体键帽（键帽内部恒定 LTR，容器弹性折行绝不重叠）
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("status-act-open")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.handle_enter_primary(false, window, cx);
                                    }))
                                    .child(kbd_cap_compact("Enter", pal))
                                    .child(i18n::tr_zh("打开")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-folder")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_selected(true, window, cx);
                                    }))
                                    .child(kbd_combo_compact("Ctrl+Enter", pal))
                                    .child(i18n::tr_zh("目录")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-preview")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_selected(true, cx);
                                    }))
                                    .child(kbd_combo_compact(&preview_hk_footer, pal))
                                    .child(i18n::tr_zh("预览")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-copy")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_selected_file_entity(cx);
                                    }))
                                    .child(kbd_combo_compact("Ctrl+C", pal))
                                    .child(i18n::t("common.copy")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-export")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_results_csv(cx);
                                    }))
                                    .child(kbd_combo_compact("Ctrl+E", pal))
                                    .child(i18n::t("common.export")),
                            )
                            .child(
                                h_dir()
                                    .id("status-act-esc")
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_search_window(window, cx);
                                    }))
                                    .child(kbd_cap_compact("Esc", pal))
                                    .child(i18n::t("common.close")),
                            ),
                    ),
            )
            // 8. 全套浮层与事件捕获幕（按 Z 序分层叠加）
            .when_some(self.context_menu.clone(), |root, menu| {
                root.child(self.render_context_menu_overlay(&menu, pal, cx))
            })
            .when_some(self.column_menu.clone(), |root, menu| {
                root.child(self.render_column_menu_overlay(&menu, vp_h, pal, cx))
            })
            .when_some(self.cat_context_menu, |root, menu| {
                root.child(self.render_category_context_menu(menu, pal, cx))
            })
            .when(self.pinned_popover_open, |root| {
                root.child(self.render_pinned_searches_popover(vp_w, vp_h, pal, cx))
            })
            .when(self.web_quick_picker_open, |root| {
                root.child(self.render_web_quick_picker_overlay(pal, cx))
            })
            .when(self.history_dropdown_open, |root| {
                root.child(self.render_history_popover_overlay(vp_w, vp_h, pal, cx))
            })
            .when(self.prefs_drawer_open, |root| {
                root.child(self.render_prefs_popover_overlay(vp_w, vp_h, pal, cx))
            })
            .when(self.syntax_help_open, |root| {
                root.child(self.render_syntax_help_modal(vp_w, vp_h, pal, cx))
            })
            .when_some(self.pinned_editor_modal.clone(), |root, modal| {
                root.child(self.render_pinned_editor_modal(&modal, pal, cx))
            })
            .when_some(self.column_manager_modal.clone(), |root, modal| {
                root.child(self.render_column_manager_modal(&modal, pal, cx))
            })
            .when_some(self.property_picker_modal.clone(), |root, modal| {
                root.child(self.render_property_picker_modal(&modal, pal, cx))
            })
            .when_some(self.rename_modal.clone(), |root, modal| {
                root.child(self.render_rename_modal_overlay(&modal, pal, cx))
            })
            .when(self.column_resize_drag.is_some(), |root| {
                root.child(self.render_column_resize_scrim(cx))
            })
            .when(
                self.column_reorder_drag.as_ref().is_some_and(|d| d.active),
                |root| root.child(self.render_column_reorder_scrim(window, pal, cx)),
            )
            .when(
                self.cat_reorder_drag.as_ref().is_some_and(|d| d.active),
                |root| root.child(self.render_category_reorder_scrim(window, pal, cx)),
            )
            .when(
                self.result_order_drag.as_ref().is_some_and(|d| d.active),
                |root| root.child(self.render_result_order_drag_scrim(window, pal, cx)),
            )
            .when(self.vscroll_drag.is_some(), |root| {
                root.child(self.render_vscroll_drag_scrim(cx))
            })
            .when(self.hscroll_drag.is_some(), |root| {
                root.child(self.render_hscroll_drag_scrim(cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_backend_search_mode_never_emits_invalid_filename_token() {
        assert_eq!(canonical_backend_search_mode("name"), "name");
        assert_eq!(canonical_backend_search_mode("filename"), "name");
        assert_eq!(canonical_backend_search_mode("content"), "content");
        assert_eq!(canonical_backend_search_mode("both"), "both");
    }

    #[test]
    fn path_query_tokenizer_splits_backslash_and_whitespace() {
        assert!(query_requests_path_match("项目\\设计稿"));
        assert!(!query_requests_path_match("项目 设计稿"));
        assert_eq!(
            tokenize_search_query("项目\\设计稿"),
            vec!["项目".to_string(), "设计稿".to_string()]
        );
    }

    #[test]
    fn escape_dismiss_requires_unmodified_escape_key() {
        assert!(should_dismiss_on_escape("escape", false, false, false));
        assert!(should_dismiss_on_escape("Escape", false, false, false));
        assert!(!should_dismiss_on_escape("escape", true, false, false));
        assert!(!should_dismiss_on_escape("escape", false, true, false));
        assert!(!should_dismiss_on_escape("enter", false, false, false));
    }

    #[test]
    fn quick_calculator_evaluates_math_functions_radix_and_units() {
        let r1 = eval_quick_calculator("(12 + 8) * 3 - 4 / 2").expect("arith");
        assert_eq!(r1.copy_value, "58");
        assert_eq!(r1.equation_text, "(12 + 8) * 3 - 4 / 2 = 58");

        let r2 = eval_quick_calculator("0.1 + 0.2").expect("float precision");
        assert_eq!(r2.copy_value, "0.3");

        let r3 = eval_quick_calculator("sqrt(144) + abs(-5) + log10(100)").expect("funcs");
        assert_eq!(r3.copy_value, "19");

        let r4 = eval_quick_calculator("2^10").expect("power");
        assert_eq!(r4.copy_value, "1024");

        let r5 = eval_quick_calculator("255 to hex").expect("radix hex");
        assert_eq!(r5.display_value, "0xFF");
        assert_eq!(r5.bases.as_ref().unwrap().bin, "0b11111111");

        let r6 = eval_quick_calculator("0xFF").expect("hex literal");
        assert_eq!(r6.copy_value, "255");
        assert_eq!(r6.bases.as_ref().unwrap().hex, "0xFF");

        let r7 = eval_quick_calculator("0b1010 + 6").expect("bin literal");
        assert_eq!(r7.copy_value, "16");

        let r8 = eval_quick_calculator("1024mb to gb").expect("storage unit");
        assert_eq!(r8.display_value, "1 GB");

        let r9 = eval_quick_calculator("37c to f").expect("temp unit");
        assert_eq!(r9.display_value, "98.6 °F");

        let r10 = eval_quick_calculator("cos(0) + sin(0)").expect("trig");
        assert_eq!(r10.copy_value, "1");

        let r11 = eval_quick_calculator("ln(e)").expect("ln(e)");
        assert_eq!(r11.copy_value, "1");
    }

    #[test]
    fn quick_calculator_supports_new_scientific_functions_and_yard_unit() {
        assert_eq!(eval_quick_calculator("sign(-42)").unwrap().copy_value, "-1");
        assert_eq!(eval_quick_calculator("sign(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sign(99)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("trunc(-3.9)").unwrap().copy_value, "-3");
        assert_eq!(eval_quick_calculator("trunc(4.8)").unwrap().copy_value, "4");
        assert_eq!(eval_quick_calculator("atan2(0, 1)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sinh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("cosh(0)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("tanh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("10yd to m").unwrap().display_value, "9.144 m");
        assert_eq!(eval_quick_calculator("1 yd to ft").unwrap().display_value, "3 ft");
    }

    #[test]
    fn quick_calculator_never_false_positives_on_files_dates_ips_or_plain_numbers() {
        assert!(eval_quick_calculator("2026-12-03").is_none());
        assert!(eval_quick_calculator("2026/12/03").is_none());
        assert!(eval_quick_calculator("192.168.1.1").is_none());
        assert!(eval_quick_calculator("v1.2.3").is_none());
        assert!(eval_quick_calculator("12345").is_none());
        assert!(eval_quick_calculator("项目\\设计稿").is_none());
        assert!(eval_quick_calculator("README.md").is_none());
        assert!(eval_quick_calculator("ext:png").is_none());
        assert!(eval_quick_calculator("app:code").is_none());
    }

    #[test]
    fn windows_filetime_formats_accurately_for_utc_and_local() {
        // 2026-12-14 01:30:00 UTC => Unix 1797211800 => FILETIME = 116444736000000000 + 1797211800 * 10_000_000
        let unix_secs: u64 = 1_797_211_800;
        let ft = FILETIME_UNIX_EPOCH_TICKS + unix_secs * FILETIME_TICKS_PER_SEC;
        assert_eq!(
            format_windows_filetime_utc(ft).as_deref(),
            Some("2026-12-14 01:30")
        );
        let local = format_windows_filetime_local(ft).expect("local formatted");
        assert_eq!(local.len(), 16);
        assert!(local.starts_with("2026-12-14 ") || local.starts_with("2026-12-13 "));
        assert!(format_windows_filetime_utc(0).is_none());
        assert!(format_windows_filetime_utc(FILETIME_UNIX_EPOCH_TICKS).is_none());
    }

    #[test]
    fn highlight_ranges_handle_ascii_and_cjk_safely() {
        let kws = extract_highlight_keywords("ext:rs 搜索 Report !draft");
        assert_eq!(kws, vec!["搜索".to_string(), "report".to_string()]);

        let text = "年度搜索_Final_REPORT.docx";
        let ranges = compute_highlight_ranges(text, &kws);
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "搜索");
        assert_eq!(&text[ranges[1].clone()], "REPORT");
    }

    #[test]
    fn folder_scope_injection_guards_or_branches() {
        let scope = normalize_folder_scope_path("D:/Work/Proj/").unwrap();
        assert_eq!(scope, "D:\\Work\\Proj");
        let q = apply_folder_scope_to_query("ext:rs | ext:toml", &scope);
        assert_eq!(q, "\"D:\\Work\\Proj\\\" ext:rs | \"D:\\Work\\Proj\\\" ext:toml");
    }

    #[test]
    fn base64_png_data_uri_decodes_to_gpui_image() {
        // 最小合法 1x1 透明 PNG
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let img = decode_icon_data_uri(png_uri).expect("valid png decoded");
        assert_eq!(img.format, ImageFormat::Png);
        assert!(!img.bytes.is_empty());
        assert!(decode_icon_data_uri("").is_none());
    }

    #[test]
    fn categories_and_syntax_guide_cover_full_production_specs() {
        assert_eq!(SEARCH_CATEGORIES.len(), 12);
        assert_eq!(SEARCH_CATEGORIES[3].id, "system");
        assert_eq!(SEARCH_CATEGORIES[3].prefix, "cmd:");
        assert!(is_local_only_prefix_query("env", "system"));
        assert_eq!(
            compose_backend_query("env", "system", None, None),
            "cmd:env"
        );
        assert_eq!(detect_explicit_category_from_query("cmd:env"), Some("system"));
        assert_eq!(strip_leading_category_prefix("cmd:env"), "env");
        assert_eq!(
            format_relative_dir_in_scope("D:\\Work\\Sub", Some("D:\\Work")),
            ".\\Sub"
        );
        assert_eq!(localize_index_phase("syncing"), "正在同步变更");
        assert!(SYNTAX_GUIDE_ITEMS.len() >= 40);
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "dc:thisweek"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "wfn:Cargo.toml"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "后缀:pdf;docx"));
        assert_eq!(
            compose_backend_query("dm:today", "doc", None, None),
            "doc: dm:today"
        );
        assert_eq!(
            compose_backend_query("size:>10mb", "doc", None, None),
            "doc: size:>10mb"
        );
        assert_eq!(visual_category_for_ext("server.ts", false), "code");
        assert_eq!(visual_category_for_ext("clip.m2ts", false), "video");
        assert_eq!(SYNTAX_TABS.len(), 5);
        assert_eq!(HOME_QUICK_EXAMPLES.len(), 6);
        assert!(is_initializing_error_text("Search service initializing"));
        assert!(is_initializing_error_text("starting index daemon"));
        assert!(!is_initializing_error_text("permission denied"));
    }

    #[test]
    fn parse_hit_preserves_filetime_snippets_and_never_drops_unlisted_extensions() {
        let ft = FILETIME_UNIX_EPOCH_TICKS + 1_797_211_800u64 * FILETIME_TICKS_PER_SEC;
        let sample = json!({
            "name": "方案.ofd",
            "path": "D:\\Docs\\方案.ofd",
            "isDirectory": false,
            "size": 2048,
            "lastWriteTime": ft,
            "runCount": 4,
            "snippets": [
                { "lineNumber": 12, "lineContent": "第一条命中" },
                { "lineNumber": 48, "lineContent": "第二条命中" }
            ]
        });
        let hit = parse_hit_from_json(&sample).expect("parsed");
        assert_eq!(hit.name, "方案.ofd");
        assert_eq!(hit.run_count, 4);
        assert_eq!(hit.snippets.len(), 2);
        assert_eq!(hit.snippets[0].line_number, 12);
        assert_ne!(hit.modified_label, "全盘索引");
        assert_eq!(hit.modified_label.len(), 16);
    }

    #[test]
    fn explicit_cancel_never_races_against_non_empty_replacement_query() {
        assert!(!should_dispatch_explicit_cancel_before_query(true, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, true));
        assert!(should_dispatch_explicit_cancel_before_query(true, true));
    }

    #[test]
    fn adaptive_search_debounce_matches_query_tier() {
        assert_eq!(resolve_search_debounce_ms("", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("   ", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("docs\\design", "all", "name"), 65);
        assert_eq!(resolve_search_debounce_ms("content:password", "all", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "content", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "all", "both"), 180);
    }

    #[test]
    fn empty_home_sections_are_hidden_by_default_and_configurable() {
        let def = SearchUserSettings::default();
        assert!(!def.show_pinned_on_empty);
        assert!(!def.show_history_on_empty);
        assert!(!def.keep_window_resident);
        assert_eq!(def.default_search_mode, "name");
        assert_eq!(def.ranking_profile, "balanced_frecency");
    }

    #[test]
    fn viewport_payload_forwards_max_results_disabled_types_and_independent_excludes() {
        let mut settings = SearchUserSettings::default();
        settings.exclude_hidden = true;
        settings.exclude_system = false;
        settings.max_results = 350;
        settings.disabled_result_types = vec!["bookmark".into(), "web".into()];

        let payload = compose_viewport_open_payload(&settings, 42, "report");
        assert_eq!(payload["excludeHidden"], json!(true));
        assert_eq!(payload["excludeSystem"], json!(false));
        assert_eq!(payload["maxResults"], json!(350));
        assert_eq!(payload["disabledResultTypes"], json!(["bookmark", "web"]));
    }

    #[test]
    fn remote_settings_sync_preserves_custom_max_results_and_detects_all_changes() {
        let mut settings = SearchUserSettings::default();
        let before = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");

        // 顶层 maxResults = 350 不应被 uiPreferences.maxResultLimit = 200 覆写 (P2-3)
        apply_remote_settings_to_struct(
            &mut settings,
            &json!({
                "maxResults": 350,
                "pinyinEnabled": false,
                "excludeHidden": true,
                "excludeSystem": false,
                "iconStyle": "vector",
                "uiPreferences": {
                    "maxResultLimit": 200,
                    "excludeGitAndModules": false
                }
            }),
        );
        assert_eq!(settings.max_results, 350);
        assert!(!settings.pinyin_enabled);
        assert!(settings.exclude_hidden);
        assert!(!settings.exclude_system);
        assert!(!settings.exclude_git_and_modules);
        assert_eq!(settings.icon_style, "vector");

        let after = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");
        assert!(before.needs_requery(&after));
        assert!(before.needs_redraw(&after));

        // 仅修改 iconStyle 或 webSearch 应触发重绘但不强制重搜
        let mut s2 = settings.clone();
        s2.icon_style = "native".into();
        let snap_icon = RemoteSearchSyncSnapshot::capture(&s2, "name", "all");
        assert!(!after.needs_requery(&snap_icon));
        assert!(after.needs_redraw(&snap_icon));
    }

    #[test]
    fn custom_content_formats_clean_stale_disabled_entries_on_add_and_remove() {
        let mut custom = Vec::new();
        let mut disabled = vec!["foo".to_string(), "bar".to_string()];

        let (added, dis_changed) = add_custom_content_formats(&mut custom, &mut disabled, ".FOO, baz");
        assert_eq!(added, 2);
        assert!(dis_changed);
        assert_eq!(custom, vec!["foo".to_string(), "baz".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);

        disabled.push("baz".to_string());
        remove_custom_content_format_entry(&mut custom, &mut disabled, "BAZ");
        assert_eq!(custom, vec!["foo".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);
    }

    #[test]
    fn drive_filter_guard_prevents_deselecting_last_remaining_drive() {
        let all = vec!["C".to_string(), "D".to_string()];
        // 全选态取消 D -> 仅剩 C
        let step1 = toggle_drive_selection(&[], &all, "d").expect("deselect D");
        assert_eq!(step1, vec!["C".to_string()]);
        // 仅剩 C 时再取消 C -> 被护栏拦截，防止反转为全盘
        assert!(toggle_drive_selection(&step1, &all, "c").is_err());
        // 单盘机器全选态取消唯一盘 -> 被护栏拦截
        assert!(toggle_drive_selection(&[], &["C".to_string()], "C").is_err());
        // 重新勾选 D -> 满盘归一化为空数组（全选语义）
        let step2 = toggle_drive_selection(&step1, &all, "D").expect("reselect D");
        assert!(step2.is_empty());
    }

    #[test]
    fn explicit_content_search_never_triggers_on_empty_or_media_categories() {
        // 默认文件名模式下，普通词绝不触发慢速全文扫描
        assert!(!is_effective_content_search("env", "all", "name"));
        assert!(!is_effective_content_search("环境变量", "all", "name"));
        // 显式指定全文分类或 content: 语法必触发
        assert!(is_effective_content_search("环境变量", "content", "name"));
        assert!(is_effective_content_search("content:环境变量", "all", "name"));
        assert!(is_effective_content_search("内容:预算", "all", "name"));
        // 即使在 both 模式下，空输入与视频/图片/音频/压缩包/文件夹/系统/应用/书签也绝不走 500 条正文扫描
        assert!(!is_effective_content_search("", "all", "both"));
        assert!(!is_effective_content_search("video:", "video", "both"));
        assert!(!is_effective_content_search("mp4", "video", "both"));
        assert!(!is_effective_content_search("pic:", "image", "both"));
        assert!(!is_effective_content_search("doc:", "doc", "both"));
        assert!(!is_effective_content_search("env", "system", "both"));
        // 非空文本查询在 both 下保留兼容
        assert!(is_effective_content_search("report", "all", "both"));
        assert!(is_effective_content_search("report", "doc", "both"));
    }

    #[test]
    fn progressive_content_sort_preserves_pinned_system_settings_at_top() {
        let mut pinned = parse_hit_from_json(&json!({
            "name": "编辑系统环境变量",
            "path": "cmd://env",
            "resultType": "command",
            "isSystemSetting": true,
            "topHitPinned": true
        }))
        .unwrap();
        pinned.content_relevance_tier = Some(5);
        let mut file_hit = parse_hit_from_json(&json!({
            "name": ".env",
            "path": "C:\\repo\\.env",
            "resultType": "file",
            "topHitPinned": false
        }))
        .unwrap();
        file_hit.content_relevance_tier = Some(0);
        let mut hits = vec![file_hit, pinned];
        sort_progressive_content_hits(&mut hits);
        assert_eq!(hits[0].name, "编辑系统环境变量");
        assert!(hits[0].top_hit_pinned);
    }
}
