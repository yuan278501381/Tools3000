//! 现代文件管理器活动目录探测子模块：OneCommander `CurrentPathGet`、RustyFiles 多通道与
//! Directory Opus Win32 聚焦分栏 / UIA 面包屑组装。
//!
//! 1:1 对齐 `main:src/core/utils/RustyFilesFolderHelper.h` 与 `ActiveFolderDetector.cpp:857-1090`。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text};
use crate::tracker::SafePathProber;

const RUSTYFILES_MAX_SESSION_FILE_BYTES: u64 = 2 * 1024 * 1024;
const RUSTYFILES_MAX_SCANNED_FILES: usize = 24;
const RUSTYFILES_MAX_CACHE_ENTRIES: usize = 64;

fn normalize_dir_candidate(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .filter(|&c| {
            c != '\u{FEFF}'
                && c != '\u{200E}'
                && c != '\u{200F}'
                && !('\u{202A}'..='\u{202E}').contains(&c)
                && !('\u{2066}'..='\u{2069}').contains(&c)
        })
        .collect();
    s = s.trim().trim_matches('"').trim().to_string();
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("file:///") {
        s = decode_percent_uri(&s[8..]);
    } else if lower.starts_with("file://") {
        s = format!(r"\\{}", decode_percent_uri(&s[7..]));
    }
    s = s.replace('/', "\\");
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
    let is_drive = s.len() >= 3
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.as_bytes()[1] == b':'
        && s.as_bytes()[2] == b'\\';
    let is_unc = s.len() >= 5 && s.starts_with(r"\\") && !s.starts_with(r"\\\");
    if !is_drive && !is_unc {
        return String::new();
    }
    if is_drive {
        let mut chars: Vec<char> = s.chars().collect();
        chars[0] = chars[0].to_ascii_uppercase();
        s = chars.into_iter().collect();
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
    } else {
        while s.len() > 2 && s.ends_with('\\') {
            s.pop();
        }
        if !s[2..].contains('\\') {
            return String::new();
        }
    }
    if s.chars()
        .any(|c| (c as u32) < 32 || matches!(c, '"' | '*' | '?' | '<' | '>' | '|'))
    {
        return String::new();
    }
    s
}

fn decode_percent_uri(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_drive_root_from_token(token: &str) -> Option<String> {
    let bytes = token.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i].is_ascii_alphabetic() && bytes[i + 1] == b':' {
            let prev_ok = i == 0 || matches!(bytes[i - 1], b'(' | b'[' | b' ' | b'\t');
            let next_ok = i + 2 == bytes.len()
                || matches!(bytes[i + 2], b'\\' | b'/' | b')' | b']' | b' ' | b'\t');
            if prev_ok && next_ok {
                return Some(format!("{}:\\", (bytes[i] as char).to_ascii_uppercase()));
            }
        }
    }
    None
}

/// 从面包屑片段序列智能组装完整本地目录路径（供 DOpus / RustyFiles / 现代 UIA 复用，100% 离线可测）。
pub fn assemble_path_from_breadcrumb_tokens<F>(tokens: &[String], mut dir_exists: F) -> Option<String>
where
    F: FnMut(&str) -> bool,
{
    if tokens.is_empty() {
        return None;
    }
    // 1. 若有任意单个 token 本身就是合法完整目录路径，优先取最深的有效目录
    let mut best_full: Option<String> = None;
    for tok in tokens {
        let norm = normalize_dir_candidate(tok);
        if !norm.is_empty()
            && dir_exists(&norm)
            && best_full
                .as_ref()
                .is_none_or(|prev| norm.len() > prev.len())
        {
            best_full = Some(norm);
        }
    }
    if best_full.is_some() {
        return best_full;
    }

    // 2. 按盘符根起点依次逐段拼接并校验存在性
    for (start_idx, tok) in tokens.iter().enumerate() {
        let Some(root) = extract_drive_root_from_token(tok) else {
            continue;
        };
        if !dir_exists(&root) {
            continue;
        }
        let mut current = root;
        for seg_raw in tokens.iter().skip(start_idx + 1) {
            let seg = seg_raw
                .trim()
                .trim_matches(|c| matches!(c, '\\' | '/' | '>' | '\u{203A}' | '"'));
            if seg.is_empty()
                || seg.len() > 240
                || seg == "."
                || seg == ".."
                || seg.contains(['\\', '/', ':', '*', '?', '<', '>', '|'])
            {
                continue;
            }
            let next = Path::new(&current).join(seg);
            let next_str = normalize_dir_candidate(&next.to_string_lossy());
            if !next_str.is_empty() && dir_exists(&next_str) {
                current = next_str;
            }
        }
        return Some(current);
    }
    None
}

fn split_title_segments(s: &str) -> Vec<&str> {
    let mut parts = vec![s];
    for delim in [" - ", " | ", " — ", " · "] {
        let mut next = Vec::with_capacity(parts.len());
        for chunk in parts {
            next.extend(chunk.split(delim));
        }
        parts = next;
    }
    parts
}

/// 从 RustyFiles 窗口标题中提取完整目录路径（支持盘符、UNC、`file:///`、`D:sub\dir`、`~/sub` 与盘符根）。
pub fn extract_rustyfiles_dir_from_title(
    title: &str,
    user_home_override: Option<&str>,
) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = extract_directory_from_file_manager_text(FileManagerKind::ModernThirdParty, trimmed);
    if !direct.is_empty() {
        let norm = normalize_dir_candidate(&direct);
        if !norm.is_empty() {
            return Some(norm);
        }
    }

    // file:/// URI
    let lower = trimmed.to_ascii_lowercase();
    if let Some(idx) = lower.find("file:///") {
        let tail = &trimmed[idx..];
        let seg = split_title_segments(tail)
            .into_iter()
            .next()
            .unwrap_or(tail)
            .trim_end_matches([')', ']', '"']);
        let norm = normalize_dir_candidate(seg);
        if !norm.is_empty() {
            return Some(norm);
        }
    }

    // 用户主目录 ~/ 或 ~\
    if let Some(idx) = trimmed.find("~/").or_else(|| trimmed.find("~\\")) {
        let home = user_home_override
            .map(str::to_string)
            .or_else(|| std::env::var("USERPROFILE").ok())
            .unwrap_or_default();
        let home_norm = normalize_dir_candidate(&home);
        if !home_norm.is_empty() {
            let tail = &trimmed[idx + 2..];
            let rel = split_title_segments(tail)
                .into_iter()
                .next()
                .unwrap_or(tail)
                .trim_end_matches([')', ']', '"']);
            let joined = Path::new(&home_norm).join(rel.replace('/', "\\"));
            let norm = normalize_dir_candidate(&joined.to_string_lossy());
            if !norm.is_empty() {
                return Some(norm);
            }
        }
    }

    // 独立盘符根（如 "Local Disk (D:) - RustyFiles"）
    for seg in split_title_segments(trimmed) {
        if let Some(root) = extract_drive_root_from_token(seg) {
            return Some(root);
        }
    }
    None
}

fn extract_title_leaf_hint(title: &str) -> String {
    let first = split_title_segments(title)
        .into_iter()
        .next()
        .unwrap_or(title)
        .trim();
    if first.eq_ignore_ascii_case("rustyfiles")
        || first.eq_ignore_ascii_case("directory opus")
        || first.is_empty()
    {
        return String::new();
    }
    first.to_string()
}

fn path_matches_leaf_hint(dir: &str, hint: &str) -> bool {
    if hint.is_empty() {
        return false;
    }
    if dir.len() == 3 && dir.as_bytes()[1] == b':' {
        return hint.to_ascii_uppercase().contains(&dir[..2]);
    }
    Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|leaf| leaf.eq_ignore_ascii_case(hint))
}

#[derive(Clone, Default)]
struct CachedSessionFile {
    mtime_ns: u128,
    size: u64,
    active_path: String,
    candidates: Vec<String>,
}

static RUSTYFILES_SESSION_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedSessionFile>>> =
    OnceLock::new();

fn collect_paths_from_json_value(v: &Value, depth: usize, active: &mut String, out: &mut Vec<String>) {
    if depth > 10 || out.len() >= 64 {
        return;
    }
    match v {
        Value::String(s) => {
            let norm = normalize_dir_candidate(s);
            if !norm.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                out.push(norm);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter().take(64) {
                collect_paths_from_json_value(item, depth + 1, active, out);
            }
        }
        Value::Object(map) => {
            for key in ["active_path", "activePath", "current_path", "currentPath", "last_path", "lastPath"] {
                if active.is_empty()
                    && let Some(s) = map.get(key).and_then(Value::as_str)
                {
                    let norm = normalize_dir_candidate(s);
                    if !norm.is_empty() {
                        *active = norm;
                    }
                }
            }
            for (_, val) in map {
                collect_paths_from_json_value(val, depth + 1, active, out);
            }
        }
        _ => {}
    }
}

fn parse_rustyfiles_session_text(content: &str, is_json: bool) -> (String, Vec<String>) {
    let mut active = String::new();
    let mut candidates = Vec::new();
    if is_json && let Ok(doc) = serde_json::from_str::<Value>(content) {
        collect_paths_from_json_value(&doc, 0, &mut active, &mut candidates);
        return (active, candidates);
    }
    // 轻量 TOML / 通用文本路径扫描
    for line in content.lines().take(2048) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let is_active_key = trimmed.starts_with("active_path")
            || trimmed.starts_with("current_path")
            || trimmed.starts_with("last_path")
            || trimmed.starts_with("last_dir");
        for part in trimmed.split('"') {
            let unescaped = part.replace("\\\\", "\\");
            let norm = normalize_dir_candidate(&unescaped);
            if norm.is_empty() {
                continue;
            }
            if is_active_key && active.is_empty() {
                active = norm.clone();
            }
            if !candidates.iter().any(|x| x.eq_ignore_ascii_case(&norm)) && candidates.len() < 64 {
                candidates.push(norm);
            }
        }
    }
    (active, candidates)
}

/// 通道 2：读取 RustyFiles 会话/配置文件（带 `(mtime, size)` 缓存）并结合标题消歧。
pub fn query_rustyfiles_session_folder(
    window_title: &str,
    prober: &dyn SafePathProber,
) -> Option<String> {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(custom) = std::env::var("RUSTYFILES_CONFIG_DIR")
        && !custom.trim().is_empty()
    {
        search_dirs.push(PathBuf::from(custom.trim()));
    }
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.is_empty()
    {
        search_dirs.push(PathBuf::from(&appdata).join("rustyfiles"));
        search_dirs.push(PathBuf::from(&appdata).join("RustyFiles"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.is_empty()
    {
        search_dirs.push(PathBuf::from(&local).join("rustyfiles"));
        search_dirs.push(PathBuf::from(&local).join("RustyFiles"));
    }

    let mut files: Vec<(u128, PathBuf)> = Vec::new();
    for dir in search_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            if files.len() >= RUSTYFILES_MAX_SCANNED_FILES {
                break;
            }
            let p = entry.path();
            let ext_ok = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                e.eq_ignore_ascii_case("json") || e.eq_ignore_ascii_case("toml")
            });
            if !ext_ok {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > RUSTYFILES_MAX_SESSION_FILE_BYTES
            {
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            files.push((mtime, p));
        }
    }
    if files.is_empty() {
        return None;
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));

    let cache_lock = RUSTYFILES_SESSION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let title_hint = extract_title_leaf_hint(window_title);
    let mut fallback_active: Option<String> = None;

    for (mtime_ns, path) in files {
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let parsed = {
            let cached = cache_lock
                .lock()
                .ok()
                .and_then(|g| g.get(&path).cloned())
                .filter(|c| c.mtime_ns == mtime_ns && c.size == size);
            if let Some(hit) = cached {
                hit
            } else {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let is_json = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                let (active_path, candidates) = parse_rustyfiles_session_text(&text, is_json);
                let item = CachedSessionFile {
                    mtime_ns,
                    size,
                    active_path,
                    candidates,
                };
                if let Ok(mut g) = cache_lock.lock() {
                    if g.len() >= RUSTYFILES_MAX_CACHE_ENTRIES {
                        g.clear();
                    }
                    g.insert(path.clone(), item.clone());
                }
                item
            }
        };

        // 若窗口标题携带末级文件夹名，优先用标题做多标签精准消歧
        if !title_hint.is_empty() {
            for cand in &parsed.candidates {
                if path_matches_leaf_hint(cand, &title_hint)
                    && prober.probe(cand, false).is_accessible_directory()
                {
                    return Some(cand.clone());
                }
            }
        }
        if fallback_active.is_none()
            && !parsed.active_path.is_empty()
            && prober.probe(&parsed.active_path, false).is_accessible_directory()
        {
            fallback_active = Some(parsed.active_path.clone());
        }
    }
    fallback_active
}

#[cfg(windows)]
pub(crate) mod win32_modern {
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId, UIA_ComboBoxControlTypeId,
        UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_TextControlTypeId,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GUITHREADINFO, GetGUIThreadInfo, GetPropW, GetWindowRect,
        GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    };
    use windows::core::{BOOL, BSTR, PCWSTR};

    use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text};
    use crate::tracker::SafePathProber;

    use super::super::win32_shared::{
        get_class_name, is_directory_valid_safe, read_window_text_bounded, to_wide_nul,
    };
    use super::{
        assemble_path_from_breadcrumb_tokens, extract_rustyfiles_dir_from_title,
        extract_title_leaf_hint, normalize_dir_candidate, path_matches_leaf_hint,
        query_rustyfiles_session_folder,
    };

    const MAX_EXTENDED_UIA_ELEMENTS: i32 = 48;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalGetAtomNameW(natom: u16, lpbuffer: *mut u16, nsize: i32) -> u32;
    }

    /// 扩展有界 UIA 目录探测（支持 `Edit`/`ComboBox`/`Text`/`Button` 与面包屑片段组装）。
    pub(crate) fn extract_folder_via_extended_uia(
        root_hwnd: HWND,
        kind: FileManagerKind,
        prober: &dyn SafePathProber,
    ) -> String {
        let Ok(uia) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        }) else {
            return String::new();
        };
        let Ok(root) = (unsafe { uia.ElementFromHandle(root_hwnd) }) else {
            return String::new();
        };

        let make_ct_cond = |ct: i32| {
            let var = VARIANT::from(ct);
            unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &var) }.ok()
        };
        let conds = [
            make_ct_cond(UIA_EditControlTypeId.0),
            make_ct_cond(UIA_ComboBoxControlTypeId.0),
            make_ct_cond(UIA_TextControlTypeId.0),
            make_ct_cond(UIA_ButtonControlTypeId.0),
        ];
        let Ok(or_cond) = (unsafe { uia.CreateOrConditionFromNativeArray(&conds) }) else {
            return String::new();
        };
        let Ok(elems) = (unsafe { root.FindAll(TreeScope_Descendants, &or_cond) }) else {
            return String::new();
        };
        let count = unsafe { elems.Length() }
            .unwrap_or(0)
            .min(MAX_EXTENDED_UIA_ELEMENTS);

        let mut breadcrumb_tokens: Vec<String> = Vec::new();
        for i in 0..count {
            let Ok(el) = (unsafe { elems.GetElement(i) }) else {
                continue;
            };
            if let Ok(vp) =
                (unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) })
                && let Ok(val) = (unsafe { vp.CurrentValue() })
            {
                let s = String::from_utf16_lossy(&val);
                let dir = extract_directory_from_file_manager_text(kind, &s);
                if !dir.is_empty() && is_directory_valid_safe(&dir, prober) {
                    return dir;
                }
                let trimmed = s.trim();
                if !trimmed.is_empty() && trimmed.len() <= 260 {
                    breadcrumb_tokens.push(trimmed.to_string());
                }
            }
            if let Ok(name_bstr) = unsafe { el.CurrentName() } {
                let name = String::from_utf16_lossy(&name_bstr);
                let dir = extract_directory_from_file_manager_text(kind, &name);
                if !dir.is_empty() && is_directory_valid_safe(&dir, prober) {
                    return dir;
                }
                let trimmed = name.trim();
                if !trimmed.is_empty() && trimmed.len() <= 260 {
                    breadcrumb_tokens.push(trimmed.to_string());
                }
            }
        }

        assemble_path_from_breadcrumb_tokens(&breadcrumb_tokens, |cand| {
            is_directory_valid_safe(cand, prober)
        })
        .unwrap_or_default()
    }

    /// OneCommander 专属探测：优先查 `AutomationId="CurrentPathGet"`，失败回退标题与扩展 UIA。
    pub(crate) fn query_one_commander_folder_win32(
        top_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> String {
        if let Ok(uia) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        }) && let Ok(root) = (unsafe { uia.ElementFromHandle(top_hwnd) })
        {
            let aid_var = VARIANT::from(BSTR::from("CurrentPathGet"));
            if let Ok(cond) =
                (unsafe { uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &aid_var) })
                && let Ok(el) = (unsafe { root.FindFirst(TreeScope_Descendants, &cond) })
            {
                if let Ok(name_bstr) = unsafe { el.CurrentName() } {
                    let dir = extract_directory_from_file_manager_text(
                        FileManagerKind::OneCommander,
                        &String::from_utf16_lossy(&name_bstr),
                    );
                    if !dir.is_empty() && is_directory_valid_safe(&dir, prober) {
                        return dir;
                    }
                }
                if let Ok(vp) = (unsafe {
                    el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                }) && let Ok(val) = (unsafe { vp.CurrentValue() })
                {
                    let dir = extract_directory_from_file_manager_text(
                        FileManagerKind::OneCommander,
                        &String::from_utf16_lossy(&val),
                    );
                    if !dir.is_empty() && is_directory_valid_safe(&dir, prober) {
                        return dir;
                    }
                }
            }
        }

        let title = read_window_text_bounded(top_hwnd, 520);
        let from_title =
            extract_directory_from_file_manager_text(FileManagerKind::OneCommander, &title);
        if !from_title.is_empty() && is_directory_valid_safe(&from_title, prober) {
            return from_title;
        }
        extract_folder_via_extended_uia(top_hwnd, FileManagerKind::OneCommander, prober)
    }

    fn query_rustyfiles_global_atom_prop(
        top_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> Option<String> {
        for prop_name in [
            "RustyFiles.ActiveFolderAtom",
            "Tools3000.ActiveFolderAtom",
            "ActiveFolderAtom",
        ] {
            let prop_w = to_wide_nul(prop_name);
            let raw = unsafe { GetPropW(top_hwnd, PCWSTR(prop_w.as_ptr())) };
            let atom_num = raw.0 as usize;
            if !(0xC000..=0xFFFF).contains(&atom_num) {
                continue;
            }
            let mut buf = [0u16; 520];
            let len = unsafe {
                GlobalGetAtomNameW(atom_num as u16, buf.as_mut_ptr(), buf.len() as i32)
            };
            if len == 0 {
                continue;
            }
            let text = String::from_utf16_lossy(&buf[..len as usize]);
            let norm = normalize_dir_candidate(&text);
            if !norm.is_empty() && is_directory_valid_safe(&norm, prober) {
                return Some(norm);
            }
        }
        None
    }

    /// RustyFiles 多通道活动目录探测：标题 -> 会话文件缓存+标题消歧 -> 扩展 UIA+面包屑 -> GlobalAtom。
    pub(crate) fn query_rustyfiles_folder_win32(
        top_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> String {
        let title = read_window_text_bounded(top_hwnd, 520);
        // 通道 1：标题完整路径
        if let Some(dir) = extract_rustyfiles_dir_from_title(&title, None)
            && is_directory_valid_safe(&dir, prober)
        {
            return dir;
        }
        // 通道 2：会话文件增量缓存 + 标题消歧
        if let Some(dir) = query_rustyfiles_session_folder(&title, prober) {
            return dir;
        }
        // 通道 3：扩展有界 UIA（含面包屑拼接）
        let from_uia =
            extract_folder_via_extended_uia(top_hwnd, FileManagerKind::ModernThirdParty, prober);
        if !from_uia.is_empty() {
            return from_uia;
        }
        // 通道 4：开放窗口 GlobalAtom 属性
        query_rustyfiles_global_atom_prop(top_hwnd, prober).unwrap_or_default()
    }

    /// Directory Opus Win32 控件（聚焦分栏水平重叠判定）+ 标题 + UIA 面包屑兜底。
    pub(crate) fn extract_dopus_fallback_folder_win32(
        top_hwnd: HWND,
        prober: &dyn SafePathProber,
    ) -> String {
        let mut focus_rect = RECT::default();
        let mut has_focus_rect = false;
        let tid = unsafe { GetWindowThreadProcessId(top_hwnd, None) };
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid != 0
            && unsafe { GetGUIThreadInfo(tid, &mut gti).is_ok() }
            && !gti.hwndFocus.0.is_null()
            && unsafe { IsWindow(Some(gti.hwndFocus)).as_bool() }
            && unsafe { GetWindowRect(gti.hwndFocus, &mut focus_rect).is_ok() }
        {
            has_focus_rect = true;
        }

        struct ScanCtx<'a> {
            has_focus_rect: bool,
            focus_rect: RECT,
            focused_preferred: String,
            preferred: String,
            fallback: String,
            focused_path_hints: Vec<HWND>,
            other_path_hints: Vec<HWND>,
            prober: &'a dyn SafePathProber,
        }

        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut ScanCtx<'_>) };
            if !unsafe { IsWindowVisible(child).as_bool() } {
                return BOOL(1);
            }
            let cls = get_class_name(child);
            let lower = cls.to_ascii_lowercase();
            let is_pref = lower.starts_with("dopus.path") || lower == "dopus.breadcrumbs";
            if !is_pref && cls != "Edit" {
                return BOOL(1);
            }
            let mut matches_focus_pane = false;
            if is_pref && c.has_focus_rect {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(child, &mut rc).is_ok() } {
                    let overlap_x = rc.right.min(c.focus_rect.right) - rc.left.max(c.focus_rect.left);
                    matches_focus_pane = overlap_x > 20;
                }
            }
            if is_pref {
                if matches_focus_pane {
                    if c.focused_path_hints.len() < 4 {
                        c.focused_path_hints.push(child);
                    }
                } else if c.other_path_hints.len() < 4 {
                    c.other_path_hints.push(child);
                }
            }

            let raw = read_window_text_bounded(child, 520);
            let extracted =
                extract_directory_from_file_manager_text(FileManagerKind::DirectoryOpus, &raw);
            if !extracted.is_empty() && is_directory_valid_safe(&extracted, c.prober) {
                if is_pref {
                    if matches_focus_pane && c.focused_preferred.is_empty() {
                        c.focused_preferred = extracted;
                        return BOOL(0);
                    }
                    if c.preferred.is_empty() {
                        c.preferred = extracted;
                        if !c.has_focus_rect {
                            return BOOL(0);
                        }
                    }
                } else if c.fallback.is_empty() {
                    c.fallback = extracted;
                }
            }
            BOOL(1)
        }

        let mut ctx = ScanCtx {
            has_focus_rect,
            focus_rect,
            focused_preferred: String::new(),
            preferred: String::new(),
            fallback: String::new(),
            focused_path_hints: Vec::new(),
            other_path_hints: Vec::new(),
            prober,
        };
        unsafe {
            let _ = EnumChildWindows(Some(top_hwnd), Some(cb), LPARAM(&mut ctx as *mut _ as isize));
        }

        let title = read_window_text_bounded(top_hwnd, 520);
        let title_hint = extract_title_leaf_hint(&title);
        let chosen = if !ctx.focused_preferred.is_empty() {
            ctx.focused_preferred
        } else if !ctx.preferred.is_empty() {
            ctx.preferred
        } else {
            ctx.fallback
        };

        let mut deferred_drive_root = String::new();
        if !chosen.is_empty() {
            let is_drive_root = chosen.len() == 3 && chosen.as_bytes()[1] == b':';
            if is_drive_root
                && !title_hint.is_empty()
                && !path_matches_leaf_hint(&chosen, &title_hint)
            {
                deferred_drive_root = chosen;
            } else {
                return chosen;
            }
        }

        let from_title =
            extract_directory_from_file_manager_text(FileManagerKind::DirectoryOpus, &title);
        if !from_title.is_empty() && is_directory_valid_safe(&from_title, prober) {
            return from_title;
        }

        // 优先对路径栏/面包屑控件做聚焦分栏 UIA 探测，再回退顶层窗 UIA
        for hint_hwnd in ctx
            .focused_path_hints
            .into_iter()
            .chain(ctx.other_path_hints)
        {
            let dir =
                extract_folder_via_extended_uia(hint_hwnd, FileManagerKind::DirectoryOpus, prober);
            if !dir.is_empty() {
                return dir;
            }
        }
        let from_top_uia =
            extract_folder_via_extended_uia(top_hwnd, FileManagerKind::DirectoryOpus, prober);
        if !from_top_uia.is_empty() {
            return from_top_uia;
        }

        deferred_drive_root
    }
}
