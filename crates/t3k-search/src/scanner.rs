//! 进程内异步零阻塞本地应用（6 源扫描）与 13 款浏览器书签（含 Firefox `places.sqlite`）扫描器。
//!
//! 严格对照原 C++ `InstalledAppIndex.cpp` & `BrowserBookmarkIndex.cpp`：
//! 1. **6 大应用来源**：
//!    - 开始菜单公共 + 当前用户（`FOLDERID_CommonPrograms` / `FOLDERID_Programs`）；
//!    - 桌面公共 + 当前用户快捷方式（`FOLDERID_PublicDesktop` / `FOLDERID_Desktop`）；
//!    - 用户自定义快捷方式目录（`customShortcutDirs`）；
//!    - UWP / MSIX 应用目录（纯零 COM 注册表 `AppModel\Repository\Packages` + `AppxManifest.xml` + `MrtCache` 纯文本缓存，彻底杜绝 `FOLDERID_AppsFolder` / `mrmcorer.dll` 拉入 `dxgi.dll` -> `shell:AppsFolder\<AUMID>`）；
//!    - 注册表 `App Paths`（`HKLM` + `HKCU` `SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths`）；
//!    - 用户便携软件目录（`portableDirs`）。
//! 2. **13 款浏览器书签**：
//!    - Chromium 系 12 源（Edge / Edge Beta / Chrome / Chrome Beta / Brave / Vivaldi / Chromium /
//!      Arc / 360Chrome / QQBrowser / Opera / Opera GX，另兼容 CentBrowser），支持根直置 `Bookmarks`、
//!      `Default` 与任意自定义命名 Profile 目录；
//!    - Firefox 只读 `places.sqlite`（动态加载系统自带 `winsqlite3.dll`，`mode=ro&nolock=1` / `immutable=1`
//!      零锁冲突只读快照）；
//!    - 扫描期按 `(browserSource, urlLower)` 分浏览器去重，留待检索过滤后再跨浏览器去重。
//! 3. 严格离线只读，100% 遵守 `DEMAND_START`（绝不唤醒 `Tools3000_Service.exe`）。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use t3k_system::lnk_parser::{expand_env_vars, resolve_local_lnk_target};
use t3k_system::safe_path::{
    ProbeStatus, SafeProbeOptions, classify_path_media, is_network_or_remote_media,
    probe_path_safe,
};

use crate::catalog::{
    BookmarkEntry, InstalledAppEntry, extract_url_host_lower, is_safe_http_url,
    parse_chromium_bookmark_json,
};
use crate::constants::MAX_BOOKMARK_ENTRIES;
use crate::matcher::extract_boundary_words_lower;

const MAX_LOCAL_APP_ENTRIES: usize = 2_000;
const MAX_LOCAL_SHORTCUT_ENTRIES: usize = 600;
const MAX_BOOKMARK_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FIREFOX_DB_BYTES: u64 = 128 * 1024 * 1024;
const MAX_START_MENU_SCAN_DEPTH: usize = 6;
const MAX_PORTABLE_SCAN_DEPTH: usize = 3;
const MAX_CUSTOM_SHORTCUT_SCAN_DEPTH: usize = 3;
const MAX_CUSTOM_SHORTCUT_DIRS: usize = 32;
const MAX_PORTABLE_DIRS: usize = 32;
const MAX_CHROMIUM_EXTRA_PROFILES: usize = 32;
const MAX_FIREFOX_PROFILES: usize = 8;

/// 本地目录扫描扩展配置（便携目录与自定义快捷方式目录）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalCatalogScanOptions {
    pub portable_dirs: Vec<String>,
    pub custom_shortcut_dirs: Vec<String>,
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 判断开始菜单快捷方式名称是否属于噪声项（卸载程序/帮助/自述等）。
pub fn is_noisy_start_menu_shortcut(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    const NOISE_KEYWORDS: &[&str] = &[
        "uninstall",
        "readme",
        "release notes",
        "license",
        "manual",
        "documentation",
        "help",
        "website",
        "visit ",
        "卸载",
        "帮助",
        "自述",
        "说明文档",
        "许可证",
    ];
    NOISE_KEYWORDS.iter().any(|kw| low.contains(kw))
}

fn should_skip_portable_exe_lower(lower_stem: &str) -> bool {
    if is_noisy_start_menu_shortcut(lower_stem) {
        return true;
    }
    const SKIP_PREFIXES: &[&str] = &[
        "unins", "setup", "install", "update", "crash", "helper", "service",
    ];
    SKIP_PREFIXES.iter().any(|pfx| lower_stem.starts_with(pfx))
}

fn is_local_shortcut_extension_lower(ext_lower: &str) -> bool {
    matches!(ext_lower, "lnk" | "url" | "appref-ms" | "desklink")
}

fn normalize_single_dir_str(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if s.is_empty() || s.len() > 512 {
        return String::new();
    }
    let expanded = if s.contains('%') {
        expand_env_vars(s)
    } else {
        s.to_string()
    };
    let mut cleaned = expanded.trim().replace('/', "\\");
    while cleaned.len() > 3 && cleaned.ends_with('\\') {
        cleaned.pop();
    }
    cleaned
}

/// 规整并去重自定义快捷方式目录或便携应用目录列表。
pub fn normalize_scan_dir_list(raw_dirs: &[String], max_count: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in raw_dirs {
        if out.len() >= max_count {
            break;
        }
        let norm = normalize_single_dir_str(raw);
        if norm.is_empty() {
            continue;
        }
        if seen.insert(norm.to_ascii_lowercase()) {
            out.push(norm);
        }
    }
    out
}

fn is_safe_local_dir_for_offline_scan(dir: &Path) -> bool {
    let s = dir.to_string_lossy();
    if s.trim().is_empty() {
        return false;
    }
    let media = classify_path_media(&s);
    if is_network_or_remote_media(media) {
        return false;
    }
    let probe = probe_path_safe(
        dir,
        &SafeProbeOptions {
            timeout_ms: 250,
            block_cloud_placeholder: true,
            allow_elevated_mapped_drive_fallback: false,
            ..SafeProbeOptions::default()
        },
    );
    probe.status == ProbeStatus::Ok && probe.is_directory
}

fn is_safe_local_file_exists(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.trim().is_empty() {
        return false;
    }
    let media = classify_path_media(&s);
    if is_network_or_remote_media(media) {
        return false;
    }
    let probe = probe_path_safe(
        path,
        &SafeProbeOptions {
            timeout_ms: 200,
            block_cloud_placeholder: true,
            allow_elevated_mapped_drive_fallback: false,
            ..SafeProbeOptions::default()
        },
    );
    probe.status == ProbeStatus::Ok && !probe.is_directory
}

fn push_dedup_app(
    out: &mut Vec<InstalledAppEntry>,
    seen_keys: &mut HashSet<String>,
    display_name: String,
    launch_path: String,
    source: &str,
    target_path: String,
    extra_aliases: Vec<String>,
) {
    if out.len() >= MAX_LOCAL_APP_ENTRIES || display_name.trim().is_empty() || launch_path.trim().is_empty() {
        return;
    }
    let dedup_key = if !target_path.is_empty() {
        format!("tgt:{}", target_path.trim().to_ascii_lowercase())
    } else if launch_path.to_ascii_lowercase().starts_with("shell:appsfolder\\") {
        format!("uwp:{}", launch_path.trim().to_ascii_lowercase())
    } else {
        format!("lnk:{}", display_name.trim().to_ascii_lowercase())
    };
    if !seen_keys.insert(dedup_key) {
        return;
    }
    let mut aliases = extra_aliases;
    if !target_path.is_empty()
        && let Some(exe_stem) = Path::new(&target_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
    {
        aliases.push(exe_stem.to_string());
    }
    out.push(InstalledAppEntry::build(
        display_name,
        launch_path,
        source,
        target_path,
        aliases,
    ));
}

#[allow(clippy::too_many_arguments)]
fn scan_directory_apps_recursive(
    root: &Path,
    source_label: &str,
    depth: usize,
    max_depth: usize,
    portable_mode: bool,
    shortcut_only: bool,
    max_total: usize,
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    if depth > max_depth || out.len() >= max_total {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for ent in rd.flatten() {
        if out.len() >= max_total {
            break;
        }
        let path = ent.path();
        let Ok(ft) = ent.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if depth < max_depth {
                scan_directory_apps_recursive(
                    &path,
                    source_label,
                    depth + 1,
                    max_depth,
                    portable_mode,
                    shortcut_only,
                    max_total,
                    seen_targets,
                    out,
                );
            }
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let allowed = if shortcut_only {
            is_local_shortcut_extension_lower(&ext)
        } else if portable_mode {
            ext == "exe" || ext == "lnk"
        } else {
            ext == "lnk" || ext == "appref-ms" || ext == "url"
        };
        if !allowed {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if portable_mode && ext == "exe" {
            if should_skip_portable_exe_lower(&stem.to_ascii_lowercase()) {
                continue;
            }
        } else if is_noisy_start_menu_shortcut(stem) {
            continue;
        }

        let target = if ext == "lnk" {
            resolve_local_lnk_target(&path).unwrap_or_default()
        } else if ext == "exe" {
            path.display().to_string()
        } else {
            String::new()
        };
        if !target.is_empty() {
            let target_low = target.to_ascii_lowercase();
            if target_low.contains("unins")
                || target_low.ends_with(".chm")
                || target_low.ends_with(".hlp")
            {
                continue;
            }
        }

        push_dedup_app(
            out,
            seen_targets,
            stem.to_string(),
            path.display().to_string(),
            source_label,
            target,
            Vec::new(),
        );
    }
}

/// 从给定目录列表扫描本地应用（支持单元测试传入隔离目录）。
pub fn scan_apps_from_directories(dirs: &[(PathBuf, &str)]) -> Vec<InstalledAppEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (dir, label) in dirs {
        if dir.is_dir() {
            scan_directory_apps_recursive(
                dir,
                label,
                0,
                MAX_START_MENU_SCAN_DEPTH,
                false,
                false,
                MAX_LOCAL_APP_ENTRIES,
                &mut seen,
                &mut out,
            );
        }
    }
    out
}

#[cfg(windows)]
fn resolve_known_folder_path(folder_id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    let pwstr = unsafe { SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None) }.ok()?;
    if pwstr.0.is_null() {
        return None;
    }
    let text = unsafe { pwstr.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
    text.filter(|s| !s.trim().is_empty()).map(PathBuf::from)
}

/// 源 1：扫描开始菜单（公共 + 当前用户）已安装应用快捷方式。
pub fn scan_windows_start_menu_apps() -> Vec<InstalledAppEntry> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_Programs};
        if let Some(p) = resolve_known_folder_path(&FOLDERID_CommonPrograms) {
            dirs.push((p, "start_menu_common"));
        } else if let Some(pd) = std::env::var_os("ProgramData") {
            dirs.push((
                PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_common",
            ));
        }
        if let Some(p) = resolve_known_folder_path(&FOLDERID_Programs) {
            dirs.push((p, "start_menu_user"));
        } else if let Some(ad) = std::env::var_os("APPDATA") {
            dirs.push((
                PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_user",
            ));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(pd) = std::env::var_os("ProgramData") {
            dirs.push((
                PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_common",
            ));
        }
        if let Some(ad) = std::env::var_os("APPDATA") {
            dirs.push((
                PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_user",
            ));
        }
    }
    scan_apps_from_directories(&dirs)
}

/// 源 2：扫描桌面（公共 + 当前用户）顶层快捷方式（`.lnk`/`.url`/`.appref-ms`/`.desklink`）。
pub fn scan_desktop_shortcuts(
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop};
        if let Some(p) = resolve_known_folder_path(&FOLDERID_Desktop) {
            dirs.push(p);
        } else if let Some(up) = std::env::var_os("USERPROFILE") {
            dirs.push(PathBuf::from(up).join("Desktop"));
        }
        if let Some(p) = resolve_known_folder_path(&FOLDERID_PublicDesktop) {
            dirs.push(p);
        } else if let Some(pub_dir) = std::env::var_os("PUBLIC") {
            dirs.push(PathBuf::from(pub_dir).join("Desktop"));
        }
    }
    let cap = out.len().saturating_add(MAX_LOCAL_SHORTCUT_ENTRIES).min(MAX_LOCAL_APP_ENTRIES);
    for dir in dirs {
        if is_safe_local_dir_for_offline_scan(&dir) {
            scan_directory_apps_recursive(
                &dir,
                "desktop_shortcut",
                0,
                0,
                false,
                true,
                cap,
                seen_targets,
                out,
            );
        }
    }
}

/// 源 3：扫描用户自定义快捷方式目录列表（`customShortcutDirs`，严格经 SafePath 跳过网络/云占位目录）。
pub fn scan_custom_shortcut_dirs(
    dirs: &[String],
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    let cleaned = normalize_scan_dir_list(dirs, MAX_CUSTOM_SHORTCUT_DIRS);
    let cap = out.len().saturating_add(MAX_LOCAL_SHORTCUT_ENTRIES).min(MAX_LOCAL_APP_ENTRIES);
    for dir_str in cleaned {
        if out.len() >= cap {
            break;
        }
        let dir = PathBuf::from(&dir_str);
        if !is_safe_local_dir_for_offline_scan(&dir) {
            continue;
        }
        scan_directory_apps_recursive(
            &dir,
            "custom_shortcut",
            0,
            MAX_CUSTOM_SHORTCUT_SCAN_DEPTH,
            false,
            true,
            cap,
            seen_targets,
            out,
        );
    }
}

/// 源 6：扫描用户便携软件目录列表（`portableDirs`，递归 3 层扫描 `.exe`/`.lnk`）。
pub fn scan_portable_app_dirs(
    dirs: &[String],
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    let cleaned = normalize_scan_dir_list(dirs, MAX_PORTABLE_DIRS);
    for dir_str in cleaned {
        if out.len() >= MAX_LOCAL_APP_ENTRIES {
            break;
        }
        let dir = PathBuf::from(&dir_str);
        if !is_safe_local_dir_for_offline_scan(&dir) {
            continue;
        }
        scan_directory_apps_recursive(
            &dir,
            "portable",
            0,
            MAX_PORTABLE_SCAN_DEPTH,
            true,
            false,
            MAX_LOCAL_APP_ENTRIES,
            seen_targets,
            out,
        );
    }
}

fn is_generic_aumid_segment_lower(seg: &str) -> bool {
    matches!(
        seg,
        "" | "app"
            | "apps"
            | "microsoft"
            | "windows"
            | "desktop"
            | "client"
            | "exe"
            | "com"
            | "org"
            | "net"
            | "inc"
            | "corp"
            | "ltd"
            | "official"
            | "uwp"
            | "msix"
            | "store"
    )
}

fn extract_aumid_aliases(aumid: &str, out_aliases: &mut Vec<String>) {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("microsoft.autogenerated.") || low.starts_with('{') {
        return;
    }
    let mut process_part = |mut part: &str| {
        if part.is_empty() {
            return;
        }
        if let Some(us) = part.rfind('_')
            && part.len() - us >= 10
        {
            part = &part[..us];
        }
        for seg in part.split('.') {
            let seg_low = seg.to_ascii_lowercase();
            if is_generic_aumid_segment_lower(&seg_low) || seg_low.len() > 48 {
                continue;
            }
            let words = extract_boundary_words_lower(seg);
            if words.len() >= 2 {
                out_aliases.push(words.join(" "));
            }
            out_aliases.push(seg_low);
        }
    };
    if let Some((pkg, app_part)) = trimmed.split_once('!') {
        process_part(pkg);
        process_part(app_part);
    } else {
        process_part(trimmed);
    }
}

fn unescape_xml_attr(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_xml_attr_ci(attrs: &str, target_name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let target_low = target_name.to_ascii_lowercase();
    let t_len = target_low.len();
    let mut i = 0usize;
    while i + t_len < bytes.len() {
        let boundary_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b':';
        if boundary_ok && attrs[i..i + t_len].eq_ignore_ascii_case(&target_low) {
            let mut j = i + t_len;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let quote = bytes[j];
                    let start = j + 1;
                    if let Some(rel_end) = attrs[start..].find(quote as char) {
                        return Some(unescape_xml_attr(attrs[start..start + rel_end].trim()));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn derive_package_family_name(pkg_full_name: &str) -> Option<(&str, String)> {
    let first_us = pkg_full_name.find('_')?;
    let last_us = pkg_full_name.rfind('_')?;
    if first_us == 0 || last_us <= first_us {
        return None;
    }
    let pkg_name = &pkg_full_name[..first_us];
    let pub_id = &pkg_full_name[last_us + 1..];
    if pkg_name.is_empty() || pub_id.len() < 10 {
        return None;
    }
    Some((pkg_name, format!("{pkg_name}_{pub_id}")))
}

fn parse_appx_manifest_applications(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel_start) = xml[cursor..].find("<Application") {
        let tag_start = cursor + rel_start;
        let after_kw = tag_start + "<Application".len();
        let next_b = xml.as_bytes().get(after_kw).copied().unwrap_or(0);
        if !next_b.is_ascii_whitespace() {
            cursor = after_kw;
            continue;
        }
        let Some(rel_tag_end) = xml[after_kw..].find('>') else {
            break;
        };
        let open_end = after_kw + rel_tag_end;
        let open_attrs = &xml[after_kw..open_end];
        let body_start = open_end + 1;
        let Some(rel_close) = xml[body_start..].find("</Application>") else {
            break;
        };
        let body = &xml[body_start..body_start + rel_close];
        cursor = body_start + rel_close + "</Application>".len();

        let Some(app_id) = extract_xml_attr_ci(open_attrs, "Id") else {
            continue;
        };
        if app_id.is_empty() {
            continue;
        }

        // 查找 <VisualElements ...> 或 <uap:VisualElements ...>
        let mut ve_cursor = 0usize;
        while let Some(rel_ve) = body[ve_cursor..].find("VisualElements") {
            let ve_pos = ve_cursor + rel_ve;
            let prev_ok = ve_pos > 0
                && matches!(body.as_bytes()[ve_pos - 1], b'<' | b':');
            let after_ve = ve_pos + "VisualElements".len();
            let next_ok = body
                .as_bytes()
                .get(after_ve)
                .is_some_and(u8::is_ascii_whitespace);
            if prev_ok && next_ok {
                if let Some(rel_ve_end) = body[after_ve..].find('>') {
                    let ve_attrs = &body[after_ve..after_ve + rel_ve_end];
                    let hidden = extract_xml_attr_ci(ve_attrs, "AppListEntry")
                        .is_some_and(|v| v.eq_ignore_ascii_case("none"));
                    if !hidden
                        && let Some(dn) = extract_xml_attr_ci(ve_attrs, "DisplayName")
                        && !dn.is_empty()
                    {
                        out.push((app_id.clone(), dn));
                    }
                }
                break;
            }
            ve_cursor = after_ve;
        }
    }
    out
}

#[cfg(windows)]
fn load_mrt_cache_text_map() -> std::collections::HashMap<String, String> {
    use std::collections::HashMap;
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW,
        RegEnumValueW, RegOpenKeyExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    const MAX_MRT_ENTRIES: usize = 8192;

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    fn walk_mrt_key(hkey: HKEY, depth: u8, out: &mut HashMap<String, String>) {
        if out.len() >= MAX_MRT_ENTRIES {
            return;
        }
        // 读取当前层级的 REG_SZ 值（@{PackageFullName?ms-resource://...} -> 本地化名称）
        let mut val_name_buf = [0u16; 512];
        let mut val_data_buf = [0u8; 1024];
        let mut v_idx = 0u32;
        while out.len() < MAX_MRT_ENTRIES {
            let mut name_len = val_name_buf.len() as u32;
            let mut data_len = val_data_buf.len() as u32;
            let mut val_type = 0u32;
            let res = unsafe {
                RegEnumValueW(
                    hkey,
                    v_idx,
                    Some(PWSTR(val_name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut val_type),
                    Some(val_data_buf.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            v_idx = v_idx.saturating_add(1);
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != ERROR_SUCCESS || name_len < 3 || REG_VALUE_TYPE(val_type) != REG_SZ || data_len < 4 {
                continue;
            }
            if val_name_buf[0] != b'@' as u16 || val_name_buf[1] != b'{' as u16 {
                continue;
            }
            let key_str = String::from_utf16_lossy(&val_name_buf[..name_len as usize]);
            let key_low = key_str.to_ascii_lowercase();
            if key_low.contains("/files/") {
                continue;
            }
            let wide_val: Vec<u16> = val_data_buf[..data_len as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&ch| ch != 0)
                .collect();
            let text = String::from_utf16_lossy(&wide_val).trim().to_string();
            if !text.is_empty() && !text.to_ascii_lowercase().starts_with("ms-resource:") {
                out.entry(key_low).or_insert(text);
            }
        }

        if depth >= 3 || out.len() >= MAX_MRT_ENTRIES {
            return;
        }
        let mut sub_name_buf = [0u16; 260];
        let mut k_idx = 0u32;
        while out.len() < MAX_MRT_ENTRIES {
            let mut sub_len = sub_name_buf.len() as u32;
            let res = unsafe {
                RegEnumKeyExW(
                    hkey,
                    k_idx,
                    Some(PWSTR(sub_name_buf.as_mut_ptr())),
                    &mut sub_len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            k_idx = k_idx.saturating_add(1);
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != ERROR_SUCCESS || sub_len == 0 {
                continue;
            }
            let sub_name = String::from_utf16_lossy(&sub_name_buf[..sub_len as usize]);
            let sub_w = to_wide_null(&sub_name);
            let mut h_child = HKEY::default();
            if unsafe {
                RegOpenKeyExW(hkey, PCWSTR(sub_w.as_ptr()), None, KEY_READ, &mut h_child)
            } == ERROR_SUCCESS
                && !h_child.0.is_null()
            {
                let _child_guard = RegKeyGuard(h_child);
                walk_mrt_key(h_child, depth + 1, out);
            }
        }
    }

    let mut map = HashMap::new();
    let root_w = to_wide_null(r"Software\Classes\Local Settings\MrtCache");
    let mut h_root = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(root_w.as_ptr()),
            None,
            KEY_READ,
            &mut h_root,
        )
    } == ERROR_SUCCESS
        && !h_root.0.is_null()
    {
        let _root_guard = RegKeyGuard(h_root);
        walk_mrt_key(h_root, 0, &mut map);
    }
    map
}

fn resolve_ms_resource_from_mrt_cache(
    mrt_cache: &std::collections::HashMap<String, String>,
    pkg_full_name: &str,
    pkg_name: &str,
    raw_dn: &str,
) -> Option<String> {
    let trimmed = raw_dn.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.to_ascii_lowercase().starts_with("ms-resource:") {
        return Some(trimmed.to_string());
    }
    let res_key = trimmed["ms-resource:".len()..].trim_start_matches('/');
    if res_key.is_empty() {
        return None;
    }
    let full_low = pkg_full_name.to_ascii_lowercase();
    let pkg_low = pkg_name.to_ascii_lowercase();
    let key_low = res_key.to_ascii_lowercase();
    let raw_low = trimmed.to_ascii_lowercase();
    let candidates = [
        format!("@{{{full_low}?ms-resource://{pkg_low}/resources/{key_low}}}"),
        format!("@{{{full_low}?ms-resource://{pkg_low}/{key_low}}}"),
        format!("@{{{full_low}?{raw_low}}}"),
    ];
    for cand in &candidates {
        if let Some(hit) = mrt_cache.get(cand) {
            return Some(hit.clone());
        }
    }
    None
}

/// 源 4：扫描 Windows UWP / MSIX 应用（输出 `shell:AppsFolder\<AUMID>`）。
///
/// 架构红线：严禁在 P1 主进程中调用 `SHGetKnownFolderItem(&FOLDERID_AppsFolder)` 或
/// `SHLoadIndirectString`（Win11 下二者均会经 `twinapi.appcore.dll` / `mrmcorer.dll` ->
/// `Windows.UI.dll` 间接拉入 `dxgi.dll`，违反 P1 全生命期 0 GPU DLL 硬门禁）；
/// 改走 100% 纯 `advapi32` 注册表 `AppModel\Repository\Packages` + 只读 `AppxManifest.xml` +
/// `HKCU\Software\Classes\Local Settings\MrtCache` 纯文本本地化映射，实测 0 GPU DLL 且毫秒级完成。
#[cfg(windows)]
pub fn scan_apps_folder_shell(
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
        RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    const MAX_APPX_MANIFEST_BYTES: u64 = 512 * 1024;

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    let mrt_cache = load_mrt_cache_text_map();
    let pkgs_path_w = to_wide_null(
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
    );
    let mut h_pkgs = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(pkgs_path_w.as_ptr()),
            None,
            KEY_READ,
            &mut h_pkgs,
        )
    } != ERROR_SUCCESS
        || h_pkgs.0.is_null()
    {
        return;
    }
    let _pkgs_guard = RegKeyGuard(h_pkgs);

    let root_val_name_w = to_wide_null("PackageRootFolder");
    let mut name_buf = [0u16; 260];
    let mut idx = 0u32;

    while out.len() < MAX_LOCAL_APP_ENTRIES {
        let mut name_len = name_buf.len() as u32;
        let enum_res = unsafe {
            RegEnumKeyExW(
                h_pkgs,
                idx,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        idx = idx.saturating_add(1);
        if enum_res == ERROR_NO_MORE_ITEMS {
            break;
        }
        if enum_res != ERROR_SUCCESS || name_len == 0 {
            continue;
        }
        let pkg_full_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let Some((pkg_name, pkg_family)) = derive_package_family_name(&pkg_full_name) else {
            continue;
        };

        let sub_w = to_wide_null(&pkg_full_name);
        let mut h_sub = HKEY::default();
        if unsafe {
            RegOpenKeyExW(h_pkgs, PCWSTR(sub_w.as_ptr()), None, KEY_READ, &mut h_sub)
        } != ERROR_SUCCESS
            || h_sub.0.is_null()
        {
            continue;
        }
        let _sub_guard = RegKeyGuard(h_sub);

        let mut val_type = REG_VALUE_TYPE(0);
        let mut byte_size = 0u32;
        if unsafe {
            RegQueryValueExW(
                h_sub,
                PCWSTR(root_val_name_w.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut byte_size),
            )
        } != ERROR_SUCCESS
            || !(4..=4096).contains(&byte_size)
            || (val_type != REG_SZ && val_type != REG_EXPAND_SZ)
        {
            continue;
        }

        let mut raw_bytes = vec![0u8; byte_size as usize];
        if unsafe {
            RegQueryValueExW(
                h_sub,
                PCWSTR(root_val_name_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(raw_bytes.as_mut_ptr()),
                Some(&mut byte_size),
            )
        } != ERROR_SUCCESS
        {
            continue;
        }
        let wide: Vec<u16> = raw_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&ch| ch != 0)
            .collect();
        let pkg_root = String::from_utf16_lossy(&wide);
        if pkg_root.trim().is_empty() {
            continue;
        }

        let manifest_path = PathBuf::from(pkg_root.trim()).join("AppxManifest.xml");
        let Ok(meta) = fs::metadata(&manifest_path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_APPX_MANIFEST_BYTES {
            continue;
        }
        let Ok(xml) = fs::read_to_string(&manifest_path) else {
            continue;
        };

        for (app_id, raw_dn) in parse_appx_manifest_applications(&xml) {
            if out.len() >= MAX_LOCAL_APP_ENTRIES {
                break;
            }
            let Some(display_name) =
                resolve_ms_resource_from_mrt_cache(&mrt_cache, &pkg_full_name, pkg_name, &raw_dn)
            else {
                continue;
            };
            let aumid = format!("{pkg_family}!{app_id}");
            let mut extra_aliases = Vec::new();
            extract_aumid_aliases(&aumid, &mut extra_aliases);
            let launch_path = format!(r"shell:AppsFolder\{aumid}");
            push_dedup_app(
                out,
                seen_targets,
                display_name,
                launch_path,
                "apps_folder",
                String::new(),
                extra_aliases,
            );
        }
    }
}

#[cfg(not(windows))]
pub fn scan_apps_folder_shell(
    _seen_targets: &mut HashSet<String>,
    _out: &mut Vec<InstalledAppEntry>,
) {
}

#[cfg(windows)]
fn scan_app_paths_hive(
    root_hive: windows::Win32::System::Registry::HKEY,
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    let subkey_w = to_wide_null(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths");
    let mut h_app_paths = HKEY::default();
    let open_err = unsafe {
        RegOpenKeyExW(
            root_hive,
            PCWSTR(subkey_w.as_ptr()),
            None,
            KEY_READ,
            &mut h_app_paths,
        )
    };
    if open_err != ERROR_SUCCESS || h_app_paths.0.is_null() {
        return;
    }
    let _root_guard = RegKeyGuard(h_app_paths);

    let mut name_buf = [0u16; 260];
    let mut idx = 0u32;
    while out.len() < MAX_LOCAL_APP_ENTRIES {
        let mut name_len = name_buf.len() as u32;
        let enum_res = unsafe {
            RegEnumKeyExW(
                h_app_paths,
                idx,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        idx = idx.saturating_add(1);
        if enum_res == ERROR_NO_MORE_ITEMS {
            break;
        }
        if enum_res != ERROR_SUCCESS || name_len == 0 {
            continue;
        }
        let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let sub_name_w = to_wide_null(&sub_name);
        let mut h_sub = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                h_app_paths,
                PCWSTR(sub_name_w.as_ptr()),
                None,
                KEY_READ,
                &mut h_sub,
            )
        } != ERROR_SUCCESS
            || h_sub.0.is_null()
        {
            continue;
        }
        let _sub_guard = RegKeyGuard(h_sub);

        let mut val_type = REG_VALUE_TYPE(0);
        let mut byte_size = 0u32;
        if unsafe {
            RegQueryValueExW(
                h_sub,
                PCWSTR::null(),
                None,
                Some(&mut val_type),
                None,
                Some(&mut byte_size),
            )
        } != ERROR_SUCCESS
            || (val_type != REG_SZ && val_type != REG_EXPAND_SZ)
            || !(2..=8192).contains(&byte_size)
        {
            continue;
        }
        let mut raw_bytes = vec![0u8; byte_size as usize + 2];
        let mut actual_size = byte_size;
        if unsafe {
            RegQueryValueExW(
                h_sub,
                PCWSTR::null(),
                None,
                Some(&mut val_type),
                Some(raw_bytes.as_mut_ptr()),
                Some(&mut actual_size),
            )
        } != ERROR_SUCCESS
        {
            continue;
        }
        let wide_units: Vec<u16> = raw_bytes[..actual_size as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        let raw_path = String::from_utf16_lossy(&wide_units);
        let stripped = raw_path.trim().trim_matches('"');
        if stripped.is_empty() {
            continue;
        }
        let target = expand_env_vars(stripped);
        let target_path = PathBuf::from(&target);
        if !is_safe_local_file_exists(&target_path) {
            continue;
        }
        let display_name = Path::new(&sub_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .or_else(|| target_path.file_stem().and_then(|s| s.to_str()))
            .unwrap_or("")
            .trim()
            .to_string();
        if display_name.is_empty() || should_skip_portable_exe_lower(&display_name.to_ascii_lowercase()) {
            continue;
        }
        push_dedup_app(
            out,
            seen_targets,
            display_name,
            target.clone(),
            "app_paths",
            target,
            Vec::new(),
        );
    }
}

/// 源 5：扫描 Windows 注册表 `App Paths`（`HKLM` + `HKCU`）。
pub fn scan_app_paths_registry(
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        scan_app_paths_hive(HKEY_LOCAL_MACHINE, seen_targets, out);
        scan_app_paths_hive(HKEY_CURRENT_USER, seen_targets, out);
    }
    #[cfg(not(windows))]
    {
        let _ = (seen_targets, out);
    }
}

/// 执行 6 源全量已安装应用与本地快捷方式扫描（严格离线只读，0 服务唤醒）。
pub fn scan_windows_installed_apps_with_options(
    options: &LocalCatalogScanOptions,
) -> Vec<InstalledAppEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    // 1. 开始菜单（公共 + 用户）
    let mut start_menu_dirs = Vec::new();
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_Programs};
        if let Some(p) = resolve_known_folder_path(&FOLDERID_CommonPrograms) {
            start_menu_dirs.push((p, "start_menu_common"));
        } else if let Some(pd) = std::env::var_os("ProgramData") {
            start_menu_dirs.push((
                PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_common",
            ));
        }
        if let Some(p) = resolve_known_folder_path(&FOLDERID_Programs) {
            start_menu_dirs.push((p, "start_menu_user"));
        } else if let Some(ad) = std::env::var_os("APPDATA") {
            start_menu_dirs.push((
                PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"),
                "start_menu_user",
            ));
        }
    }
    for (dir, label) in &start_menu_dirs {
        if dir.is_dir() {
            scan_directory_apps_recursive(
                dir,
                label,
                0,
                MAX_START_MENU_SCAN_DEPTH,
                false,
                false,
                MAX_LOCAL_APP_ENTRIES,
                &mut seen,
                &mut out,
            );
        }
    }

    // 2. 桌面快捷方式（公共 + 当前用户）
    scan_desktop_shortcuts(&mut seen, &mut out);

    // 3. 用户自定义快捷方式目录
    if !options.custom_shortcut_dirs.is_empty() {
        scan_custom_shortcut_dirs(&options.custom_shortcut_dirs, &mut seen, &mut out);
    }

    // 4. UWP / MSIX 纯注册表 + AppxManifest 枚举（0 COM / 0 dxgi.dll）
    scan_apps_folder_shell(&mut seen, &mut out);

    // 5. 注册表 App Paths (HKLM + HKCU)
    scan_app_paths_registry(&mut seen, &mut out);

    // 6. 用户便携软件目录
    if !options.portable_dirs.is_empty() {
        scan_portable_app_dirs(&options.portable_dirs, &mut seen, &mut out);
    }

    out
}

// ── 浏览器书签扫描器（13 款浏览器 + Firefox places.sqlite 只读快照） ─────────────

fn should_skip_chromium_profile_subdir(lower_dir_name: &str) -> bool {
    if lower_dir_name.is_empty() || lower_dir_name == "default" {
        return true;
    }
    const SKIPPED: &[&str] = &[
        "system profile",
        "guest profile",
        "snapshots",
        "crashpad",
        "shadercache",
        "grshadercache",
        "graphite dawn cache",
        "optguideondevicemodel",
        "widevinecdm",
        "pnacl",
        "subresource filter",
    ];
    SKIPPED.contains(&lower_dir_name)
}

/// 扫描指定 Chromium 系浏览器 User Data 目录下的全部 Profile 书签（支持根直置 Opera、`Default` 与自定义命名 Profile）。
pub fn scan_chromium_bookmarks_in_user_data_dir(
    user_data_dir: &Path,
    browser_label: &str,
    max_entries: usize,
) -> Vec<BookmarkEntry> {
    let mut out = Vec::new();
    if !user_data_dir.is_dir() || max_entries == 0 {
        return out;
    }

    let mut candidate_files = Vec::new();
    // 1. 根直置 Bookmarks（Opera / Opera GX）
    let direct_bm = user_data_dir.join("Bookmarks");
    if direct_bm.is_file() {
        candidate_files.push(direct_bm);
    }
    // 2. Default Profile
    let default_bm = user_data_dir.join("Default").join("Bookmarks");
    if default_bm.is_file() {
        candidate_files.push(default_bm);
    }
    // 3. 动态枚举所有用户 Profile 子目录（兼容 Profile 1..N 与自定义命名 Profile）
    let mut extra_profiles = Vec::new();
    if let Ok(rd) = fs::read_dir(user_data_dir) {
        for ent in rd.flatten() {
            if extra_profiles.len() >= MAX_CHROMIUM_EXTRA_PROFILES {
                break;
            }
            let Ok(ft) = ent.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let name_lower = ent.file_name().to_string_lossy().to_ascii_lowercase();
            if should_skip_chromium_profile_subdir(&name_lower) {
                continue;
            }
            let p = ent.path().join("Bookmarks");
            if p.is_file() {
                extra_profiles.push(p);
            }
        }
    }
    extra_profiles.sort();
    candidate_files.extend(extra_profiles);

    let mut seen_urls = HashSet::new();
    for file in candidate_files {
        if out.len() >= max_entries {
            break;
        }
        let Ok(meta) = fs::metadata(&file) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BOOKMARK_FILE_BYTES {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let remain = max_entries.saturating_sub(out.len());
        for entry in parse_chromium_bookmark_json(&val, browser_label, remain) {
            if seen_urls.insert(entry.url_lower.clone()) {
                out.push(entry);
            }
        }
    }
    out
}

#[cfg(windows)]
mod firefox_sqlite {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::sync::OnceLock;

    use super::*;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW, LoadLibraryW,
    };
    use windows::core::{PCSTR, PCWSTR};

    const SQLITE_OK: c_int = 0;
    const SQLITE_ROW: c_int = 100;
    const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
    const SQLITE_OPEN_URI: c_int = 0x0000_0040;

    type OpenV2Fn = unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
    type CloseFn = unsafe extern "system" fn(*mut c_void) -> c_int;
    type PrepareV2Fn = unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
    type StepFn = unsafe extern "system" fn(*mut c_void) -> c_int;
    type ColumnTextFn = unsafe extern "system" fn(*mut c_void, c_int) -> *const u8;
    type FinalizeFn = unsafe extern "system" fn(*mut c_void) -> c_int;

    struct WinSqlite3Api {
        open_v2: OpenV2Fn,
        close: CloseFn,
        prepare_v2: PrepareV2Fn,
        step: StepFn,
        column_text: ColumnTextFn,
        finalize: FinalizeFn,
    }

    static SQLITE_API: OnceLock<Option<WinSqlite3Api>> = OnceLock::new();

    fn get_api() -> Option<&'static WinSqlite3Api> {
        SQLITE_API
            .get_or_init(|| {
                let dll_w = to_wide_null("winsqlite3.dll");
                let hmod = unsafe {
                    LoadLibraryExW(PCWSTR(dll_w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                        .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
                }
                .ok()?;
                unsafe {
                    let open_v2: OpenV2Fn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_open_v2".as_ptr().cast()),
                    )?);
                    let close: CloseFn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_close".as_ptr().cast()),
                    )?);
                    let prepare_v2: PrepareV2Fn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_prepare_v2".as_ptr().cast()),
                    )?);
                    let step: StepFn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_step".as_ptr().cast()),
                    )?);
                    let column_text: ColumnTextFn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_column_text".as_ptr().cast()),
                    )?);
                    let finalize: FinalizeFn = std::mem::transmute(GetProcAddress(
                        hmod,
                        PCSTR(c"sqlite3_finalize".as_ptr().cast()),
                    )?);
                    Some(WinSqlite3Api {
                        open_v2,
                        close,
                        prepare_v2,
                        step,
                        column_text,
                        finalize,
                    })
                }
            })
            .as_ref()
    }

    pub(super) fn build_sqlite_file_uri(db_path: &Path, query_flags: &str) -> String {
        let utf8 = db_path.to_string_lossy();
        let mut encoded = String::with_capacity(utf8.len() + 32);
        encoded.push_str("file:///");
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for &b in utf8.as_bytes() {
            if b == b'\\' {
                encoded.push('/');
            } else if matches!(b, b'?' | b'#' | b'%' | b' ') {
                encoded.push('%');
                encoded.push(HEX[((b >> 4) & 0x0F) as usize] as char);
                encoded.push(HEX[(b & 0x0F) as usize] as char);
            } else {
                encoded.push(b as char);
            }
        }
        if !query_flags.is_empty() {
            encoded.push('?');
            encoded.push_str(query_flags);
        }
        encoded
    }

    unsafe fn c_text_to_string(ptr: *const u8) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let cstr = unsafe { std::ffi::CStr::from_ptr(ptr.cast::<c_char>()) };
        cstr.to_string_lossy().into_owned()
    }

    pub(super) fn load_places_bookmarks(
        db_path: &Path,
        browser_source: &str,
        max_entries: usize,
        seen_browser_urls: &mut HashSet<String>,
        out: &mut Vec<BookmarkEntry>,
    ) {
        if out.len() >= max_entries {
            return;
        }
        let Ok(meta) = fs::metadata(db_path) else {
            return;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_FIREFOX_DB_BYTES {
            return;
        }
        let Some(api) = get_api() else {
            return;
        };

        let try_open = |flags: &str| -> *mut c_void {
            let uri = build_sqlite_file_uri(db_path, flags);
            let Ok(c_uri) = CString::new(uri) else {
                return std::ptr::null_mut();
            };
            let mut db: *mut c_void = std::ptr::null_mut();
            let rc = unsafe {
                (api.open_v2)(
                    c_uri.as_ptr(),
                    &mut db,
                    SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                    std::ptr::null(),
                )
            };
            if rc == SQLITE_OK && !db.is_null() {
                db
            } else {
                if !db.is_null() {
                    unsafe {
                        let _ = (api.close)(db);
                    }
                }
                std::ptr::null_mut()
            }
        };

        let mut db = try_open("mode=ro&nolock=1");
        if db.is_null() {
            db = try_open("mode=ro&immutable=1");
        }
        if db.is_null() {
            return;
        }
        struct DbGuard {
            api: &'static WinSqlite3Api,
            db: *mut c_void,
        }
        impl Drop for DbGuard {
            fn drop(&mut self) {
                if !self.db.is_null() {
                    unsafe {
                        let _ = (self.api.close)(self.db);
                    }
                }
            }
        }
        let _db_guard = DbGuard { api, db };

        const FIREFOX_SQL: &std::ffi::CStr = c"SELECT b.title, p.url, COALESCE(parent.title, '') \
            FROM moz_bookmarks b \
            JOIN moz_places p ON b.fk = p.id \
            LEFT JOIN moz_bookmarks parent ON b.parent = parent.id \
            WHERE b.type = 1 AND p.url IS NOT NULL \
              AND (p.url LIKE 'https://%' OR p.url LIKE 'http://%') \
            ORDER BY b.dateAdded DESC LIMIT 4000";

        let mut stmt: *mut c_void = std::ptr::null_mut();
        let prep_rc = unsafe {
            (api.prepare_v2)(
                db,
                FIREFOX_SQL.as_ptr(),
                -1,
                &mut stmt,
                std::ptr::null_mut(),
            )
        };
        if prep_rc != SQLITE_OK || stmt.is_null() {
            return;
        }
        struct StmtGuard {
            api: &'static WinSqlite3Api,
            stmt: *mut c_void,
        }
        impl Drop for StmtGuard {
            fn drop(&mut self) {
                if !self.stmt.is_null() {
                    unsafe {
                        let _ = (self.api.finalize)(self.stmt);
                    }
                }
            }
        }
        let _stmt_guard = StmtGuard { api, stmt };

        let browser_low = browser_source.to_ascii_lowercase();
        while out.len() < max_entries && unsafe { (api.step)(stmt) } == SQLITE_ROW {
            let url = unsafe { c_text_to_string((api.column_text)(stmt, 1)) }
                .trim()
                .to_string();
            if !is_safe_http_url(&url) {
                continue;
            }
            let url_lower = url.to_ascii_lowercase();
            let dedup_key = format!("{browser_low}\n{url_lower}");
            if !seen_browser_urls.insert(dedup_key) {
                continue;
            }
            let raw_title = unsafe { c_text_to_string((api.column_text)(stmt, 0)) };
            let title = if raw_title.trim().is_empty() {
                url.clone()
            } else {
                raw_title.trim().to_string()
            };
            let folder_path = unsafe { c_text_to_string((api.column_text)(stmt, 2)) }
                .trim()
                .to_string();
            let title_lower = title.to_lowercase();
            let host_lower = extract_url_host_lower(&url);
            let folder_lower = folder_path.to_lowercase();
            out.push(BookmarkEntry {
                title,
                url,
                folder_path,
                browser_source: browser_source.to_string(),
                title_lower,
                url_lower,
                host_lower,
                folder_lower,
            });
        }
    }
}

/// 读取单个 Firefox `places.sqlite` 书签库（使用 Windows 内置 `winsqlite3.dll` 只读无锁快照）。
pub fn scan_firefox_places_bookmarks_file(
    db_path: &Path,
    browser_source: &str,
    max_entries: usize,
) -> Vec<BookmarkEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    #[cfg(windows)]
    {
        firefox_sqlite::load_places_bookmarks(
            db_path,
            browser_source,
            max_entries.min(MAX_BOOKMARK_ENTRIES),
            &mut seen,
            &mut out,
        );
    }
    #[cfg(not(windows))]
    {
        let _ = (db_path, browser_source, max_entries, &mut seen);
    }
    out
}

/// 扫描当前 Windows 用户 13 款主流浏览器书签（12 个 Chromium 系来源 + Firefox `places.sqlite`）。
///
/// 注意：扫描阶段仅按 `(browserSource, urlLower)` 分浏览器去重，保留各浏览器副本；
/// 排除过滤后的跨浏览器去重在 `catalog::search_bookmarks` 中执行，确保排除某浏览器后另一浏览器同 URL 自动补位。
pub fn scan_windows_browser_bookmarks() -> Vec<BookmarkEntry> {
    let mut chromium_roots: Vec<(PathBuf, &str)> = Vec::new();
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
        let local_root = PathBuf::from(local_app);
        chromium_roots.extend([
            (local_root.join(r"Microsoft\Edge\User Data"), "Edge"),
            (local_root.join(r"Microsoft\Edge Beta\User Data"), "Edge"),
            (local_root.join(r"Google\Chrome\User Data"), "Chrome"),
            (local_root.join(r"Google\Chrome Beta\User Data"), "Chrome"),
            (local_root.join(r"BraveSoftware\Brave-Browser\User Data"), "Brave"),
            (local_root.join(r"Vivaldi\User Data"), "Vivaldi"),
            (local_root.join(r"Chromium\User Data"), "Chromium"),
            (local_root.join(r"Arc\User Data"), "Arc"),
            (local_root.join(r"360ChromeX\Chrome\User Data"), "360Chrome"),
            (local_root.join(r"Tencent\QQBrowser\User Data"), "QQBrowser"),
            (local_root.join(r"CentBrowser\User Data"), "CentBrowser"),
        ]);
    }
    let roaming_root = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(ref rr) = roaming_root {
        chromium_roots.push((rr.join(r"Opera Software\Opera Stable"), "Opera"));
        chromium_roots.push((rr.join(r"Opera Software\Opera GX Stable"), "Opera"));
    }

    let mut out = Vec::new();
    let mut seen_browser_urls = HashSet::new();
    for (dir, label) in chromium_roots {
        if out.len() >= MAX_BOOKMARK_ENTRIES {
            break;
        }
        let remain = MAX_BOOKMARK_ENTRIES.saturating_sub(out.len());
        let label_low = label.to_ascii_lowercase();
        for entry in scan_chromium_bookmarks_in_user_data_dir(&dir, label, remain) {
            let dedup_key = format!("{label_low}\n{}", entry.url_lower);
            if seen_browser_urls.insert(dedup_key) {
                out.push(entry);
            }
        }
    }

    // Firefox 只读 places.sqlite 自动发现
    #[cfg(windows)]
    if let Some(rr) = roaming_root {
        let ff_profiles = rr.join(r"Mozilla\Firefox\Profiles");
        if ff_profiles.is_dir()
            && let Ok(rd) = fs::read_dir(&ff_profiles)
        {
            let mut ff_count = 0usize;
            for ent in rd.flatten() {
                if ff_count >= MAX_FIREFOX_PROFILES || out.len() >= MAX_BOOKMARK_ENTRIES {
                    break;
                }
                let Ok(ft) = ent.file_type() else {
                    continue;
                };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let places_db = ent.path().join("places.sqlite");
                if places_db.is_file() {
                    firefox_sqlite::load_places_bookmarks(
                        &places_db,
                        "Firefox",
                        MAX_BOOKMARK_ENTRIES,
                        &mut seen_browser_urls,
                        &mut out,
                    );
                    ff_count += 1;
                }
            }
        }
    }

    out
}

/// 后台离线扫描本机 6 源应用与 13 浏览器书签快照（严格只读，0 服务唤醒）。
pub fn scan_local_catalog_snapshot_with_options(
    options: &LocalCatalogScanOptions,
) -> (Vec<InstalledAppEntry>, Vec<BookmarkEntry>) {
    let apps = scan_windows_installed_apps_with_options(options);
    let bookmarks = scan_windows_browser_bookmarks();
    (apps, bookmarks)
}

/// 一次性后台离线扫描本机应用与浏览器书签快照（默认配置，严格只读，0 服务唤醒）。
pub fn scan_local_catalog_snapshot() -> (Vec<InstalledAppEntry>, Vec<BookmarkEntry>) {
    scan_local_catalog_snapshot_with_options(&LocalCatalogScanOptions::default())
}

#[cfg(test)]
mod appx_manifest_tests {
    use super::*;

    #[test]
    fn parses_launchable_appx_applications_and_skips_hidden_entries() {
        let xml = r##"
<Package>
  <Applications>
    <Application Id="Microsoft.Xbox.App" Executable="XboxPcAppCE.exe">
      <uap:VisualElements DisplayName="XBOX &amp; Games" BackgroundColor="#080808" />
    </Application>
    <Application Id="Microsoft.Xbox.AppL" Executable="XboxPcApp.exe">
      <uap:VisualElements DisplayName="Hidden" AppListEntry="none" />
    </Application>
    <Application Id="App" Executable="Calc.exe">
      <uap:VisualElements DisplayName="ms-resource:AppName" />
    </Application>
  </Applications>
</Package>
"##;
        let apps = parse_appx_manifest_applications(xml);
        assert_eq!(
            apps,
            vec![
                ("Microsoft.Xbox.App".to_string(), "XBOX & Games".to_string()),
                ("App".to_string(), "ms-resource:AppName".to_string()),
            ]
        );
        assert_eq!(
            derive_package_family_name("Microsoft.GamingApp_2701.1001.48.0_x64__8wekyb3d8bbwe"),
            Some(("Microsoft.GamingApp", "Microsoft.GamingApp_8wekyb3d8bbwe".to_string()))
        );
        let mut mrt = std::collections::HashMap::new();
        mrt.insert(
            "@{microsoft.windowscalculator_11.0_x64__8wekyb3d8bbwe?ms-resource://microsoft.windowscalculator/resources/appname}".to_string(),
            "计算器".to_string(),
        );
        assert_eq!(
            resolve_ms_resource_from_mrt_cache(
                &mrt,
                "Microsoft.WindowsCalculator_11.0_x64__8wekyb3d8bbwe",
                "Microsoft.WindowsCalculator",
                "ms-resource:AppName",
            ),
            Some("计算器".to_string())
        );
        assert_eq!(
            resolve_ms_resource_from_mrt_cache(
                &mrt,
                "Microsoft.GamingApp_2701.1001.48.0_x64__8wekyb3d8bbwe",
                "Microsoft.GamingApp",
                "XBOX",
            ),
            Some("XBOX".to_string())
        );
    }
}
