// ─────────────────────────────────────────────────────────────────────────────
// domain.rs — 剪贴板 UI 纯函数领域工具（颜色转换 / 文件列表结构化 / 格式化 / 拆行统计）
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorFormats {
    pub hex: String,
    pub rgb: String,
    pub hsl: String,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFileEntry {
    pub full_path: String,
    pub file_name: String,
    pub parent_dir: String,
    pub exists: bool,
    pub is_dir: bool,
}

/// 将归一化 #RGB / #RRGGBB / #RRGGBBAA / rgb(r,g,b) 解析为 RGBA + HEX / RGB / HSL 三格式
pub fn parse_color_formats(raw: &str) -> Option<ColorFormats> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return None;
    }

    let (r, g, b, a) = if let Some(hex) = trimmed.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                (r, g, b, 255)
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                (r, g, b, 255)
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                (r, g, b, a)
            }
            _ => return None,
        }
    } else if let Some(inner) = trimmed
        .strip_prefix("rgb(")
        .or_else(|| trimmed.strip_prefix("RGB("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() != 3 {
            return None;
        }
        let r: u8 = parts[0].parse().ok()?;
        let g: u8 = parts[1].parse().ok()?;
        let b: u8 = parts[2].parse().ok()?;
        (r, g, b, 255)
    } else if let Some(inner) = trimmed
        .strip_prefix("rgba(")
        .or_else(|| trimmed.strip_prefix("RGBA("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() != 4 {
            return None;
        }
        let r: u8 = parts[0].parse().ok()?;
        let g: u8 = parts[1].parse().ok()?;
        let b: u8 = parts[2].parse().ok()?;
        let af: f32 = parts[3].parse().ok()?;
        let a = (af.clamp(0.0, 1.0) * 255.0).round() as u8;
        (r, g, b, a)
    } else {
        return None;
    };

    let hex = if a == 255 {
        format!("#{:02X}{:02X}{:02X}", r, g, b)
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", r, g, b, a)
    };
    let rgb = if a == 255 {
        format!("rgb({}, {}, {})", r, g, b)
    } else {
        format!("rgba({}, {}, {}, {:.2})", r, g, b, (a as f32) / 255.0)
    };

    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max_c = rf.max(gf).max(bf);
    let min_c = rf.min(gf).min(bf);
    let delta = max_c - min_c;
    let l = (max_c + min_c) * 0.5;
    let s = if delta == 0.0 {
        0.0
    } else {
        delta / (1.0 - (2.0 * l - 1.0).abs())
    };
    let mut h = if delta == 0.0 {
        0.0
    } else if (max_c - rf).abs() < f32::EPSILON {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max_c - gf).abs() < f32::EPSILON {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    let h_deg = h.round() as i32 % 360;
    let s_pct = (s * 100.0).round() as i32;
    let l_pct = (l * 100.0).round() as i32;
    let hsl = if a == 255 {
        format!("hsl({}, {}%, {}%)", h_deg, s_pct, l_pct)
    } else {
        format!("hsla({}, {}%, {}%, {:.2})", h_deg, s_pct, l_pct, (a as f32) / 255.0)
    };

    Some(ColorFormats {
        hex,
        rgb,
        hsl,
        r,
        g,
        b,
        a,
    })
}

/// 判定路径字符串是否属于网络 UNC 路径（`\\server\share`、`//server/share`、`\\?\UNC\...`、`\\.\UNC\...`），
/// 同时放行本地长路径 `\\?\C:\...` 与本地设备路径 `\\.\C:\...`
pub fn is_unc_path_str(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 2 {
        return false;
    }
    if let Some(rest) = s
        .strip_prefix("\\\\?\\")
        .or_else(|| s.strip_prefix("\\\\.\\"))
    {
        return rest.len() >= 4
            && (rest[..4].eq_ignore_ascii_case("UNC\\")
                || rest[..4].eq_ignore_ascii_case("UNC/"));
    }
    s.starts_with("\\\\") || s.starts_with("//")
}

/// 提取 Windows 盘符根路径（如 `C:\`、`Z:\`，兼容 `\\?\Z:\...` 长路径前缀），供 `GetDriveTypeW` 快速判定远端映射盘
#[cfg(any(windows, test))]
pub(crate) fn extract_windows_drive_root(raw: &str) -> Option<String> {
    let s = raw.trim();
    let body = s
        .strip_prefix("\\\\?\\")
        .or_else(|| s.strip_prefix("\\\\.\\"))
        .unwrap_or(s);
    let bytes = body.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        return Some(format!("{drive}:\\"));
    }
    None
}

/// 剪贴板文件条目安全存在性与目录探测（零阻塞 + 零云端占位符下载触发）：
/// - UNC 网络共享路径：直接返回 `(true, false)`，杜绝同步网络元数据请求卡死后台媒体 worker；
/// - Windows 映射网络盘 (`DRIVE_REMOTE = 4`)：经 `GetDriveTypeW` 零 I/O 短路返回 `(true, false)`；
/// - 本地盘：优先调用 `GetFileAttributesW`（零句柄打开，严防触发 OneDrive/iCloud
///   `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` / `FILE_ATTRIBUTE_RECALL_ON_OPEN` / `FILE_ATTRIBUTE_OFFLINE` 按需召回下载）。
pub fn safe_probe_clipboard_file_entry(p: &Path) -> (bool, bool) {
    let raw = p.to_string_lossy();
    if is_unc_path_str(&raw) {
        return (true, false);
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            GetDriveTypeW, GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, INVALID_FILE_ATTRIBUTES,
        };

        const WIN32_DRIVE_REMOTE: u32 = 4;

        if let Some(root) = extract_windows_drive_root(&raw) {
            let root_w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let drive_type = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
            if drive_type == WIN32_DRIVE_REMOTE {
                return (true, false);
            }
        }

        let wide: Vec<u16> = p
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            (false, false)
        } else {
            (true, (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0)
        }
    }

    #[cfg(not(windows))]
    {
        match std::fs::metadata(p) {
            Ok(m) => (true, m.is_dir()),
            Err(_) => (false, false),
        }
    }
}

/// 将 files 类型的换行路径文本解析为结构化文件条目（上限 200 条防超大列表卡顿）
pub fn parse_file_entries(raw_text: &str, check_fs: bool) -> Vec<ParsedFileEntry> {
    let mut out = Vec::new();
    for line in raw_text.lines().take(200) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = Path::new(trimmed);
        let file_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(trimmed)
            .to_string();
        let parent_dir = p
            .parent()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let (exists, is_dir) = if check_fs {
            safe_probe_clipboard_file_entry(p)
        } else {
            (true, false)
        };
        out.push(ParsedFileEntry {
            full_path: trimmed.to_string(),
            file_name,
            parent_dir,
            exists,
            is_dir,
        });
    }
    out
}

/// 与 ClipboardApp.tsx 100% 对齐的紧凑字节大小格式化
pub fn format_bytes_compact(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// 与 ClipboardApp.tsx 100% 对齐的相对时间格式化（Ns / Nm / Nh / Nd）
pub fn format_relative_time(updated_ms: u64, now_ms: u64) -> String {
    let diff_sec = now_ms.saturating_sub(updated_ms) / 1000;
    if diff_sec < 60 {
        format!("{}s", diff_sec.max(1))
    } else if diff_sec < 3600 {
        format!("{}m", diff_sec / 60)
    } else if diff_sec < 86_400 {
        format!("{}h", diff_sec / 3600)
    } else {
        format!("{}d", diff_sec / 86_400)
    }
}

/// 统计可供「拆行入队」的非空行数（与 ClipboardApp.tsx countSplitLines 一致）
pub fn count_split_lines(raw_text: &str) -> usize {
    raw_text.lines().filter(|l| !l.trim().is_empty()).count()
}

/// 去掉 .exe 后缀的默认来源应用展示名（回退值）
pub fn fallback_app_display_name(raw_exe: &str) -> String {
    let trimmed = raw_exe.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
        trimmed[..trimmed.len() - 4].to_string()
    } else {
        trimmed.to_string()
    }
}

/// 列表缩略图文件名推导（宽或高 > 360px 且为 .png 时优先走 `<stem>_thumb.jpg`）
pub fn resolve_thumbnail_filename(image_file: &str, width: u32, height: u32) -> Option<String> {
    if image_file.is_empty() {
        return None;
    }
    if (width > 360 || height > 360)
        && image_file.len() > 4
        && image_file[image_file.len() - 4..].eq_ignore_ascii_case(".png")
    {
        Some(format!("{}_thumb.jpg", &image_file[..image_file.len() - 4]))
    } else {
        None
    }
}

/// 判定剪贴板条目类型是否支持直接悬浮「贴图到桌面」（图片 / 文本 / 色值）
pub fn is_screen_pinnable_kind(kind: &str) -> bool {
    matches!(kind, "image" | "text" | "color")
}

/// 与 `ClipListPane.row-at-window-point` 完全同构的虚拟列表坐标命中算法（供单测与防回退验证）
pub fn hit_test_list_row(
    lx: f32,
    ly: f32,
    visible_w: f32,
    visible_h: f32,
    viewport_y: f32,
    density: &str,
    item_count: usize,
) -> Option<usize> {
    if item_count == 0 || lx < 0.0 || lx > visible_w || ly < 0.0 || ly > visible_h {
        return None;
    }
    let row_h = match density {
        "compact" => 34.0,
        "standard" => 68.0,
        _ => 116.0,
    };
    let idx = ((ly - viewport_y) / row_h).floor() as isize;
    if idx >= 0 && (idx as usize) < item_count {
        Some(idx as usize)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_hsl_accurately() {
        let c = parse_color_formats("#3b82f6").unwrap();
        assert_eq!(c.hex, "#3B82F6");
        assert_eq!(c.rgb, "rgb(59, 130, 246)");
        assert_eq!(c.hsl, "hsl(217, 91%, 60%)");

        let short = parse_color_formats("#0f8").unwrap();
        assert_eq!(short.hex, "#00FF88");
        assert_eq!(short.rgb, "rgb(0, 255, 136)");

        let from_rgb = parse_color_formats("rgb(255, 0, 0)").unwrap();
        assert_eq!(from_rgb.hex, "#FF0000");
        assert_eq!(from_rgb.hsl, "hsl(0, 100%, 50%)");

        // 非 ASCII 6 字节中文绝不 panic
        assert!(parse_color_formats("#红色").is_none());
    }

    #[test]
    fn parses_structured_file_entries_and_split_lines() {
        let raw = "C:\\Users\\demo\\report.pdf\n  \nD:\\Work\\assets\\logo.png\n";
        let files = parse_file_entries(raw, false);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].file_name, "report.pdf");
        assert_eq!(files[0].parent_dir, "C:\\Users\\demo");
        assert_eq!(files[1].file_name, "logo.png");
        assert_eq!(count_split_lines(raw), 2);
    }

    #[test]
    fn safe_probe_short_circuits_unc_paths_without_blocking_and_checks_local_entries() {
        // 1. UNC 与扩展 UNC 路径精确识别，且本地长路径不被误判为 UNC
        assert!(is_unc_path_str(r"\\192.0.2.1\offline\a.png"));
        assert!(is_unc_path_str(r"\\?\UNC\server\share\b.zip"));
        assert!(is_unc_path_str(r"\\?\unc\server\share\b.zip"));
        assert!(is_unc_path_str("//nas/share/c.txt"));
        assert!(!is_unc_path_str(r"\\?\C:\Users\demo\report.pdf"));
        assert!(!is_unc_path_str(r"C:\Users\demo\report.pdf"));

        assert_eq!(
            extract_windows_drive_root(r"z:\share\doc.docx").as_deref(),
            Some("Z:\\")
        );
        assert_eq!(
            extract_windows_drive_root(r"\\?\D:\work\img.png").as_deref(),
            Some("D:\\")
        );
        assert_eq!(extract_windows_drive_root(r"\\192.0.2.1\offline\a.png"), None);

        // 2. 不可达 RFC 5737 TEST-NET UNC 路径在 check_fs=true 下毫秒级短路，绝不阻塞
        let unc_raw = concat!(
            r"\\192.0.2.1\offline\a.png",
            "\n",
            r"\\?\UNC\server\share\b.zip",
            "\n",
            "//nas/share/c.txt\n"
        );
        let started = std::time::Instant::now();
        let unc_entries = parse_file_entries(unc_raw, true);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "UNC safe probe unexpectedly blocked"
        );
        assert_eq!(unc_entries.len(), 3);
        for entry in &unc_entries {
            assert!(entry.exists, "UNC entry should stay safely renderable: {}", entry.full_path);
            assert!(!entry.is_dir);
        }

        // 3. 本地真实目录、真实文件与不存在路径经 GetFileAttributesW 精准判定
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_dir = std::env::temp_dir().join(format!(
            "tools3000_clip_probe_{}_{}",
            std::process::id(),
            stamp
        ));
        std::fs::create_dir_all(&temp_dir).expect("create temp probe dir");
        let temp_file = temp_dir.join("sample.txt");
        std::fs::write(&temp_file, b"ok").expect("write temp probe file");
        let missing_file = temp_dir.join("nonexistent_entry.bin");

        let local_raw = format!(
            "{}\n{}\n{}\n",
            temp_dir.display(),
            temp_file.display(),
            missing_file.display()
        );
        let local_entries = parse_file_entries(&local_raw, true);
        assert_eq!(local_entries.len(), 3);
        assert!(local_entries[0].exists && local_entries[0].is_dir);
        assert!(local_entries[1].exists && !local_entries[1].is_dir);
        assert!(!local_entries[2].exists && !local_entries[2].is_dir);

        let _ = std::fs::remove_file(&temp_file);
        let _ = std::fs::remove_dir(&temp_dir);
    }

    #[test]
    fn formats_bytes_relative_time_and_thumb_path() {
        assert_eq!(format_bytes_compact(512), "512 B");
        assert_eq!(format_bytes_compact(755_097), "737.4 KB");
        assert_eq!(format_relative_time(10_000, 10_000), "1s");
        assert_eq!(format_relative_time(0, 16 * 60 * 1000), "16m");
        assert_eq!(fallback_app_display_name("Tools3000.exe"), "Tools3000");
        assert_eq!(
            resolve_thumbnail_filename("abc123.png", 2912, 1687).as_deref(),
            Some("abc123_thumb.jpg")
        );
        assert_eq!(resolve_thumbnail_filename("small.png", 200, 120), None);
    }

    #[test]
    fn screen_pinnable_kinds_cover_text_color_and_image() {
        assert!(is_screen_pinnable_kind("image"));
        assert!(is_screen_pinnable_kind("text"));
        assert!(is_screen_pinnable_kind("color"));
        assert!(!is_screen_pinnable_kind("files"));
        assert!(!is_screen_pinnable_kind(""));
    }

    #[test]
    fn hit_test_list_row_handles_all_densities_scroll_and_bounds() {
        // 舒适卡片 (116px) 未滚动
        assert_eq!(hit_test_list_row(80.0, 10.0, 320.0, 500.0, 0.0, "comfortable", 10), Some(0));
        assert_eq!(hit_test_list_row(80.0, 120.0, 320.0, 500.0, 0.0, "comfortable", 10), Some(1));
        // 向下滚动 116px (viewport_y = -116.0) 后顶部即第 1 条
        assert_eq!(hit_test_list_row(80.0, 10.0, 320.0, 500.0, -116.0, "comfortable", 10), Some(1));
        // 标准 (68px) 与 紧凑 (34px)
        assert_eq!(hit_test_list_row(20.0, 70.0, 320.0, 500.0, 0.0, "standard", 10), Some(1));
        assert_eq!(hit_test_list_row(20.0, 105.0, 320.0, 500.0, 0.0, "compact", 10), Some(3));
        // 越界（滚动条右侧、列表上方、超出总条数）均返回 None
        assert_eq!(hit_test_list_row(330.0, 10.0, 320.0, 500.0, 0.0, "comfortable", 10), None);
        assert_eq!(hit_test_list_row(20.0, -4.0, 320.0, 500.0, 0.0, "comfortable", 10), None);
        assert_eq!(hit_test_list_row(20.0, 300.0, 320.0, 500.0, 0.0, "comfortable", 2), None);
    }
}
