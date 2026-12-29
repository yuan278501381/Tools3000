//! 进程内异步零阻塞本地应用（开始菜单 `.lnk` + 注册表 App Paths）与浏览器书签扫描器。
//!
//! 架构红线：
//! - 严格离线只读，100% 遵守 `DEMAND_START`（绝不唤醒 `Tools3000_Service.exe`）；
//! - 解析 `.lnk` 使用纯 Rust 零 COM 阻塞 `t3k_system::lnk_parser::resolve_local_lnk_target`（拒绝网络/UNC 快捷方式防 SMB 卡死）；
//! - 扫描 Chromium 系浏览器 `Bookmarks` JSON 时仅读取常规小文件（<= 16 MiB），跳过损坏/锁冲突文件。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use t3k_system::lnk_parser::resolve_local_lnk_target;

use crate::catalog::{BookmarkEntry, InstalledAppEntry, parse_chromium_bookmark_json};
use crate::constants::MAX_BOOKMARK_ENTRIES;

const MAX_LOCAL_APP_ENTRIES: usize = 1_500;
const MAX_BOOKMARK_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCAN_DEPTH: usize = 6;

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

fn scan_start_menu_dir(
    root: &Path,
    source_label: &str,
    depth: usize,
    seen_targets: &mut HashSet<String>,
    out: &mut Vec<InstalledAppEntry>,
) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_LOCAL_APP_ENTRIES {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for ent in rd.flatten() {
        if out.len() >= MAX_LOCAL_APP_ENTRIES {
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
            scan_start_menu_dir(&path, source_label, depth + 1, seen_targets, out);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "lnk" {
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
        if is_noisy_start_menu_shortcut(stem) {
            continue;
        }

        let target = resolve_local_lnk_target(&path).unwrap_or_default();
        if !target.is_empty() {
            let target_low = target.to_ascii_lowercase();
            if target_low.contains("unins") || target_low.ends_with(".chm") || target_low.ends_with(".hlp") {
                continue;
            }
        }

        let dedup_key = if !target.is_empty() {
            format!("tgt:{}", target.to_ascii_lowercase())
        } else {
            format!("lnk:{}", stem.to_ascii_lowercase())
        };
        if !seen_targets.insert(dedup_key) {
            continue;
        }

        let mut aliases = Vec::new();
        if !target.is_empty()
            && let Some(exe_stem) = Path::new(&target)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
        {
            aliases.push(exe_stem.to_string());
        }
        out.push(InstalledAppEntry::build(
            stem,
            path.display().to_string(),
            source_label,
            target,
            aliases,
        ));
    }
}

/// 从给定目录列表扫描本地开始菜单应用（支持单元测试传入隔离目录）。
pub fn scan_apps_from_directories(dirs: &[(PathBuf, &str)]) -> Vec<InstalledAppEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (dir, label) in dirs {
        if dir.is_dir() {
            scan_start_menu_dir(dir, label, 0, &mut seen, &mut out);
        }
    }
    out
}

/// 扫描当前 Windows 用户的开始菜单（公共 + 当前用户）已安装应用快捷方式。
pub fn scan_windows_start_menu_apps() -> Vec<InstalledAppEntry> {
    let mut dirs = Vec::new();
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
    scan_apps_from_directories(&dirs)
}

/// 扫描指定 Chromium 系浏览器 User Data 目录下的全部 Profile 书签（支持单测注入目录）。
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
    let default_bm = user_data_dir.join("Default").join("Bookmarks");
    if default_bm.is_file() {
        candidate_files.push(default_bm);
    }
    if let Ok(rd) = fs::read_dir(user_data_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with("Profile ") {
                let p = ent.path().join("Bookmarks");
                if p.is_file() {
                    candidate_files.push(p);
                }
            }
        }
    }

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

/// 扫描当前 Windows 用户主流 Chromium 系浏览器书签（Edge / Chrome / Brave / Vivaldi / Opera）。
pub fn scan_windows_browser_bookmarks() -> Vec<BookmarkEntry> {
    let Some(local_app) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let local_root = PathBuf::from(local_app);
    let mut roots: Vec<(PathBuf, &str)> = vec![
        (local_root.join(r"Microsoft\Edge\User Data"), "Edge"),
        (local_root.join(r"Google\Chrome\User Data"), "Chrome"),
        (local_root.join(r"BraveSoftware\Brave-Browser\User Data"), "Brave"),
        (local_root.join(r"Vivaldi\User Data"), "Vivaldi"),
        (local_root.join(r"CentBrowser\User Data"), "CentBrowser"),
    ];
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let rr = PathBuf::from(roaming);
        roots.push((rr.join(r"Opera Software\Opera Stable"), "Opera"));
    }

    let mut out = Vec::new();
    let mut seen_urls = HashSet::new();
    for (dir, label) in roots {
        if out.len() >= MAX_BOOKMARK_ENTRIES {
            break;
        }
        let remain = MAX_BOOKMARK_ENTRIES.saturating_sub(out.len());
        for entry in scan_chromium_bookmarks_in_user_data_dir(&dir, label, remain) {
            if seen_urls.insert(entry.url_lower.clone()) {
                out.push(entry);
            }
        }
    }
    out
}

/// 一次性后台离线扫描本机应用与浏览器书签快照（严格只读，0 服务唤醒）。
pub fn scan_local_catalog_snapshot() -> (Vec<InstalledAppEntry>, Vec<BookmarkEntry>) {
    let apps = scan_windows_start_menu_apps();
    let bookmarks = scan_windows_browser_bookmarks();
    (apps, bookmarks)
}
