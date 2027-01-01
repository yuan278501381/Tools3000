// ─────────────────────────────────────────────────────────────────────────────
// policy.rs — 外部 CLI / MCP 零信任安全策略、查询构造与 Token 预算裁剪引擎
//
// 核心防线:
//   1. 内置高危凭证目录/文件名/扩展名黑名单，永不向外部 Agent 暴露密钥与浏览器凭据；
//   2. 支持用户追加自定义排除模式与可选允许根目录白名单 (allowedRoots)；
//   3. 按 UTF-8 字符边界安全截断内容片段，防止压缩 JS/长日志撑爆 LLM 上下文窗口。
// ─────────────────────────────────────────────────────────────────────────────

use crate::constants::{
    BUILTIN_SENSITIVE_EXTENSIONS, BUILTIN_SENSITIVE_FILENAMES, BUILTIN_SENSITIVE_SEGMENTS,
    DEFAULT_MAX_SNIPPET_CHARS, MAX_SNIPPET_CHARS, MAX_SNIPPETS_PER_FILE, MIN_SNIPPET_CHARS,
};
use crate::json::JsonValue;

#[derive(Debug, Clone, Default)]
pub struct SecurityPolicy {
    pub external_api_enabled: bool,
    pub extra_exclude_patterns: Vec<String>,
    pub allowed_roots: Vec<String>,
}

impl SecurityPolicy {
    /// 剥离 Win32 设备命名空间前缀（`\\?\`、`\\.\`、`\??\` 及对应 `UNC\` 变体）。
    fn strip_win32_device_prefix(path: &str) -> String {
        let mut s = path.to_string();
        loop {
            let lower = s.to_ascii_lowercase();
            if lower.starts_with(r"\\?\unc\")
                || lower.starts_with(r"\\.\unc\")
                || lower.starts_with(r"\??\unc\")
            {
                s = format!(r"\\{}", &s[8..]);
                continue;
            }
            if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") || s.starts_with(r"\??\") {
                s = s[4..].to_string();
                continue;
            }
            break;
        }
        s
    }

    /// 检测路径是否包含 NTFS Alternate Data Stream（如 `:$DATA` 或 `:stream`），盘符 `X:` 除外。
    pub fn has_ntfs_ads(raw_path: &str) -> bool {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return false;
        }
        let s = Self::strip_win32_device_prefix(&trimmed.replace('/', "\\"));
        let rest = if let Some(after_unc) = s.strip_prefix(r"\\") {
            after_unc
        } else {
            s.as_str()
        };
        for (idx, seg) in rest.split('\\').filter(|p| !p.is_empty()).enumerate() {
            if idx == 0
                && !s.starts_with(r"\\")
                && seg.len() >= 2
                && seg.as_bytes()[0].is_ascii_alphabetic()
                && seg.as_bytes()[1] == b':'
            {
                if seg[2..].contains(':') {
                    return true;
                }
                continue;
            }
            if seg.contains(':') {
                return true;
            }
        }
        false
    }

    #[cfg(windows)]
    fn win32_get_full_path_name(input: &str) -> Option<String> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFullPathNameW(
                lp_file_name: *const u16,
                n_buffer_length: u32,
                lp_buffer: *mut u16,
                lp_file_part: *mut *mut u16,
            ) -> u32;
        }
        let wide: Vec<u16> = input.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = [0u16; 512];
        let needed = unsafe {
            GetFullPathNameW(
                wide.as_ptr(),
                buf.len() as u32,
                buf.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if needed == 0 {
            return None;
        }
        if (needed as usize) <= buf.len() {
            return Some(String::from_utf16_lossy(&buf[..needed as usize]));
        }
        let mut dyn_buf = vec![0u16; needed as usize];
        let written = unsafe {
            GetFullPathNameW(
                wide.as_ptr(),
                dyn_buf.len() as u32,
                dyn_buf.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if written == 0 || (written as usize) >= dyn_buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&dyn_buf[..written as usize]))
    }

    fn canonicalize_lexical(input: &str) -> String {
        let s = Self::strip_win32_device_prefix(&input.trim().replace('/', "\\"));
        if s.is_empty() || s.contains('\0') {
            return String::new();
        }

        let mut parts: Vec<String> = Vec::new();
        let mut is_unc = false;
        let mut drive_prefix: Option<String> = None;
        let mut is_rooted_backslash = false;
        let rest: &str;

        if let Some(after_unc) = s.strip_prefix(r"\\") {
            is_unc = true;
            rest = after_unc;
        } else if s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':'
        {
            let drv = format!("{}:", s.chars().next().unwrap().to_ascii_lowercase());
            drive_prefix = Some(drv);
            let after_drv = &s[2..];
            if after_drv.starts_with('\\') {
                is_rooted_backslash = true;
            }
            rest = after_drv;
        } else if let Some(after_slash) = s.strip_prefix('\\') {
            is_rooted_backslash = true;
            rest = after_slash;
        } else {
            rest = &s;
        }

        let min_root_len = if is_unc { 2 } else { 0 };
        let is_absolute = is_unc || drive_prefix.is_some() || is_rooted_backslash;

        for raw_seg in rest.split('\\') {
            if raw_seg.is_empty() {
                continue;
            }
            // 剥离每段 NTFS ADS (`:$DATA` / `:stream`)
            let base_seg = match raw_seg.split_once(':') {
                Some((before, _)) => before,
                None => raw_seg,
            };
            let trimmed_space = base_seg.trim_end_matches(' ');
            if trimmed_space == "." {
                continue;
            }
            if trimmed_space == ".." {
                if parts.len() > min_root_len {
                    parts.pop();
                } else if !is_absolute {
                    parts.push("..".to_string());
                }
                continue;
            }
            let clean_seg = trimmed_space.trim_end_matches(['.', ' ']);
            if clean_seg.is_empty() {
                continue;
            }
            parts.push(clean_seg.to_lowercase());
        }

        if is_unc {
            if parts.is_empty() {
                return String::new();
            }
            format!(r"\\{}", parts.join("\\"))
        } else if let Some(drv) = drive_prefix {
            if parts.is_empty() {
                if is_rooted_backslash {
                    format!(r"{drv}\")
                } else {
                    drv
                }
            } else {
                format!(r"{drv}\{}", parts.join("\\"))
            }
        } else if is_rooted_backslash {
            format!(r"\{}", parts.join("\\"))
        } else {
            parts.join("\\")
        }
    }

    /// 标准化路径：
    /// 1. 拒绝含 NUL 字节路径；
    /// 2. 统一 `/` -> `\`，剥离 `\\?\` 与 `\\.\` 设备前缀；
    /// 3. 在 Win32 上通过 `GetFullPathNameW` 对路径与存在目录前缀执行规范化；
    /// 4. 逐段折叠 `.` / `..`、剥离尾随 `.` 与空格、剥离 NTFS ADS (`:$DATA` / `:stream`) 并小写折叠。
    pub fn normalize_path(raw: &str) -> String {
        if raw.contains('\0') {
            return String::new();
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let stripped = Self::strip_win32_device_prefix(&trimmed.replace('/', "\\"));
        if stripped.is_empty() {
            return String::new();
        }

        #[cfg(windows)]
        let resolved = {
            let is_path_like = stripped.starts_with('\\')
                || stripped.contains('\\')
                || (stripped.len() >= 2
                    && stripped.as_bytes()[0].is_ascii_alphabetic()
                    && stripped.as_bytes()[1] == b':')
                || stripped == "."
                || stripped == "..";
            if is_path_like {
                Self::win32_get_full_path_name(&stripped).unwrap_or(stripped)
            } else {
                stripped
            }
        };
        #[cfg(not(windows))]
        let resolved = stripped;

        Self::canonicalize_lexical(&resolved)
    }

    fn normalize_root_prefix(raw: &str) -> Option<String> {
        let mut n = Self::normalize_path(raw);
        if n.is_empty() {
            return None;
        }
        if !n.ends_with('\\') {
            n.push('\\');
        }
        Some(n)
    }

    /// 判定某绝对路径是否命中内置高危敏感凭证规则
    pub fn is_builtin_sensitive(raw_path: &str) -> bool {
        let norm = Self::normalize_path(raw_path);
        if norm.is_empty() {
            return true;
        }

        // 1. 多级目录片段匹配（如 microsoft\credentials、google\chrome\user data）
        for seg in BUILTIN_SENSITIVE_SEGMENTS {
            if seg.contains('\\') {
                let needle_mid = format!("\\{}\\", seg);
                let needle_end = format!("\\{}", seg);
                if norm.contains(&needle_mid) || norm.ends_with(&needle_end) {
                    return true;
                }
            }
        }

        // 2. 逐路径段精确匹配（如 .ssh、.aws、.gnupg、.kube）
        let mut last_segment = "";
        for part in norm.split('\\') {
            if part.is_empty() {
                continue;
            }
            last_segment = part;
            for seg in BUILTIN_SENSITIVE_SEGMENTS {
                if !seg.contains('\\') && part == *seg {
                    return true;
                }
            }
        }

        // 3. 文件名黑名单与 .env.* 前缀拦截
        if !last_segment.is_empty() {
            if last_segment == ".env" || last_segment.starts_with(".env.") {
                return true;
            }
            for fname in BUILTIN_SENSITIVE_FILENAMES {
                if last_segment == *fname {
                    return true;
                }
            }
            if let Some((_, ext)) = last_segment.rsplit_once('.') {
                for sens_ext in BUILTIN_SENSITIVE_EXTENSIONS {
                    if ext == *sens_ext {
                        return true;
                    }
                }
            }
        }

        false
    }

    /// 判定某路径在当前策略下是否允许返回给外部 CLI / MCP 客户端
    pub fn is_path_allowed(&self, raw_path: &str) -> bool {
        if Self::has_ntfs_ads(raw_path) {
            return false;
        }
        if Self::is_builtin_sensitive(raw_path) {
            return false;
        }

        let norm = Self::normalize_path(raw_path);
        if norm.is_empty() {
            return false;
        }

        // 校验可选白名单根目录
        if !self.allowed_roots.is_empty() {
            let mut matched_root = false;
            for root in &self.allowed_roots {
                if let Some(prefix) = Self::normalize_root_prefix(root) {
                    let exact = prefix.trim_end_matches('\\');
                    if norm == exact || norm.starts_with(&prefix) {
                        matched_root = true;
                        break;
                    }
                }
            }
            if !matched_root {
                return false;
            }
        }

        // 校验用户自定义排除模式
        for pat in &self.extra_exclude_patterns {
            let p = Self::normalize_path(pat);
            if p.is_empty() {
                continue;
            }
            if p.contains('\\') || p.contains(':') {
                let prefix = if p.ends_with('\\') {
                    p.clone()
                } else {
                    format!("{}\\", p)
                };
                if norm == p || norm.starts_with(&prefix) || norm.contains(&format!("\\{}\\", p.trim_matches('\\'))) {
                    return false;
                }
            } else {
                // 目录段或文件名子串
                if norm.split('\\').any(|seg| seg == p || seg.ends_with(&p)) {
                    return false;
                }
            }
        }

        true
    }

    /// 构造传给 Tools3000_Service.exe 的合成排除列表（兼顾服务端提前剪枝性能）
    pub fn merged_service_excludes(&self, global_excludes: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(global_excludes.len() + self.extra_exclude_patterns.len() + 8);
        for item in global_excludes {
            let t = item.trim();
            if !t.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                out.push(t.to_string());
            }
        }
        for item in &self.extra_exclude_patterns {
            let t = item.trim();
            if !t.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                out.push(t.to_string());
            }
        }
        // 高频敏感目录提前交由服务端剪枝，减少无谓磁盘读取
        for seg in [".ssh", ".gnupg", ".aws", ".azure", ".kube", ".gcloud"] {
            if !out.iter().any(|x| x.eq_ignore_ascii_case(seg)) {
                out.push(seg.to_string());
            }
        }
        out
    }

    /// 过滤服务端返回的 results 数组，剔除敏感与越界条目并按 max_snippet_chars 裁剪上下文片段
    pub fn sanitize_results(
        &self,
        raw_results: &[JsonValue],
        limit: usize,
        max_snippet_chars: usize,
    ) -> (Vec<JsonValue>, usize) {
        let clamped_chars = max_snippet_chars.clamp(MIN_SNIPPET_CHARS, MAX_SNIPPET_CHARS);
        let mut clean = Vec::with_capacity(raw_results.len().min(limit));
        let mut redacted_count = 0usize;

        for item in raw_results {
            let path = item.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if !self.is_path_allowed(path) {
                redacted_count += 1;
                continue;
            }
            if clean.len() >= limit {
                break;
            }

            let mut obj = JsonValue::object();
            if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                obj.insert("name", JsonValue::String(name.to_string()));
            }
            obj.insert("path", JsonValue::String(path.to_string()));
            if let Some(is_dir) = item.get("isDirectory").and_then(|v| v.as_bool()) {
                obj.insert("isDirectory", JsonValue::Bool(is_dir));
            }
            if let Some(size) = item.get("size").and_then(|v| v.as_i64()) {
                obj.insert("size", JsonValue::Int(size));
            }
            if let Some(mtime) = item.get("lastWriteTime").and_then(|v| v.as_i64()) {
                obj.insert("lastWriteTime", JsonValue::Int(mtime));
            }
            if let Some(snips) = item.get("snippets").and_then(|v| v.as_array()) {
                let mut clean_snips = Vec::with_capacity(snips.len().min(MAX_SNIPPETS_PER_FILE));
                for snip in snips.iter().take(MAX_SNIPPETS_PER_FILE) {
                    let mut s_obj = JsonValue::object();
                    if let Some(line_no) = snip.get("lineNumber").and_then(|v| v.as_i64()) {
                        s_obj.insert("lineNumber", JsonValue::Int(line_no));
                    }
                    let line_text = snip.get("lineContent").and_then(|v| v.as_str()).unwrap_or("");
                    let match_offset = snip
                        .get("matchOffset")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let (truncated, was_truncated) =
                        truncate_snippet_utf8(line_text, match_offset, clamped_chars);
                    s_obj.insert("lineContent", JsonValue::String(truncated));
                    if was_truncated {
                        s_obj.insert("truncated", JsonValue::Bool(true));
                    }
                    clean_snips.push(s_obj);
                }
                obj.insert("snippets", JsonValue::Array(clean_snips));
            }
            clean.push(obj);
        }

        (clean, redacted_count)
    }
}

/// 构造发往 Tools3000_Service 的统一查询表达式（叠加 scope 路径前缀与 ext 扩展名过滤）
pub fn build_service_query_expression(
    raw_query: &str,
    scope: Option<&str>,
    extensions: &[String],
    content_mode: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(sc) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let mut normalized = sc.replace('/', "\\");
        if !normalized.ends_with('\\') {
            normalized.push('\\');
        }
        if normalized.contains(' ') {
            parts.push(format!("path:\"{}\"", normalized.replace('"', "")));
        } else {
            parts.push(format!("path:{}", normalized));
        }
    }

    let cleaned_exts: Vec<String> = extensions
        .iter()
        .flat_map(|e| e.split([',', ';', ' ']))
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .collect();
    if !cleaned_exts.is_empty() {
        parts.push(format!("ext:{}", cleaned_exts.join(";")));
    }

    let q = raw_query.trim();
    if !q.is_empty() {
        if content_mode && !q.to_ascii_lowercase().contains("content:") {
            if q.contains(' ') && !(q.starts_with('"') && q.ends_with('"')) {
                parts.push(format!("content:\"{}\"", q.replace('"', "")));
            } else {
                parts.push(format!("content:{}", q));
            }
        } else {
            parts.push(q.to_string());
        }
    }

    parts.join(" ")
}

/// 按 UTF-8 字符边界居中裁剪内容片段，优先保留命中关键词附近上下文，绝不切碎多字节中文
pub fn truncate_snippet_utf8(text: &str, match_char_offset: usize, max_chars: usize) -> (String, bool) {
    let limit = if max_chars == 0 {
        DEFAULT_MAX_SNIPPET_CHARS
    } else {
        max_chars
    };
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return (text.to_string(), false);
    }

    let half = limit / 2;
    let center = match_char_offset.min(chars.len());
    let mut start = center.saturating_sub(half);
    let end = (start + limit).min(chars.len());
    if end - start < limit {
        start = end.saturating_sub(limit);
    }

    let mut out = String::with_capacity(limit * 2 + 6);
    if start > 0 {
        out.push_str("...");
    }
    for ch in &chars[start..end] {
        out.push(*ch);
    }
    if end < chars.len() {
        out.push_str("...");
    }
    (out, true)
}

/// 将逗号/分号/换行分隔的文本配置项拆分为去重列表
pub fn split_config_list(raw: &str) -> Vec<String> {
    let mut list = Vec::new();
    for piece in raw.split(['\n', '\r', ';', ',']) {
        let trimmed = piece.trim();
        if !trimmed.is_empty() && !list.iter().any(|x: &String| x.eq_ignore_ascii_case(trimmed)) {
            list.push(trimmed.to_string());
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_builtin_sensitive_paths_and_credentials() {
        let policy = SecurityPolicy {
            external_api_enabled: true,
            extra_exclude_patterns: vec!["D:\\PrivateVault".to_string()],
            allowed_roots: vec![],
        };

        assert!(!policy.is_path_allowed(r"C:\Users\alice\.ssh\id_ed25519"));
        assert!(!policy.is_path_allowed(r"C:\Users\alice\.aws\credentials"));
        assert!(!policy.is_path_allowed(r"C:\repo\app\.env"));
        assert!(!policy.is_path_allowed(r"C:\repo\app\.env.production"));
        assert!(!policy.is_path_allowed(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Login Data"));
        assert!(!policy.is_path_allowed(r"C:\certs\prod.pem"));
        assert!(!policy.is_path_allowed(r"D:\PrivateVault\secret.txt"));

        assert!(policy.is_path_allowed(r"C:\repo\Tools3000\README.md"));
        assert!(policy.is_path_allowed(r"D:\Docs\architecture_2026.docx"));
    }

    #[test]
    fn enforces_optional_allowed_roots_whitelist() {
        let policy = SecurityPolicy {
            external_api_enabled: true,
            extra_exclude_patterns: vec![],
            allowed_roots: vec![r"C:\repo\Tools3000".to_string()],
        };
        assert!(policy.is_path_allowed(r"C:\repo\Tools3000\src\main.cpp"));
        assert!(!policy.is_path_allowed(r"C:\repo\Tools3000_Secret\a.txt"));
        assert!(!policy.is_path_allowed(r"D:\Docs\notes.md"));
        assert!(!policy.is_path_allowed(r"C:\repo\Tools3000\.env"));
    }

    #[test]
    fn truncates_multibyte_utf8_snippet_cleanly_around_match() {
        let long_cn = format!("{}核心命中词{}", "前导文本".repeat(30), "后续文本".repeat(30));
        let (out, truncated) = truncate_snippet_utf8(&long_cn, 122, 60);
        assert!(truncated);
        assert!(out.contains("核心命中词"));
        assert!(out.starts_with("..."));
        assert!(out.ends_with("..."));
    }

    #[test]
    fn builds_service_query_with_scope_and_extensions() {
        let q = build_service_query_expression(
            "quarterly report",
            Some(r"D:\Work Docs"),
            &[".pdf".to_string(), "docx".to_string()],
            true,
        );
        assert_eq!(q, r#"path:"D:\Work Docs\" ext:pdf;docx content:"quarterly report""#);
    }

    #[test]
    fn normalize_path_and_policy_block_ads_trailing_dots_device_prefixes_and_traversal() {
        let policy = SecurityPolicy {
            external_api_enabled: true,
            extra_exclude_patterns: vec!["PrivateSegment".to_string()],
            allowed_roots: vec![],
        };

        // 1. NTFS ADS 伪装（::$DATA / :stream）不可绕过敏感文件与路径策略
        assert_eq!(
            SecurityPolicy::normalize_path(r"C:\Users\alice\.ssh\id_rsa::$DATA"),
            r"c:\users\alice\.ssh\id_rsa"
        );
        assert!(!policy.is_path_allowed(r"C:\Users\alice\.ssh\id_rsa::$DATA"));
        assert!(!policy.is_path_allowed(r"C:\repo\app\.env:hidden"));
        assert!(!policy.is_path_allowed(r"C:\repo\Tools3000\README.md:secret_ads"));
        assert!(!policy.is_path_allowed("id_rsa::$DATA"));

        // 2. 尾点 / 尾空格不可绕过
        assert_eq!(
            SecurityPolicy::normalize_path(r"C:\repo\app\.env."),
            r"c:\repo\app\.env"
        );
        assert_eq!(
            SecurityPolicy::normalize_path(r"C:\repo\app\.env. ."),
            r"c:\repo\app\.env"
        );
        assert!(!policy.is_path_allowed(r"C:\repo\app\.env."));
        assert!(!policy.is_path_allowed(r"C:\Users\alice\.ssh.\id_rsa. "));

        // 3. `..`/`.` 穿越与 `\\?\` / `\\.\` 设备前缀不可绕过
        assert_eq!(
            SecurityPolicy::normalize_path(r"C:\repo\safe\..\.ssh\id_rsa"),
            r"c:\repo\.ssh\id_rsa"
        );
        assert!(!policy.is_path_allowed(r"C:\repo\safe\..\.ssh\id_rsa"));
        assert!(!policy.is_path_allowed(r"safe\..\.ssh\id_rsa"));
        assert!(!policy.is_path_allowed(r"\\?\C:\repo\.env."));
        assert!(!policy.is_path_allowed(r"\\.\C:\Users\alice\.ssh\id_rsa"));
        assert!(!policy.is_path_allowed(r"//./C:/repo/safe/../.env::$DATA"));

        // 4. 真实存在的目录前缀通过 GetFullPathNameW 规范化且保留合法路径与裸段排除词
        let tmp_dir = std::env::temp_dir().join(format!("t3k_cli_norm_{}", std::process::id()));
        let sub_dir = tmp_dir.join("safe_sub");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&sub_dir).unwrap();
        let traversal = format!(r"{}\..\.ssh\id_rsa", sub_dir.display());
        assert!(!policy.is_path_allowed(&traversal));
        let clean_real = format!(r"{}\..\notes.md", sub_dir.display());
        assert!(policy.is_path_allowed(&clean_real));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert!(!policy.is_path_allowed(r"C:\repo\PrivateSegment\file.txt"));
        assert!(!policy.is_path_allowed("bad\0path"));
    }
}
