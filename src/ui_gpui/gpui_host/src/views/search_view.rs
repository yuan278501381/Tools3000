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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, FontWeight,
    HighlightStyle, Image, ImageFormat, ImageSource, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    StyledText, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    animated_page_enter, desktop_status_bar, elevated_card, flat_divider, floating_shadows,
    friendly_backend_error, kbd_cap_compact, kbd_combo_compact, paper_surface, pill_shadows,
    pulsing_status_pill, segmented_item, segmented_track, svg_squircle, titlebar_clickable,
    tools3000_brand_logo, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
};
use crate::window_shell::{
    find_own_window_by_title, hide_own_window_by_title, is_own_window_visible,
    resize_and_center_own_window_dip,
};

const SEARCH_WINDOW_TITLE: &str = "Tools3000 全局秒搜";
const COLD_START_RETRY_INTERVAL_MS: u64 = 450;
const COLD_START_RETRY_MAX_SECS: u64 = 25;
const SEARCH_HISTORY_MAX_ITEMS: usize = 25;
const SEARCH_HISTORY_AUTO_RECORD_DELAY_MS: u64 = 1300;
const LIVE_WATCH_INTERVAL_MS: u64 = 3000;
const ICON_CACHE_MAX_ENTRIES: usize = 512;
const ICON_BATCH_MAX_ITEMS: usize = 40;
const DEFAULT_UNLIMITED_QUERY_LIMIT: u64 = 500;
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
                    | "sort"
                    | "orderby"
                    | "regex"
                    | "r"
                    | "pinyin"
                    | "py"
                    | "parent"
                    | "p"
                    | "path"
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

fn render_highlighted_text(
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
        background_color: Some(pal.accent_soft),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(text).with_highlights(ranges.into_iter().map(move |r| (r, hl)))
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

fn has_search_scope_prefix(expr: &str) -> bool {
    let norm = normalize_fullwidth_colon(expr);
    let Some((prefix, _)) = norm.split_once(':') else {
        return false;
    };
    let p = prefix.trim().to_ascii_lowercase();
    matches!(
        p.as_str(),
        "ext"
            | "extension"
            | "path"
            | "parent"
            | "p"
            | "in"
            | "folder"
            | "dir"
            | "file"
            | "doc"
            | "docs"
            | "document"
            | "pic"
            | "img"
            | "image"
            | "video"
            | "vid"
            | "audio"
            | "archive"
            | "zip"
            | "code"
            | "size"
            | "dm"
            | "dc"
            | "date"
            | "modified"
            | "created"
            | "content"
            | "b"
            | "bm"
            | "app"
            | "cmd"
            | "set"
            | "setting"
            | "settings"
            | "exact"
            | "wfn"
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
    pub modified_label: String,
    pub created_label: String,
    pub category: &'static str,
    pub result_type: String,
    pub ext_label: String,
    pub browser_source: Option<String>,
    pub command_hint: Option<String>,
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
    pub path: String,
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
}

#[derive(Debug, Clone)]
pub struct SearchUserSettings {
    pub default_search_mode: String,
    pub default_category: String,
    pub pinyin_enabled: bool,
    pub match_path: bool,
    pub case_sensitive: bool,
    pub max_results: u64,
    pub icon_style: String, // "native" | "vector"
    pub hide_on_blur: bool,
    pub hide_on_open: bool,
    pub clear_query_on_show: bool,
    pub keep_window_resident: bool,
    pub preview_shortcut: String,
    pub live_refresh_enabled: bool,
    pub enabled_drives: Vec<String>,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    pub exclude_git_and_modules: bool,
    pub custom_excluded_paths: Vec<String>,
    pub custom_content_formats: Vec<String>,
    pub disabled_content_formats: Vec<String>,
    pub pinned_searches: Vec<PinnedSearchItem>,
    pub category_order: Vec<String>,
    pub density: &'static str, // "compact" | "standard" | "comfortable"
    pub sort_field: &'static str, // "relevance" | "modified" | "name" | "size"
    pub sort_direction: &'static str, // "asc" | "desc"
}

impl Default for SearchUserSettings {
    fn default() -> Self {
        Self {
            default_search_mode: "name".into(),
            default_category: "all".into(),
            pinyin_enabled: true,
            match_path: false,
            case_sensitive: false,
            max_results: 100,
            icon_style: "native".into(),
            hide_on_blur: false,
            hide_on_open: false,
            clear_query_on_show: false,
            keep_window_resident: true,
            preview_shortcut: "Alt+P".into(),
            live_refresh_enabled: true,
            enabled_drives: Vec::new(),
            exclude_hidden: false,
            exclude_system: false,
            exclude_git_and_modules: true,
            custom_excluded_paths: Vec::new(),
            custom_content_formats: Vec::new(),
            disabled_content_formats: Vec::new(),
            pinned_searches: Vec::new(),
            category_order: SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect(),
            density: "standard",
            sort_field: "relevance",
            sort_direction: "desc",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CategorySpec {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    prefix: &'static str,
    placeholder_hint: &'static str,
}

const SEARCH_CATEGORIES: &[CategorySpec] = &[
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

/// 5 个语法分类 Tab（全部 / 文件与路径 / 正文内容 / 逻辑与正则 / 大小时间与计算器）
const SYNTAX_TABS: &[(&str, &str)] = &[
    ("all", "全部 (30)"),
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
    // 逻辑与正则 (6)
    SyntaxGuideItem { tab: "logic", group: "排除 NOT", example: "report !draft", desc: "包含 report 且排除含 draft 的条目", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "或 OR", example: "ext:jpg | ext:png", desc: "逻辑或组合条件，满足任一分支即可命中", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "正则", example: "regex:^app_\\d+\\.log$", desc: "正则表达式精确筛选复杂命名规律", highlight: true },
    SyntaxGuideItem { tab: "logic", group: "大小写", example: "case:Tools3000", desc: "强制区分大小写精确匹配", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "拼音", example: "pinyin:wd", desc: "显式按拼音首字母或全拼检索中文文件名", highlight: false },
    SyntaxGuideItem { tab: "logic", group: "禁拼音", example: "nopy:wd", desc: "关闭本词拼音展开，仅按英文字面匹配", highlight: false },
    // 大小时间、直达通道与计算器 (9)
    SyntaxGuideItem { tab: "meta_calc", group: "文件体积", example: "size:>10mb", desc: "按体积筛选（支持 kb/mb/gb 及 > < >= <=）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "修改时间", example: "dm:today", desc: "按修改日期筛选（today/yesterday/thisweek/2026-12）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "书签直搜", example: "b:github", desc: "离线秒搜 Edge/Chrome/Brave 书签（不唤醒索引）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "应用直搜", example: "app:code", desc: "离线秒搜开始菜单、App Paths 与便携应用", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "系统命令", example: "cmd:env", desc: "直达 35+ Windows 系统命令（env/services/hosts）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "系统设置", example: "set:display", desc: "直达 85+ Windows 10/11 系统设置（wifi/proxy/sound）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "科学计算", example: "exp(2) + log2(8)", desc: "离线科学计算（含 sqrt/atan2/sinh/cosh/tanh/pi）", highlight: true },
    SyntaxGuideItem { tab: "meta_calc", group: "进制换算", example: "255 to hex", desc: "程序员进制转换与运算（0xFF/0b1010/hex/bin/oct）", highlight: false },
    SyntaxGuideItem { tab: "meta_calc", group: "单位换算", example: "1024mb to gb", desc: "离线存储/长度(含 yd)/重量/时间/温度换算", highlight: false },
];

/// 4 档窗口尺寸预设
const WINDOW_SIZE_PRESETS: &[(&str, f32, f32)] = &[
    ("800×600", 800.0, 600.0),
    ("960×640", 960.0, 640.0),
    ("1180×720", 1180.0, 720.0),
    ("1400×800", 1400.0, 800.0),
];

// ─────────────────────────────────────────────────────────────────────────────
// 路径、分类、图标请求、排序、查询合成与 CSV 导出工具
// ─────────────────────────────────────────────────────────────────────────────

fn format_size(bytes: u64, is_dir: bool, result_type: &str) -> String {
    if result_type == "bookmark" {
        return "书签".into();
    }
    if result_type == "command" {
        return "命令".into();
    }
    if is_dir {
        return "文件夹".into();
    }
    if bytes == 0 && result_type == "app" {
        return "应用".into();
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
        | "csv" | "wps" | "wpt" | "et" | "dps" | "ofd" | "rtf" | "odt" | "epub" => "doc",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" | "ts" | "wmv" | "rmvb" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "ape" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" | "bz2" | "xz" | "apk" => "archive",
        "exe" | "msi" | "lnk" | "bat" | "cmd" | "appref-ms" => "app",
        "rs" | "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "cs" | "tsx" | "js" | "jsx" | "py"
        | "go" | "java" | "kt" | "vue" | "svelte" | "lua" | "rb" | "php" | "swift" | "dart"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "ps1" | "sh" | "html" | "css"
        | "scss" => "code",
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

fn visual_for_category(cat: &str, dark: bool) -> (&'static str, u32, &'static str) {
    match cat {
        "folder" => ("folder", if dark { 0x60A5FA } else { 0x2563EB }, "文件夹"),
        "image" => ("image", if dark { 0xFB7185 } else { 0xE11D48 }, "图片"),
        "doc" => ("file-text", if dark { 0x34D399 } else { 0x059669 }, "文档"),
        "code" => ("code", if dark { 0xA78BFA } else { 0x7C3AED }, "代码"),
        "app" => ("app-window", if dark { 0x22D3EE } else { 0x0891B2 }, "应用"),
        "command" => ("terminal", if dark { 0x38BDF8 } else { 0x0284C7 }, "命令"),
        "bookmark" => ("bookmark", if dark { 0xFBBF24 } else { 0xD97706 }, "书签"),
        "content" => ("file-text", if dark { 0x38BDF8 } else { 0x0284C7 }, "全文"),
        "archive" => ("archive", if dark { 0xFBBF24 } else { 0xD97706 }, "压缩包"),
        "video" => ("film", if dark { 0xF472B6 } else { 0xDB2777 }, "视频"),
        "audio" => ("music", if dark { 0x818CF8 } else { 0x4F46E5 }, "音频"),
        _ => ("file", if dark { 0x94A3B8 } else { 0x64748B }, "文件"),
    }
}

fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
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
    if is_effective_content_search(backend_query, category, search_mode) || search_mode == "both" {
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

fn is_effective_content_search(query: &str, category: &str, search_mode: &str) -> bool {
    category == "content"
        || search_mode == "content"
        || search_mode == "both"
        || query_has_content_syntax(query)
}

fn is_local_only_prefix_query(query: &str, category: &str) -> bool {
    if category == "app" || category == "bookmark" {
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

fn compose_backend_query(
    raw_trimmed: &str,
    category: &str,
    folder_scope: Option<&str>,
) -> String {
    if category == "app" || category == "bookmark" {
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
                        && !norm[2..].starts_with('/'))));
        if already {
            return raw_trimmed.to_string();
        }
        let prefix = if category == "app" { "app:" } else { "b:" };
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

    let has_prefix = has_search_scope_prefix(raw_trimmed);
    let base = if has_prefix || category == "all" || category == "content" {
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
    let command_hint = v
        .get("commandHint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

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
            .unwrap_or_else(|| "Windows 系统命令".into())
    } else {
        pb.parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    };

    let size_bytes = parse_u64_field(v, "size");
    let last_write_time = parse_u64_field(v, "lastWriteTime");
    let creation_time = parse_u64_field(v, "creationTime");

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
            "app" => "本地应用".into(),
            "bookmark" => browser_source
                .as_deref()
                .map(|b| format!("{b} 书签"))
                .unwrap_or_else(|| "浏览器书签".into()),
            "command" => "系统命令".into(),
            _ => "—".into(),
        });

    let created_label = format_windows_filetime_local(creation_time).unwrap_or_else(|| "—".into());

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
        "command" => "CMD".into(),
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
        modified_label,
        created_label,
        category,
        result_type,
        ext_label,
        browser_source,
        command_hint,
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

fn sort_hits(hits: &mut [SearchHit], sort_field: &str, sort_direction: &str) {
    if hits.len() <= 1 || sort_field == "relevance" {
        return;
    }
    let asc = sort_direction == "asc";
    // 分层保护：topHitPinned 应用/命令始终锚定在最上方，普通文件按所选列排序
    let has_pinned = hits.iter().any(|h| h.top_hit_pinned);
    let cmp_item = |a: &SearchHit, b: &SearchHit| -> std::cmp::Ordering {
        let ord = match sort_field {
            "modified" => {
                let a_ts = if a.last_write_time > 0 {
                    a.last_write_time
                } else {
                    a.creation_time
                };
                let b_ts = if b.last_write_time > 0 {
                    b.last_write_time
                } else {
                    b.creation_time
                };
                if a_ts == 0 && b_ts == 0 {
                    std::cmp::Ordering::Equal
                } else if a_ts == 0 {
                    return std::cmp::Ordering::Greater;
                } else if b_ts == 0 {
                    return std::cmp::Ordering::Less;
                } else {
                    a_ts.cmp(&b_ts)
                        .then_with(|| a.creation_time.cmp(&b.creation_time))
                }
            }
            "size" => {
                if a.is_dir && b.is_dir {
                    std::cmp::Ordering::Equal
                } else if a.is_dir {
                    return std::cmp::Ordering::Greater;
                } else if b.is_dir {
                    return std::cmp::Ordering::Less;
                } else {
                    a.size_bytes.cmp(&b.size_bytes)
                }
            }
            "name" => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            _ => std::cmp::Ordering::Equal,
        };
        let directed = if asc { ord } else { ord.reverse() };
        if directed != std::cmp::Ordering::Equal {
            return directed;
        }
        a.match_rank
            .cmp(&b.match_rank)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    };

    if has_pinned {
        let mut pinned = Vec::new();
        let mut body = Vec::new();
        for item in hits.iter().cloned() {
            if item.top_hit_pinned {
                pinned.push(item);
            } else {
                body.push(item);
            }
        }
        body.sort_by(cmp_item);
        let mut idx = 0usize;
        for item in pinned.into_iter().chain(body.into_iter()) {
            hits[idx] = item;
            idx += 1;
        }
    } else {
        hits.sort_by(cmp_item);
    }
}

fn sort_progressive_content_hits(hits: &mut [SearchHit]) {
    if hits.len() <= 1 {
        return;
    }
    hits.sort_by(|a, b| match (a.content_relevance_tier, b.content_relevance_tier) {
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(ta), Some(tb)) => ta
            .cmp(&tb)
            .then_with(|| {
                b.content_relevance_score
                    .partial_cmp(&a.content_relevance_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
        (None, None) => std::cmp::Ordering::Equal,
    });
}

fn escape_csv_cell(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn build_results_csv_utf8_bom(hits: &[SearchHit]) -> String {
    let mut out = String::from("\u{FEFF}");
    out.push_str("\"名称\",\"路径\",\"所在目录\",\"类型\",\"大小\",\"修改时间\",\"打开次数\"\r\n");
    for h in hits {
        let size_s = format_size(h.size_bytes, h.is_dir, &h.result_type);
        let row = [
            escape_csv_cell(&h.name),
            escape_csv_cell(&h.path),
            escape_csv_cell(&h.parent_dir),
            escape_csv_cell(&h.ext_label),
            escape_csv_cell(&size_s),
            escape_csv_cell(&h.modified_label),
            escape_csv_cell(&h.run_count.to_string()),
        ]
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
                            format_windows_filetime_local(ft).unwrap_or_else(|| "本地目录".into()),
                        )
                    })
                    .unwrap_or((0, "本地目录".into()));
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
                    modified_label,
                    created_label: "—".into(),
                    category: cat,
                    result_type: "file".into(),
                    ext_label,
                    browser_source: None,
                    command_hint: None,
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
                        .unwrap_or_else(|| "常用搜索".into())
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

fn serialize_pinned_searches(items: &[PinnedSearchItem]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| {
                let mut m = serde_json::Map::new();
                m.insert("id".into(), json!(item.id));
                m.insert("name".into(), json!(item.name));
                m.insert("query".into(), json!(item.query));
                if let Some(ref fs) = item.folder_scope {
                    m.insert("folderScope".into(), json!(fs));
                }
                if let Some(ref cat) = item.category {
                    m.insert("category".into(), json!(cat));
                }
                if let Some(ref sm) = item.search_mode {
                    m.insert("searchMode".into(), json!(sm));
                }
                Value::Object(m)
            })
            .collect(),
    )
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
    query: String,
    folder_scope: Option<String>,
    search_mode: &'static str, // "name" | "content" | "both"
    category: &'static str,
    pinned: bool,
    window_visible: bool,
    shown_at: Instant,
    inspector_open: bool,

    // 浮层与抽屉状态（Esc 按栈逐层关闭）
    syntax_help_open: bool,
    syntax_tab: &'static str,
    prefs_drawer_open: bool,
    history_dropdown_open: bool,
    context_menu: Option<ContextMenuState>,
    rename_modal: Option<RenameModalState>,

    // 结果与运行状态
    selected_idx: usize,
    elapsed_ms: u64,
    total_indexed: u64,
    searching: bool,
    service_initializing: bool,
    query_seq: u64,
    debounce_seq: u64,
    cancel_heal_budget_seq: u64,
    history_record_seq: u64,
    main_query_arrived_for_seq: u64,
    progressive_scan: Option<ProgressiveScanState>,
    scan_progress: Option<(u64, u64)>, // (scanned, total)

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

    // 原生 Shell 图标缓存
    icon_cache: HashMap<String, Option<Arc<Image>>>,
    icon_in_flight: HashSet<String>,

    // 异步回包队列
    async_queue: Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    pump_active: bool,

    // UI 控件实体与句柄
    query_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    list_scroll_handle: ScrollHandle,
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
                SEARCH_CATEGORIES[0].placeholder_hint,
            );
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入新名称…"));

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

        // 2. 失焦自动隐藏（遵守 hideOnBlur && !pinned，且放行 450ms 冷启/热呼聚焦过渡期防止误杀刚呼出的窗口）
        let weak_blur = cx.entity().downgrade();
        subs.push(cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                this.window_visible = true;
                return;
            }
            if this.window_visible
                && this.shown_at.elapsed() >= Duration::from_millis(450)
                && this.settings.hide_on_blur
                && !this.pinned
                && this.rename_modal.is_none()
                && this.context_menu.is_none()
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
                        this.query = next;
                        this.history_dropdown_open = false;
                        this.context_menu = None;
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

        query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });

        let calc_initial = eval_quick_calculator(&init_q);
        let init_highlights = extract_highlight_keywords(&init_q);
        let mut view = Self {
            dark,
            accent,
            query: init_q,
            folder_scope: init_scope,
            search_mode: "name",
            category: "all",
            pinned: false,
            window_visible: true,
            shown_at: Instant::now(),
            inspector_open: true,
            syntax_help_open: false,
            syntax_tab: "all",
            prefs_drawer_open: false,
            history_dropdown_open: false,
            context_menu: None,
            rename_modal: None,
            selected_idx: 0,
            elapsed_ms: 0,
            total_indexed: 0,
            searching: false,
            service_initializing: false,
            query_seq: 0,
            debounce_seq: 0,
            cancel_heal_budget_seq: 0,
            history_record_seq: 0,
            main_query_arrived_for_seq: 0,
            progressive_scan: None,
            scan_progress: None,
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
            icon_cache: HashMap::new(),
            icon_in_flight: HashSet::new(),
            async_queue,
            pump_active: false,
            query_input,
            rename_input,
            list_scroll_handle: ScrollHandle::new(),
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
        view
    }

    // ── 对外约定公共接口（100% 兼容 main.rs）────────────────────────────────

    pub fn focus_and_apply_query(
        &mut self,
        initial_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_visible = true;
        self.shown_at = Instant::now();
        self.context_menu = None;
        self.history_dropdown_open = false;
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
        } else if !self.query.trim().is_empty() || self.folder_scope.is_some() {
            // 温和同步增量变动
            if is_ipc_connected() {
                call_rpc_fire_and_forget("search", "search.sync", json!({}));
            }
        }
        self.sync_input_placeholder(window, cx);
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub fn apply_folder_scope(
        &mut self,
        folder_scope: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = folder_scope
            .as_deref()
            .and_then(normalize_folder_scope_path);
        self.folder_scope = normalized;
        if self.folder_scope.is_some() && (self.category == "app" || self.category == "bookmark") {
            self.category = "all";
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
        cx.notify();
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        self.icon_cache.clear();
        self.icon_cache.shrink_to_fit();
        if !self.window_visible {
            self.results.clear();
            self.results.shrink_to_fit();
            self.selected_idx = 0;
        }
        cx.notify();
    }

    pub fn on_hidden_by_toggle(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible = false;
        self.context_menu = None;
        self.history_dropdown_open = false;
        self.rename_modal = None;
        self.stop_active_search(cx);
        // 隐藏后立即释放图标纹理与大结果集，大幅压降常驻态内存
        self.icon_cache.clear();
        self.icon_cache.shrink_to_fit();
        if self.results.len() > 24 {
            self.results.clear();
            self.results.shrink_to_fit();
            self.selected_idx = 0;
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.windowHidden", json!({}));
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
                self.focus_and_apply_query(None, window, cx);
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
                if !self.results.is_empty() {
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
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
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
                    self.apply_remote_settings_payload(&payload, is_initial);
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
                        self.results = hits;
                        self.elapsed_ms = elapsed_ms;
                        if self.selected_idx >= self.results.len() {
                            self.selected_idx = 0;
                        }
                        need_icon_prefetch = true;
                    }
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
                                            self.settings.sort_field,
                                            self.settings.sort_direction,
                                        );
                                    }
                                    need_icon_prefetch = true;
                                }
                                self.elapsed_ms = ps.accumulated_ms;
                                let should_continue = has_more
                                    && next_cursor > ps.cursor
                                    && self.results.len() < ps.target_limit
                                    && ps.accumulated_ms < 25_000;
                                ps.cursor = next_cursor;
                                if should_continue {
                                    self.searching = true;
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
                                    self.progressive_scan = None;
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
                        let mut sorted_hits = hits;
                        sort_hits(
                            &mut sorted_hits,
                            self.settings.sort_field,
                            self.settings.sort_direction,
                        );
                        let prev_selected_path = if silent {
                            self.results.get(self.selected_idx).map(|h| h.path.clone())
                        } else {
                            None
                        };
                        self.results = sorted_hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(prev_path) = prev_selected_path {
                            if let Some(pos) =
                                self.results.iter().position(|h| h.path == prev_path)
                            {
                                self.selected_idx = pos;
                            } else if self.selected_idx >= self.results.len() {
                                self.selected_idx = 0;
                            }
                        } else if self.selected_idx >= self.results.len() {
                            self.selected_idx = 0;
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
                        let has_non_empty = !self.query.trim().is_empty() || self.folder_scope.is_some();
                        if has_non_empty && self.cancel_heal_budget_seq != seq {
                            self.cancel_heal_budget_seq = seq;
                            need_cancel_heal_seq = Some(seq);
                        }
                    }
                }
                AsyncUiUpdate::IconsLoaded(entries) => {
                    for (k, img_opt) in entries {
                        self.icon_in_flight.remove(&k);
                        if self.icon_cache.len() >= ICON_CACHE_MAX_ENTRIES {
                            if let Some(evict_k) = self.icon_cache.keys().next().cloned() {
                                self.icon_cache.remove(&evict_k);
                            }
                        }
                        self.icon_cache.insert(k, img_opt);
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
                            if p != generation
                                && self.window_visible
                                && self.settings.live_refresh_enabled
                                && !self.query.trim().is_empty()
                                && !self.searching
                                && !self.service_initializing
                                && !is_effective_content_search(
                                    &self.query,
                                    self.category,
                                    self.search_mode,
                                )
                                && !is_local_only_prefix_query(&self.query, self.category)
                            {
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
                            for hit in &mut self.results {
                                if hit.path == old_path {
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
                                    break;
                                }
                            }
                        }
                        self.action_notice = Some(format!("已重命名为：{new_name}"));
                    } else {
                        self.action_notice = Some(format!(
                            "重命名失败：{}",
                            friendly_backend_error(error.as_deref().unwrap_or("请检查文件占用"))
                        ));
                    }
                }
                AsyncUiUpdate::ActionNotice(note) => {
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
        let s = &mut self.settings;
        if let Some(m) = val.get("defaultSearchMode").and_then(Value::as_str) {
            if matches!(m, "name" | "both" | "content") {
                s.default_search_mode = m.to_string();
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
        if let Some(n) = val.get("maxResults").and_then(Value::as_u64) {
            s.max_results = n;
        }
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
            if let Some(lim) = prefs.get("maxResultLimit").and_then(Value::as_u64) {
                if matches!(lim, 0 | 50 | 100 | 200) {
                    s.max_results = lim;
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
                s.sort_field = match sf {
                    "modified" => "modified",
                    "name" => "name",
                    "size" => "size",
                    _ => "relevance",
                };
            }
            if let Some(sd) = prefs.get("sortDirection").and_then(Value::as_str) {
                s.sort_direction = if sd == "asc" { "asc" } else { "desc" };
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

        if is_initial {
            self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
            if let Some(spec) = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == self.settings.default_category.as_str())
            {
                self.category = spec.id;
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
                        path: d
                            .get("path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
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
                        if visible
                            && view.settings.live_refresh_enabled
                            && !view.query.trim().is_empty()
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
        if !is_ipc_connected() || self.settings.icon_style != "native" || self.results.is_empty() {
            return;
        }
        let mut batch = Vec::new();
        let mut requested_keys = Vec::new();
        for hit in self.results.iter().take(ICON_BATCH_MAX_ITEMS) {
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
            "excludeSystem": self.settings.exclude_system || self.settings.exclude_hidden,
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

    fn effective_result_limit(&self) -> u64 {
        if self.settings.max_results == 0 {
            DEFAULT_UNLIMITED_QUERY_LIMIT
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
        let backend_q = compose_backend_query(&q, self.category, self.folder_scope.as_deref());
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
                    && (!view.query.trim().is_empty() || view.folder_scope.is_some())
                {
                    view.trigger_search_internal(None, false, cx);
                }
            });
        })
        .detach();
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

        let backend_q = compose_backend_query(&q, self.category, self.folder_scope.as_deref());

        // 仅在清空回首页且此前有在途查询时发送显式 search.cancel；
        // 非空新查询直接交由服务端 issueServerEpoch 原子顶替旧查询，杜绝 detached cancel 线程误杀最新查询！
        if should_dispatch_explicit_cancel_before_query(was_running, backend_q.is_empty())
            && retry_started.is_none()
            && is_ipc_connected()
        {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }

        if is_ipc_connected() {
            if backend_q.is_empty() {
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                self.selected_idx = 0;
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

            let is_content = is_effective_content_search(&backend_q, self.category, mode);
            let limit = self.effective_result_limit();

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
                    json!({ "query": raw_q }),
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

            // 2. 主检索引擎调用：全文检索走渐进流式分片，常规文件名检索直出
            if is_content {
                self.results.clear();
                self.selected_idx = 0;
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
                let payload = self.build_query_payload(&backend_q, mode, limit, false, 0, 0);
                let q_slot = self.async_queue.clone();
                self.ensure_async_pump(cx);
                call_rpc("search", "search.query", payload, move |val| {
                    Self::handle_query_rpc_response(val, my_seq, false, silent, &q_slot);
                });
            }
            cx.notify();
        } else {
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
                    self.effective_result_limit() as usize,
                );
                sort_hits(
                    &mut hits,
                    self.settings.sort_field,
                    self.settings.sort_direction,
                );
                self.results = hits;
            }
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = 0;
            cx.notify();
        }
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
                    view.error_banner = Some("全盘索引服务首次建库耗时较长，请稍后重试".into());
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
        self.action_notice = Some("已清空最近搜索历史".into());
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
            self.action_notice = Some("请先输入关键词或限定目录后再固定搜索".into());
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
            self.persist_pinned_searches();
            self.action_notice = Some(format!("已取消固定搜索：{}", removed.name));
        } else {
            let label = if !q.is_empty() {
                q.clone()
            } else {
                self.folder_scope
                    .as_deref()
                    .map(folder_scope_display_label)
                    .unwrap_or_else(|| "常用搜索".into())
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
            self.persist_pinned_searches();
            self.action_notice = Some(format!("已固定常用搜索：{label}"));
        }
        cx.notify();
    }

    fn remove_pinned_search(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings.pinned_searches.retain(|p| p.id != id);
        self.persist_pinned_searches();
        self.action_notice = Some("已删除固定搜索卡片".into());
        cx.notify();
    }

    fn apply_pinned_search(
        &mut self,
        item: PinnedSearchItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folder_scope = item.folder_scope;
        self.search_mode = canonical_backend_search_mode(
            item.search_mode.as_deref().unwrap_or("name"),
        );
        self.category = item
            .category
            .as_deref()
            .and_then(|cid| SEARCH_CATEGORIES.iter().find(|c| c.id == cid).map(|c| c.id))
            .unwrap_or("all");
        self.query = item.query.clone();
        self.query_input.update(cx, |st, cx| {
            st.set_value(item.query, window, cx);
            st.focus(window, cx);
        });
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    fn persist_pinned_searches(&self) {
        if !is_ipc_connected() {
            return;
        }
        call_rpc_fire_and_forget(
            "search",
            "search.saveSettings",
            json!({
                "uiPreferences": {
                    "pinnedSearches": serialize_pinned_searches(&self.settings.pinned_searches)
                }
            }),
        );
    }

    fn save_settings_patch(&self, patch: Value) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.saveSettings", patch);
        }
    }

    // ── 窗口隐藏/置顶/占位符/导航辅助 ────────────────────────────────────────

    fn dismiss_search_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible = false;
        self.context_menu = None;
        self.history_dropdown_open = false;
        self.rename_modal = None;
        self.stop_active_search(cx);
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.windowHidden", json!({}));
        }
        if self.settings.keep_window_resident {
            hide_own_window_by_title(SEARCH_WINDOW_TITLE);
        } else {
            window.remove_window();
        }
    }

    fn sync_input_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if let Some(ref scope) = self.folder_scope {
            format!(
                "在「{}」目录中搜索文件或内容（空输入按退格键退出目录限定）",
                folder_scope_display_label(scope)
            )
        } else if self.search_mode == "content" {
            "全文内容穿透搜索（支持代码、Office、WPS、PDF 与配置文件）".to_string()
        } else if self.search_mode == "both" {
            "智能混合搜索（文件名 + 全文正文同步检索）".to_string()
        } else {
            SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == self.category)
                .map(|c| c.placeholder_hint.to_string())
                .unwrap_or_else(|| SEARCH_CATEGORIES[0].placeholder_hint.to_string())
        };
        self.query_input.update(cx, |st, cx| {
            st.set_placeholder(placeholder, window, cx);
        });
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

    fn set_category(&mut self, cat: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.category = cat;
        if (cat == "app" || cat == "bookmark") && self.folder_scope.is_some() {
            self.folder_scope = None;
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    fn move_selection_wrapped(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.results.len();
        if len == 0 {
            return;
        }
        let next = ((self.selected_idx as isize + delta).rem_euclid(len as isize)) as usize;
        self.selected_idx = next;
        self.list_scroll_handle.scroll_to_item(next);
        cx.notify();
    }

    fn move_selection_clamped(&mut self, target: usize, cx: &mut Context<Self>) {
        let len = self.results.len();
        if len == 0 {
            return;
        }
        let next = target.min(len - 1);
        self.selected_idx = next;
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
            "搜索窗口已置顶".into()
        } else {
            "已取消搜索窗口置顶".into()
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
            "已开启 Live Watch 实时变动监控".into()
        } else {
            "已暂停 Live Watch 实时监控".into()
        });
        cx.notify();
    }

    fn rebuild_index(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.action_notice = Some("重建索引需联机主引擎运行".into());
            cx.notify();
            return;
        }
        self.action_notice = Some("已触发全盘索引后台重建…".into());
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.rebuildIndex", json!({}), move |_| {
            Self::push_async(
                &q,
                AsyncUiUpdate::ActionNotice("全盘索引重建指令已受理，完成后自动刷新".into()),
            );
        });
        self.fetch_db_stats(cx);
        cx.notify();
    }

    fn apply_syntax_example(
        &mut self,
        syntax: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syntax_help_open = false;
        self.history_dropdown_open = false;
        self.query = syntax.to_string();
        let val = syntax.to_string();
        self.query_input.update(cx, |st, cx| {
            st.set_value(val, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    fn set_sort(&mut self, field: &'static str, cx: &mut Context<Self>) {
        if self.settings.sort_field == field && field != "relevance" {
            self.settings.sort_direction = if self.settings.sort_direction == "desc" {
                "asc"
            } else {
                "desc"
            };
        } else {
            self.settings.sort_field = field;
            self.settings.sort_direction = if field == "name" { "asc" } else { "desc" };
        }
        sort_hits(
            &mut self.results,
            self.settings.sort_field,
            self.settings.sort_direction,
        );
        self.save_settings_patch(json!({
            "uiPreferences": {
                "sortField": self.settings.sort_field,
                "sortDirection": self.settings.sort_direction,
            }
        }));
        cx.notify();
    }

    fn set_density(&mut self, density: &'static str, cx: &mut Context<Self>) {
        self.settings.density = density;
        self.save_settings_patch(json!({
            "uiPreferences": { "density": density }
        }));
        cx.notify();
    }

    fn set_max_results(&mut self, limit: u64, cx: &mut Context<Self>) {
        self.settings.max_results = limit;
        self.save_settings_patch(json!({
            "maxResults": limit,
            "uiPreferences": { "maxResultLimit": limit }
        }));
        self.trigger_search(cx);
    }

    fn toggle_drive_filter(&mut self, letter: String, cx: &mut Context<Self>) {
        let up = letter.to_ascii_uppercase();
        if self.settings.enabled_drives.is_empty() {
            // 从“全部盘”切换为排除所点盘，保留其他全部盘
            let mut next: Vec<String> = self
                .drives
                .iter()
                .map(|d| d.letter.clone())
                .filter(|l| l != &up)
                .collect();
            if next.is_empty() {
                next.push(up);
            }
            self.settings.enabled_drives = next;
        } else if let Some(pos) = self.settings.enabled_drives.iter().position(|d| d == &up) {
            self.settings.enabled_drives.remove(pos);
        } else {
            self.settings.enabled_drives.push(up);
            self.settings.enabled_drives.sort();
            // 若已勾选全部系统盘，归一为空表示“全部”
            if !self.drives.is_empty() && self.settings.enabled_drives.len() >= self.drives.len() {
                self.settings.enabled_drives.clear();
            }
        }
        let drives_csv = self.settings.enabled_drives.join(",");
        self.save_settings_patch(json!({ "enabledDrives": drives_csv }));
        self.trigger_search(cx);
    }

    fn set_icon_style(&mut self, style: &str, cx: &mut Context<Self>) {
        self.settings.icon_style = style.to_string();
        self.save_settings_patch(json!({ "iconStyle": style }));
        if style == "native" {
            self.prefetch_visible_native_icons(cx);
        }
        cx.notify();
    }

    fn apply_window_preset(&mut self, w: f32, h: f32, label: &str, cx: &mut Context<Self>) {
        // 延后至下一消息循环执行 SetWindowPos，避免在 on_click 借用期间同步重入 WndProc(WM_SIZE)
        cx.spawn(async move |_, _| {
            resize_and_center_own_window_dip(SEARCH_WINDOW_TITLE, w, h);
        })
        .detach();
        self.action_notice = Some(format!("已调整搜索窗口为 {label} 并居中"));
        cx.notify();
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
                format!("已复制完整等式：{}", calc.equation_text),
                "已复制等式",
            )
        } else {
            (
                calc.copy_value.clone(),
                format!("已复制计算结果：{}", calc.display_value),
                "已复制",
            )
        };
        cx.write_to_clipboard(ClipboardItem::new_string(val));
        self.calc_copied_until = Some(Instant::now() + Duration::from_millis(1800));
        self.calc_copied_label = Some(badge.into());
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
        if shift && self.calc_result.is_some() {
            self.copy_calc_result(true, cx);
            return;
        }
        if let Some(calc) = &self.calc_result {
            if calc.explicit_equals {
                self.copy_calc_result(false, cx);
                return;
            }
        }
        if !self.results.is_empty() {
            self.open_selected(false, window, cx);
            return;
        }
        if self.calc_result.is_some() {
            self.copy_calc_result(false, cx);
            return;
        }
        // 0 命中时，自动一键切换至「全文内容」搜索！
        let q = self.query.trim().to_string();
        if !q.is_empty()
            && !self.searching
            && !is_effective_content_search(&q, self.category, self.search_mode)
            && !is_local_only_prefix_query(&q, self.category)
        {
            self.action_notice = Some("文件名未命中，已自动切换「全文内容」穿透检索…".into());
            self.set_search_mode("content", window, cx);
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
                format!("已在资源管理器定位：{}", hit.name)
            } else {
                format!("已打开：{}", hit.name)
            });
            self.maybe_hide_after_open(window, cx);
            cx.notify();
            return;
        }

        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
            self.action_notice = Some(format!("已在资源管理器定位：{}", hit.name));
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            self.action_notice = Some(format!("已打开：{}", hit.name));
        }
        self.maybe_hide_after_open(window, cx);
        cx.notify();
    }

    fn open_selected(&mut self, reveal_in_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            "bookmark" => "已复制书签链接到剪贴板",
            "command" => "已复制系统命令到剪贴板",
            _ => "已复制完整路径到剪贴板",
        };
        self.copy_text(text, label.into(), cx);
    }

    fn copy_selected_path(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
        self.action_notice = Some(format!("已复制文件实体：{}", hit.name));
        cx.notify();
    }

    fn copy_selected_file_entity(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some(format!("已唤起 QuickLook 预览：{}", hit.name));
        } else {
            self.action_notice = Some("QuickLook 预览需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn quick_look_selected(&mut self, toggle: bool, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some(format!("已请求以管理员运行：{}", hit.name));
            self.maybe_hide_after_open(window, cx);
        } else {
            self.action_notice = Some("管理员运行需联机主引擎执行".into());
        }
        cx.notify();
    }

    fn open_selected_as_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some(format!("已用记事本打开：{}", hit.name));
            self.maybe_hide_after_open(window, cx);
        } else {
            let _ = std::process::Command::new("notepad.exe")
                .arg(&hit.path)
                .spawn();
            self.action_notice = Some(format!("已用记事本打开：{}", hit.name));
        }
        cx.notify();
    }

    fn open_selected_with_notepad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some(format!("已打开属性窗口：{}", hit.name));
        } else {
            self.action_notice = Some("查看文件属性需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn show_selected_properties(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some(format!("已打开文件占用诊断：{}", hit.name));
        } else {
            self.action_notice = Some("文件占用解锁需联机主引擎运行".into());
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
            self.action_notice = Some("Windows 原生右键菜单需联机主引擎运行".into());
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
            self.action_notice = Some("该目录已在自定义排除列表中".into());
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
        if self.selected_idx >= self.results.len() {
            self.selected_idx = 0;
        }
        self.action_notice = Some(format!("已从搜索中排除目录：{folder}"));
        cx.notify();
    }

    fn pin_hit_image(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.is_dir || !is_pinnable_image_name(&hit.name) {
            self.action_notice = Some("仅图片文件支持一键桌面贴图".into());
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "capture.pinImageFile",
                json!({ "path": hit.path }),
            );
            self.action_notice = Some(format!("已将图片贴至桌面：{}", hit.name));
        } else {
            self.action_notice = Some("一键贴图需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn pin_selected_image(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        self.pin_hit_image(&hit, cx);
    }

    fn start_rename_hit(&mut self, hit: SearchHit, window: &mut Window, cx: &mut Context<Self>) {
        if hit.result_type != "file" {
            self.action_notice = Some("仅磁盘文件或文件夹支持重命名".into());
            cx.notify();
            return;
        }
        self.context_menu = None;
        let orig_name = hit.name.clone();
        self.rename_modal = Some(RenameModalState { hit });
        self.rename_input.update(cx, |st, cx| {
            st.set_value(orig_name, window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    fn start_rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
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
            self.action_notice = Some("文件名不能包含 \\ / : * ? \" < > |".into());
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
                        self.action_notice = Some(format!("已重命名为：{new_name}"));
                    }
                    Err(e) => {
                        self.action_notice = Some(format!("重命名失败：{e}"));
                    }
                }
            }
        }
        cx.notify();
    }

    fn export_results_csv(&mut self, cx: &mut Context<Self>) {
        if self.results.is_empty() {
            self.action_notice = Some("当前没有可导出的搜索结果".into());
            cx.notify();
            return;
        }
        let base_dir = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("Tools3000")
            .join("exports");
        if let Err(e) = std::fs::create_dir_all(&base_dir) {
            self.action_notice = Some(format!("创建导出目录失败：{e}"));
            cx.notify();
            return;
        }
        let ts = current_local_timestamp_compact();
        let file_path = base_dir.join(format!("Tools3000_Search_Export_{ts}.csv"));
        let csv_data = build_results_csv_utf8_bom(&self.results);
        match std::fs::write(&file_path, csv_data.as_bytes()) {
            Ok(()) => {
                let path_str = file_path.to_string_lossy().to_string();
                let count = self.results.len();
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
                self.action_notice = Some(format!("已导出 {count} 条结果至 CSV 并定位目录"));
            }
            Err(e) => {
                self.action_notice = Some(format!("导出 CSV 失败：{e}"));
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
        let Some(hit) = self.results.get(idx).cloned() else {
            return;
        };
        self.selected_idx = idx;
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
        let menu_w = 242.0f32;
        let menu_h = 420.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);
        self.history_dropdown_open = false;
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
        let query_focused = self.query_input.read(cx).focus_handle(cx).is_focused(window);

        // 1. Escape 最高优先级逐层退栈：
        // 偏好抽屉 -> 语法抽屉 -> 历史下拉 -> 右键菜单 -> 重命名弹窗 -> 清输入/清芯片 -> 隐藏窗口
        if should_dismiss_on_escape(key, ctrl, alt, platform) {
            if self.prefs_drawer_open {
                self.prefs_drawer_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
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
            if !self.query.is_empty() {
                self.query.clear();
                self.query_input.update(cx, |st, cx| {
                    st.set_value(String::new(), window, cx);
                    st.focus(window, cx);
                });
                self.trigger_search(cx);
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

        // 重命名弹窗打开时屏蔽主列表快捷键（Enter/Esc 已处理）
        if self.rename_modal.is_some() {
            return false;
        }

        // 2. Alt+Down / Ctrl+H 历史下拉切换
        if (alt && !ctrl && !shift && key.eq_ignore_ascii_case("down"))
            || (ctrl && !alt && !shift && key.eq_ignore_ascii_case("h"))
        {
            self.history_dropdown_open = !self.history_dropdown_open;
            if self.history_dropdown_open {
                self.prefs_drawer_open = false;
                self.syntax_help_open = false;
                self.context_menu = None;
                self.fetch_search_history(cx);
            }
            cx.notify();
            return true;
        }

        // 右键菜单或抽屉打开时屏蔽后台列表热键穿透
        if self.context_menu.is_some() || self.prefs_drawer_open || self.syntax_help_open {
            return false;
        }

        // 3. 输入框为空时按 Backspace 清除作用域芯片（分类 -> 目录）
        if key.eq_ignore_ascii_case("backspace")
            && !ctrl
            && !alt
            && !shift
            && query_focused
            && self.query.is_empty()
        {
            if self.category != "all" {
                self.set_category("all", window, cx);
                return true;
            }
            if self.folder_scope.is_some() {
                self.apply_folder_scope(None, window, cx);
                return true;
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

        // 9. Tab / Shift+Tab 切换分类
        if !ctrl && !alt && !platform && key.eq_ignore_ascii_case("tab") {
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

        // 11. QuickLook 预览（自定义 previewShortcut 默认 Alt+P，或列表聚焦时单按 Space）
        let is_preview_hk =
            matches_preview_shortcut(&self.settings.preview_shortcut, key, ctrl, alt, shift)
                || (alt && !ctrl && !shift && key.eq_ignore_ascii_case("p"));
        let is_list_space =
            !query_focused && !ctrl && !alt && !shift && (key == "space" || key == " ");
        if is_preview_hk || is_list_space {
            if !self.results.is_empty() {
                self.quick_look_selected(true, cx);
                return true;
            }
        }

        // 12. 列表导航：ArrowUp/Down 首尾循环、PageUp/Down 跳 10 项、Home/End
        if !ctrl && !alt && !shift {
            if key.eq_ignore_ascii_case("down") {
                if !self.results.is_empty() {
                    self.move_selection_wrapped(1, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("up") {
                if !self.results.is_empty() {
                    self.move_selection_wrapped(-1, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("pagedown") {
                if !self.results.is_empty() {
                    let target = self.selected_idx.saturating_add(10);
                    self.move_selection_clamped(target, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("pageup") {
                if !self.results.is_empty() {
                    let target = self.selected_idx.saturating_sub(10);
                    self.move_selection_clamped(target, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("home") && (!query_focused || self.query.is_empty())
            {
                if !self.results.is_empty() {
                    self.move_selection_clamped(0, cx);
                    return true;
                }
            } else if key.eq_ignore_ascii_case("end") && (!query_focused || self.query.is_empty())
            {
                if !self.results.is_empty() {
                    self.move_selection_clamped(self.results.len() - 1, cx);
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
            if shift && !ctrl && !alt && self.calc_result.is_some() {
                self.copy_calc_result(true, cx);
                return true;
            }
        }

        // 14. Ctrl+Shift+C 复制完整路径；Ctrl+C 无输入选区时复制文件实体
        if ctrl && !alt && key.eq_ignore_ascii_case("c") {
            if shift {
                if !self.results.is_empty() {
                    self.copy_selected_path(cx);
                    return true;
                }
            } else {
                let has_input_selection = query_focused
                    && !self.query_input.read(cx).selected_range().is_empty();
                if !has_input_selection && !self.results.is_empty() {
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
    fn render_hit_icon(&self, hit: &SearchHit, box_px: f32, icon_px: f32, pal: GpuiPalette) -> gpui_kit::AnyElement {
        if self.settings.icon_style == "native" {
            if let Some(Some(arc_img)) = self.icon_cache.get(&hit.icon_cache_key) {
                return div()
                    .size(px(box_px))
                    .rounded(px(R_CONTROL))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(ImageSource::Image(arc_img.clone()))
                            .size(px((box_px - 4.0).max(16.0)))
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
        let is_primary = self.results.is_empty() || calc.explicit_equals;
        let kind_label = match calc.kind {
            CalcKind::Radix => "进制换算",
            CalcKind::Unit => "单位换算",
            CalcKind::Arithmetic => "实时计算",
        };
        let is_copied = self
            .calc_copied_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let copied_btn_label = self
            .calc_copied_label
            .clone()
            .unwrap_or_else(|| "已复制".into());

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
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        h_flex()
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
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .truncate()
                                                    .child(calc.expression.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(kind_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child(format!("= {}", calc.display_value)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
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
                                        "回车复制".into()
                                    } else {
                                        "复制结果".into()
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
                    h_flex()
                        .gap(px(6.0))
                        .flex_wrap()
                        .children(items.into_iter().map(|(tag, val)| {
                            let val_copy = val.clone();
                            h_flex()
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
                                        format!("已复制 {tag}：{val_copy}"),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(tag),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(val),
                                )
                        })),
                )
            })
    }

    /// 30 条 5 分类检索语法速查抽屉
    fn render_syntax_help_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let filtered: Vec<&SyntaxGuideItem> = SYNTAX_GUIDE_ITEMS
            .iter()
            .filter(|it| self.syntax_tab == "all" || it.tab == self.syntax_tab)
            .collect();

        let mut grid = v_flex().gap(px(5.0)).w_full();
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = h_flex().gap(px(6.0)).w_full();
            for (col_idx, item) in pair.iter().enumerate() {
                let example = item.example;
                row = row.child(
                    h_flex()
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
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.control_track)
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(item.group),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(item.example),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(item.desc),
                                ),
                        )
                        .child(lucide_svg("arrow-up-right", 13.0).text_color(pal.text_muted)),
                );
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1());
            }
            grid = grid.child(row);
        }

        let card = elevated_card(pal)
            .p(px(10.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("sparkles", 14.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("检索语法速查（30 条 · 点击示例一键填入）"),
                            ),
                    )
                    .child(
                        Button::new("close-syntax-help")
                            .ghost()
                            .h(px(BTN_H_COMPACT))
                            .px(px(7.0))
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.syntax_help_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(4.0))
                    .flex_wrap()
                    .children(SYNTAX_TABS.iter().map(|(tid, tlabel)| {
                        let active = self.syntax_tab == *tid;
                        let target = *tid;
                        div()
                            .id(SharedString::from(format!("syn-tab-{tid}")))
                            .h(px(24.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .bg(if active {
                                pal.control_active
                            } else {
                                pal.control_track
                            })
                            .border_1()
                            .border_color(if active {
                                pal.border_strong
                            } else {
                                pal.border_hairline
                            })
                            .text_size(px(11.5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.syntax_tab = target;
                                cx.notify();
                            }))
                            .child(*tlabel)
                    })),
            )
            .child(div().max_h(px(240.0)).child(grid.overflow_y_scrollbar()));

        animated_page_enter("search-syntax-enter", card)
    }

    /// 嵌入式「视图与搜索偏好抽屉」
    fn render_prefs_drawer(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let sort_opts: &[(&str, &str)] = &[
            ("relevance", "智能相关"),
            ("modified", "修改时间"),
            ("name", "名称"),
            ("size", "体积"),
        ];
        let density_opts: &[(&str, &str)] = &[
            ("compact", "紧凑"),
            ("standard", "标准"),
            ("comfortable", "宽松"),
        ];
        let limit_opts: &[(u64, &str)] = &[(50, "50"), (100, "100"), (200, "200"), (0, "不限")];

        let chip_btn = |id: String, label: String, active: bool| {
            div()
                .id(SharedString::from(id))
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active {
                    pal.control_active
                } else {
                    pal.control_track
                })
                .border_1()
                .border_color(if active {
                    pal.border_strong
                } else {
                    pal.border_hairline
                })
                .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                .hover(|s| s.bg(pal.wash_strong))
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    pal.text_primary
                } else {
                    pal.text_secondary
                })
                .child(label)
        };

        let toggle_chip = |id: String, label: &'static str, enabled: bool| {
            h_flex()
                .id(SharedString::from(id))
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(R_CONTROL))
                .gap(px(6.0))
                .items_center()
                .cursor_pointer()
                .bg(if enabled {
                    pal.accent_soft
                } else {
                    pal.surface_elevated
                })
                .border_1()
                .border_color(if enabled {
                    pal.accent_border
                } else {
                    pal.border_hairline
                })
                .hover(|s| s.bg(pal.wash_strong))
                .child(
                    div()
                        .size(px(7.0))
                        .rounded(px(99.0))
                        .bg(if enabled { pal.accent } else { pal.text_muted }),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if enabled {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        })
                        .child(label),
                )
        };

        let card = elevated_card(pal)
            .p(px(11.0))
            .gap(px(9.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg("sliders-horizontal", 14.0)
                                    .text_color(pal.text_secondary),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("视图、窗口与全盘索引偏好"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                Button::new("prefs-rebuild-index")
                                    .outline()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(9.0))
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .label("重建全盘索引")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rebuild_index(cx);
                                    })),
                            )
                            .child(
                                Button::new("close-prefs-drawer")
                                    .ghost()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(7.0))
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prefs_drawer_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 第一排：排序 + 列表密度 + 结果上限 + 图标风格
            .child(
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("排序"),
                            )
                            .children(sort_opts.iter().map(|(fid, lbl)| {
                                let active = self.settings.sort_field == *fid;
                                let dir_tag = if active && *fid != "relevance" {
                                    if self.settings.sort_direction == "asc" {
                                        " ↑"
                                    } else {
                                        " ↓"
                                    }
                                } else {
                                    ""
                                };
                                let f = *fid;
                                chip_btn(format!("pref-sort-{fid}"), format!("{lbl}{dir_tag}"), active)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_sort(f, cx);
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("密度"),
                            )
                            .children(density_opts.iter().map(|(did, lbl)| {
                                let d = *did;
                                chip_btn(
                                    format!("pref-den-{did}"),
                                    (*lbl).into(),
                                    self.settings.density == *did,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_density(d, cx);
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("上限"),
                            )
                            .children(limit_opts.iter().map(|(lim, lbl)| {
                                let l = *lim;
                                chip_btn(
                                    format!("pref-lim-{lim}"),
                                    (*lbl).into(),
                                    self.settings.max_results == *lim,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_max_results(l, cx);
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("图标"),
                            )
                            .child(
                                chip_btn(
                                    "pref-ico-native".into(),
                                    "系统原生".into(),
                                    self.settings.icon_style == "native",
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_icon_style("native", cx);
                                })),
                            )
                            .child(
                                chip_btn(
                                    "pref-ico-vector".into(),
                                    "精致矢量".into(),
                                    self.settings.icon_style == "vector",
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_icon_style("vector", cx);
                                })),
                            ),
                    ),
            )
            // 第二排：4 档窗口尺寸预设 + 重置居中
            .child(
                h_flex()
                    .w_full()
                    .gap(px(6.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.text_muted)
                            .child("窗口尺寸"),
                    )
                    .children(WINDOW_SIZE_PRESETS.iter().map(|(lbl, w, h)| {
                        let (w, h, lbl) = (*w, *h, *lbl);
                        chip_btn(format!("pref-win-{lbl}"), lbl.into(), false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.apply_window_preset(w, h, lbl, cx);
                            }),
                        )
                    }))
                    .child(
                        chip_btn("pref-win-center".into(), "重置居中".into(), false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.apply_window_preset(960.0, 640.0, "默认居中 960×640", cx);
                            }),
                        ),
                    ),
            )
            // 第三排：本地驱动器勾选过滤 (search.getDrives -> enabledDrives)
            .when(!self.drives.is_empty(), |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .gap(px(6.0))
                        .flex_wrap()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(pal.text_muted)
                                .child("检索磁盘"),
                        )
                        .child(
                            chip_btn(
                                "pref-drv-all".into(),
                                "全部磁盘".into(),
                                self.settings.enabled_drives.is_empty(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.enabled_drives.clear();
                                this.save_settings_patch(json!({ "enabledDrives": "" }));
                                this.trigger_search(cx);
                            })),
                        )
                        .children(self.drives.iter().map(|d| {
                            let active = self.settings.enabled_drives.is_empty()
                                || self
                                    .settings
                                    .enabled_drives
                                    .iter()
                                    .any(|l| l.eq_ignore_ascii_case(&d.letter));
                            let letter = d.letter.clone();
                            let root_label = if !d.path.is_empty() {
                                d.path.trim_end_matches('\\').to_string()
                            } else {
                                format!("{}:", d.letter)
                            };
                            let cap = if d.volume_label.is_empty() {
                                root_label
                            } else {
                                format!("{root_label} {}", d.volume_label)
                            };
                            let meta = match (d.file_system.is_empty(), d.total_bytes > 0) {
                                (false, true) => format!(
                                    "{} · 剩 {}/{}",
                                    d.file_system,
                                    format_size(d.free_bytes, false, "file"),
                                    format_size(d.total_bytes, false, "file")
                                ),
                                (false, false) => d.file_system.clone(),
                                (true, true) => format!(
                                    "剩 {}/{}",
                                    format_size(d.free_bytes, false, "file"),
                                    format_size(d.total_bytes, false, "file")
                                ),
                                (true, false) => String::new(),
                            };
                            h_flex()
                                .id(SharedString::from(format!("pref-drv-{}", d.letter)))
                                .h(px(26.0))
                                .px(px(8.0))
                                .rounded(px(R_CONTROL))
                                .gap(px(5.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(if active {
                                    pal.control_active
                                } else {
                                    pal.control_track
                                })
                                .border_1()
                                .border_color(if active {
                                    pal.border_strong
                                } else {
                                    pal.border_hairline
                                })
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_drive_filter(letter.clone(), cx);
                                }))
                                .child(lucide_svg("hard-drive", 12.0).text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                }))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if active {
                                            pal.text_primary
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(cap),
                                )
                                .when(!meta.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child(meta),
                                    )
                                })
                        })),
                )
            })
            // 第四排：核心开关
            .child(
                h_flex()
                    .w_full()
                    .gap(px(6.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        toggle_chip(
                            "pref-sw-hidden".into(),
                            "排除隐藏文件",
                            self.settings.exclude_hidden,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.settings.exclude_hidden;
                            this.settings.exclude_hidden = next;
                            this.save_settings_patch(json!({ "excludeHidden": next }));
                            this.trigger_search(cx);
                        })),
                    )
                    .child(
                        toggle_chip(
                            "pref-sw-live".into(),
                            "Live Watch 实时监控",
                            self.settings.live_refresh_enabled,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_live_refresh(cx);
                        })),
                    )
                    .child(
                        toggle_chip(
                            "pref-sw-pinyin".into(),
                            "拼音首字母匹配",
                            self.settings.pinyin_enabled,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.settings.pinyin_enabled;
                            this.settings.pinyin_enabled = next;
                            this.save_settings_patch(json!({ "pinyinEnabled": next }));
                            this.trigger_search(cx);
                        })),
                    )
                    .child(
                        toggle_chip(
                            "pref-sw-hideopen".into(),
                            "打开后自动隐藏",
                            self.settings.hide_on_open,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.settings.hide_on_open;
                            this.settings.hide_on_open = next;
                            this.save_settings_patch(json!({ "hideOnOpen": next }));
                            cx.notify();
                        })),
                    )
                    .child(
                        toggle_chip(
                            "pref-sw-resident".into(),
                            "窗口热隐藏常驻",
                            self.settings.keep_window_resident,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.settings.keep_window_resident;
                            this.settings.keep_window_resident = next;
                            this.save_settings_patch(json!({ "keepWindowResident": next }));
                            cx.notify();
                        })),
                    )
                    .child(
                        toggle_chip(
                            "pref-sw-clearshow".into(),
                            "呼出时清空旧词",
                            self.settings.clear_query_on_show,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.settings.clear_query_on_show;
                            this.settings.clear_query_on_show = next;
                            this.save_settings_patch(json!({ "clearQueryOnShow": next }));
                            cx.notify();
                        })),
                    ),
            );

        animated_page_enter("search-prefs-enter", card)
    }

    /// 历史搜索下拉抽屉 (Alt+Down / Ctrl+H)
    fn render_history_dropdown(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let card = elevated_card(pal)
            .p(px(10.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("history", 14.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(format!(
                                        "最近搜索历史 ({} 条)",
                                        self.search_history.len()
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .when(!self.search_history.is_empty(), |row| {
                                row.child(
                                    Button::new("hist-drop-clear")
                                        .ghost()
                                        .h(px(BTN_H_COMPACT))
                                        .px(px(8.0))
                                        .icon(t3k_btn_icon("trash-2"))
                                        .label("清空")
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.history_dropdown_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(if self.search_history.is_empty() {
                div()
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .text_color(pal.text_muted)
                    .child("暂无搜索历史，输入关键词停留 1.3 秒或回车执行后自动沉淀")
                    .into_any_element()
            } else {
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(self.search_history.iter().enumerate().map(|(i, h)| {
                        let term_apply = h.search.clone();
                        let term_del = h.search.clone();
                        h_flex()
                            .id(SharedString::from(format!("hdrop-{i}")))
                            .h(px(26.0))
                            .pl(px(9.0))
                            .pr(px(5.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(5.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_syntax_example(&term_apply, window, cx);
                            }))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(h.search.clone()),
                            )
                            .when(h.search_count > 1, |row| {
                                row.child(
                                    div()
                                        .px(px(4.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(px(10.5))
                                        .text_color(pal.text_muted)
                                        .child(format!("×{}", h.search_count)),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("hdrop-del-{i}")))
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
            });

        animated_page_enter("search-hist-drop", card)
    }

    /// 空态首页 3 件套（消灭左右空框，单栏全宽舒展：固定常用搜索 + 最近历史气泡 + 就绪与 6 枚语法芯片）
    fn render_empty_home_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let ipc_online = is_ipc_connected();
        let total_files = self.total_indexed.max(self.db_stats.total_records);
        let is_building = self.db_stats.indexing
            || self.db_stats.rebuild_in_progress
            || (!self.db_stats.phase.is_empty() && self.db_stats.phase != "idle");

        let ready_subtitle = if !ipc_online {
            "离线本地目录预览模式（经 Tools3000.exe 启动即可解锁全盘百万级 MFT 毫秒检索）".to_string()
        } else if is_building {
            let drv = if self.db_stats.current_drive.is_empty() {
                String::new()
            } else {
                format!(" · 扫描 {} 盘", self.db_stats.current_drive)
            };
            format!("全盘 MFT 索引构建中（{}）{}", self.db_stats.phase, drv)
        } else if total_files > 0 {
            format!(
                "全盘 MFT 实时索引已就绪 · 已收录 {} 项文件与目录（按 Enter 或点击下方快捷标签秒搜）",
                format_thousands_u64(total_files)
            )
        } else {
            "全盘实时索引就绪 · 支持拼音首字母、跨目录斜杠路径、全文穿透与离线科学计算".to_string()
        };

        v_flex()
            .size_full()
            .p(px(18.0))
            .gap(px(16.0))
            // 1. 固定常用搜索卡片区 (Pinned Searches)
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("star", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("固定常用搜索"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("输入关键词后点顶栏星标即可固定"),
                            ),
                    )
                    .child(if self.settings.pinned_searches.is_empty() {
                        h_flex()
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
                                    .text_size(px(12.0))
                                    .text_color(pal.text_secondary)
                                    .child("暂无固定搜索卡片 — 可将高频项目目录、扩展名或全文查询一键固定在此，秒级还原"),
                            )
                            .into_any_element()
                    } else {
                        let mut grid = v_flex().gap(px(8.0)).w_full();
                        for (row_idx, chunk) in self.settings.pinned_searches.chunks(3).enumerate() {
                            let mut row = h_flex().gap(px(8.0)).w_full();
                            for (col_idx, item) in chunk.iter().enumerate() {
                                let item_clone = item.clone();
                                let del_id = item.id.clone();
                                let sub_meta = {
                                    let mut parts = Vec::new();
                                    if let Some(ref fs) = item.folder_scope {
                                        parts.push(folder_scope_display_label(fs));
                                    }
                                    if let Some(ref cat) = item.category {
                                        if let Some(spec) =
                                            SEARCH_CATEGORIES.iter().find(|c| c.id == cat.as_str())
                                        {
                                            parts.push(spec.label.to_string());
                                        }
                                    }
                                    if let Some(ref m) = item.search_mode {
                                        let ml = match m.as_str() {
                                            "content" => "全文",
                                            "both" => "混合",
                                            _ => "文件名",
                                        };
                                        parts.push(ml.to_string());
                                    }
                                    parts.join(" · ")
                                };
                                row = row.child(
                                    h_flex()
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
                                            this.apply_pinned_search(item_clone.clone(), window, cx);
                                        }))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .truncate()
                                                        .child(item.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(pal.text_muted)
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
            // 2. 最近搜索历史气泡条 (Search History)
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("history", 13.5).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("最近搜索历史"),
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
                                        .text_size(px(11.5))
                                        .text_color(pal.text_muted)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_all_history(cx);
                                        }))
                                        .child("清空历史"),
                                )
                            }),
                    )
                    .child(if self.search_history.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("暂无历史记录 · 键入关键词停顿 1.3s 或回车打开结果将自动记入")
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(self.search_history.iter().enumerate().map(|(i, h)| {
                                let term_apply = h.search.clone();
                                let term_del = h.search.clone();
                                h_flex()
                                    .id(SharedString::from(format!("home-hist-{i}")))
                                    .h(px(27.0))
                                    .pl(px(10.0))
                                    .pr(px(5.0))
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
                                            .text_size(px(12.0))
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
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(format!("×{}", h.search_count)),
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
            // 3. 就绪统计与 6 枚一键填入快捷语法示例芯片
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("zap", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("快捷检索示例"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .truncate()
                                    .child(ready_subtitle),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(HOME_QUICK_EXAMPLES.iter().enumerate().map(|(i, (ex, desc))| {
                                let syntax = *ex;
                                h_flex()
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
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(*ex),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child(*desc),
                                    )
                            })),
                    ),
            )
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
            "运行系统命令"
        } else if is_app {
            "启动应用程序"
        } else if is_bm {
            "在浏览器中打开"
        } else if hit.is_dir {
            "打开文件夹"
        } else {
            "打开文件"
        };

        let copy_path_label = if is_cmd {
            "复制命令文本"
        } else if is_bm {
            "复制书签链接"
        } else {
            "复制完整路径"
        };

        let menu_row = |id: &'static str, icon: &'static str, label: &'static str, shortcut: &'static str| {
            h_flex()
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
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .min_w_0()
                        .child(lucide_svg(icon, 13.5).text_color(pal.text_secondary))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .truncate()
                                .child(label),
                        ),
                )
                .when(!shortcut.is_empty(), |r| {
                    r.child(kbd_combo_compact(shortcut, pal))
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
                    .w(px(242.0))
                    .p(px(5.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
                    .gap(px(2.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // 头部文件名
                    .child(
                        div()
                            .px(px(9.0))
                            .py(px(5.0))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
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
                            menu_row("ctx-folder", "folder-open", "打开所在文件夹", "Ctrl+Enter")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.context_menu = None;
                                    this.open_hit(h2.clone(), true, window, cx);
                                })),
                        )
                    })
                    // 3. QuickLook 快速预览
                    .when(is_file && !hit.is_dir, |col| {
                        let hk_str: &'static str = if preview_hk.eq_ignore_ascii_case("Alt+P") {
                            "Alt+P"
                        } else {
                            "Space"
                        };
                        col.child(
                            menu_row("ctx-quicklook", "eye", "QuickLook 快速预览", hk_str)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.quick_look_hit(&h3, true, cx);
                                })),
                        )
                    })
                    // 4. 用记事本编辑
                    .when(is_file && !hit.is_dir, |col| {
                        col.child(
                            menu_row("ctx-notepad", "file-text", "用记事本编辑", "").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.context_menu = None;
                                    this.open_hit_with_notepad(h4.clone(), window, cx);
                                }),
                            ),
                        )
                    })
                    // 5. 重命名 (F2)
                    .when(is_file, |col| {
                        col.child(
                            menu_row("ctx-rename", "pencil", "重命名", "F2").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.start_rename_hit(h5.clone(), window, cx);
                                }),
                            ),
                        )
                    })
                    // 6. 查看文件占用与解锁
                    .when(is_file, |col| {
                        col.child(
                            menu_row("ctx-locksmith", "lock-open", "查看文件占用与解锁", "")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.open_hit_file_locksmith(&h6, cx);
                                })),
                        )
                    })
                    // 7. 排除所在文件夹
                    .when(is_file, |col| {
                        let ex_lbl = if hit.is_dir {
                            "从搜索中排除此文件夹"
                        } else {
                            "排除所在文件夹"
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
                    // 8. 图片贴图到屏幕
                    .when(is_img, |col| {
                        col.child(
                            menu_row("ctx-pin-img", "pin", "图片贴图到屏幕", "Ctrl+T").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.pin_hit_image(&h8, cx);
                                }),
                            ),
                        )
                    })
                    // 9. 以管理员身份运行
                    .when(can_admin, |col| {
                        col.child(
                            menu_row("ctx-admin", "shield", "以管理员身份运行", "Ctrl+Shift+Enter")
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
                            menu_row("ctx-copy-file", "clipboard-list", "复制文件实体", "Ctrl+C")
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
                        menu_row("ctx-copy-name", "file", "复制文件名", "").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_text(
                                    h12.name.clone(),
                                    "已复制文件名到剪贴板".into(),
                                    cx,
                                );
                            },
                        )),
                    )
                    // 13. 复制父目录路径
                    .when(is_disk && !hit.parent_dir.is_empty(), |col| {
                        col.child(
                            menu_row("ctx-copy-parent", "folder", "复制父目录路径", "").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.copy_text(
                                        h13.parent_dir.clone(),
                                        "已复制父目录路径到剪贴板".into(),
                                        cx,
                                    );
                                }),
                            ),
                        )
                    })
                    // 14 & 15. Windows 原生右键菜单 + 属性
                    .when(is_disk, |col| {
                        col.child(flat_divider(pal))
                            .child(
                                menu_row(
                                    "ctx-shell-menu",
                                    "app-window",
                                    "Windows 原生右键菜单",
                                    "Shift+右键",
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.show_hit_shell_context_menu(&h14, false, cx);
                                })),
                            )
                            .child(
                                menu_row("ctx-props", "info", "属性", "Alt+Enter").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.show_hit_properties(&h15, cx);
                                    }),
                                ),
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
            .bg(hex_alpha(0x000000, if pal.dark { 0x80 } else { 0x40 }))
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
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
                    .gap(px(12.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("pencil", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("重命名文件 / 文件夹"),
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
                            .text_size(px(11.5))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(format!("所在位置：{}", modal.hit.parent_dir)),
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
                        h_flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                Button::new("rename-cancel")
                                    .outline()
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(14.0))
                                    .label("取消")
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
                                    .label("确认重命名")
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
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(hit.name.clone()),
                                )
                                .child(
                                    h_flex()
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
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(hit.ext_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(11.0))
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
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(format!("打开 {} 次", hit.run_count)),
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
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("完整路径"),
                                        )
                                        .child(
                                            div()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(px(11.5))
                                                .text_color(pal.text_secondary)
                                                .child(render_highlighted_text(
                                                    hit.path.clone(),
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
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_muted)
                                                    .child(format!(
                                                        "全文命中摘录（{snip_count} 条 · 点击行号复制）"
                                                    )),
                                            )
                                            .children(hit.snippets.iter().enumerate().map(
                                                |(si, snip)| {
                                                    let line_copy = snip.line_content.clone();
                                                    let line_no = snip.line_number;
                                                    h_flex()
                                                        .id(SharedString::from(format!(
                                                            "insp-snip-{si}"
                                                        )))
                                                        .relative()
                                                        .pl(px(9.0))
                                                        .pr(px(8.0))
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
                                                                this.copy_text(
                                                                    line_copy.clone(),
                                                                    format!(
                                                                        "已复制第 L{line_no} 行内容"
                                                                    ),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .left(px(0.0))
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
                                                                .text_size(px(10.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(format!("L{line_no}")),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(px(11.5))
                                                                .text_color(pal.text_primary)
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
                                    h_flex()
                                        .gap(px(8.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(pal.text_muted)
                                                        .child("体积"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(format_size(
                                                            hit.size_bytes,
                                                            hit.is_dir,
                                                            &hit.result_type,
                                                        )),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .p(px(8.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(pal.text_muted)
                                                        .child("修改时间"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .truncate()
                                                        .child(hit.modified_label.clone()),
                                                ),
                                        ),
                                )
                                .when(hit.created_label != "—", |col| {
                                    col.child(
                                        h_flex()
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
                                                    .text_size(px(11.0))
                                                    .text_color(pal.text_muted)
                                                    .child("创建时间"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(hit.created_label.clone()),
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
                                    h_flex()
                                        .gap(px(5.0))
                                        .child(
                                            Button::new("insp-open")
                                                .primary()
                                                .flex_1()
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(10.0))
                                                .icon(t3k_btn_icon("external-link"))
                                                .label("立即打开")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_selected(false, window, cx);
                                                })),
                                        )
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                Button::new("insp-quicklook")
                                                    .outline()
                                                    .flex_1()
                                                    .h(px(BTN_H_STANDARD))
                                                    .px(px(10.0))
                                                    .icon(t3k_btn_icon("eye"))
                                                    .label("快速预览")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.quick_look_selected(true, cx);
                                                    })),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(5.0))
                                        .when(is_disk_item, |row| {
                                            row.child(
                                                Button::new("insp-reveal")
                                                    .outline()
                                                    .flex_1()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("folder-open"))
                                                    .label("定位目录")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_selected(true, window, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("insp-copy-path")
                                                .outline()
                                                .flex_1()
                                                .h(px(BTN_H_COMPACT))
                                                .px(px(9.0))
                                                .icon(t3k_btn_icon("copy"))
                                                .label("复制路径")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.copy_selected_path(cx);
                                                })),
                                        ),
                                )
                                .when(is_disk_item, |col| {
                                    col.child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .child(
                                                Button::new("insp-copy-file")
                                                    .outline()
                                                    .flex_1()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("file"))
                                                    .label("复制文件")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.copy_selected_file_entity(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("insp-rename")
                                                    .outline()
                                                    .flex_1()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .label("重命名")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.start_rename_selected(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .when(!hit.is_dir, |row| {
                                                row.child(
                                                    Button::new("insp-notepad")
                                                        .outline()
                                                        .flex_1()
                                                        .h(px(BTN_H_COMPACT))
                                                        .px(px(9.0))
                                                        .icon(t3k_btn_icon("file-text"))
                                                        .label("记事本编辑")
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
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(9.0))
                                                    .icon(t3k_btn_icon("info"))
                                                    .label("属性")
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
                                            .label("一键贴图到桌面")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pin_selected_image(cx);
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(self.results.is_empty(), |card| {
                card.items_center().justify_center().p(px(16.0)).child(
                    v_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("compass", 22.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_center()
                                .text_size(px(12.0))
                                .text_color(pal.text_muted)
                                .child("选中任意检索结果\n即可检视元信息、全文摘录与快捷动作"),
                        ),
                )
            })
    }
}

impl Render for SearchAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live_input = self.query_input.read(cx).value().to_string();
        if live_input != self.query {
            self.query = live_input;
            self.trigger_search(cx);
            self.schedule_auto_record_history(cx);
        }
        let _ = self.drain_async_updates(cx);

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();
        let modes: &[(&str, &str)] = &[
            ("name", "文件名"),
            ("both", "智能混合"),
            ("content", "全文内容"),
        ];
        let ordered_cats = self.ordered_categories();
        let selected_hit = self.results.get(self.selected_idx).cloned();
        let results_len = self.results.len();
        let is_empty_home = self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && self.results.is_empty()
            && !self.searching
            && !self.service_initializing
            && self.calc_result.is_none();
        let show_inspector = !is_empty_home && self.inspector_open && !self.results.is_empty();
        let current_pinned = self.is_current_search_pinned();
        let row_height = match self.settings.density {
            "compact" => 36.0f32,
            "comfortable" => 52.0f32,
            _ => 44.0f32,
        };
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

        let selected_size_str = selected_hit
            .as_ref()
            .filter(|h| !h.is_dir && h.size_bytes > 0)
            .map(|h| format!(" · 选中 {}", format_size(h.size_bytes, h.is_dir, &h.result_type)))
            .unwrap_or_default();

        let total_idx_display = self.total_indexed.max(self.db_stats.total_records);
        let status_summary_text = if let Some(ref note) = self.action_notice {
            note.clone()
        } else if self.service_initializing {
            "索引服务唤醒中 · 就绪后自动刷新结果".to_string()
        } else if let Some((scanned, total)) = self.scan_progress {
            format!(
                "全文穿透扫描中 · 已匹配 {} 项 · 进度 {}/{} · {} ms",
                results_len,
                format_thousands_u64(scanned),
                format_thousands_u64(total),
                self.elapsed_ms
            )
        } else if self.db_stats.indexing || self.db_stats.rebuild_in_progress {
            let drv = if self.db_stats.current_drive.is_empty() {
                String::new()
            } else {
                format!(" {}盘", self.db_stats.current_drive)
            };
            format!(
                "索引同步中({}{}) · 命中 {} 项 · {} ms{}",
                self.db_stats.phase, drv, results_len, self.elapsed_ms, selected_size_str
            )
        } else if ipc_online && total_idx_display > 0 {
            format!(
                "命中 {} / {} 项 · {} ms{}",
                results_len,
                format_thousands_u64(total_idx_display),
                self.elapsed_ms,
                selected_size_str
            )
        } else if ipc_online {
            format!(
                "索引在线 · 命中 {} 项 · {} ms{}",
                results_len, self.elapsed_ms, selected_size_str
            )
        } else {
            format!(
                "离线预览 · 命中 {} 项 · {} ms{}",
                results_len, self.elapsed_ms, selected_size_str
            )
        };

        let _ = window;

        v_flex()
            .id("search-root")
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 精简 36px 中性顶栏（全部交互按钮包裹 titlebar_clickable 防止 HTCAPTION 吞点击）
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(tools3000_brand_logo(17.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(SEARCH_WINDOW_TITLE),
                                )
                                .child(div().size(px(6.0)).rounded(px(99.0)).bg(status_dot_color)),
                        )
                        .child(
                            h_flex()
                                .gap(px(5.0))
                                .items_center()
                                // 模式分段器（文件名 | 智能混合 | 全文内容）
                                .child(
                                    segmented_track(pal).children(modes.iter().map(
                                        |(mid, label)| {
                                            let active = self.search_mode == *mid;
                                            let target = *mid;
                                            segmented_item(
                                                SharedString::from(format!("mode-{mid}")),
                                                *label,
                                                active,
                                                22.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_search_mode(target, window, cx);
                                            }))
                                        },
                                    )),
                                )
                                // 固定当前搜索
                                .child(
                                    title_icon_btn("search-pin-query", current_pinned)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_pin_current_search(cx);
                                        }))
                                        .child(lucide_svg("star", 13.5).text_color(
                                            if current_pinned {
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
                                        if this.history_dropdown_open {
                                            this.prefs_drawer_open = false;
                                            this.syntax_help_open = false;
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
                                // 视图与索引偏好抽屉
                                .child(
                                    title_icon_btn("search-prefs-toggle", self.prefs_drawer_open)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prefs_drawer_open = !this.prefs_drawer_open;
                                            if this.prefs_drawer_open {
                                                this.syntax_help_open = false;
                                                this.history_dropdown_open = false;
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
                                // 30 条 5 分类语法速查抽屉
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("search-syntax-toggle")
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
                                            .text_size(px(12.0))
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
                                        }
                                        cx.notify();
                                    }))
                                    .child("?"),
                                )
                                // 右侧检视栏折叠/展开钮（非空态时显示）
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
            // 2. 精密输入栏（含目录作用域芯片 + 分类作用域芯片）+ 抽屉/横幅 + 11 分类条
            .child(
                v_flex()
                    .px(px(14.0))
                    .pt(px(8.0))
                    .pb(px(8.0))
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .h(px(42.0))
                            .items_center()
                            .gap(px(7.0))
                            .px(px(11.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(lucide_svg("search", 16.0).text_color(pal.text_muted))
                            // 文件夹作用域芯片 (folderScope)
                            .when_some(self.folder_scope.clone(), |row, scope| {
                                let label = folder_scope_display_label(&scope);
                                row.child(
                                    h_flex()
                                        .h(px(25.0))
                                        .pl(px(8.0))
                                        .pr(px(4.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .gap(px(5.0))
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(
                                            lucide_svg("folder", 12.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(140.0))
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .truncate()
                                                .child(label),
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
                                                .child(
                                                    lucide_svg("x", 11.0)
                                                        .text_color(pal.accent_text),
                                                ),
                                        ),
                                )
                            })
                            // 分类作用域芯片（选中非 all 时显示）
                            .when(self.category != "all", |row| {
                                let spec = SEARCH_CATEGORIES
                                    .iter()
                                    .find(|c| c.id == self.category)
                                    .copied()
                                    .unwrap_or(SEARCH_CATEGORIES[0]);
                                row.child(
                                    h_flex()
                                        .h(px(25.0))
                                        .pl(px(8.0))
                                        .pr(px(4.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(5.0))
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(
                                            lucide_svg(spec.icon, 12.0)
                                                .text_color(pal.text_secondary),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(spec.label),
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
                                                .child(
                                                    lucide_svg("x", 11.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div().flex_1().min_w_0().text_size(px(14.5)).child(
                                    Input::new(&self.query_input)
                                        .appearance(false)
                                        .cleanable(true)
                                        .large(),
                                ),
                            )
                            .when(self.searching && !self.service_initializing, |row| {
                                row.child(Spinner::new().color(pal.accent))
                            })
                            .when(query_requests_path_match(&self.query), |row| {
                                row.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child("路径模式"),
                                )
                            }),
                    )
                    // 实时计算器 / 进制 / 单位换算结果横幅
                    .when_some(self.calc_result.clone(), |col, calc| {
                        col.child(self.render_calculator_banner(&calc, pal, cx))
                    })
                    // 历史搜索下拉抽屉
                    .when(self.history_dropdown_open, |col| {
                        col.child(self.render_history_dropdown(pal, cx))
                    })
                    // 嵌入式视图与索引偏好抽屉
                    .when(self.prefs_drawer_open, |col| {
                        col.child(self.render_prefs_drawer(pal, cx))
                    })
                    // 30 条 5 分类语法速查抽屉
                    .when(self.syntax_help_open, |col| {
                        col.child(self.render_syntax_help_card(pal, cx))
                    })
                    // 11 完整分类中性过滤条（遵守 uiPreferences.categoryOrder）
                    .child(
                        h_flex()
                            .gap(px(4.0))
                            .flex_wrap()
                            .children(ordered_cats.into_iter().map(|spec| {
                                let active = self.category == spec.id;
                                let target = spec.id;
                                h_flex()
                                    .id(SharedString::from(format!("cat-{}", spec.id)))
                                    .h(px(24.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.0))
                                    .items_center()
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
                                    .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                                    .hover(|s| {
                                        s.bg(if active {
                                            pal.control_active
                                        } else {
                                            pal.wash
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_category(target, window, cx);
                                    }))
                                    .child(lucide_svg(spec.icon, 12.5).text_color(if active {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(spec.label),
                                    )
                            })),
                    )
                    // 冷唤醒脉冲呼吸加载条
                    .when(self.service_initializing, |col| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(Spinner::new().color(pal.accent))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child("全盘索引服务正在极速加载，就绪后自动刷新结果…"),
                                        ),
                                )
                                .child(pulsing_status_pill(
                                    "search-warmup-pill",
                                    pal.accent,
                                    "自动重连中",
                                    pal,
                                )),
                        )
                    })
                    // 真实后端错误温和中文提示
                    .when_some(
                        if self.service_initializing {
                            None
                        } else {
                            self.error_banner.clone()
                        },
                        |col, err| {
                            col.child(
                                h_flex()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(hex_alpha(
                                        0xD97706,
                                        if pal.dark { 0x55 } else { 0x3E },
                                    ))
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("circle-alert", 14.5).text_color(pal.warning),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(err),
                                    ),
                            )
                        },
                    ),
            )
            // 3. 主舞台：空态自动全宽展示 3 件套；有查询时左列表 + 可折叠右 Live Inspector
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(14.0))
                    .pb(px(10.0))
                    .gap(px(10.0))
                    .overflow_hidden()
                    .child(paper_surface(pal).child(if is_empty_home {
                        self.render_empty_home_stage(pal, cx).into_any_element()
                    } else if self.results.is_empty() {
                        let empty_title = if self.service_initializing {
                            "全盘索引服务正在极速加载，就绪后自动刷新结果…"
                        } else if self.searching {
                            "正在极速检索…"
                        } else if self.calc_result.is_some() {
                            "上方已呈现实时计算结果，按 Enter 直接复制"
                        } else if !ipc_online {
                            "离线常用目录未命中（请经 Tools3000.exe 启动以启用全盘 MFT 索引）"
                        } else {
                            "未找到匹配的文件或应用 — 按 Enter 可一键切换「全文内容」穿透检索"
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
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .px(px(24.0))
                            .gap(px(10.0))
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
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(empty_title),
                            )
                            .when(show_content_cta, |col| {
                                col.child(
                                    Button::new("empty-switch-content")
                                        .outline()
                                        .h(px(BTN_H_STANDARD))
                                        .px(px(14.0))
                                        .icon(t3k_btn_icon("file-text"))
                                        .label("立即切换全文内容搜索 (Enter)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_search_mode("content", window, cx);
                                        })),
                                )
                            })
                            .into_any_element()
                    } else {
                        let keywords = self.highlight_keywords.clone();
                        div()
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .id("search-results-scroll")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.list_scroll_handle)
                                    .children(self.results.iter().enumerate().map(|(idx, hit)| {
                                        let selected = idx == self.selected_idx;
                                        let show_divider = idx + 1 < results_len;
                                        let has_snippets = !hit.snippets.is_empty();
                                        let first_snippet = hit.snippets.first().cloned();
                                        let extra_snip_cnt = hit.snippets.len().saturating_sub(1);
                                        let eff_row_h = if has_snippets {
                                            (row_height + 6.0).max(48.0)
                                        } else {
                                            row_height
                                        };
                                        let badge_tag: Option<String> = match hit.result_type.as_str() {
                                            "app" => Some("APP".into()),
                                            "command" => Some("CMD".into()),
                                            "bookmark" => Some(
                                                hit.browser_source
                                                    .clone()
                                                    .unwrap_or_else(|| "书签".into()),
                                            ),
                                            _ => None,
                                        };
                                        // 每条结果的整块作为直接子元素，保证 ScrollHandle::scroll_to_item(idx) 1:1 精准对齐！
                                        v_flex()
                                            .w_full()
                                            .child(
                                                h_flex()
                                                    .id(SharedString::from(format!("hit-{idx}")))
                                                    .relative()
                                                    .w_full()
                                                    .h(px(eff_row_h))
                                                    .px(px(10.0))
                                                    .gap(px(9.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if selected {
                                                        pal.wash_strong
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if selected {
                                                            pal.wash_strong
                                                        } else {
                                                            pal.wash
                                                        })
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this,
                                                              ev: &gpui_kit::ClickEvent,
                                                              window,
                                                              cx| {
                                                            this.selected_idx = idx;
                                                            this.context_menu = None;
                                                            if ev.click_count() >= 2 {
                                                                this.open_selected(false, window, cx);
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .on_mouse_down(
                                                        MouseButton::Right,
                                                        cx.listener(
                                                            move |this,
                                                                  ev: &MouseDownEvent,
                                                                  window,
                                                                  cx| {
                                                                this.open_context_menu_for_hit(
                                                                    idx, ev, window, cx,
                                                                );
                                                                cx.stop_propagation();
                                                            },
                                                        ),
                                                    )
                                                    .when(selected, |row| {
                                                        row.child(
                                                            div()
                                                                .absolute()
                                                                .left(px(0.0))
                                                                .top(px(7.0))
                                                                .bottom(px(7.0))
                                                                .w(px(3.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent),
                                                        )
                                                    })
                                                    .child(self.render_hit_icon(hit, 26.0, 14.0, pal))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .gap(px(2.0))
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(6.0))
                                                                    .items_center()
                                                                    .min_w_0()
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .text_size(px(13.0))
                                                                            .font_weight(if selected {
                                                                                FontWeight::SEMIBOLD
                                                                            } else {
                                                                                FontWeight::MEDIUM
                                                                            })
                                                                            .text_color(pal.text_primary)
                                                                            .truncate()
                                                                            .child(render_highlighted_text(
                                                                                hit.name.clone(),
                                                                                &keywords,
                                                                                pal,
                                                                            )),
                                                                    )
                                                                    .when_some(badge_tag, |r, tag| {
                                                                        r.child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .px(px(5.0))
                                                                                .py(px(0.5))
                                                                                .rounded(px(R_CHIP))
                                                                                .bg(pal.control_track)
                                                                                .border_1()
                                                                                .border_color(
                                                                                    pal.border_hairline,
                                                                                )
                                                                                .text_size(px(10.0))
                                                                                .font_weight(
                                                                                    FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(
                                                                                    pal.text_secondary,
                                                                                )
                                                                                .child(tag),
                                                                        )
                                                                    })
                                                                    .when(hit.run_count > 0, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .px(px(4.5))
                                                                                .rounded(px(R_CHIP))
                                                                                .bg(pal.accent_soft)
                                                                                .text_size(px(10.0))
                                                                                .font_weight(
                                                                                    FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(
                                                                                    pal.accent_text,
                                                                                )
                                                                                .child(format!(
                                                                                    "×{}",
                                                                                    hit.run_count
                                                                                )),
                                                                        )
                                                                    }),
                                                            )
                                                            .child(if let Some(snip) = first_snippet {
                                                                h_flex()
                                                                    .gap(px(5.0))
                                                                    .items_center()
                                                                    .min_w_0()
                                                                    .child(
                                                                        div()
                                                                            .flex_shrink_0()
                                                                            .px(px(4.5))
                                                                            .rounded(px(R_CHIP))
                                                                            .bg(pal.accent_soft)
                                                                            .text_size(px(10.0))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(pal.accent_text)
                                                                            .child(format!(
                                                                                "L{}",
                                                                                snip.line_number
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .text_size(px(11.5))
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            )
                                                                            .truncate()
                                                                            .child(render_highlighted_text(
                                                                                snip.line_content,
                                                                                &keywords,
                                                                                pal,
                                                                            )),
                                                                    )
                                                                    .when(extra_snip_cnt > 0, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .text_size(px(10.5))
                                                                                .text_color(
                                                                                    pal.text_muted,
                                                                                )
                                                                                .child(format!(
                                                                                    "+{extra_snip_cnt}处"
                                                                                )),
                                                                        )
                                                                    })
                                                                    .into_any_element()
                                                            } else {
                                                                div()
                                                                    .text_size(px(11.5))
                                                                    .text_color(pal.text_muted)
                                                                    .truncate()
                                                                    .child(render_highlighted_text(
                                                                        hit.parent_dir.clone(),
                                                                        &keywords,
                                                                        pal,
                                                                    ))
                                                                    .into_any_element()
                                                            }),
                                                    )
                                                    // 右侧元数据：文件体积 + 真实修改时间
                                                    .child(
                                                        v_flex()
                                                            .flex_shrink_0()
                                                            .items_end()
                                                            .gap(px(1.5))
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.5))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_secondary)
                                                                    .child(format_size(
                                                                        hit.size_bytes,
                                                                        hit.is_dir,
                                                                        &hit.result_type,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.5))
                                                                    .text_color(pal.text_muted)
                                                                    .child(
                                                                        hit.modified_label.clone(),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .when(show_divider, |c| {
                                                c.child(div().px(px(10.0)).child(flat_divider(pal)))
                                            })
                                    })),
                            )
                            .vertical_scrollbar(&self.list_scroll_handle)
                            .into_any_element()
                    }))
                    // 可折叠右侧 Live Inspector（空态自动隐藏，非空态随用户开关呈现）
                    .when(show_inspector, |row| {
                        row.child(self.render_inspector_panel(selected_hit, pal, cx))
                    }),
            )
            // 4. 高信息密度可交互 24px 底部状态栏
            .child(
                desktop_status_bar(pal)
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().size(px(6.0)).rounded(px(99.0)).bg(status_dot_color))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(status_summary_text),
                            )
                            // 一键 F5 刷新重建索引小按钮
                            .child(
                                h_flex()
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
                                h_flex()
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
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if self.settings.live_refresh_enabled {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(if self.settings.live_refresh_enabled {
                                                "Live"
                                            } else {
                                                "已暂停"
                                            }),
                                    ),
                            )
                            // 全文扫描中「停止 (search.cancel)」按钮
                            .when(self.searching || self.progressive_scan.is_some(), |row| {
                                row.child(
                                    h_flex()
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
                                            this.action_notice = Some("已中止当前检索".into());
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("x", 10.5).text_color(pal.danger))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.danger)
                                                .child("停止"),
                                        ),
                                )
                            }),
                    )
                    // 右侧可点击微操作实体键帽（键帽与中文动作语义分离，一目了然）
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                h_flex()
                                    .id("status-act-open")
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.handle_enter_primary(false, window, cx);
                                    }))
                                    .child(kbd_cap_compact("Enter", pal))
                                    .child("打开"),
                            )
                            .child(
                                h_flex()
                                    .id("status-act-preview")
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_selected(true, cx);
                                    }))
                                    .child(kbd_combo_compact("Alt+P", pal))
                                    .child("预览"),
                            )
                            .child(
                                h_flex()
                                    .id("status-act-copy")
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_selected_file_entity(cx);
                                    }))
                                    .child(kbd_combo_compact("Ctrl+C", pal))
                                    .child("复制"),
                            )
                            .child(
                                h_flex()
                                    .id("status-act-export")
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_results_csv(cx);
                                    }))
                                    .child(kbd_combo_compact("Ctrl+E", pal))
                                    .child("导出"),
                            )
                            .child(
                                h_flex()
                                    .id("status-act-syntax")
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.syntax_help_open = !this.syntax_help_open;
                                        if this.syntax_help_open {
                                            this.prefs_drawer_open = false;
                                            this.history_dropdown_open = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(kbd_cap_compact("?", pal))
                                    .child("语法"),
                            ),
                    ),
            )
            // 5. 浮层 1：15 项右键上下文菜单
            .when_some(self.context_menu.clone(), |root, menu| {
                root.child(self.render_context_menu_overlay(&menu, pal, cx))
            })
            // 6. 浮层 2：F2 内嵌重命名弹窗
            .when_some(self.rename_modal.clone(), |root, modal| {
                root.child(self.render_rename_modal_overlay(&modal, pal, cx))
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
        assert_eq!(SEARCH_CATEGORIES.len(), 11);
        assert_eq!(SYNTAX_GUIDE_ITEMS.len(), 30);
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
}
