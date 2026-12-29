//! 进程内异步零阻塞本地应用（6 源扫描）与 13 款浏览器书签（含 Firefox `places.sqlite`）扫描器。
//!
//! 严格对照原 C++ `InstalledAppIndex.cpp` & `BrowserBookmarkIndex.cpp`：
//! 1. **6 大应用来源**：
//!    - 开始菜单公共 + 当前用户（`FOLDERID_CommonPrograms` / `FOLDERID_Programs`）；
//!    - 桌面公共 + 当前用户快捷方式（`FOLDERID_PublicDesktop` / `FOLDERID_Desktop`）；
//!    - 用户自定义快捷方式目录（`customShortcutDirs`）；
//!    - UWP / MSIX 应用目录（`FOLDERID_AppsFolder` COM `IShellItem2` -> `shell:AppsFolder\<AUMID>`）；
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

/// 源 4：扫描 Windows `FOLDERID_AppsFolder` UWP / MSIX 应用（输出 `shell:AppsFolder\<AUMID>`）。
#[cfg(windows)]
pub fn scan_apps_folder_shell(
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx,
    };
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
        KF_FLAG_DONT_VERIFY, SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::core::{GUID, Interface};

    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    const PKEY_KEYWORDS: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
        pid: 5,
    };
    const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
        pid: 2,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com = ComGuard(hr.is_ok());

    let Ok(apps_folder): windows::core::Result<IShellItem> =
        (unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DONT_VERIFY, None) })
    else {
        return;
    };
    let Ok(enum_items): windows::core::Result<IEnumShellItems> =
        (unsafe { apps_folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems) })
    else {
        return;
    };

    let take_pwstr = |pw: windows::core::PWSTR| -> String {
        if pw.0.is_null() {
            return String::new();
        }
        let s = unsafe { pw.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(pw.0.cast())) };
        s
    };

    while out.len() < MAX_LOCAL_APP_ENTRIES {
        let mut batch: [Option<IShellItem>; 1] = [None];
        let mut fetched = 0u32;
        let next_res = unsafe { enum_items.Next(&mut batch, Some(&mut fetched)) };
        if next_res.is_err() || fetched == 0 {
            break;
        }
        let Some(item) = batch[0].take() else {
            break;
        };

        let display_name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }
            .map(take_pwstr)
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut parsing_name = unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) }
            .map(take_pwstr)
            .unwrap_or_default();
        if parsing_name.trim().is_empty() {
            parsing_name = unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }
                .map(take_pwstr)
                .unwrap_or_default();
        }

        let mut aumid = String::new();
        let mut target_path = String::new();
        let mut extra_aliases = Vec::new();

        if let Ok(item2) = item.cast::<IShellItem2>() {
            if let Ok(pw) = unsafe { item2.GetString(&PKEY_APP_USER_MODEL_ID) } {
                aumid = take_pwstr(pw).trim().to_string();
            }
            if let Ok(pw) = unsafe { item2.GetString(&PKEY_KEYWORDS) } {
                let kws = take_pwstr(pw);
                for part in kws.split([';', ',', '\n']) {
                    let t = part.trim();
                    if !t.is_empty() && extra_aliases.len() < 12 {
                        extra_aliases.push(t.to_string());
                    }
                }
            }
            if let Ok(pw) = unsafe { item2.GetString(&PKEY_LINK_TARGET_PARSING_PATH) } {
                let raw_tgt = take_pwstr(pw);
                let stripped = raw_tgt.trim().trim_matches('"');
                if !stripped.is_empty() {
                    target_path = expand_env_vars(stripped);
                }
            }
        }

        if display_name.is_empty() || parsing_name.trim().is_empty() {
            continue;
        }
        if !aumid.is_empty() {
            extract_aumid_aliases(&aumid, &mut extra_aliases);
        }

        let mut app_id_view = parsing_name.trim();
        if app_id_view.starts_with("::{")
            && let Some(close_pos) = app_id_view.find("}\\")
        {
            app_id_view = &app_id_view[close_pos + 2..];
        }
        if app_id_view.is_empty() {
            continue;
        }

        let b = app_id_view.as_bytes();
        let is_drive_or_unc = app_id_view.starts_with(r"\\")
            || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'));
        let launch_path = if is_drive_or_unc {
            if target_path.is_empty() {
                target_path = app_id_view.to_string();
            }
            app_id_view.to_string()
        } else if app_id_view.to_ascii_lowercase().starts_with("shell:") {
            if aumid.is_empty() {
                extract_aumid_aliases(app_id_view, &mut extra_aliases);
            }
            app_id_view.to_string()
        } else {
            if aumid.is_empty() {
                extract_aumid_aliases(app_id_view, &mut extra_aliases);
            }
            format!(r"shell:AppsFolder\{app_id_view}")
        };

        push_dedup_app(
            out,
            seen_targets,
            display_name,
            launch_path,
            "apps_folder",
            target_path,
            extra_aliases,
        );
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

    // 4. UWP / MSIX FOLDERID_AppsFolder COM 枚举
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
