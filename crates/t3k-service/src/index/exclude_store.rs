//! 路径排除匹配器、排除卷配置持久化 (`index_policy.json`)、安全弹出注册表与 Partial-Ready 裁决。

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};
use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows::core::PCWSTR;

use crate::index::store::{
    RawNameRef, ascii_contains_ignore_case, wide_contains_ascii_ignore_case,
    wide_contains_ignore_case,
};
use crate::index::volume_mount::{
    is_drive_letter_volume_key, normalize_exclude_volume_token, to_upper_ascii_drive,
};
use crate::win_utils::{path_to_wide_null, fold_path_char_lower};

/// 预编译单段排除模式（热路径零堆分配：纯 ASCII 走字节直扫，含非 ASCII 走 UTF-16 直扫）。
#[derive(Debug, Clone)]
struct CompiledSingleSegment {
    ascii_lower: Option<Vec<u8>>,
    wide_lower: Vec<u16>,
}

/// 统一多路径/目录段边界精确排除匹配器（100% 对齐 `PathExclusionMatcher.h`）。
#[derive(Debug, Clone, Default)]
pub struct PathExclusionMatcher {
    absolute_prefixes: Vec<String>,
    relative_path_patterns: Vec<String>,
    single_segment_patterns: Vec<String>,
    compiled_single_segments: Vec<CompiledSingleSegment>,
    file_extension_suffixes: Vec<String>,
    file_extension_ascii: Vec<Option<Vec<u8>>>,
    file_extension_wide: Vec<Vec<u16>>,
    file_wildcard_patterns: Vec<String>,
    exact_file_names: Vec<String>,
    exact_file_ascii: Vec<Option<Vec<u8>>>,
    exact_file_wide: Vec<Vec<u16>>,
}

impl PathExclusionMatcher {
    pub fn compile(raw_patterns: &[String]) -> Self {
        let mut matcher = Self::default();
        for raw in raw_patterns {
            let mut norm = normalize_pattern(raw);
            if norm.is_empty() {
                continue;
            }
            let mut file_only = false;
            if let Some(rest) = norm.strip_prefix("file:") {
                file_only = true;
                norm = rest.trim_start().to_string();
                if norm.is_empty() {
                    continue;
                }
            }

            let has_colon = norm.contains(':');
            let has_slash = norm.contains('\\');
            let has_wildcard = norm.contains('*') || norm.contains('?');

            if !file_only && has_colon && norm.len() >= 2 && norm.as_bytes()[1] == b':' {
                if norm.len() == 2 {
                    norm.push('\\');
                }
                push_unique(&mut matcher.absolute_prefixes, norm);
            } else if !file_only && has_slash {
                let trimmed = norm.trim_matches('\\').to_string();
                if !trimmed.is_empty() {
                    push_unique(&mut matcher.relative_path_patterns, trimmed);
                }
            } else if has_wildcard {
                if !has_slash
                    && norm.starts_with("*.")
                    && norm.len() >= 3
                    && !norm[2..].contains(['*', '?'])
                {
                    push_unique(&mut matcher.file_extension_suffixes, norm[1..].to_string());
                } else if !has_slash {
                    push_unique(&mut matcher.file_wildcard_patterns, norm);
                }
            } else if file_only {
                if !has_slash {
                    push_unique(&mut matcher.exact_file_names, norm);
                }
            } else {
                push_unique(&mut matcher.single_segment_patterns, norm);
            }
        }
        // 预编译零分配字节/UTF-16 匹配表（热扫描 356 万条 0 次堆分配）
        for seg in &matcher.single_segment_patterns {
            matcher.compiled_single_segments.push(CompiledSingleSegment {
                ascii_lower: if seg.is_ascii() {
                    Some(seg.as_bytes().to_vec())
                } else {
                    None
                },
                wide_lower: seg.encode_utf16().collect(),
            });
        }
        for ext in &matcher.file_extension_suffixes {
            matcher.file_extension_ascii.push(if ext.is_ascii() {
                Some(ext.as_bytes().to_vec())
            } else {
                None
            });
            matcher.file_extension_wide.push(ext.encode_utf16().collect());
        }
        for exact in &matcher.exact_file_names {
            matcher.exact_file_ascii.push(if exact.is_ascii() {
                Some(exact.as_bytes().to_vec())
            } else {
                None
            });
            matcher.exact_file_wide.push(exact.encode_utf16().collect());
        }
        matcher
    }

    pub fn is_empty(&self) -> bool {
        self.absolute_prefixes.is_empty()
            && self.relative_path_patterns.is_empty()
            && self.single_segment_patterns.is_empty()
            && self.file_extension_suffixes.is_empty()
            && self.file_wildcard_patterns.is_empty()
            && self.exact_file_names.is_empty()
    }

    pub fn has_only_single_segment_patterns(&self) -> bool {
        self.absolute_prefixes.is_empty() && self.relative_path_patterns.is_empty()
    }

    /// 是否存在目录级单段排除规则（决定是否需要对父目录链执行祖先排除预筛）。
    #[inline]
    pub fn has_single_segment_patterns(&self) -> bool {
        !self.compiled_single_segments.is_empty()
    }

    /// 零堆分配检查原始名称切片（ASCII `&[u8]` 或宽字符 `&[u16]`）是否命中单段目录/文件名排除规则。
    pub fn matches_raw_single_segment(
        &self,
        raw_name: RawNameRef<'_>,
        is_directory: bool,
        scratch_utf8: &mut String,
    ) -> bool {
        if raw_name.is_empty() {
            return false;
        }
        match raw_name {
            RawNameRef::Ascii(bytes) => {
                for seg in &self.compiled_single_segments {
                    if let Some(ref ascii_pat) = seg.ascii_lower
                        && ascii_contains_ignore_case(bytes, ascii_pat)
                    {
                        return true;
                    }
                }
                if !is_directory && self.has_file_name_rules() {
                    for ext in &self.file_extension_ascii {
                        if let Some(ext_bytes) = ext
                            && raw_name.ends_with_ascii_ignore_case(ext_bytes)
                        {
                            return true;
                        }
                    }
                    for exact in &self.exact_file_ascii {
                        if let Some(exact_bytes) = exact
                            && raw_name.eq_ascii_ignore_case(exact_bytes)
                        {
                            return true;
                        }
                    }
                    if !self.file_wildcard_patterns.is_empty() {
                        scratch_utf8.clear();
                        for &b in bytes {
                            scratch_utf8.push((b.to_ascii_lowercase()) as char);
                        }
                        if self
                            .file_wildcard_patterns
                            .iter()
                            .any(|pat| wildcard_match_lower(scratch_utf8, pat))
                        {
                            return true;
                        }
                    }
                }
                false
            }
            RawNameRef::Wide(units) => {
                for seg in &self.compiled_single_segments {
                    if let Some(ref ascii_pat) = seg.ascii_lower {
                        if wide_contains_ascii_ignore_case(units, ascii_pat) {
                            return true;
                        }
                    } else if wide_contains_ignore_case(units, &seg.wide_lower) {
                        return true;
                    }
                }
                if !is_directory && self.has_file_name_rules() {
                    for (idx, ext_w) in self.file_extension_wide.iter().enumerate() {
                        if let Some(Some(ext_a)) = self.file_extension_ascii.get(idx) {
                            if raw_name.ends_with_ascii_ignore_case(ext_a) {
                                return true;
                            }
                        } else if units.len() >= ext_w.len()
                            && units[units.len() - ext_w.len()..]
                                .iter()
                                .zip(ext_w.iter())
                                .all(|(&a, &b)| {
                                    a == b || crate::index::store::fast_lower_u16(a) == b
                                })
                        {
                            return true;
                        }
                    }
                    for (idx, exact_w) in self.exact_file_wide.iter().enumerate() {
                        if let Some(Some(exact_a)) = self.exact_file_ascii.get(idx) {
                            if raw_name.eq_ascii_ignore_case(exact_a) {
                                return true;
                            }
                        } else if units.len() == exact_w.len()
                            && units.iter().zip(exact_w.iter()).all(|(&a, &b)| {
                                a == b || crate::index::store::fast_lower_u16(a) == b
                            })
                        {
                            return true;
                        }
                    }
                    if !self.file_wildcard_patterns.is_empty() {
                        scratch_utf8.clear();
                        for decoded in char::decode_utf16(units.iter().copied()) {
                            let ch = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
                            for lc in ch.to_lowercase() {
                                scratch_utf8.push(lc);
                            }
                        }
                        if self
                            .file_wildcard_patterns
                            .iter()
                            .any(|pat| wildcard_match_lower(scratch_utf8, pat))
                        {
                            return true;
                        }
                    }
                }
                false
            }
        }
    }

    /// 零堆分配仅检查单段目录名（用于祖先链递归剪枝）。
    #[inline]
    pub fn matches_raw_directory_segment(&self, raw_name: RawNameRef<'_>) -> bool {
        if raw_name.is_empty() || self.compiled_single_segments.is_empty() {
            return false;
        }
        match raw_name {
            RawNameRef::Ascii(bytes) => self.compiled_single_segments.iter().any(|seg| {
                seg.ascii_lower
                    .as_deref()
                    .is_some_and(|pat| ascii_contains_ignore_case(bytes, pat))
            }),
            RawNameRef::Wide(units) => self.compiled_single_segments.iter().any(|seg| {
                if let Some(ref ascii_pat) = seg.ascii_lower {
                    wide_contains_ascii_ignore_case(units, ascii_pat)
                } else {
                    wide_contains_ignore_case(units, &seg.wide_lower)
                }
            }),
        }
    }

    /// 检查已小写反斜杠化的完整路径是否被任一规则排除。
    pub fn matches_normalized_full_path(
        &self,
        lower_full_path: &str,
        check_single_segment: bool,
        is_directory: bool,
    ) -> bool {
        if lower_full_path.is_empty() {
            return false;
        }
        for abs_prefix in &self.absolute_prefixes {
            if matches_absolute_prefix(lower_full_path, abs_prefix) {
                return true;
            }
        }
        for rel_pat in &self.relative_path_patterns {
            if matches_relative_segment_boundary(lower_full_path, rel_pat) {
                return true;
            }
        }
        if check_single_segment {
            for seg_pat in &self.single_segment_patterns {
                if lower_full_path.contains(seg_pat.as_str()) {
                    return true;
                }
            }
            if !is_directory && self.has_file_name_rules() {
                let leaf = match lower_full_path.rfind('\\') {
                    Some(pos) => &lower_full_path[pos + 1..],
                    None => lower_full_path,
                };
                if self.matches_file_name_lower(leaf) {
                    return true;
                }
            }
        }
        false
    }

    /// 检查单段文件名或目录名（原始大小写）是否命中排除规则。
    pub fn matches_single_segment_name(&self, raw_name: &str, is_directory: bool) -> bool {
        if raw_name.is_empty() {
            return false;
        }
        let lower = raw_name.to_lowercase();
        for seg_pat in &self.single_segment_patterns {
            if lower.contains(seg_pat.as_str()) {
                return true;
            }
        }
        if !is_directory && self.has_file_name_rules() {
            return self.matches_file_name_lower(&lower);
        }
        false
    }

    fn has_file_name_rules(&self) -> bool {
        !self.file_extension_suffixes.is_empty()
            || !self.file_wildcard_patterns.is_empty()
            || !self.exact_file_names.is_empty()
    }

    fn matches_file_name_lower(&self, lower_name: &str) -> bool {
        if self.file_extension_suffixes.iter().any(|ext| lower_name.ends_with(ext.as_str())) {
            return true;
        }
        if self.exact_file_names.iter().any(|exact| lower_name == exact) {
            return true;
        }
        self.file_wildcard_patterns
            .iter()
            .any(|pat| wildcard_match_lower(lower_name, pat))
    }

    pub fn normalize_path_for_match(raw: &str) -> String {
        let mut s = String::with_capacity(raw.len());
        let mut prev_slash = false;
        for (idx, ch) in raw.chars().enumerate() {
            let mapped = fold_path_char_lower(ch);
            if mapped == '\\' {
                if prev_slash && idx > 1 {
                    continue;
                }
                prev_slash = true;
            } else {
                prev_slash = false;
            }
            s.push(mapped);
        }
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        s
    }
}

fn normalize_pattern(raw: &str) -> String {
    let mut trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed = &trimmed[1..trimmed.len() - 1];
    }
    PathExclusionMatcher::normalize_path_for_match(trimmed)
}

fn push_unique(vec: &mut Vec<String>, val: String) {
    if !vec.iter().any(|x| x == &val) {
        vec.push(val);
    }
}

fn matches_absolute_prefix(lower_full_path: &str, abs_prefix: &str) -> bool {
    if !lower_full_path.starts_with(abs_prefix) {
        return false;
    }
    if abs_prefix.ends_with('\\') {
        return true;
    }
    lower_full_path.len() == abs_prefix.len()
        || lower_full_path.as_bytes().get(abs_prefix.len()) == Some(&b'\\')
}

fn matches_relative_segment_boundary(lower_full_path: &str, rel_pat: &str) -> bool {
    if rel_pat.is_empty() || lower_full_path.len() < rel_pat.len() {
        return false;
    }
    let bytes = lower_full_path.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = lower_full_path[start..].find(rel_pat) {
        let pos = start + rel;
        let left_ok = pos == 0 || bytes[pos - 1] == b'\\';
        let after = pos + rel_pat.len();
        let right_ok = after == bytes.len() || bytes[after] == b'\\';
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// O(N+M) 双指针通配符匹配（免疫 ReDoS）。
pub fn wildcard_match_lower(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut match_ti = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            match_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 驱动器盘符与排除卷令牌解析工具。
pub fn parse_drive_token(raw: &str) -> Option<char> {
    let s = raw.trim();
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    let drv = to_upper_ascii_drive(b[0] as char)?;
    if b.len() >= 2 && !matches!(b[1], b':' | b'\\' | b'/') {
        return None;
    }
    Some(drv)
}

pub fn normalize_drive_json(val: &Value) -> Vec<char> {
    let mut seen = [false; 26];
    match val {
        Value::String(s) => {
            for tok in s.split([',', ';', ' ', '\t', '\r', '\n']) {
                if let Some(d) = parse_drive_token(tok) {
                    seen[(d as u8 - b'A') as usize] = true;
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str()
                    && let Some(d) = parse_drive_token(s)
                {
                    seen[(d as u8 - b'A') as usize] = true;
                }
            }
        }
        _ => {}
    }
    (0..26u8)
        .filter(|&i| seen[i as usize])
        .map(|i| (b'A' + i) as char)
        .collect()
}

pub fn normalize_volume_tokens_json(val: &Value) -> Vec<String> {
    let mut drives = BTreeSet::new();
    let mut mounts = BTreeSet::new();
    let mut push_tok = |raw: &str| {
        if let Some(norm) = normalize_exclude_volume_token(raw) {
            if is_drive_letter_volume_key(&norm) {
                drives.insert(norm);
            } else {
                mounts.insert(norm);
            }
        }
    };
    match val {
        Value::String(s) => {
            for tok in s.split([',', ';', '\r', '\n']) {
                push_tok(tok);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    push_tok(s);
                }
            }
        }
        _ => {}
    }
    let mut out = Vec::with_capacity(drives.len() + mounts.len());
    out.extend(drives);
    out.extend(mounts);
    out
}

/// 线程安全、原子落盘的排除卷配置仓 (`index_policy.json`)。
#[derive(Debug, Default)]
pub struct IndexExcludeStore {
    inner: Mutex<ExcludeState>,
}

#[derive(Debug, Default)]
struct ExcludeState {
    policy_path: Option<PathBuf>,
    excluded_drive_mask: u32,
    excluded_mounts: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ExcludeUpdateDiff {
    pub current_drives: Vec<char>,
    pub added_drives: Vec<char>,
    pub removed_drives: Vec<char>,
    pub current_keys: Vec<String>,
    pub added_keys: Vec<String>,
    pub removed_keys: Vec<String>,
    pub persisted: bool,
}

impl IndexExcludeStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolve_policy_path(db_path: &Path) -> Option<PathBuf> {
        if db_path.as_os_str().is_empty() {
            return None;
        }
        let dir = if db_path.file_name().is_some() {
            db_path.parent()?
        } else {
            db_path
        };
        if dir.as_os_str().is_empty() {
            None
        } else {
            Some(dir.join("index_policy.json"))
        }
    }

    pub fn init_and_load(&self, db_path: &Path) -> bool {
        let policy_path = Self::resolve_policy_path(db_path);
        let loaded = policy_path
            .as_deref()
            .map(Self::load_keys_from_file)
            .unwrap_or_default();

        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.policy_path = policy_path;
        st.excluded_drive_mask = 0;
        st.excluded_mounts.clear();
        for key in loaded {
            if is_drive_letter_volume_key(&key) {
                let idx = (key.as_bytes()[0].to_ascii_uppercase() - b'A') as u32;
                st.excluded_drive_mask |= 1u32 << idx;
            } else if !key.is_empty() {
                st.excluded_mounts.insert(key);
            }
        }
        st.policy_path.is_some()
    }

    pub fn is_excluded_drive(&self, drive: char) -> bool {
        let Some(up) = to_upper_ascii_drive(drive) else {
            return false;
        };
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (st.excluded_drive_mask & (1u32 << (up as u8 - b'A'))) != 0
    }

    pub fn is_excluded_volume(&self, volume_key: &str, drive_letter: Option<char>) -> bool {
        if let Some(d) = drive_letter
            && self.is_excluded_drive(d)
        {
            return true;
        }
        let Some(norm) = normalize_exclude_volume_token(volume_key) else {
            return false;
        };
        if is_drive_letter_volume_key(&norm) {
            return self.is_excluded_drive(norm.as_bytes()[0] as char);
        }
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.excluded_mounts.contains(&norm)
    }

    pub fn excluded_volume_keys(&self) -> Vec<String> {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_ordered_keys(st.excluded_drive_mask, &st.excluded_mounts)
    }

    pub fn update_volume_keys(&self, requested_tokens: &[String]) -> ExcludeUpdateDiff {
        let mut next_mask = 0u32;
        let mut next_mounts = BTreeSet::new();
        for tok in requested_tokens {
            if let Some(norm) = normalize_exclude_volume_token(tok) {
                if is_drive_letter_volume_key(&norm) {
                    let idx = (norm.as_bytes()[0].to_ascii_uppercase() - b'A') as u32;
                    next_mask |= 1u32 << idx;
                } else {
                    next_mounts.insert(norm);
                }
            }
        }

        let (diff_base, path_copy, changed, next_mount_vec) = {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let prev_mask = st.excluded_drive_mask;
            let prev_mounts = st.excluded_mounts.clone();
            let changed = next_mask != prev_mask || next_mounts != prev_mounts;
            st.excluded_drive_mask = next_mask;
            st.excluded_mounts = next_mounts.clone();

            let current_drives = drives_from_mask(next_mask);
            let added_drives = drives_from_mask(next_mask & !prev_mask);
            let removed_drives = drives_from_mask(prev_mask & !next_mask);
            let current_keys = build_ordered_keys(next_mask, &st.excluded_mounts);
            let mut added_keys: Vec<String> = added_drives.iter().map(|d| d.to_string()).collect();
            for m in &st.excluded_mounts {
                if !prev_mounts.contains(m) {
                    added_keys.push(m.clone());
                }
            }
            let mut removed_keys: Vec<String> =
                removed_drives.iter().map(|d| d.to_string()).collect();
            for m in &prev_mounts {
                if !st.excluded_mounts.contains(m) {
                    removed_keys.push(m.clone());
                }
            }

            let diff = ExcludeUpdateDiff {
                current_drives,
                added_drives,
                removed_drives,
                current_keys,
                added_keys,
                removed_keys,
                persisted: false,
            };
            (
                diff,
                st.policy_path.clone(),
                changed,
                next_mounts.into_iter().collect::<Vec<_>>(),
            )
        };

        let mut diff = diff_base;
        if let Some(path) = path_copy {
            if changed || !path.is_file() {
                diff.persisted = save_policy_atomic(&path, &diff.current_drives, &next_mount_vec);
            } else {
                diff.persisted = true;
            }
        }
        diff
    }

    pub fn load_keys_from_file(path: &Path) -> Vec<String> {
        let Ok(raw) = fs::read_to_string(path) else {
            return Vec::new();
        };
        let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
            return Vec::new();
        };
        let Some(obj) = doc.as_object() else {
            return Vec::new();
        };
        let mut combined = Vec::new();
        if let Some(v) = obj.get("excludeDrives") {
            combined.extend(normalize_volume_tokens_json(v));
        }
        if let Some(v) = obj.get("excludeVolumes") {
            combined.extend(normalize_volume_tokens_json(v));
        }
        normalize_volume_tokens_json(&Value::Array(
            combined.into_iter().map(Value::String).collect(),
        ))
    }
}

fn drives_from_mask(mask: u32) -> Vec<char> {
    (0..26u8)
        .filter(|&i| (mask & (1u32 << i)) != 0)
        .map(|i| (b'A' + i) as char)
        .collect()
}

fn build_ordered_keys(mask: u32, mounts: &BTreeSet<String>) -> Vec<String> {
    let mut out: Vec<String> = drives_from_mask(mask)
        .into_iter()
        .map(|d| d.to_string())
        .collect();
    out.extend(mounts.iter().cloned());
    out
}

fn save_policy_atomic(path: &Path, drives: &[char], mounts: &[String]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let drive_arr: Vec<Value> = drives.iter().map(|d| Value::String(d.to_string())).collect();
    let mut doc = json!({
        "version": 1,
        "excludeDrives": drive_arr,
    });
    if !mounts.is_empty() {
        doc["excludeVolumes"] = Value::Array(mounts.iter().cloned().map(Value::String).collect());
    }
    let payload = format!("{}\n", serde_json::to_string_pretty(&doc).unwrap_or_default());
    let pid = std::process::id();
    let tmp_name = format!(
        "{}.tmp.{pid}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("index_policy.json")
    );
    let tmp_path = path.with_file_name(tmp_name);
    let write_ok = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(payload.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })()
    .is_ok();
    if !write_ok {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    let wide_tmp = path_to_wide_null(&tmp_path);
    let wide_dst = path_to_wide_null(path);
    // SAFETY: wide_tmp / wide_dst 以 NUL 结尾。
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    true
}

/// 卷级独立就绪裁决（Partial-Ready，好盘立即可搜，坏盘绝不连坐）。
#[derive(Debug, Clone)]
pub struct VolumeReadinessInfo {
    pub drive_letter: Option<char>,
    pub ready: bool,
    pub host_drive_letter: Option<char>,
    pub volume_key: String,
}

#[derive(Debug, Clone, Default)]
pub struct PartialQueryReadiness {
    pub allow_query: bool,
    pub partial_index: bool,
    pub indexing_drives: Vec<char>,
    pub ready_volume_count: usize,
    pub target_volume_count: usize,
}

pub fn evaluate_query_readiness(
    parsers_assembled: bool,
    volumes: &[VolumeReadinessInfo],
    requested_drives: &[char],
    has_active_initial_workers: bool,
    any_external_ready: bool,
) -> PartialQueryReadiness {
    let mut result = PartialQueryReadiness::default();
    let mut req_mask = 0u32;
    for &d in requested_drives {
        if let Some(up) = to_upper_ascii_drive(d) {
            req_mask |= 1u32 << (up as u8 - b'A');
        }
    }

    let mut target_indexing_mask = 0u32;
    for v in volumes {
        let up = v.drive_letter.and_then(to_upper_ascii_drive);
        let host = up.or_else(|| v.host_drive_letter.and_then(to_upper_ascii_drive));
        let is_mount = up.is_none() && (!v.volume_key.is_empty() || host.is_some());
        if up.is_none() && !is_mount {
            continue;
        }
        let match_bit = host.map(|h| 1u32 << (h as u8 - b'A')).unwrap_or(0);
        if req_mask != 0 && (match_bit == 0 || (req_mask & match_bit) == 0) {
            continue;
        }
        result.target_volume_count += 1;
        if v.ready {
            result.ready_volume_count += 1;
        } else if let Some(d) = up {
            target_indexing_mask |= 1u32 << (d as u8 - b'A');
        }
    }

    result.indexing_drives = drives_from_mask(target_indexing_mask);
    if !parsers_assembled {
        result.allow_query = any_external_ready;
        result.partial_index = true;
        return result;
    }

    if result.target_volume_count == 0 {
        result.allow_query = !has_active_initial_workers || any_external_ready;
        result.partial_index = has_active_initial_workers;
        return result;
    }

    if result.ready_volume_count > 0 || any_external_ready {
        result.allow_query = true;
        result.partial_index = result.ready_volume_count < result.target_volume_count;
    } else {
        result.allow_query = false;
        result.partial_index = true;
    }
    result
}

/// 轻量每卷设备移除通知跟踪表（供 PnP 安全弹出 <50ms 释放句柄）。
#[derive(Debug, Default)]
pub struct VolumeNotifyTracker {
    active: Mutex<HashMap<String, usize>>,
}

impl VolumeNotifyTracker {
    pub fn track(&self, volume_key: &str, handle_id: usize) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(volume_key.to_string(), handle_id);
    }

    pub fn untrack(&self, volume_key: &str) -> Option<usize> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(volume_key)
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
