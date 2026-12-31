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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(rename = "type")]
    pub file_type: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub modified: String,
    pub encoding: String,
    pub truncated: bool,
    pub content: String,
    pub should_read_file_content: bool,
    pub error: String,
    pub data_uri: String,
    pub image_width: u32,
    pub image_height: u32,
    pub design_meta: String,
    pub design_fallback: bool,
    pub encrypted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder_children: Vec<serde_json::Value>,
    pub folder_total_dirs: usize,
    pub folder_total_files: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dxf_data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lnk_info: Option<serde_json::Value>,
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

/// 判断扩展名（小写无点号）是否纳入 Office 原生外壳 `IPreviewHandler` 预览支持范围。
pub fn is_native_office_preview_extension(lower_ext_no_dot: &str) -> bool {
    matches!(
        lower_ext_no_dot,
        "doc"
            | "docx"
            | "docm"
            | "xls"
            | "xlsx"
            | "xlsm"
            | "ppt"
            | "pptx"
            | "pptm"
            | "ppsx"
            | "rtf"
            | "wps"
            | "et"
            | "dps"
    )
}

/// 判断扩展名（小写无点号）是否纳入 CAD 原生外壳 `IPreviewHandler` 预览支持范围。
pub fn is_native_cad_preview_extension(lower_ext_no_dot: &str) -> bool {
    matches!(
        lower_ext_no_dot,
        "dwg" | "dwt" | "dws" | "dxf" | "dwf" | "dwfx" | "sldprt" | "sldasm" | "slddrw" | "skp"
    )
}

/// 判断扩展名（小写无点号）是否纳入 Windows Shell `IPreviewHandler` 隔离原生预览支持范围（Office + CAD）。
pub fn is_native_shell_preview_extension(lower_ext_no_dot: &str) -> bool {
    is_native_office_preview_extension(lower_ext_no_dot)
        || is_native_cad_preview_extension(lower_ext_no_dot)
}

/// 判断扩展名（小写无点号）是否支持优先尝试 Windows 原生 MFPlay 硬件解码播放。
pub fn is_native_video_playable_extension(lower_ext_no_dot: &str) -> bool {
    matches!(
        lower_ext_no_dot,
        "mp4"
            | "m4v"
            | "mov"
            | "wmv"
            | "avi"
            | "asf"
            | "3gp"
            | "mpg"
            | "mpeg"
            | "mkv"
            | "webm"
            | "ts"
            | "m2ts"
            | "mts"
    )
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
            modified: "-".to_string(),
            content: content.to_string(),
            should_read_file_content: false,
            error: "network path unavailable".to_string(),
            ..Default::default()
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
            modified: "-".to_string(),
            content: content.to_string(),
            should_read_file_content: false,
            ..Default::default()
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
            modified: "-".to_string(),
            content: String::new(),
            should_read_file_content: false,
            error: format!("path probe failed: {:?}", probe.status),
            ..Default::default()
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
        modified: "-".to_string(),
        content: String::new(),
        should_read_file_content: !probe.is_directory,
        ..Default::default()
    }
}

fn format_mtime_local(st: std::time::SystemTime) -> String {
    let Ok(dur) = st.duration_since(std::time::UNIX_EPOCH) else {
        return "-".to_string();
    };
    let secs = dur.as_secs();
    let sec_day = secs % 86_400;
    let hour = sec_day / 3600;
    let min = (sec_day % 3600) / 60;
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}

fn encode_base64_preview_bytes(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

fn parse_basic_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG IHDR
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h));
    }
    // GIF
    if bytes.len() >= 10 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return Some((w, h));
    }
    // BMP
    if bytes.len() >= 26 && &bytes[..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return Some((w, h));
    }
    None
}

/// QuickLook 文本预览最大字节数上限（256 KB，超长文本截断读取前 256 KB 并置 `truncated = true`）。
pub const QUICKLOOK_MAX_TEXT_PREVIEW_BYTES: usize = 256 * 1024;

fn read_bounded_prefix_bytes(path: &Path, max_bytes: usize) -> std::io::Result<(Vec<u8>, bool)> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(max_bytes.min(64 * 1024));
    // 多预读至多 4 字节用于跨 256KB 边界的多字节编码判定（UTF-8 vs GBK），同时保留真实截断判断
    let read_limit = (max_bytes as u64).saturating_add(4);
    file.take(read_limit).read_to_end(&mut buf)?;
    let exceeded = buf.len() > max_bytes;
    Ok((buf, exceeded))
}

#[cfg(windows)]
fn try_decode_multibyte_codepage(bytes: &[u8], codepage: u32) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            dw_flags: u32,
            lp_multi_byte_str: *const u8,
            cb_multi_byte: i32,
            lp_wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }
    const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;
    // CP_GB18030 (54936) 与部分代码页在 Win32 中允许 MB_ERR_INVALID_CHARS；若返回 0 再尝试不截尾字节一次
    let try_slice = |sub: &[u8]| -> Option<String> {
        if sub.is_empty() {
            return Some(String::new());
        }
        let len_i32 = i32::try_from(sub.len()).ok()?;
        let wide_len = unsafe {
            MultiByteToWideChar(
                codepage,
                MB_ERR_INVALID_CHARS,
                sub.as_ptr(),
                len_i32,
                std::ptr::null_mut(),
                0,
            )
        };
        if wide_len <= 0 {
            return None;
        }
        let mut wide = vec![0u16; wide_len as usize];
        let written = unsafe {
            MultiByteToWideChar(
                codepage,
                MB_ERR_INVALID_CHARS,
                sub.as_ptr(),
                len_i32,
                wide.as_mut_ptr(),
                wide_len,
            )
        };
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        Some(String::from_utf16_lossy(&wide))
    };

    if let Some(s) = try_slice(bytes) {
        return Some(s);
    }
    // 截断恰好落在双字节 GBK/多字节边界时，退回至多 3 字节重试
    for trim in 1..=3usize {
        if bytes.len() > trim
            && let Some(s) = try_slice(&bytes[..bytes.len() - trim])
        {
            return Some(s);
        }
    }
    None
}

/// 安全解码 QuickLook 文本预览载荷（支持 `>256KB` 截断、UTF-8 多字节字符边界、BOM 及无 BOM GBK/CP936）。
///
/// 返回 `(content, encoding, truncated, is_binary)`。
pub fn decode_text_preview_bounded(
    raw: &[u8],
    total_file_size: u64,
) -> (String, String, bool, bool) {
    let truncated = raw.len() > QUICKLOOK_MAX_TEXT_PREVIEW_BYTES
        || total_file_size > QUICKLOOK_MAX_TEXT_PREVIEW_BYTES as u64;
    let slice = if raw.len() > QUICKLOOK_MAX_TEXT_PREVIEW_BYTES {
        &raw[..QUICKLOOK_MAX_TEXT_PREVIEW_BYTES]
    } else {
        raw
    };
    // 允许使用截断边界后最多 3 字节辅助区分 UTF-8 多字节被截断与 GBK 双字节首字节
    let probe_slice = if raw.len() > QUICKLOOK_MAX_TEXT_PREVIEW_BYTES {
        &raw[..raw.len().min(QUICKLOOK_MAX_TEXT_PREVIEW_BYTES + 3)]
    } else {
        raw
    };

    // 1. UTF-8 BOM
    if let Some(rest) = slice.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let valid_end = match std::str::from_utf8(rest) {
            Ok(s) => return (s.to_string(), "UTF-8".to_string(), truncated, false),
            Err(e) => e.valid_up_to(),
        };
        if valid_end == rest.len() || std::str::from_utf8(&rest[..valid_end]).is_ok() {
            let s = unsafe { std::str::from_utf8_unchecked(&rest[..valid_end]) };
            if valid_end > 0 || rest.len() <= 3 {
                return (s.to_string(), "UTF-8".to_string(), truncated, false);
            }
        }
    }

    // 2. UTF-16 LE BOM
    if let Some(rest) = slice.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        return (
            String::from_utf16_lossy(&units),
            "UTF-16LE".to_string(),
            truncated,
            false,
        );
    }

    // 3. UTF-16 BE BOM
    if let Some(rest) = slice.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_be_bytes)
            .collect();
        return (
            String::from_utf16_lossy(&units),
            "UTF-16BE".to_string(),
            truncated,
            false,
        );
    }

    // 4. 含 NUL 字节且非 UTF-16 BOM -> 二进制文件保护
    if slice.contains(&0u8) {
        return (String::new(), String::new(), truncated, true);
    }

    // 5. 无 BOM UTF-8（结合 probe_slice 准确判定 256KB 处多字节字符是 UTF-8 还是 GBK）
    let probe_is_valid_utf8_prefix = match std::str::from_utf8(probe_slice) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    };
    if probe_is_valid_utf8_prefix {
        match std::str::from_utf8(slice) {
            Ok(s) => return (s.to_string(), "UTF-8".to_string(), truncated, false),
            Err(e) if e.error_len().is_none() => {
                let valid = &slice[..e.valid_up_to()];
                let s = String::from_utf8_lossy(valid).into_owned();
                return (s, "UTF-8".to_string(), truncated, false);
            }
            Err(_) => {}
        }
    }

    // 6. 无 BOM 非 UTF-8 中文文本（GBK/CP936 -> GB18030 -> 系统 ACP）
    #[cfg(windows)]
    {
        for (cp, label) in [(936u32, "GBK"), (54936u32, "GB18030"), (0u32, "ANSI")] {
            if let Some(decoded) = try_decode_multibyte_codepage(slice, cp) {
                return (decoded, label.to_string(), truncated, false);
            }
        }
    }

    // 7. 兜底容错：非二进制文本按 UTF-8 lossy 解码（不误判普通日志为 binary）
    (
        String::from_utf8_lossy(slice).into_owned(),
        "UTF-8".to_string(),
        truncated,
        false,
    )
}

/// 经 `t3k_system::safe_path::probe_path_safe` 执行真实安全探测并生成 QuickLook 预览载荷。
pub fn probe_and_build_preview_payload(
    raw_file_path: &str,
    opts: &SafeProbeOptions<'_>,
    is_zh: bool,
) -> QuickLookPreviewPayload {
    let probe = probe_path_safe(std::path::Path::new(raw_file_path), opts);
    let mut payload = resolve_preview_payload_from_probe(raw_file_path, &probe, is_zh);
    if !payload.exists || payload.cloud_placeholder || payload.network_unavailable {
        return payload;
    }

    let eff = Path::new(&payload.path);
    if let Ok(meta) = std::fs::metadata(eff) {
        if !payload.is_directory {
            payload.size = meta.len();
            payload.formatted_size = format_file_size_human(meta.len());
        }
        if let Ok(mtime) = meta.modified() {
            payload.modified = format_mtime_local(mtime);
        }
    }

    if payload.is_directory {
        if let Ok(rd) = std::fs::read_dir(eff) {
            for entry in rd.flatten().take(500) {
                let ep = entry.path();
                let meta = entry.metadata().ok();
                let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
                let size = if is_dir {
                    0
                } else {
                    meta.as_ref().map_or(0, |m| m.len())
                };
                let modified = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(format_mtime_local)
                    .unwrap_or_else(|| "-".to_string());
                if is_dir {
                    payload.folder_total_dirs += 1;
                } else {
                    payload.folder_total_files += 1;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let ext = ep
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                payload.folder_children.push(serde_json::json!({
                    "name": name,
                    "path": ep.to_string_lossy(),
                    "isDirectory": is_dir,
                    "extension": ext,
                    "size": size,
                    "formattedSize": if is_dir { "-".to_string() } else { format_file_size_human(size) },
                    "modified": modified,
                }));
            }
        }
    } else if payload.should_read_file_content {
        if matches!(
            payload.file_type.as_str(),
            "code" | "markdown" | "csv" | "html"
        ) && let Ok((bytes, exceeded)) =
            read_bounded_prefix_bytes(eff, QUICKLOOK_MAX_TEXT_PREVIEW_BYTES)
        {
            let total_size = payload.size.max(if exceeded {
                (QUICKLOOK_MAX_TEXT_PREVIEW_BYTES as u64) + 1
            } else {
                bytes.len() as u64
            });
            let (content, encoding, truncated, is_binary) =
                decode_text_preview_bounded(&bytes, total_size);
            if is_binary {
                payload.file_type = "binary".to_string();
                payload.content.clear();
                payload.encoding.clear();
                payload.truncated = truncated;
            } else {
                payload.content = content;
                payload.encoding = encoding;
                payload.truncated = truncated;
            }
        } else if payload.file_type == "image"
            && payload.extension != "svg"
            && payload.size > 0
            && payload.size <= 8 * 1024 * 1024
            && let Ok(bytes) = std::fs::read(eff)
        {
            let mime = match payload.extension.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" | "jfif" => "image/jpeg",
                "webp" => "image/webp",
                "gif" => "image/gif",
                "bmp" => "image/bmp",
                "ico" => "image/x-icon",
                "avif" => "image/avif",
                _ => "application/octet-stream",
            };
            if let Some((w, h)) = parse_basic_image_dimensions(&bytes) {
                payload.image_width = w;
                payload.image_height = h;
            }
            payload.data_uri = format!("data:{mime};base64,{}", encode_base64_preview_bytes(&bytes));
        }
    }

    payload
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

    #[test]
    fn native_shell_preview_and_video_extension_predicates_match_main() {
        assert!(is_native_office_preview_extension("docx"));
        assert!(is_native_office_preview_extension("wps"));
        assert!(is_native_cad_preview_extension("dwg"));
        assert!(is_native_shell_preview_extension("pptx"));
        assert!(is_native_shell_preview_extension("dxf"));
        assert!(!is_native_shell_preview_extension("png"));

        assert!(is_native_video_playable_extension("mp4"));
        assert!(is_native_video_playable_extension("mkv"));
        assert!(is_native_video_playable_extension("webm"));
        assert!(!is_native_video_playable_extension("mp3"));
    }

    #[test]
    fn large_text_over_256kb_truncates_on_utf8_boundary_and_decodes_gbk() {
        let dir = std::env::temp_dir().join(format!("t3k_ql_large_txt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1) 构造 >256KB 的 UTF-8 日志，且第 262144 字节刚好切在 3 字节中文字符 '中' (E4 B8 AD) 第 1 字节处
        let mut utf8_bytes = vec![b'A'; QUICKLOOK_MAX_TEXT_PREVIEW_BYTES - 1];
        utf8_bytes.extend_from_slice("中文日志尾行".as_bytes());
        utf8_bytes.extend_from_slice(&vec![b'B'; 4096]);
        let large_utf8 = dir.join("big_utf8.log");
        std::fs::write(&large_utf8, &utf8_bytes).unwrap();

        let p1 = probe_and_build_preview_payload(
            &large_utf8.display().to_string(),
            &SafeProbeOptions::default(),
            true,
        );
        assert!(p1.exists);
        assert_eq!(p1.file_type, "code");
        assert!(p1.truncated);
        assert_eq!(p1.encoding, "UTF-8");
        assert!(!p1.content.is_empty());
        assert!(!p1.content.contains('\u{FFFD}'));
        assert_eq!(p1.content.len(), QUICKLOOK_MAX_TEXT_PREVIEW_BYTES - 1);

        // 2) 无 BOM GBK 中文文本（含 >256KB 在双字节 GBK 汉字中间截断场景）
        // GBK "中文测试" = D6 D0 CE C4 B2 E2 CA D4
        let gbk_small = dir.join("gbk_small.txt");
        let gbk_phrase = [0xD6u8, 0xD0, 0xCE, 0xC4, 0xB2, 0xE2, 0xCA, 0xD4];
        std::fs::write(&gbk_small, gbk_phrase).unwrap();
        let p2 = probe_and_build_preview_payload(
            &gbk_small.display().to_string(),
            &SafeProbeOptions::default(),
            true,
        );
        assert_eq!(p2.file_type, "code");
        assert!(!p2.truncated);
        assert_eq!(p2.encoding, "GBK");
        assert_eq!(p2.content, "中文测试");

        // >256KB 切在 GBK 汉字半字边界：256KB - 1 字节填充 + "中文" (4B)
        let mut gbk_big = vec![b'X'; QUICKLOOK_MAX_TEXT_PREVIEW_BYTES - 1];
        gbk_big.extend_from_slice(&[0xD6, 0xD0, 0xCE, 0xC4, b'Y', b'Z']);
        let (decoded_big, enc_big, trunc_big, bin_big) =
            decode_text_preview_bounded(&gbk_big, gbk_big.len() as u64);
        assert!(trunc_big);
        assert!(!bin_big);
        assert_eq!(enc_big, "GBK");
        assert!(!decoded_big.contains('\u{FFFD}'));
        assert_eq!(decoded_big.len(), QUICKLOOK_MAX_TEXT_PREVIEW_BYTES - 1);

        // 3) 真实含 NUL 的二进制字节不被误收为文本
        let (_, _, _, is_bin) = decode_text_preview_bounded(&[0x4D, 0x5A, 0x00, 0x00, 0x03], 5);
        assert!(is_bin);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
