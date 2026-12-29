//! Directory Opus 13 官方 `dopusrt.exe /info` XML 解析与跨提权安全执行子模块。
//!
//! 1:1 对齐 `main:src/core/utils/DirectoryOpusHelper.cpp`：
//! - `parse_dopus_paths_xml` / `parse_dopus_listsel_xml` 兼容 `<lister handle="0x...">`、扁平
//!   `<path lister="0x..." active_lister="1" real_path="..." active_tab="2">` 与 `<items lister="..." dir="...">`；
//! - `active_tab="2"`（双栏右/下栏活动标签）与 `"1"` 同等判真；
//! - 维护 `target_lister_matched_virtual_only`，目标窗位于虚拟路径（如 `coll://`）时绝不串取他窗；
//! - `run_dopusrt_info_xml` 具备进程目录 -> 注册表（带缓存）-> 默认目录三级寻址、提权下复制
//!   Medium-IL 主令牌绕过 UIPI、短路径压缩与引号外逗号（`"<xml>",paths`）命令行构造。

use std::collections::HashSet;
use std::path::Path;

/// Directory Opus 状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectoryOpusSnapshot {
    pub valid: bool,
    pub active_folder: String,
    pub all_open_folders: Vec<String>,
    pub selected_paths: Vec<String>,
    /// 目标 Lister 在 XML 中明确存在但其全部标签均为虚拟路径（如 `coll://`），禁止串取其他窗口。
    pub target_lister_matched_virtual_only: bool,
}

fn push_unique_ci(out: &mut Vec<String>, val: String) {
    if val.is_empty() {
        return;
    }
    if !out.iter().any(|x| x.eq_ignore_ascii_case(&val)) {
        out.push(val);
    }
}

fn normalize_folder_slash(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\");
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim().to_string();
    }
    if let Some(rest) = s
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| s.strip_prefix(r"\\?\unc\"))
    {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    let b = s.as_bytes();
    if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        s.push('\\');
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn looks_like_real_fs_path(raw: &str) -> bool {
    let b = raw.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        || (b.len() >= 5 && b[0] == b'\\' && b[1] == b'\\' && b[2] != b'\\')
}

fn join_dir_and_item(folder: &str, item: &str) -> String {
    let item = item.trim();
    if item.is_empty() {
        return String::new();
    }
    let norm_item = normalize_folder_slash(item);
    if looks_like_real_fs_path(&norm_item) {
        return norm_item;
    }
    if folder.is_empty() {
        return String::new();
    }
    let joined = Path::new(folder).join(item);
    normalize_folder_slash(&joined.to_string_lossy())
}

/// 解码 Directory Opus `dopusrt.exe /info` XML 字节流（兼容 UTF-16LE / UTF-16BE / UTF-8 BOM）。
pub fn decode_dopus_xml_bytes(raw: &[u8]) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let u16_len = (raw.len() - 2) / 2;
        let units: Vec<u16> = (0..u16_len)
            .map(|i| u16::from_le_bytes([raw[2 + i * 2], raw[2 + i * 2 + 1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let u16_len = (raw.len() - 2) / 2;
        let units: Vec<u16> = (0..u16_len)
            .map(|i| u16::from_be_bytes([raw[2 + i * 2], raw[2 + i * 2 + 1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    String::from_utf8_lossy(body).into_owned()
}

fn unescape_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_xml_attr(attrs: &str, name: &str) -> Option<String> {
    let lower_attrs = attrs.to_ascii_lowercase();
    let needle_dq = format!("{}=\"", name.to_ascii_lowercase());
    let needle_sq = format!("{}='", name.to_ascii_lowercase());

    let mut search_from = 0usize;
    while search_from < lower_attrs.len() {
        let (pos, quote, needle_len) = match (
            lower_attrs[search_from..].find(&needle_dq),
            lower_attrs[search_from..].find(&needle_sq),
        ) {
            (Some(a), Some(b)) if a <= b => (search_from + a, '"', needle_dq.len()),
            (Some(_), Some(b)) => (search_from + b, '\'', needle_sq.len()),
            (Some(a), None) => (search_from + a, '"', needle_dq.len()),
            (None, Some(b)) => (search_from + b, '\'', needle_sq.len()),
            (None, None) => return None,
        };
        let boundary_ok = pos == 0
            || attrs.as_bytes()[pos - 1].is_ascii_whitespace()
            || attrs.as_bytes()[pos - 1] == b'/';
        if boundary_ok {
            let val_start = pos + needle_len;
            if let Some(rel_end) = attrs[val_start..].find(quote) {
                return Some(unescape_xml_entities(&attrs[val_start..val_start + rel_end]));
            }
            return None;
        }
        search_from = pos + 1;
    }
    None
}

fn is_dopus_virtual_uri(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("lib://")
        || lower.starts_with("coll://")
        || lower.starts_with("ftp://")
        || lower.starts_with("ftps://")
        || lower.starts_with("sftp://")
        || lower.starts_with("mtp://")
        || lower.starts_with("::{")
        || lower.starts_with("shell:")
        || lower.starts_with("/")
}

fn parse_hwnd_attr(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return usize::from_str_radix(hex.trim(), 16).ok();
    }
    if let Ok(dec) = trimmed.parse::<usize>() {
        return Some(dec);
    }
    usize::from_str_radix(trimmed, 16).ok()
}

fn matches_target_hwnd_attr(attr: &str, target_hwnd: usize) -> bool {
    target_hwnd != 0 && parse_hwnd_attr(attr) == Some(target_hwnd)
}

fn is_attr_truthy(val: Option<String>) -> bool {
    val.is_some_and(|v| {
        let t = v.trim();
        t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
    })
}

/// Directory Opus `active_tab` 属性："1"（左/上栏活动）与 "2"（右/下栏活动）均为真。
fn is_active_tab_truthy(val: Option<String>) -> bool {
    val.is_some_and(|v| {
        let t = v.trim();
        t == "1" || t == "2" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
    })
}

fn pick_lister_attr(attrs: &str) -> String {
    for key in ["lister", "lister_hwnd", "hwnd", "handle", "id"] {
        if let Some(v) = extract_xml_attr(attrs, key)
            && !v.trim().is_empty()
        {
            return v;
        }
    }
    String::new()
}

fn find_closing_tag_ci(xml: &str, start: usize, close_tag_lower: &str) -> Option<usize> {
    let lower = xml[start..].to_ascii_lowercase();
    lower.find(close_tag_lower).map(|rel| start + rel)
}

/// 构造 `dopusrt.exe /info` 命令行（逗号必须在引号之外，防止用户名含空格时破坏 `/info` 解析）。
pub fn build_dopusrt_info_command_line(
    dopusrt_exe: &str,
    output_xml_path: &str,
    cmd_suffix: &str,
) -> String {
    let needs_quotes = output_xml_path
        .chars()
        .any(|c| c.is_whitespace() || c == ',' || c == ';');
    if needs_quotes {
        format!("\"{dopusrt_exe}\" /info \"{output_xml_path}\",{cmd_suffix}")
    } else {
        format!("\"{dopusrt_exe}\" /info {output_xml_path},{cmd_suffix}")
    }
}

/// 解析 Directory Opus `/info ...,paths` XML 输出（100% 离线可测）。
pub fn parse_dopus_paths_xml(xml: &str, target_hwnd: usize) -> DirectoryOpusSnapshot {
    let mut snap = DirectoryOpusSnapshot::default();
    if xml.trim().is_empty() {
        return snap;
    }

    #[derive(Clone)]
    struct Entry {
        path: String,
        score: i32,
        order: usize,
    }
    let mut entries = Vec::new();
    let mut seq = 0usize;
    let mut cur_lister_handle = String::new();
    let mut cur_lister_active = false;
    let mut saw_target_lister_tag = false;
    let mut has_valid_target_lister_path = false;
    let mut pos = 0usize;

    while let Some(rel_lt) = xml[pos..].find('<') {
        let tag_start = pos + rel_lt;
        let Some(rel_gt) = xml[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_raw = xml[tag_start + 1..tag_end].trim();
        pos = tag_end + 1;

        if tag_raw.starts_with('?') || tag_raw.starts_with('!') {
            continue;
        }
        if tag_raw.to_ascii_lowercase().starts_with("/lister") {
            cur_lister_handle.clear();
            cur_lister_active = false;
            continue;
        }
        if tag_raw.starts_with('/') {
            continue;
        }
        let self_closing = tag_raw.ends_with('/');
        let tag_inner = tag_raw.trim_end_matches('/').trim();
        let (tag_name, attrs) = tag_inner
            .split_once(char::is_whitespace)
            .unwrap_or((tag_inner, ""));

        if tag_name.eq_ignore_ascii_case("lister") {
            let lh = pick_lister_attr(attrs);
            if matches_target_hwnd_attr(&lh, target_hwnd) {
                saw_target_lister_tag = true;
            }
            if !self_closing {
                cur_lister_handle = lh;
                cur_lister_active = is_attr_truthy(extract_xml_attr(attrs, "active"))
                    || is_attr_truthy(extract_xml_attr(attrs, "active_lister"))
                    || is_attr_truthy(extract_xml_attr(attrs, "lister_active"));
            }
            continue;
        }

        if !tag_name.eq_ignore_ascii_case("path") {
            continue;
        }

        let body = if !self_closing
            && let Some(close_abs) = find_closing_tag_ci(xml, pos, "</path>")
        {
            let b = unescape_xml_entities(xml[pos..close_abs].trim());
            pos = close_abs + "</path>".len();
            b
        } else {
            String::new()
        };

        let mut lister_attr = pick_lister_attr(attrs);
        if lister_attr.is_empty() {
            lister_attr = cur_lister_handle.clone();
        }
        let matched_target = matches_target_hwnd_attr(&lister_attr, target_hwnd);
        if matched_target {
            saw_target_lister_tag = true;
        }

        let mut cand = String::new();
        if !body.is_empty() && !is_dopus_virtual_uri(&body) {
            let n = normalize_folder_slash(&body);
            if looks_like_real_fs_path(&n) {
                cand = n;
            }
        }
        if cand.is_empty() && !is_dopus_virtual_uri(&body) {
            for attr_key in ["path", "real_path", "display_path"] {
                if let Some(v) = extract_xml_attr(attrs, attr_key)
                    && !v.is_empty()
                    && !is_dopus_virtual_uri(&v)
                {
                    let n = normalize_folder_slash(&v);
                    if looks_like_real_fs_path(&n) {
                        cand = n;
                        break;
                    }
                }
            }
        }
        if cand.is_empty() {
            continue;
        }
        if matched_target {
            has_valid_target_lister_path = true;
        }

        let active_lister = cur_lister_active
            || is_attr_truthy(extract_xml_attr(attrs, "active_lister"))
            || is_attr_truthy(extract_xml_attr(attrs, "lister_active"));
        let active_tab = is_active_tab_truthy(extract_xml_attr(attrs, "active_tab"))
            || is_active_tab_truthy(extract_xml_attr(attrs, "tab_active"))
            || is_active_tab_truthy(extract_xml_attr(attrs, "active"));
        let tab_state = extract_xml_attr(attrs, "tab_state").unwrap_or_default();
        let role_type = extract_xml_attr(attrs, "type").unwrap_or_default();
        let side = extract_xml_attr(attrs, "side").unwrap_or_default();

        let is_source = tab_state.trim() == "1"
            || tab_state.trim().eq_ignore_ascii_case("source")
            || role_type.trim().eq_ignore_ascii_case("source");
        let is_dest = tab_state.trim() == "2"
            || tab_state.trim().eq_ignore_ascii_case("dest")
            || role_type.trim().eq_ignore_ascii_case("dest");
        let has_explicit_role = is_source || is_dest;
        let is_left_side = side.trim().eq_ignore_ascii_case("left") || side.trim() == "1";

        let mut score = 0;
        if matched_target {
            score += 2000;
        }
        if active_lister {
            score += 400;
        }
        if active_tab {
            score += 150;
        }
        if is_source {
            score += 100;
        } else if !is_dest {
            score += if !has_explicit_role && is_left_side {
                20
            } else {
                10
            };
        }

        entries.push(Entry {
            path: cand,
            score,
            order: seq,
        });
        seq += 1;
    }

    if target_hwnd != 0 && saw_target_lister_tag && !has_valid_target_lister_path {
        snap.target_lister_matched_virtual_only = true;
    }

    if entries.is_empty() {
        return snap;
    }

    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.order.cmp(&b.order)));
    let mut seen = HashSet::new();
    for e in entries {
        if seen.insert(e.path.to_ascii_lowercase()) {
            snap.all_open_folders.push(e.path);
        }
    }
    if !snap.all_open_folders.is_empty() {
        snap.valid = true;
        if !snap.target_lister_matched_virtual_only {
            snap.active_folder = snap.all_open_folders[0].clone();
        }
    }
    snap
}

/// 解析 Directory Opus `/info ...,listsel` XML 输出（100% 离线可测）。
pub fn parse_dopus_listsel_xml(xml: &str, target_hwnd: usize) -> Vec<String> {
    if xml.trim().is_empty() {
        return Vec::new();
    }
    #[derive(Clone)]
    struct SelEntry {
        path: String,
        score: i32,
        order: usize,
        matched_target: bool,
    }
    let mut entries = Vec::new();
    let mut seq = 0usize;
    let mut cur_lister_handle = String::new();
    let mut cur_lister_active = false;
    let mut cur_items_lister = String::new();
    let mut cur_items_dir = String::new();
    let mut cur_items_active = false;
    let mut cur_items_source = false;
    let mut cur_tab_lister = String::new();
    let mut cur_tab_dir = String::new();
    let mut cur_tab_active = false;
    let mut cur_tab_source = false;
    let mut saw_target_lister = false;
    let mut pos = 0usize;

    let extract_dir_attr = |attrs: &str| -> String {
        for key in ["path", "real_path", "display_path", "dir"] {
            if let Some(v) = extract_xml_attr(attrs, key)
                && !v.is_empty()
                && !is_dopus_virtual_uri(&v)
            {
                let n = normalize_folder_slash(&v);
                if looks_like_real_fs_path(&n) {
                    return n;
                }
            }
        }
        String::new()
    };

    while let Some(rel_lt) = xml[pos..].find('<') {
        let tag_start = pos + rel_lt;
        let Some(rel_gt) = xml[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_raw = xml[tag_start + 1..tag_end].trim();
        pos = tag_end + 1;

        if tag_raw.starts_with('?') || tag_raw.starts_with('!') {
            continue;
        }
        let lower_raw = tag_raw.to_ascii_lowercase();
        if lower_raw.starts_with("/lister") {
            cur_lister_handle.clear();
            cur_lister_active = false;
            continue;
        }
        if lower_raw.starts_with("/items") {
            cur_items_lister.clear();
            cur_items_dir.clear();
            cur_items_active = false;
            cur_items_source = false;
            continue;
        }
        if lower_raw.starts_with("/tab") {
            cur_tab_lister.clear();
            cur_tab_dir.clear();
            cur_tab_active = false;
            cur_tab_source = false;
            continue;
        }
        if tag_raw.starts_with('/') {
            continue;
        }

        let self_closing = tag_raw.ends_with('/');
        let tag_inner = tag_raw.trim_end_matches('/').trim();
        let (tag_name, attrs) = tag_inner
            .split_once(char::is_whitespace)
            .unwrap_or((tag_inner, ""));

        if tag_name.eq_ignore_ascii_case("lister") {
            let lh = pick_lister_attr(attrs);
            if matches_target_hwnd_attr(&lh, target_hwnd) {
                saw_target_lister = true;
            }
            if !self_closing {
                cur_lister_handle = lh;
                cur_lister_active = is_attr_truthy(extract_xml_attr(attrs, "active"))
                    || is_attr_truthy(extract_xml_attr(attrs, "active_lister"))
                    || is_attr_truthy(extract_xml_attr(attrs, "lister_active"));
                let d = extract_dir_attr(attrs);
                if !d.is_empty() {
                    cur_items_dir = d;
                }
            }
            continue;
        }

        if tag_name.eq_ignore_ascii_case("items") {
            let lh = pick_lister_attr(attrs);
            if matches_target_hwnd_attr(&lh, target_hwnd) {
                saw_target_lister = true;
            }
            if !self_closing {
                cur_items_lister = lh;
                let d = extract_dir_attr(attrs);
                if !d.is_empty() {
                    cur_items_dir = d;
                }
                cur_items_active = is_active_tab_truthy(extract_xml_attr(attrs, "active_tab"))
                    || is_active_tab_truthy(extract_xml_attr(attrs, "tab_active"))
                    || is_active_tab_truthy(extract_xml_attr(attrs, "active"));
                let st = extract_xml_attr(attrs, "tab_state").unwrap_or_default();
                let tp = extract_xml_attr(attrs, "type").unwrap_or_default();
                cur_items_source = st.trim() == "1"
                    || st.trim().eq_ignore_ascii_case("source")
                    || tp.trim().eq_ignore_ascii_case("source");
            }
            continue;
        }

        if tag_name.eq_ignore_ascii_case("tab") {
            let lh = pick_lister_attr(attrs);
            if matches_target_hwnd_attr(&lh, target_hwnd) {
                saw_target_lister = true;
            }
            if !self_closing {
                cur_tab_lister = lh;
                let d = extract_dir_attr(attrs);
                if !d.is_empty() {
                    cur_tab_dir = d;
                }
                cur_tab_active = is_active_tab_truthy(extract_xml_attr(attrs, "active_tab"))
                    || is_active_tab_truthy(extract_xml_attr(attrs, "tab_active"))
                    || is_active_tab_truthy(extract_xml_attr(attrs, "active"));
                let st = extract_xml_attr(attrs, "tab_state")
                    .or_else(|| extract_xml_attr(attrs, "state"))
                    .unwrap_or_default();
                let tp = extract_xml_attr(attrs, "type").unwrap_or_default();
                cur_tab_source = st.trim() == "1"
                    || st.trim().eq_ignore_ascii_case("source")
                    || tp.trim().eq_ignore_ascii_case("source");
            }
            continue;
        }

        if tag_name.eq_ignore_ascii_case("item") {
            let body = if !self_closing
                && let Some(close_abs) = find_closing_tag_ci(xml, pos, "</item>")
            {
                let b = unescape_xml_entities(xml[pos..close_abs].trim());
                pos = close_abs + "</item>".len();
                b
            } else {
                String::new()
            };

            let item_lister = pick_lister_attr(attrs);
            let eff_lister = if !item_lister.is_empty() {
                item_lister
            } else if !cur_tab_lister.is_empty() {
                cur_tab_lister.clone()
            } else if !cur_items_lister.is_empty() {
                cur_items_lister.clone()
            } else {
                cur_lister_handle.clone()
            };
            let matched_target = matches_target_hwnd_attr(&eff_lister, target_hwnd);
            if matched_target {
                saw_target_lister = true;
            }

            let parent_dir = if !cur_tab_dir.is_empty() {
                cur_tab_dir.as_str()
            } else {
                cur_items_dir.as_str()
            };

            let mut cand = String::new();
            for key in ["path", "real_path", "display_path"] {
                if let Some(v) = extract_xml_attr(attrs, key)
                    && !v.is_empty()
                    && !is_dopus_virtual_uri(&v)
                {
                    cand = join_dir_and_item(parent_dir, &v);
                    if !cand.is_empty() {
                        break;
                    }
                }
            }
            if cand.is_empty() {
                if let Some(name) = extract_xml_attr(attrs, "name") {
                    if !is_dopus_virtual_uri(&name) {
                        cand = join_dir_and_item(parent_dir, &name);
                    }
                } else if !body.is_empty() && !is_dopus_virtual_uri(&body) {
                    cand = join_dir_and_item(parent_dir, &body);
                }
            }
            if cand.is_empty() || is_dopus_virtual_uri(&cand) {
                continue;
            }

            let mut score = 0;
            if matched_target {
                score += 2000;
            }
            if cur_lister_active {
                score += 400;
            }
            if cur_tab_active || cur_items_active {
                score += 150;
            }
            if cur_tab_source || cur_items_source {
                score += 100;
            }
            entries.push(SelEntry {
                path: cand,
                score,
                order: seq,
                matched_target,
            });
            seq += 1;
        }
    }

    if target_hwnd != 0 && saw_target_lister {
        entries.retain(|e| e.matched_target);
    }
    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.order.cmp(&b.order)));
    let mut out = Vec::new();
    for e in entries {
        push_unique_ci(&mut out, e.path);
    }
    out
}

#[cfg(windows)]
pub(crate) mod win32_dopus {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_EXPAND_SZ,
        REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, OpenProcess, PROCESS_INFORMATION,
        PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetShellWindow, GetWindowThreadProcessId, IsWindow,
    };
    use windows::core::{PCWSTR, PWSTR};

    use crate::constants::DOPUS_QUERY_TIMEOUT_MS;
    use crate::tracker::SafePathProber;

    use super::{build_dopusrt_info_command_line, decode_dopus_xml_bytes};

    const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
    const TOKEN_QUERY_ACCESS: u32 = 0x0008;
    const TOKEN_DUPLICATE_ACCESS: u32 = 0x0002;
    const TOKEN_ASSIGN_PRIMARY_ACCESS: u32 = 0x0001;
    const TOKEN_ADJUST_DEFAULT_ACCESS: u32 = 0x0080;
    const TOKEN_ADJUST_SESSIONID_ACCESS: u32 = 0x0100;
    const TOKEN_ELEVATION_CLASS: u32 = 20;
    const SECURITY_IMPERSONATION_LEVEL_IMPERSONATION: u32 = 2;
    const TOKEN_TYPE_PRIMARY: u32 = 1;
    const LOGON_WITH_PROFILE_NONE: u32 = 0;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(lpszlongpath: *const u16, lpszshortpath: *mut u16, cchbuffer: u32)
            -> u32;
        fn WaitForSingleObject(hhandle: *mut c_void, dwmilliseconds: u32) -> u32;
        fn TerminateProcess(hprocess: *mut c_void, uexitcode: u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            processhandle: *mut c_void,
            desiredaccess: u32,
            tokenhandle: *mut *mut c_void,
        ) -> i32;
        fn GetTokenInformation(
            tokenhandle: *mut c_void,
            tokeninformationclass: u32,
            tokeninformation: *mut c_void,
            tokeninformationlength: u32,
            returnlength: *mut u32,
        ) -> i32;
        fn DuplicateTokenEx(
            hexistingtoken: *mut c_void,
            dwdesiredaccess: u32,
            lptokenattributes: *const c_void,
            impersonationlevel: u32,
            tokentype: u32,
            phnewtoken: *mut *mut c_void,
        ) -> i32;
        fn CreateProcessWithTokenW(
            htoken: *mut c_void,
            dwlogonflags: u32,
            lpapplicationname: *const u16,
            lpcommandline: *mut u16,
            dwcreationflags: u32,
            lpenvironment: *const c_void,
            lpcurrentdirectory: *const u16,
            lpstartupinfo: *const STARTUPINFOW,
            lpprocessinformation: *mut PROCESS_INFORMATION,
        ) -> i32;
    }

    static DOPUSRT_CACHE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn is_process_handle_elevated(proc_h: *mut c_void) -> Option<bool> {
        let mut tok: *mut c_void = std::ptr::null_mut();
        if unsafe { OpenProcessToken(proc_h, TOKEN_QUERY_ACCESS, &mut tok) } == 0 || tok.is_null() {
            return None;
        }
        let mut elev: u32 = 0;
        let mut ret_len: u32 = 0;
        let ok = unsafe {
            GetTokenInformation(
                tok,
                TOKEN_ELEVATION_CLASS,
                (&mut elev as *mut u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
                &mut ret_len,
            )
        };
        unsafe {
            let _ = CloseHandle(HANDLE(tok));
        }
        if ok != 0 { Some(elev != 0) } else { None }
    }

    fn is_current_process_elevated() -> bool {
        is_process_handle_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
    }

    fn duplicate_unelevated_primary_token_from_hwnd(hwnd: HWND) -> Option<*mut c_void> {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return None;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return None;
        }
        let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let elevated = is_process_handle_elevated(proc_h.0).unwrap_or(false);
        if elevated {
            unsafe {
                let _ = CloseHandle(proc_h);
            }
            return None;
        }
        let mut src_tok: *mut c_void = std::ptr::null_mut();
        let ok_open = unsafe {
            OpenProcessToken(
                proc_h.0,
                TOKEN_DUPLICATE_ACCESS | TOKEN_QUERY_ACCESS,
                &mut src_tok,
            )
        };
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        if ok_open == 0 || src_tok.is_null() {
            return None;
        }
        let mut dup_tok: *mut c_void = std::ptr::null_mut();
        let desired = TOKEN_QUERY_ACCESS
            | TOKEN_DUPLICATE_ACCESS
            | TOKEN_ASSIGN_PRIMARY_ACCESS
            | TOKEN_ADJUST_DEFAULT_ACCESS
            | TOKEN_ADJUST_SESSIONID_ACCESS;
        let ok_dup = unsafe {
            DuplicateTokenEx(
                src_tok,
                desired,
                std::ptr::null(),
                SECURITY_IMPERSONATION_LEVEL_IMPERSONATION,
                TOKEN_TYPE_PRIMARY,
                &mut dup_tok,
            )
        };
        unsafe {
            let _ = CloseHandle(HANDLE(src_tok));
        }
        if ok_dup != 0 && !dup_tok.is_null() {
            Some(dup_tok)
        } else {
            None
        }
    }

    fn read_reg_str(root: HKEY, sub: &str, name: Option<&str>, wow64_64: bool) -> String {
        let sub_w = to_wide_nul(sub);
        let sam = if wow64_64 {
            KEY_READ | KEY_WOW64_64KEY
        } else {
            KEY_READ
        };
        let mut hkey = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), sam, &mut hkey) }
            != ERROR_SUCCESS
            || hkey.is_invalid()
        {
            return String::new();
        }
        let name_w = name.map(to_wide_nul);
        let name_ptr = name_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let mut rtype = REG_VALUE_TYPE::default();
        let mut cb = 0u32;
        let st1 = unsafe {
            RegQueryValueExW(hkey, name_ptr, None, Some(&mut rtype), None, Some(&mut cb))
        };
        let out = if st1 == ERROR_SUCCESS
            && (rtype == REG_SZ || rtype == REG_EXPAND_SZ)
            && (2..=4096).contains(&cb)
        {
            let mut buf = vec![0u16; (cb as usize).div_ceil(2)];
            let st2 = unsafe {
                RegQueryValueExW(
                    hkey,
                    name_ptr,
                    None,
                    Some(&mut rtype),
                    Some(buf.as_mut_ptr().cast::<u8>()),
                    Some(&mut cb),
                )
            };
            if st2 == ERROR_SUCCESS {
                let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..nul])
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        out
    }

    fn resolve_dopusrt_from_candidate(raw: &str, prober: &dyn SafePathProber) -> Option<PathBuf> {
        let trimmed = raw
            .trim()
            .trim_matches('"')
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        if trimmed.is_empty() {
            return None;
        }
        let p = PathBuf::from(trimmed);
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("dopusrt.exe"))
        {
            let s = p.to_string_lossy();
            if prober.probe(&s, false).is_ok() {
                return Some(p);
            }
        }
        let in_dir = p.join("dopusrt.exe");
        if prober.probe(&in_dir.to_string_lossy(), false).is_ok() {
            return Some(in_dir);
        }
        if let Some(parent) = p.parent() {
            let beside = parent.join("dopusrt.exe");
            if prober.probe(&beside.to_string_lossy(), false).is_ok() {
                return Some(beside);
            }
        }
        None
    }

    fn locate_dopusrt_beside_window(
        dopus_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> Option<PathBuf> {
        // 1. 进程目录（最权威）
        let mut pid = 0u32;
        if !dopus_hwnd.0.is_null() && unsafe { IsWindow(Some(dopus_hwnd)).as_bool() } {
            unsafe {
                GetWindowThreadProcessId(dopus_hwnd, Some(&mut pid));
            }
        }
        if pid != 0
            && let Ok(proc_h) =
                (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    proc_h,
                    PROCESS_NAME_FORMAT(0),
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
            };
            unsafe {
                let _ = CloseHandle(proc_h);
            }
            if ok.is_ok() && len > 0 {
                let exe = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                if let Some(dir) = exe.parent() {
                    let rt = dir.join("dopusrt.exe");
                    if prober.probe(&rt.to_string_lossy(), false).is_ok() {
                        return Some(rt);
                    }
                }
            }
        }

        // 2. 进程级缓存
        let cache = DOPUSRT_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(g) = cache.lock()
            && let Some(ref cached) = *g
            && prober.probe(&cached.to_string_lossy(), false).is_ok()
        {
            return Some(cached.clone());
        }

        // 3. 注册表探测
        let probes: &[(HKEY, &str, Option<&str>)] = &[
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\dopusrt.exe",
                None,
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\dopus.exe",
                None,
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\dopus.exe",
                Some("Path"),
            ),
            (
                HKEY_CURRENT_USER,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\dopus.exe",
                None,
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\GPSoftware\Directory Opus",
                Some("InstallDir"),
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\GPSoftware\Directory Opus",
                Some("Path"),
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\GPSoftware\Directory Opus",
                None,
            ),
            (
                HKEY_CURRENT_USER,
                r"SOFTWARE\GPSoftware\Directory Opus",
                Some("InstallDir"),
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Directory Opus",
                Some("InstallLocation"),
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Directory Opus",
                Some("DisplayIcon"),
            ),
        ];
        for &(root, sub, val_name) in probes {
            for wow64 in [true, false] {
                let raw = read_reg_str(root, sub, val_name, wow64);
                if raw.is_empty() {
                    continue;
                }
                if let Some(hit) = resolve_dopusrt_from_candidate(&raw, prober) {
                    if let Ok(mut g) = cache.lock() {
                        *g = Some(hit.clone());
                    }
                    return Some(hit);
                }
            }
        }

        // 4. 默认安装目录兜底
        let mut dirs = Vec::new();
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Ok(base) = std::env::var(env_key)
                && !base.is_empty()
            {
                dirs.push(
                    PathBuf::from(base)
                        .join("GPSoftware")
                        .join("Directory Opus")
                        .join("dopusrt.exe"),
                );
            }
        }
        dirs.push(PathBuf::from(
            r"C:\Program Files\GPSoftware\Directory Opus\dopusrt.exe",
        ));
        for cand in dirs {
            if prober.probe(&cand.to_string_lossy(), false).is_ok() {
                if let Ok(mut g) = cache.lock() {
                    *g = Some(cand.clone());
                }
                return Some(cand);
            }
        }
        None
    }

    fn prefer_safe_short_temp_dir(raw_dir: &Path) -> PathBuf {
        let wide = to_wide_nul(&raw_dir.to_string_lossy());
        let mut short_buf = [0u16; 520];
        let len = unsafe {
            GetShortPathNameW(
                wide.as_ptr(),
                short_buf.as_mut_ptr(),
                short_buf.len() as u32,
            )
        };
        if len > 0 && (len as usize) < short_buf.len() {
            let cand = String::from_utf16_lossy(&short_buf[..len as usize]);
            if !cand.chars().any(|c| c.is_whitespace() || c == ',' || c == '"') {
                let p = PathBuf::from(&cand);
                if p.is_dir() {
                    return p;
                }
            }
        }
        raw_dir.to_path_buf()
    }

    /// 运行 `dopusrt.exe /info <xml>,<cmd>` 并读取 XML 输出（三级寻址、提权 Medium-IL 降权、短路径与引号外逗号）。
    pub(crate) fn run_dopusrt_info_xml(
        dopus_hwnd: HWND,
        cmd_suffix: &str,
        prober: &dyn SafePathProber,
    ) -> String {
        let Some(dopusrt) = locate_dopusrt_beside_window(dopus_hwnd, prober) else {
            return String::new();
        };
        let dopusrt_str = dopusrt.to_string_lossy().into_owned();
        let temp_base = prefer_safe_short_temp_dir(&std::env::temp_dir());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let prefix = if cmd_suffix.eq_ignore_ascii_case("listsel") {
            "t3k_dopus_sel_"
        } else {
            "t3k_dopus_"
        };
        let tmp_path = temp_base.join(format!("{prefix}{}_{seq}.xml", std::process::id()));
        let tmp_str = tmp_path.to_string_lossy().into_owned();
        let cmd_line = build_dopusrt_info_command_line(&dopusrt_str, &tmp_str, cmd_suffix);

        let exe_w = to_wide_nul(&dopusrt_str);
        let mut cmd_w = to_wide_nul(&cmd_line);
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();

        let mut launched = false;
        if is_current_process_elevated() {
            let tok = duplicate_unelevated_primary_token_from_hwnd(dopus_hwnd).or_else(|| {
                let shell_w = unsafe { GetShellWindow() };
                duplicate_unelevated_primary_token_from_hwnd(shell_w)
            });
            if let Some(primary_tok) = tok {
                let mut cmd_tok_w = cmd_w.clone();
                let ok = unsafe {
                    CreateProcessWithTokenW(
                        primary_tok,
                        LOGON_WITH_PROFILE_NONE,
                        exe_w.as_ptr(),
                        cmd_tok_w.as_mut_ptr(),
                        CREATE_NO_WINDOW_FLAG | CREATE_UNICODE_ENVIRONMENT.0,
                        std::ptr::null(),
                        std::ptr::null(),
                        &si,
                        &mut pi,
                    )
                };
                unsafe {
                    let _ = CloseHandle(HANDLE(primary_tok));
                }
                if ok != 0 {
                    launched = true;
                }
            }
        }

        if !launched {
            let ok = unsafe {
                CreateProcessW(
                    PCWSTR(exe_w.as_ptr()),
                    Some(PWSTR(cmd_w.as_mut_ptr())),
                    None,
                    None,
                    false,
                    windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(
                        CREATE_NO_WINDOW_FLAG | CREATE_UNICODE_ENVIRONMENT.0,
                    ),
                    None,
                    PCWSTR::null(),
                    &si,
                    &mut pi,
                )
            };
            if ok.is_ok() {
                launched = true;
            }
        }

        if !launched {
            let _ = std::fs::remove_file(&tmp_path);
            return String::new();
        }

        let wait_res = unsafe { WaitForSingleObject(pi.hProcess.0, DOPUS_QUERY_TIMEOUT_MS) };
        if wait_res != 0 {
            unsafe {
                let _ = TerminateProcess(pi.hProcess.0, 1);
                let _ = WaitForSingleObject(pi.hProcess.0, 100);
            }
            unsafe {
                let _ = CloseHandle(pi.hThread);
                let _ = CloseHandle(pi.hProcess);
            }
            let _ = std::fs::remove_file(&tmp_path);
            return String::new();
        }

        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }

        let bytes = std::fs::read(&tmp_path).unwrap_or_default();
        let _ = std::fs::remove_file(&tmp_path);
        decode_dopus_xml_bytes(&bytes)
    }
}
