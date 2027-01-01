// ─────────────────────────────────────────────────────────────────────────────
// core/app_icon/mod.rs — 全形态应用图标解析与提取引擎 (SSOT, Rule-H1 合规)
// ─────────────────────────────────────────────────────────────────────────────

use std::path::{Path, PathBuf};

#[cfg(feature = "windows-pal")]
mod win_extract;
#[cfg(feature = "windows-pal")]
pub use win_extract::*;

/// 窗口归属的 Packaged / UWP 身份元数据。
#[derive(Debug, Clone, Default)]
pub struct PackageAppIdentity {
    pub is_uwp_frame: bool,
    pub aumid: String,
    pub app_id: String,
    pub package_full_name: String,
    pub package_root: Option<PathBuf>,
}

impl PackageAppIdentity {
    pub fn is_packaged(&self) -> bool {
        self.is_uwp_frame
            || !self.aumid.is_empty()
            || !self.package_full_name.is_empty()
            || self.package_root.is_some()
    }
}

pub fn compute_icon_target_px_for_dpi(dpi: u32) -> u32 {
    let scale = (dpi.max(96) as f32) / 96.0;
    let raw = (28.0 * scale).round() as u32;
    if raw <= 32 {
        32
    } else if raw <= 40 {
        40
    } else if raw <= 48 {
        48
    } else if raw <= 64 {
        64
    } else {
        80
    }
}

/// 通过隔离委托（由 Tools3000_Worker.exe 执行）从 shell:AppsFolder\{AUMID} 提取原生图标，
/// 彻底避免主进程或管理层调用进程内 Shell 路径解析接口 (Rule-H1 0 违规)。
pub fn extract_shell_apps_folder_image_rgba8(
    aumid: &str,
    target_px: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let clean = aumid.trim();
    if clean.is_empty() || clean.contains('\0') {
        return None;
    }
    crate::pal::apps_folder_icon_delegate()?.extract_apps_folder_rgba8(clean, target_px.clamp(16, 128))
}
pub fn find_package_root_from_exe_path(exe_path: &str) -> Option<PathBuf> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut dir = Path::new(trimmed).parent()?;
    for _ in 0..3 {
        if dir.join("AppxManifest.xml").is_file() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
    None
}

/// 解析窗口最权威的 `System.AppUserModel.ID`（窗口 PropertyStore + UWP CoreWindow/本进程内核 Token 双通道）
pub fn extract_app_id_from_aumid(aumid: &str) -> Option<String> {
    let (_, app_id) = aumid.trim().split_once('!')?;
    let clean = app_id.trim();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. AppxManifest.xml 零依赖解析与 MRT 未镀底图标智能优选引擎（纯逻辑可单测）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestAppEntry {
    pub id: String,
    pub executable: String,
    pub square44_logo: String,
    pub square150_logo: String,
    pub legacy_logo: String,
}

/// 剥离 XML 注释，防止注释中的示例标签干扰解析
fn strip_xml_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// 从单个 XML 开始标签片段（不含 `<` 与 `>`）解析所有属性键值对（支持单/双引号与常见实体转义）
fn parse_xml_tag_attributes(tag_body: &str) -> Vec<(String, String)> {
    let bytes = tag_body.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    // 跳过标签名
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }

    let mut attrs = Vec::new();
    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let raw_name = &tag_body[name_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        i += 1;
        let val_start = i;
        while i < len && bytes[i] != quote {
            i += 1;
        }
        let raw_val = &tag_body[val_start..i];
        if i < len {
            i += 1;
        }

        // 取去除命名空间前缀后的本地属性名
        let local_name = raw_name.rsplit(':').next().unwrap_or(raw_name).trim();
        let unescaped = raw_val
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">");
        attrs.push((local_name.to_string(), unescaped));
    }
    attrs
}

fn find_attr_ci(attrs: &[(String, String)], key: &str) -> String {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default()
}

/// 迭代解析全部 XML 标签，提取 `<Application>` 条目及其 `<*:VisualElements>` 与包级 `<Properties><Logo>`
pub fn parse_appx_manifest_logos(xml_raw: &str) -> (Vec<ManifestAppEntry>, Option<String>) {
    let cleaned = strip_xml_comments(xml_raw);
    let bytes = cleaned.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut entries: Vec<ManifestAppEntry> = Vec::new();
    let mut current_app: Option<ManifestAppEntry> = None;
    let mut in_properties = false;
    let mut in_properties_logo = false;
    let mut properties_logo: Option<String> = None;
    let mut text_start = 0usize;

    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }

        if in_properties_logo && i > text_start {
            let txt = cleaned[text_start..i].trim();
            if !txt.is_empty() && properties_logo.is_none() {
                properties_logo = Some(txt.to_string());
            }
        }

        // 找到闭合 '>'（跳过引号内部的 '>'）
        let tag_start = i + 1;
        let mut j = tag_start;
        let mut quote: Option<u8> = None;
        while j < len {
            let b = bytes[j];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        if j >= len {
            break;
        }
        let tag_body = cleaned[tag_start..j].trim();
        i = j + 1;
        text_start = i;

        if tag_body.is_empty() || tag_body.starts_with('?') || tag_body.starts_with('!') {
            continue;
        }

        let is_closing = tag_body.starts_with('/');
        let is_self_closing = !is_closing && tag_body.ends_with('/');
        let name_slice = tag_body
            .trim_start_matches('/')
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let local_tag = name_slice.rsplit(':').next().unwrap_or(name_slice);

        if is_closing {
            if local_tag.eq_ignore_ascii_case("Application") {
                if let Some(app) = current_app.take() {
                    entries.push(app);
                }
            } else if local_tag.eq_ignore_ascii_case("Properties") {
                in_properties = false;
                in_properties_logo = false;
            } else if local_tag.eq_ignore_ascii_case("Logo") {
                in_properties_logo = false;
            }
            continue;
        }

        if local_tag.eq_ignore_ascii_case("Properties") {
            in_properties = !is_self_closing;
        } else if in_properties && local_tag.eq_ignore_ascii_case("Logo") && !is_self_closing {
            in_properties_logo = true;
        } else if local_tag.eq_ignore_ascii_case("Application") {
            let attrs = parse_xml_tag_attributes(tag_body);
            let app = ManifestAppEntry {
                id: find_attr_ci(&attrs, "Id"),
                executable: find_attr_ci(&attrs, "Executable"),
                ..Default::default()
            };
            if is_self_closing {
                entries.push(app);
            } else {
                current_app = Some(app);
            }
        } else if local_tag.eq_ignore_ascii_case("VisualElements")
            && let Some(app) = current_app.as_mut() {
                let attrs = parse_xml_tag_attributes(tag_body);
                let sq44 = find_attr_ci(&attrs, "Square44x44Logo");
                let sq150 = find_attr_ci(&attrs, "Square150x150Logo");
                let logo = find_attr_ci(&attrs, "Logo");
                let sq30 = find_attr_ci(&attrs, "Square30x30Logo");
                if !sq44.is_empty() {
                    app.square44_logo = sq44;
                }
                if !sq150.is_empty() {
                    app.square150_logo = sq150;
                }
                if !logo.is_empty() {
                    app.legacy_logo = logo;
                } else if app.legacy_logo.is_empty() && !sq30.is_empty() {
                    app.legacy_logo = sq30;
                }
            }
    }

    if let Some(app) = current_app.take() {
        entries.push(app);
    }
    (entries, properties_logo)
}

/// 按 `app_id` -> `exe_path` 文件名 -> 首项 的优先级从 `AppxManifest.xml` 提取有序 Logo 相对路径候选
pub fn select_manifest_logo_candidates(
    xml_raw: &str,
    app_id: &str,
    exe_path: &str,
) -> Vec<String> {
    let (entries, prop_logo) = parse_appx_manifest_logos(xml_raw);
    let clean_app_id = app_id.trim();
    let exe_file_name = Path::new(exe_path.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let matched = if !clean_app_id.is_empty() {
        entries
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(clean_app_id))
    } else {
        None
    }
    .or_else(|| {
        if !exe_file_name.is_empty() {
            entries.iter().find(|e| {
                Path::new(&e.executable)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|f| f.eq_ignore_ascii_case(exe_file_name))
                    .unwrap_or(false)
            })
        } else {
            None
        }
    })
    .or_else(|| {
        entries.iter().find(|e| {
            !e.square44_logo.is_empty() || !e.square150_logo.is_empty() || !e.legacy_logo.is_empty()
        })
    });

    let mut out = Vec::new();
    let mut push_unique = |val: &str| {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return;
        }
        // `ms-resource:` 为间接 PRI 资源引用，需交由 Tier 3 Shell MRT 解析
        if trimmed.to_ascii_lowercase().starts_with("ms-resource:") {
            return;
        }
        if !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    };

    if let Some(app) = matched {
        push_unique(&app.square44_logo);
        push_unique(&app.legacy_logo);
        push_unique(&app.square150_logo);
    }
    if let Some(logo) = prop_logo {
        push_unique(&logo);
    }
    out
}

#[derive(Debug, Default)]
struct MrtQualifiers {
    target_size: Option<u32>,
    scale: Option<u32>,
    is_light_unplated: bool,
    is_unplated: bool,
    is_colorful: bool,
    theme_light: bool,
    theme_dark: bool,
    is_high_contrast: bool,
}

fn parse_mrt_qualifiers(qualifier_part: &str) -> MrtQualifiers {
    let mut q = MrtQualifiers::default();
    let lower = qualifier_part.to_ascii_lowercase();
    for token in lower.split(['.', '_', '/', '\\']) {
        if token.is_empty() {
            continue;
        }
        if let Some(n) = token.strip_prefix("targetsize-") {
            if let Ok(v) = n.parse::<u32>() {
                q.target_size = Some(v);
            }
        } else if let Some(n) = token.strip_prefix("scale-") {
            if let Ok(v) = n.parse::<u32>() {
                q.scale = Some(v);
            }
        } else if token == "altform-lightunplated" {
            q.is_light_unplated = true;
            q.is_unplated = true;
        } else if token == "altform-unplated" || token == "unplated" {
            q.is_unplated = true;
        } else if token == "altform-colorful" {
            q.is_colorful = true;
        } else if token == "theme-light" {
            q.theme_light = true;
        } else if token == "theme-dark" {
            q.theme_dark = true;
        } else if token == "contrast-black"
            || token == "contrast-white"
            || token == "contrast-high"
        {
            q.is_high_contrast = true;
        }
    }
    q
}

/// 对同一基础 Logo 名下的 MRT 候选文件名进行严格打分，返回最优文件名（纯函数，100% 可单测）
///
/// 排序权重优先级：
///   1. 排除高对比度黑白线框（`contrast-black` / `contrast-white`），杜绝正常主题误出黑白图
///   2. 强优先透明未镀底（浅色背景：`altform-lightunplated` > `altform-unplated`；
///      深色背景：`altform-unplated` > `altform-lightunplated`），1:1 复刻 Windows 11 任务栏
///   3. 主题匹配（`theme-light` / `theme-dark`）
///   4. 像素尺寸精准贴近 `target_px`（优先 `>= target_px` 最小者，次之 `< target_px` 最大者）
pub fn select_best_mrt_candidate_name<'a>(
    base_stem: &str,
    candidates: &'a [String],
    target_px: u32,
    dark_theme: bool,
) -> Option<&'a str> {
    let base_lower = base_stem.to_ascii_lowercase();
    let target = target_px.clamp(16, 256) as i32;

    let mut best: Option<(i64, &'a str)> = None;

    for cand in candidates {
        let p = Path::new(cand);
        let Some(ext) = p.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "ico" | "jpg" | "jpeg" | "bmp"
        ) {
            continue;
        }
        let Some(file_stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem_lower = file_stem.to_ascii_lowercase();

        // 严格匹配 `base` 或 `base.<qualifiers>` / `base_<qualifiers>`，杜绝 `Logo` 误配 `LogoWide`
        let qualifier_str = if stem_lower == base_lower {
            ""
        } else if let Some(rest) = stem_lower.strip_prefix(&base_lower) {
            if rest.starts_with('.') || rest.starts_with('_') {
                &rest[1..]
            } else {
                continue;
            }
        } else {
            continue;
        };

        let q = parse_mrt_qualifiers(qualifier_str);
        let mut score: i64 = 0;

        // 1. 强力过滤高对比度黑白图标（仅在完全没有正常彩色图标时才会兜底选中）
        if q.is_high_contrast {
            score -= 10_000_000;
        }

        // 2. 透明未镀底（Unplated）最高优先级，避免 Win10 磁贴纯色背景块
        if dark_theme {
            if q.is_unplated && !q.is_light_unplated {
                score += 500_000;
            } else if q.is_light_unplated {
                score += 360_000;
            } else if q.is_colorful {
                score += 240_000;
            }
        } else if q.is_light_unplated {
            score += 500_000;
        } else if q.is_unplated {
            score += 420_000;
        } else if q.is_colorful {
            score += 260_000;
        }

        // 3. 显式主题限定符加分
        if dark_theme {
            if q.theme_dark {
                score += 80_000;
            } else if q.theme_light {
                score -= 20_000;
            }
        } else if q.theme_light {
            score += 80_000;
        } else if q.theme_dark {
            score -= 20_000;
        }

        // 4. 分辨率贴近度打分（targetsize 优先于 scale，优先 >= target 且差值最小）
        if let Some(ts) = q.target_size {
            score += 50_000;
            let diff = ts as i32 - target;
            if diff == 0 {
                score += 40_000;
            } else if diff > 0 {
                // 向下高质量缩小极其清晰；偏好离目标最近的大图（如 48->48, 40->48, 56->60/64）
                score += 35_000 - (diff.min(256) as i64) * 60;
            } else {
                // 低于目标分辨率会有轻微放大惩罚
                score += 18_000 + (diff.max(-256) as i64) * 350;
            }
        } else if let Some(sc) = q.scale {
            let approx_px = ((44 * sc) / 100) as i32;
            let diff = approx_px - target;
            if diff >= 0 {
                score += 22_000 - (diff.min(256) as i64) * 50;
            } else {
                score += 10_000 + (diff.max(-256) as i64) * 300;
            }
        } else {
            // 无限定符基础文件（如 Square44x44Logo.png）作为中立兜底
            score += 5_000;
        }

        // PNG 优先于 JPG/BMP（保证真 Alpha 透明通道）
        if ext.eq_ignore_ascii_case("png") {
            score += 1_000;
        }

        match best {
            Some((best_score, _)) if score <= best_score => {}
            _ => best = Some((score, cand.as_str())),
        }
    }

    best.map(|(_, name)| name)
}

/// 从指定包根目录和 `AppxManifest.xml` 解析出最匹配的未镀底高清 PNG 资产路径
pub fn resolve_package_best_icon_file(
    package_root: &Path,
    app_id: &str,
    exe_path: &str,
    target_px: u32,
    dark_theme: bool,
) -> Option<PathBuf> {
    let manifest_path = package_root.join("AppxManifest.xml");
    let xml = std::fs::read_to_string(&manifest_path).ok()?;
    let logo_rel_candidates = select_manifest_logo_candidates(&xml, app_id, exe_path);

    for rel in logo_rel_candidates {
        let normalized = rel.replace('/', "\\");
        let rel_path = Path::new(&normalized);
        let parent_rel = rel_path.parent().unwrap_or_else(|| Path::new(""));
        let Some(base_stem) = rel_path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };

        let search_dir = if parent_rel.as_os_str().is_empty() {
            package_root.to_path_buf()
        } else {
            package_root.join(parent_rel)
        };

        if let Ok(read_dir) = std::fs::read_dir(&search_dir) {
            let mut file_names = Vec::new();
            for entry in read_dir.flatten() {
                if let Ok(ft) = entry.file_type()
                    && ft.is_file()
                        && let Some(name) = entry.file_name().to_str() {
                            file_names.push(name.to_string());
                        }
            }
            if let Some(best_name) =
                select_best_mrt_candidate_name(base_stem, &file_names, target_px, dark_theme)
            {
                let full = search_dir.join(best_name);
                if full.is_file() {
                    return Some(full);
                }
            }
        }

        // 若目录枚举未命中，尝试直连原始声明路径（如部分包直接放精准文件）
        let exact = package_root.join(rel_path);
        if exact.is_file() {
            return Some(exact);
        }
    }
    None
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. WIC 原生高清解码缩放 + Worker 隔离委托位图提取（零第三方依赖）
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
