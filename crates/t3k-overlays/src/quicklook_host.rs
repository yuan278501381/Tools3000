//! QuickLook 极速预览宿主策略、自适应布局、同目录导航、Explorer 联动与直打字搜索桥。
//!
//! 关键工程红线：
//! 1. 100% 经 `t3k_system::safe_path` 执行路径安全探测，云端按需占位文件 (`CLOUD`) 0 触发下载，
//!    网络超时/熔断路径 (`OFFLINE`) 毫秒级返回友好元数据卡片，绝不阻塞 UI 线程；
//! 2. HTML 沙箱路径解析严格阻断 `..` 穿越、盘符冒号、反斜杠与 `.js`/子 `.html` 脚本逃逸；
//! 3. `ExplorerTypeToSearchBridge` 严守资源管理器与 Directory Opus 白名单聚焦规则，100% 保护重命名与地址栏。

use std::cmp::Ordering;
use std::path::Path;

use serde::{Deserialize, Serialize};
use t3k_graphics::RectI;
use t3k_system::safe_path::{ProbeStatus, SafePathProbeResult, SafeProbeOptions, probe_path_safe};

/// 最大同目录枚举文件数上限（与 `QuickLookNavigation.h` / `QuickLookExplorerSync.h` 同步）。
pub const MAX_ENUMERATED_SIBLINGS: usize = 10_000;

/// 沙箱 HTML 预览强制 CSP 响应头。
pub const SANDBOXED_HTML_CSP_HEADER: &str = "default-src 'self' data: blob:; \
style-src 'self' 'unsafe-inline' data:; \
img-src 'self' data: blob:; \
font-src 'self' data:; \
script-src 'none'; \
connect-src 'none'; \
object-src 'none'; \
frame-src 'none'; \
form-action 'none'; \
base-uri 'none';";

// ── QuickLookLayout ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickLookWindowRectSpec {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickLookHtmlResourceResolution {
    pub allowed: bool,
    pub is_main_document: bool,
    pub resolved_file_path: String,
    pub mime_type: String,
}

pub struct QuickLookLayout;

impl QuickLookLayout {
    pub fn scale_logical_px(logical_px: i32, dpi_scale: f32) -> i32 {
        let s = dpi_scale.clamp(0.75, 4.0);
        (((logical_px as f32) * s).round() as i32).max(1)
    }

    /// 按媒体真实宽高比、文件类别、DPI 与工作区比例计算 QuickLook 最佳窗口矩形。
    #[allow(clippy::too_many_arguments)]
    pub fn compute_window_rect(
        work_area: RectI,
        dpi_scale: f32,
        file_type: &str,
        content_pixel_w: i32,
        content_pixel_h: i32,
        is_fallback_card: bool,
        anchor_center: Option<(i32, i32)>,
    ) -> QuickLookWindowRectSpec {
        let work_w = work_area.width().max(320);
        let work_h = work_area.height().max(240);
        let s = dpi_scale.clamp(0.75, 4.0);

        let margin_x = Self::scale_logical_px(24, s);
        let margin_y = Self::scale_logical_px(24, s);
        let hard_max_w = (work_w - margin_x * 2).max(320);
        let hard_max_h = (work_h - margin_y * 2).max(240);

        let max_w = hard_max_w.min(((work_w as f64) * 0.80).round().max(360.0) as i32);
        let max_h = hard_max_h.min(((work_h as f64) * 0.84).round().max(280.0) as i32);
        let min_w = max_w.min(Self::scale_logical_px(560, s));
        let min_h = max_h.min(Self::scale_logical_px(340, s));

        let is_tight_image = file_type == "image";
        let chrome_w = Self::scale_logical_px(if is_tight_image { 18 } else { 32 }, s);
        let chrome_h = Self::scale_logical_px(if is_tight_image { 114 } else { 118 }, s);

        let has_media_dim = content_pixel_w > 0
            && content_pixel_h > 0
            && matches!(
                file_type,
                "image" | "video" | "psd" | "cdr" | "cad_snapshot" | "presentation"
            );

        let (mut target_w, mut target_h) = if has_media_dim && !is_fallback_card {
            let avail_w = (max_w - chrome_w).max(240) as f64;
            let avail_h = (max_h - chrome_h).max(200) as f64;
            let down_scale = (avail_w / content_pixel_w as f64)
                .min(avail_h / content_pixel_h as f64)
                .min(1.0);
            let desired_w = (content_pixel_w as f64) * down_scale;
            let desired_h = (content_pixel_h as f64) * down_scale;

            let mut tw = desired_w.round() as i32 + chrome_w;
            let mut th = desired_h.round() as i32 + chrome_h;

            if file_type == "image" {
                tw = tw.max(max_w.min(Self::scale_logical_px(680, s)));
            }
            if content_pixel_h > content_pixel_w {
                let floor_h = max_h.min(Self::scale_logical_px(520, s));
                if th < floor_h && content_pixel_h + chrome_h >= floor_h {
                    th = floor_h;
                }
            }
            if file_type == "video" {
                tw = tw.max(Self::scale_logical_px(600, s));
                th = th.max(Self::scale_logical_px(400, s));
            } else if file_type == "presentation" {
                tw = (desired_w.round() as i32 + Self::scale_logical_px(210, s))
                    .max(Self::scale_logical_px(860, s));
                th = th.max(Self::scale_logical_px(560, s));
            }
            (tw, th)
        } else {
            let (lw, lh) = if is_fallback_card || file_type == "binary" {
                (580, 380)
            } else if file_type == "audio" {
                (560, 320)
            } else if file_type == "folder" {
                (740, 520)
            } else if matches!(file_type, "image" | "video") {
                (840, 580)
            } else if matches!(file_type, "code" | "markdown" | "document") {
                (880, 660)
            } else if matches!(
                file_type,
                "html" | "pdf" | "spreadsheet" | "csv" | "presentation" | "office_legacy"
            ) {
                (980, 700)
            } else if matches!(file_type, "archive" | "font") {
                (860, 600)
            } else if matches!(
                file_type,
                "cad_dxf" | "model_3d" | "psd" | "cdr" | "vector_design" | "cad_snapshot"
            ) {
                (940, 660)
            } else {
                (860, 620)
            };
            (Self::scale_logical_px(lw, s), Self::scale_logical_px(lh, s))
        };

        target_w = target_w.clamp(min_w, max_w);
        target_h = target_h.clamp(min_h, max_h);

        let (raw_x, raw_y) = match anchor_center {
            Some((ax, ay)) => (ax - target_w / 2, ay - target_h / 2),
            None => (
                work_area.left + (work_w - target_w) / 2,
                work_area.top + (work_h - target_h) / 2,
            ),
        };
        let min_x = work_area.left + margin_x / 2;
        let max_x = (work_area.right - target_w - margin_x / 2).max(min_x);
        let min_y = work_area.top + margin_y / 2;
        let max_y = (work_area.bottom - target_h - margin_y / 2).max(min_y);
        QuickLookWindowRectSpec {
            x: raw_x.clamp(min_x, max_x),
            y: raw_y.clamp(min_y, max_y),
            width: target_w,
            height: target_h,
        }
    }

    pub fn percent_decode_url_component(raw: &str) -> String {
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        let hex_val = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(10 + b - b'a'),
                b'A'..=b'F' => Some(10 + b - b'A'),
                _ => None,
            }
        };
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
            {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    pub fn mime_type_for_sandboxed_html_asset(ext_lower: &str) -> Option<&'static str> {
        match ext_lower {
            ".css" => Some("text/css; charset=utf-8"),
            ".png" | ".apng" => Some("image/png"),
            ".jpg" | ".jpeg" | ".jfif" => Some("image/jpeg"),
            ".webp" => Some("image/webp"),
            ".gif" => Some("image/gif"),
            ".bmp" => Some("image/bmp"),
            ".svg" => Some("image/svg+xml"),
            ".ico" | ".cur" => Some("image/x-icon"),
            ".avif" => Some("image/avif"),
            ".woff" => Some("font/woff"),
            ".woff2" => Some("font/woff2"),
            ".ttf" => Some("font/ttf"),
            ".otf" => Some("font/otf"),
            _ => None,
        }
    }

    /// 严格规范化本地 HTML 相对静态资源路径（防 `..` 穿越、反斜杠/盘符逃逸与 `.js`/子 `.html` 执行）。
    pub fn resolve_sandboxed_html_resource(
        root_html_file_path: &str,
        request_relative_path: &str,
    ) -> QuickLookHtmlResourceResolution {
        let mut res = QuickLookHtmlResourceResolution::default();
        if root_html_file_path.trim().is_empty() {
            return res;
        }
        let clean_rel = request_relative_path
            .split(['?', '#'])
            .next()
            .unwrap_or("");
        let decoded = Self::percent_decode_url_component(clean_rel);
        if decoded.is_empty() || decoded == "index" || decoded == "__main__.html" {
            res.allowed = true;
            res.is_main_document = true;
            res.resolved_file_path = root_html_file_path.to_string();
            res.mime_type = "text/html; charset=utf-8".to_string();
            return res;
        }
        if decoded.starts_with('/')
            || decoded.contains('\0')
            || decoded.contains(':')
            || decoded.contains('\\')
        {
            return res;
        }
        let segments: Vec<&str> = decoded.split('/').collect();
        if segments.iter().any(|s| *s == ".." || *s == "." || s.is_empty()) {
            return res;
        }

        let root_path = Path::new(root_html_file_path);
        let Some(base_dir) = root_path.parent() else {
            return res;
        };
        let mut candidate = base_dir.to_path_buf();
        for seg in &segments {
            candidate.push(seg);
        }

        if candidate
            .to_string_lossy()
            .eq_ignore_ascii_case(root_html_file_path)
        {
            res.allowed = true;
            res.is_main_document = true;
            res.resolved_file_path = root_html_file_path.to_string();
            res.mime_type = "text/html; charset=utf-8".to_string();
            return res;
        }

        let ext_lower = candidate
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        let Some(mime) = Self::mime_type_for_sandboxed_html_asset(&ext_lower) else {
            return res;
        };
        res.allowed = true;
        res.is_main_document = false;
        res.resolved_file_path = candidate.to_string_lossy().into_owned();
        res.mime_type = mime.to_string();
        res
    }
}

// ── QuickLookNavigation ──────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickLookSiblingItem {
    pub full_path: String,
    pub file_name: String,
    pub is_dir: bool,
}

pub struct QuickLookNavigation;

impl QuickLookNavigation {
    /// RFC 3986 路径段百分号编码（保护 `#`/`?`/`%`/空格与非 ASCII 文件名）。
    pub fn encode_uri_path_segment(utf8_name: &str) -> String {
        let mut out = String::with_capacity(utf8_name.len() * 3);
        for b in utf8_name.bytes() {
            let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
            if unreserved {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    pub fn strip_extended_length_path_prefix(raw: &str) -> String {
        if raw.len() > 8 && raw[..8].eq_ignore_ascii_case(r"\\?\UNC\") {
            return format!(r"\\{}", &raw[8..]);
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
        raw.to_string()
    }

    pub fn normalize_preview_file_path(raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        let mut trimmed = Self::strip_extended_length_path_prefix(raw);
        let min_len = if trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            3
        } else {
            1
        };
        while trimmed.len() > min_len && (trimmed.ends_with('\\') || trimmed.ends_with('/')) {
            trimmed.pop();
        }
        trimmed
    }

    /// 与 Windows `StrCmpLogicalW` 一致的自然序不区分大小写比较（如 `img2.png` < `img10.png`）。
    pub fn compare_natural_ci(a: &str, b: &str) -> Ordering {
        let mut ia = a.chars().peekable();
        let mut ib = b.chars().peekable();
        loop {
            match (ia.peek().copied(), ib.peek().copied()) {
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
                (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                    let mut na = String::new();
                    while let Some(d) = ia.peek().copied() {
                        if d.is_ascii_digit() {
                            na.push(d);
                            ia.next();
                        } else {
                            break;
                        }
                    }
                    let mut nb = String::new();
                    while let Some(d) = ib.peek().copied() {
                        if d.is_ascii_digit() {
                            nb.push(d);
                            ib.next();
                        } else {
                            break;
                        }
                    }
                    let ta = na.trim_start_matches('0');
                    let tb = nb.trim_start_matches('0');
                    let num_ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                    if num_ord != Ordering::Equal {
                        return num_ord;
                    }
                    let len_ord = na.len().cmp(&nb.len());
                    if len_ord != Ordering::Equal {
                        return len_ord;
                    }
                }
                (Some(ca), Some(cb)) => {
                    ia.next();
                    ib.next();
                    let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
            }
        }
    }

    /// 文件夹在前、文件在后、组内按自然序排序并环绕步进。
    pub fn resolve_sibling_from_items(
        mut items: Vec<QuickLookSiblingItem>,
        current_file_name: &str,
        delta: i32,
    ) -> Option<String> {
        if items.is_empty() || delta == 0 {
            return None;
        }
        items.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| Self::compare_natural_ci(&a.file_name, &b.file_name))
                .then_with(|| a.full_path.cmp(&b.full_path))
        });
        let cur_idx = items
            .iter()
            .position(|it| it.file_name.eq_ignore_ascii_case(current_file_name));
        let Some(idx) = cur_idx else {
            return Some(items[0].full_path.clone());
        };
        let total = items.len() as i32;
        let step = if delta > 0 { 1 } else { -1 };
        let next = ((idx as i32 + step).rem_euclid(total)) as usize;
        Some(items[next].full_path.clone())
    }
}

// ── QuickLookExplorerSync ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerRootKind {
    ExplorerWindow,
    Desktop,
    Other,
}

pub struct QuickLookExplorerSync;

impl QuickLookExplorerSync {
    pub fn classify_root_window(class_name: &str, has_shell_def_view_child: bool) -> ExplorerRootKind {
        if class_name.eq_ignore_ascii_case("CabinetWClass")
            || class_name.eq_ignore_ascii_case("ExploreWClass")
        {
            return ExplorerRootKind::ExplorerWindow;
        }
        if class_name.eq_ignore_ascii_case("Progman")
            || (class_name.eq_ignore_ascii_case("WorkerW") && has_shell_def_view_child)
        {
            return ExplorerRootKind::Desktop;
        }
        ExplorerRootKind::Other
    }

    /// 在 Explorer 真实视图排序列表中执行大小写无关循环步进。
    pub fn resolve_ordered_sibling_path(
        ordered_paths: &[String],
        current_file_path: &str,
        delta: i32,
    ) -> Option<String> {
        if ordered_paths.is_empty() || delta == 0 {
            return None;
        }
        let norm = QuickLookNavigation::normalize_preview_file_path(current_file_path);
        let idx = ordered_paths.iter().position(|p| {
            QuickLookNavigation::normalize_preview_file_path(p).eq_ignore_ascii_case(&norm)
        })?;
        let total = ordered_paths.len() as i32;
        let step = if delta > 0 { 1 } else { -1 };
        let next = ((idx as i32 + step).rem_euclid(total)) as usize;
        Some(ordered_paths[next].clone())
    }
}

// ── ExplorerTypeToSearchBridge (Issue #278 方案 B) ────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct ExplorerTypeToSearchBridge {
    feature_enabled: bool,
    setting_enabled: bool,
    suppressed_vks: [u32; 8],
    pending_burst_chars: String,
    last_burst_tick_ms: u64,
}

impl ExplorerTypeToSearchBridge {
    pub const MAX_BURST_CHARS: usize = 16;
    pub const BURST_JOIN_WINDOW_MS: u64 = 260;

    pub fn new(feature_enabled: bool, setting_enabled: bool) -> Self {
        Self {
            feature_enabled,
            setting_enabled,
            suppressed_vks: [0; 8],
            pending_burst_chars: String::new(),
            last_burst_tick_ms: 0,
        }
    }

    pub fn is_directory_opus_file_list_focus(
        focus_class: &str,
        ancestor_classes: &[&str],
        has_active_caret: bool,
        in_menu_mode: bool,
    ) -> bool {
        if has_active_caret || in_menu_mode {
            return false;
        }
        if !focus_class.eq_ignore_ascii_case("dopus.filedisplay") {
            return false;
        }
        const BLOCKED_ANCESTORS: &[&str] = &[
            "Edit",
            "dopus.tree",
            "dopus.viewpane",
            "dopus.metapane",
            "dopus.findfield",
            "dopus.searchfield",
            "dopus.fayt",
            "dopus.utilitypanel",
        ];
        !ancestor_classes.iter().any(|cls| {
            BLOCKED_ANCESTORS.iter().any(|b| cls.eq_ignore_ascii_case(b))
                || cls.to_ascii_lowercase().starts_with("dopus.inlinerename")
        })
    }

    /// 快速解析资源管理器直接打字的起始 ASCII 字符（字母/数字）。
    pub fn resolve_starter_char(vk: u32, shift_down: bool, caps_lock: bool) -> Option<char> {
        if (0x41..=0x5A).contains(&vk) {
            let upper = shift_down ^ caps_lock;
            let base = if upper { vk } else { vk + 32 };
            return char::from_u32(base);
        }
        if !shift_down && (0x30..=0x39).contains(&vk) {
            return char::from_u32(vk);
        }
        None
    }

    pub fn record_suppressed_vk(&mut self, vk: u32) {
        if vk == 0 || self.suppressed_vks.contains(&vk) {
            return;
        }
        if let Some(slot) = self.suppressed_vks.iter_mut().find(|v| **v == 0) {
            *slot = vk;
        } else {
            self.suppressed_vks[0] = vk;
        }
    }

    pub fn consume_suppressed_vk(&mut self, vk: u32) -> bool {
        if vk == 0 {
            return false;
        }
        if let Some(slot) = self.suppressed_vks.iter_mut().find(|v| **v == vk) {
            *slot = 0;
            return true;
        }
        false
    }

    /// 推入连打首字符缓冲（260ms 窗口内自动合批，最多 16 字符）。
    pub fn push_burst_char(&mut self, ch: char, now_ms: u64) -> Option<String> {
        if !self.feature_enabled || !self.setting_enabled {
            return None;
        }
        if self.last_burst_tick_ms == 0
            || now_ms.saturating_sub(self.last_burst_tick_ms) > Self::BURST_JOIN_WINDOW_MS
        {
            self.pending_burst_chars.clear();
        }
        self.last_burst_tick_ms = now_ms;
        if self.pending_burst_chars.chars().count() < Self::MAX_BURST_CHARS {
            self.pending_burst_chars.push(ch);
        }
        Some(self.pending_burst_chars.clone())
    }
}

// ── QuickLook SafePath 语义徽标与元数据载荷解析（100% 经 t3k-system::safe_path） ──

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuickLookSemanticBadge {
    #[default]
    None,
    /// 云端按需占位文件（OneDrive / iCloud），严禁水合触发下载。
    Cloud,
    /// 网络路径超时或已触发熔断短路。
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickLookPreviewPayload {
    pub exists: bool,
    pub loading: bool,
    pub cloud_placeholder: bool,
    pub network_unavailable: bool,
    pub semantic_badge: QuickLookSemanticBadge,
    pub safe_probe_status: String,
    pub path: String,
    pub name: String,
    pub extension: String,
    pub file_type: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub content: String,
    pub should_read_file_content: bool,
}

pub fn format_file_size_human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.1} {}", UNITS[idx])
}

pub fn detect_quicklook_file_type(path: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "avif" | "jfif" => {
            "image"
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "m4v" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "aac" | "m4a" | "opus" => "audio",
        "pdf" => "pdf",
        "html" | "htm" | "xhtml" => "html",
        "md" | "markdown" => "markdown",
        "csv" | "tsv" => "csv",
        "xlsx" | "xls" | "ods" => "spreadsheet",
        "pptx" | "ppt" | "odp" => "presentation",
        "docx" | "doc" | "rtf" | "odt" => "document",
        "zip" | "7z" | "rar" | "tar" | "gz" => "archive",
        "ttf" | "otf" | "woff" | "woff2" | "ttc" => "font",
        "rs" | "cpp" | "cc" | "c" | "h" | "hpp" | "ts" | "tsx" | "js" | "jsx" | "py" | "go"
        | "java" | "cs" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "xml" | "sql" | "ps1"
        | "sh" | "bat" | "cmd" | "ini" | "cfg" | "log" | "txt" | "css" | "scss" | "lua" => "code",
        _ => "binary",
    }
}

/// 纯函数：根据 `t3k_system::safe_path::SafePathProbeResult` 解析 QuickLook 语义徽标与元数据载荷。
///
/// 100% 保证：
/// - `probe.is_network_failure()` -> `networkUnavailable: true`, `semanticBadge: OFFLINE`, `shouldReadFileContent: false`；
/// - `probe.is_cloud_placeholder` -> `cloudPlaceholder: true`, `semanticBadge: CLOUD`, `shouldReadFileContent: false`。
pub fn resolve_preview_payload_from_probe(
    raw_file_path: &str,
    probe: &SafePathProbeResult,
    is_zh: bool,
) -> QuickLookPreviewPayload {
    let effective_path = if probe.resolved_path.is_empty() {
        raw_file_path
    } else {
        probe.resolved_path.as_str()
    };
    let p = Path::new(effective_path);
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(effective_path)
        .to_string();
    let extension = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if probe.is_network_failure() {
        let content = if is_zh {
            "## 网络路径当前不可达或响应超时\n\n目标网络共享当前离线或响应超时，已触发安全熔断以防止预览窗口卡死。请检查网络连接后重试。"
        } else {
            "## Network Path Unreachable or Timed Out\n\nThe target network share is offline or timed out. Safe circuit-breaker protection stopped the read to keep QuickLook responsive."
        };
        return QuickLookPreviewPayload {
            exists: true,
            loading: false,
            cloud_placeholder: false,
            network_unavailable: true,
            semantic_badge: QuickLookSemanticBadge::Offline,
            safe_probe_status: if probe.from_circuit_breaker
                || probe.status == ProbeStatus::CircuitOpen
            {
                "circuit_open".to_string()
            } else {
                "network_timeout".to_string()
            },
            path: effective_path.to_string(),
            name,
            extension,
            file_type: "document".to_string(),
            is_directory: false,
            size: 0,
            formatted_size: "-".to_string(),
            content: content.to_string(),
            should_read_file_content: false,
        };
    }

    if probe.is_cloud_placeholder || probe.status == ProbeStatus::CloudPlaceholderBlocked {
        let content = if is_zh {
            "## 云端按需文件（未下载到本地）\n\n该文件当前仅保存在云端按需存储（OneDrive / iCloud）。为防止快速预览自动触发下载，已跳过内容读取。按 Enter 可使用默认程序下载并打开。"
        } else {
            "## Cloud-Only File (Not Downloaded Locally)\n\nThis file is currently stored online-only (OneDrive / iCloud). Content reading was skipped to avoid triggering an automatic download."
        };
        return QuickLookPreviewPayload {
            exists: true,
            loading: false,
            cloud_placeholder: true,
            network_unavailable: false,
            semantic_badge: QuickLookSemanticBadge::Cloud,
            safe_probe_status: "cloud_placeholder".to_string(),
            path: effective_path.to_string(),
            name,
            extension,
            file_type: "document".to_string(),
            is_directory: false,
            size: probe.file_size,
            formatted_size: format_file_size_human(probe.file_size),
            content: content.to_string(),
            should_read_file_content: false,
        };
    }

    if !probe.is_ok() {
        return QuickLookPreviewPayload {
            exists: false,
            loading: false,
            cloud_placeholder: false,
            network_unavailable: false,
            semantic_badge: QuickLookSemanticBadge::None,
            safe_probe_status: format!("{:?}", probe.status).to_ascii_lowercase(),
            path: effective_path.to_string(),
            name,
            extension,
            file_type: "binary".to_string(),
            is_directory: false,
            size: 0,
            formatted_size: "-".to_string(),
            content: String::new(),
            should_read_file_content: false,
        };
    }

    let file_type = detect_quicklook_file_type(effective_path, probe.is_directory).to_string();
    let size = if probe.is_directory { 0 } else { probe.file_size };
    QuickLookPreviewPayload {
        exists: true,
        loading: false,
        cloud_placeholder: false,
        network_unavailable: false,
        semantic_badge: QuickLookSemanticBadge::None,
        safe_probe_status: "ok".to_string(),
        path: effective_path.to_string(),
        name,
        extension,
        file_type,
        is_directory: probe.is_directory,
        size,
        formatted_size: if probe.is_directory {
            "-".to_string()
        } else {
            format_file_size_human(size)
        },
        content: String::new(),
        should_read_file_content: !probe.is_directory,
    }
}

/// 经 `t3k_system::safe_path::probe_path_safe` 执行真实安全探测并生成 QuickLook 预览载荷。
pub fn probe_and_build_preview_payload(
    raw_file_path: &str,
    opts: &SafeProbeOptions<'_>,
    is_zh: bool,
) -> QuickLookPreviewPayload {
    let probe = probe_path_safe(std::path::Path::new(raw_file_path), opts);
    resolve_preview_payload_from_probe(raw_file_path, &probe, is_zh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_system::safe_path::PathMediaClass;

    #[test]
    fn quicklook_cloud_and_offline_semantics_prevent_download_and_blocking() {
        let cloud_probe = SafePathProbeResult {
            status: ProbeStatus::CloudPlaceholderBlocked,
            attributes: 0x0040_1000,
            media_class: PathMediaClass::LocalFixed,
            resolved_path: r"C:\Users\Demo\OneDrive\deck.pptx".into(),
            is_directory: false,
            is_cloud_placeholder: true,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 0,
            file_size: 4_194_304,
        };
        let cloud_payload = resolve_preview_payload_from_probe(
            r"C:\Users\Demo\OneDrive\deck.pptx",
            &cloud_probe,
            true,
        );
        assert!(cloud_payload.cloud_placeholder);
        assert!(!cloud_payload.network_unavailable);
        assert_eq!(cloud_payload.semantic_badge, QuickLookSemanticBadge::Cloud);
        assert_eq!(cloud_payload.safe_probe_status, "cloud_placeholder");
        assert!(!cloud_payload.should_read_file_content);

        let offline_probe = SafePathProbeResult {
            status: ProbeStatus::CircuitOpen,
            attributes: u32::MAX,
            media_class: PathMediaClass::NetworkUnc,
            resolved_path: r"\\nas-offline\share\report.pdf".into(),
            is_directory: false,
            is_cloud_placeholder: false,
            from_circuit_breaker: true,
            used_elevated_unc_fallback: false,
            win32_error: 53,
            file_size: 0,
        };
        let offline_payload = resolve_preview_payload_from_probe(
            r"\\nas-offline\share\report.pdf",
            &offline_probe,
            false,
        );
        assert!(offline_payload.network_unavailable);
        assert!(!offline_payload.cloud_placeholder);
        assert_eq!(offline_payload.semantic_badge, QuickLookSemanticBadge::Offline);
        assert_eq!(offline_payload.safe_probe_status, "circuit_open");
        assert!(!offline_payload.should_read_file_content);
    }

    #[test]
    fn quicklook_html_sandbox_and_natural_navigation() {
        let ok = QuickLookLayout::resolve_sandboxed_html_resource(
            r"C:\Docs\index.html",
            "assets/style.css?v=1",
        );
        assert!(ok.allowed);
        assert_eq!(ok.mime_type, "text/css; charset=utf-8");

        // 拦截目录穿越与 JS 脚本逃逸
        assert!(
            !QuickLookLayout::resolve_sandboxed_html_resource(
                r"C:\Docs\index.html",
                "../secret.png"
            )
            .allowed
        );
        assert!(
            !QuickLookLayout::resolve_sandboxed_html_resource(
                r"C:\Docs\index.html",
                "assets/evil.js"
            )
            .allowed
        );

        let items = vec![
            QuickLookSiblingItem {
                full_path: r"C:\a\img10.png".into(),
                file_name: "img10.png".into(),
                is_dir: false,
            },
            QuickLookSiblingItem {
                full_path: r"C:\a\img2.png".into(),
                file_name: "img2.png".into(),
                is_dir: false,
            },
            QuickLookSiblingItem {
                full_path: r"C:\a\dirA".into(),
                file_name: "dirA".into(),
                is_dir: true,
            },
        ];
        // 自然序：dirA -> img2.png -> img10.png
        assert_eq!(
            QuickLookNavigation::resolve_sibling_from_items(items, "img2.png", 1).as_deref(),
            Some(r"C:\a\img10.png")
        );
    }

    #[test]
    fn explorer_type_to_search_protects_dopus_inline_rename() {
        assert!(ExplorerTypeToSearchBridge::is_directory_opus_file_list_focus(
            "dopus.filedisplay",
            &["dopus.lister"],
            false,
            false
        ));
        assert!(!ExplorerTypeToSearchBridge::is_directory_opus_file_list_focus(
            "dopus.filedisplay",
            &["dopus.inlinerename.edit"],
            false,
            false
        ));
        assert!(!ExplorerTypeToSearchBridge::is_directory_opus_file_list_focus(
            "dopus.filedisplay",
            &["dopus.lister"],
            true,
            false
        ));
    }
}
