//! 纯 Rust 标准 ZIP 诊断打包器（`flate2` rust_backend + 标准本地头/中央目录/EOCD，零外部 C 库）
//! 与 `FeedbackHistoryStore` 本地反馈追踪仓。

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::{atomic_write_bytes, atomic_write_str};

use crate::constants::{
    CURRENT_APP_VERSION, DEFAULT_FEEDBACK_RELAY_ENDPOINT, FORCED_REFRESH_MAX_GATEWAY_AGE_SECS,
    GITHUB_ISSUES_NEW_URL, GITHUB_REPO_NAME, GITHUB_REPO_OWNER, MAX_GATEWAY_BATCH_IDS,
    MAX_ISSUE_NUMBER, MAX_STORED_HISTORY_ITEMS, REFRESH_COOLDOWN_SECS,
    TRUSTED_GITHUB_ISSUE_PREFIX, ZIP_CENTRAL_DIR_HEADER_SIG, ZIP_EOCD_SIG, ZIP_FLAG_UTF8,
    ZIP_LOCAL_FILE_HEADER_SIG, ZIP_METHOD_DEFLATE, ZIP_METHOD_STORE,
};
use crate::redactor::redact_sensitive_text;

// ── 纯 Rust 标准 ZIP 打包与解包（零 C 库） ────────────────────────────────────

/// ZIP 压缩方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipCompressionMethod {
    Store,
    Deflate,
}

/// 待打包的单条 ZIP 归档项。
#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
    pub method: ZipCompressionMethod,
}

impl ZipEntry {
    pub fn deflate_utf8(name: impl Into<String>, text: impl AsRef<str>) -> Self {
        Self {
            name: name.into(),
            data: text.as_ref().as_bytes().to_vec(),
            method: ZipCompressionMethod::Deflate,
        }
    }

    pub fn store_bytes(name: impl Into<String>, data: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            data,
            method: ZipCompressionMethod::Store,
        }
    }
}

/// 校验归档内部路径安全性（禁止绝对路径与 `..` 穿越）。
pub fn is_safe_zip_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 260
        && !name.starts_with(['/', '\\'])
        && !name.contains("..")
        && !name.contains([':', '\0'])
}

/// 纯 Rust 构建标准 PKZIP 字节流（Local File Header + Central Directory + EOCD + UTF-8 标志）。
pub fn build_zip_bytes(entries: &[ZipEntry]) -> Result<Vec<u8>, String> {
    struct CentralDirRecord {
        name: Vec<u8>,
        method_code: u16,
        crc32: u32,
        compressed_size: u32,
        uncompressed_size: u32,
        local_offset: u32,
    }

    let mut out = Vec::with_capacity(64 * 1024);
    let mut cd_records = Vec::with_capacity(entries.len());

    for entry in entries {
        if !is_safe_zip_entry_name(&entry.name) {
            return Err(format!("unsafe_zip_entry_name: {}", entry.name));
        }
        let name_bytes = entry.name.as_bytes();
        let name_len =
            u16::try_from(name_bytes.len()).map_err(|_| "zip_name_too_long".to_string())?;
        let crc = crc32fast::hash(&entry.data);
        let uncompressed_size =
            u32::try_from(entry.data.len()).map_err(|_| "zip_entry_too_large".to_string())?;

        let (method_code, payload) = match entry.method {
            ZipCompressionMethod::Store => (ZIP_METHOD_STORE, entry.data.clone()),
            ZipCompressionMethod::Deflate => {
                let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
                encoder
                    .write_all(&entry.data)
                    .map_err(|e| format!("deflate_write_failed: {e}"))?;
                let compressed = encoder
                    .finish()
                    .map_err(|e| format!("deflate_finish_failed: {e}"))?;
                if compressed.len() < entry.data.len() {
                    (ZIP_METHOD_DEFLATE, compressed)
                } else {
                    (ZIP_METHOD_STORE, entry.data.clone())
                }
            }
        };

        let compressed_size =
            u32::try_from(payload.len()).map_err(|_| "zip_compressed_too_large".to_string())?;
        let local_offset =
            u32::try_from(out.len()).map_err(|_| "zip_archive_too_large".to_string())?;

        // Local File Header (30 bytes + name)
        out.extend_from_slice(&ZIP_LOCAL_FILE_HEADER_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&method_code.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compressed_size.to_le_bytes());
        out.extend_from_slice(&uncompressed_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        cd_records.push(CentralDirRecord {
            name: name_bytes.to_vec(),
            method_code,
            crc32: crc,
            compressed_size,
            uncompressed_size,
            local_offset,
        });
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "zip_archive_too_large".to_string())?;
    for rec in &cd_records {
        // Central Directory Header (46 bytes + name)
        out.extend_from_slice(&ZIP_CENTRAL_DIR_HEADER_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&rec.method_code.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&rec.crc32.to_le_bytes());
        out.extend_from_slice(&rec.compressed_size.to_le_bytes());
        out.extend_from_slice(&rec.uncompressed_size.to_le_bytes());
        out.extend_from_slice(&(rec.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&rec.local_offset.to_le_bytes());
        out.extend_from_slice(&rec.name);
    }

    let cd_size = (out.len() as u32).saturating_sub(cd_offset);
    let entry_count =
        u16::try_from(cd_records.len()).map_err(|_| "too_many_zip_entries".to_string())?;

    // End of Central Directory (22 bytes)
    out.extend_from_slice(&ZIP_EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

/// 将 ZIP 字节流原子写入目标文件。
pub fn write_zip_file(zip_path: &Path, entries: &[ZipEntry]) -> Result<usize, String> {
    let bytes = build_zip_bytes(entries)?;
    if let Some(parent) = zip_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_failed: {e}"))?;
    }
    atomic_write_bytes(zip_path, &bytes, true)
        .map_err(|e| format!("atomic_write_zip_failed: {e}"))?;
    Ok(bytes.len())
}

/// 纯 Rust 解析标准 ZIP 并按条目名提取解压后的原始字节（校验 CRC32，供验收与自检使用）。
pub fn extract_all_zip_entries(zip_bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if zip_bytes.len() < 22 {
        return Err("zip_too_short".to_string());
    }
    let eocd_pos = (0..=zip_bytes.len() - 22)
        .rev()
        .find(|&pos| {
            u32::from_le_bytes([
                zip_bytes[pos],
                zip_bytes[pos + 1],
                zip_bytes[pos + 2],
                zip_bytes[pos + 3],
            ]) == ZIP_EOCD_SIG
        })
        .ok_or_else(|| "zip_eocd_not_found".to_string())?;

    let total_entries =
        u16::from_le_bytes([zip_bytes[eocd_pos + 10], zip_bytes[eocd_pos + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        zip_bytes[eocd_pos + 16],
        zip_bytes[eocd_pos + 17],
        zip_bytes[eocd_pos + 18],
        zip_bytes[eocd_pos + 19],
    ]) as usize;

    let mut cursor = cd_offset;
    let mut results = Vec::with_capacity(total_entries);

    for _ in 0..total_entries {
        if cursor + 46 > zip_bytes.len() {
            return Err("zip_cd_truncated".to_string());
        }
        let sig = u32::from_le_bytes([
            zip_bytes[cursor],
            zip_bytes[cursor + 1],
            zip_bytes[cursor + 2],
            zip_bytes[cursor + 3],
        ]);
        if sig != ZIP_CENTRAL_DIR_HEADER_SIG {
            return Err("zip_cd_bad_signature".to_string());
        }
        let method = u16::from_le_bytes([zip_bytes[cursor + 10], zip_bytes[cursor + 11]]);
        let expected_crc = u32::from_le_bytes([
            zip_bytes[cursor + 16],
            zip_bytes[cursor + 17],
            zip_bytes[cursor + 18],
            zip_bytes[cursor + 19],
        ]);
        let comp_size = u32::from_le_bytes([
            zip_bytes[cursor + 20],
            zip_bytes[cursor + 21],
            zip_bytes[cursor + 22],
            zip_bytes[cursor + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([zip_bytes[cursor + 28], zip_bytes[cursor + 29]]) as usize;
        let extra_len =
            u16::from_le_bytes([zip_bytes[cursor + 30], zip_bytes[cursor + 31]]) as usize;
        let comment_len =
            u16::from_le_bytes([zip_bytes[cursor + 32], zip_bytes[cursor + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            zip_bytes[cursor + 42],
            zip_bytes[cursor + 43],
            zip_bytes[cursor + 44],
            zip_bytes[cursor + 45],
        ]) as usize;

        if cursor + 46 + name_len > zip_bytes.len() {
            return Err("zip_cd_name_truncated".to_string());
        }
        let name = String::from_utf8(zip_bytes[cursor + 46..cursor + 46 + name_len].to_vec())
            .map_err(|_| "zip_invalid_utf8_name".to_string())?;
        cursor += 46 + name_len + extra_len + comment_len;

        if local_off + 30 > zip_bytes.len() {
            return Err("zip_local_header_truncated".to_string());
        }
        let local_sig = u32::from_le_bytes([
            zip_bytes[local_off],
            zip_bytes[local_off + 1],
            zip_bytes[local_off + 2],
            zip_bytes[local_off + 3],
        ]);
        if local_sig != ZIP_LOCAL_FILE_HEADER_SIG {
            return Err("zip_local_bad_signature".to_string());
        }
        let l_name_len =
            u16::from_le_bytes([zip_bytes[local_off + 26], zip_bytes[local_off + 27]]) as usize;
        let l_extra_len =
            u16::from_le_bytes([zip_bytes[local_off + 28], zip_bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let data_end = data_start + comp_size;
        if data_end > zip_bytes.len() {
            return Err("zip_data_truncated".to_string());
        }
        let raw_slice = &zip_bytes[data_start..data_end];
        let unpacked = match method {
            ZIP_METHOD_STORE => raw_slice.to_vec(),
            ZIP_METHOD_DEFLATE => {
                let mut decoder = DeflateDecoder::new(raw_slice);
                let mut buf = Vec::new();
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("zip_inflate_failed: {e}"))?;
                buf
            }
            other => return Err(format!("zip_unsupported_method: {other}")),
        };
        if crc32fast::hash(&unpacked) != expected_crc {
            return Err(format!("zip_crc_mismatch: {name}"));
        }
        results.push((name, unpacked));
    }

    Ok(results)
}

// ── 诊断预览与反馈包构建 ─────────────────────────────────────────────────────

/// 反馈提交输入。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackSubmissionInput {
    pub feedback_type: String,
    pub title: String,
    pub description: String,
    pub steps_to_reproduce: String,
    pub contact: String,
    pub include_logs: bool,
    pub submit_channel: String,
    pub main_log_excerpt: String,
    pub service_log_excerpt: String,
}

/// 脱敏诊断包预览结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackBundlePreview {
    pub environment: Value,
    pub redacted_main_log: String,
    pub redacted_service_log: String,
    pub markdown_report: String,
    pub github_issue_url: String,
    pub total_redactions: u32,
    pub relay_configured: bool,
    pub relay_endpoint: String,
    pub bundle_required: bool,
}

/// 归一化反馈类别。
pub fn normalize_feedback_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "feature" => "feature",
        "performance" => "performance",
        "other" => "other",
        _ => "bug",
    }
}

/// 构造脱敏诊断预览报告（自动对正文、复现步骤及日志执行 10 维隐私脱敏）。
pub fn build_diagnostic_preview(
    input: &FeedbackSubmissionInput,
    relay_endpoint_override: Option<&str>,
) -> FeedbackBundlePreview {
    let ftype = normalize_feedback_type(&input.feedback_type);
    let type_tag = match ftype {
        "feature" => "Feature Request",
        "performance" => "Performance / Memory",
        "other" => "General Feedback",
        _ => "Bug Report",
    };

    let mut total_redactions = 0u32;
    let desc = redact_sensitive_text(&input.description);
    total_redactions += desc.total_replacements;
    let steps = redact_sensitive_text(&input.steps_to_reproduce);
    total_redactions += steps.total_replacements;

    let redacted_main = if input.include_logs && !input.main_log_excerpt.is_empty() {
        let r = redact_sensitive_text(&input.main_log_excerpt);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let redacted_service = if input.include_logs && !input.service_log_excerpt.is_empty() {
        let r = redact_sensitive_text(&input.service_log_excerpt);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let env = json!({
        "appVersion": CURRENT_APP_VERSION,
        "arch": if cfg!(target_arch = "aarch64") { "ARM64" } else { "x64" },
        "os": "Windows",
    });

    let title = if input.title.trim().is_empty() {
        "User Feedback"
    } else {
        input.title.trim()
    };
    let mut md = format!("## [{type_tag}] {title}\n\n");
    md.push_str("### Description\n");
    md.push_str(if desc.redacted_text.is_empty() {
        "(No description provided)"
    } else {
        &desc.redacted_text
    });
    md.push_str("\n\n");
    if !steps.redacted_text.is_empty() {
        md.push_str("### Steps to Reproduce\n");
        md.push_str(&steps.redacted_text);
        md.push_str("\n\n");
    }
    md.push_str("### Environment Snapshot\n```json\n");
    md.push_str(&serde_json::to_string_pretty(&env).unwrap_or_else(|_| "{}".to_string()));
    md.push_str("\n```\n");
    if !redacted_main.is_empty() {
        md.push_str("\n### Redacted Log Excerpt\n```text\n");
        md.push_str(&redacted_main);
        md.push_str("\n```\n");
    }

    let (relay_configured, relay_endpoint) = match relay_endpoint_override {
        Some(raw) => {
            let t = raw.trim();
            let low = t.to_ascii_lowercase();
            if low == "disabled" || low == "none" {
                (false, String::new())
            } else if t.is_empty() {
                (true, DEFAULT_FEEDBACK_RELAY_ENDPOINT.to_string())
            } else {
                (t.starts_with("https://"), t.to_string())
            }
        }
        None => (true, DEFAULT_FEEDBACK_RELAY_ENDPOINT.to_string()),
    };

    let label = match ftype {
        "feature" => "enhancement",
        "performance" => "performance",
        _ => "bug",
    };
    let github_issue_url = format!(
        "{GITHUB_ISSUES_NEW_URL}?labels={label}&title={}",
        url_encode_component(&format!("[{type_tag}] {title}"))
    );

    FeedbackBundlePreview {
        environment: env,
        redacted_main_log: redacted_main,
        redacted_service_log: redacted_service,
        markdown_report: md,
        github_issue_url,
        total_redactions,
        relay_configured,
        relay_endpoint,
        bundle_required: input.include_logs,
    }
}

/// 打包脱敏诊断 `.zip`（`report.md` + `environment.json` + 脱敏主/服务日志）。
pub fn export_diagnostic_zip_bundle(
    input: &FeedbackSubmissionInput,
    output_zip_path: &Path,
) -> Result<(FeedbackBundlePreview, usize), String> {
    let preview = build_diagnostic_preview(input, None);
    let mut entries = vec![
        ZipEntry::deflate_utf8("report.md", &preview.markdown_report),
        ZipEntry::deflate_utf8(
            "environment.json",
            serde_json::to_string_pretty(&preview.environment).unwrap_or_else(|_| "{}".to_string()),
        ),
    ];
    if !preview.redacted_main_log.is_empty() {
        entries.push(ZipEntry::deflate_utf8(
            "tools3000_redacted.log",
            &preview.redacted_main_log,
        ));
    }
    if !preview.redacted_service_log.is_empty() {
        entries.push(ZipEntry::deflate_utf8(
            "service_redacted.log",
            &preview.redacted_service_log,
        ));
    }
    let bytes_written = write_zip_file(output_zip_path, &entries)?;
    Ok((preview, bytes_written))
}

fn url_encode_component(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[((b >> 4) & 0x0F) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

// ── FeedbackHistoryStore 本地反馈追踪仓 ──────────────────────────────────────

/// 本机追踪的反馈 Issue 记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedFeedbackItem {
    pub issue_number: i32,
    pub tracking_id: String,
    pub issue_url: String,
    pub title: String,
    pub feedback_type: String,
    pub submitted_at: String,
    pub state: String,
    pub state_reason: String,
    pub comments_count: i32,
    pub updated_at: String,
    pub latest_reply_author: String,
    pub latest_reply_is_maintainer: bool,
    pub latest_reply_body: String,
    pub latest_reply_at: String,
    pub last_seen_comments_count: i32,
    pub last_seen_state: String,
    pub last_seen_reply_at: String,
    pub has_unread: bool,
}

/// 远端同步返回的单条状态更新。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFeedbackStatusUpdate {
    pub issue_number: i32,
    pub state: String,
    pub state_reason: String,
    pub title: String,
    pub issue_url: String,
    pub comments_count: i32,
    pub updated_at: String,
    pub latest_reply_author: String,
    pub latest_reply_is_maintainer: bool,
    pub latest_reply_body: String,
    pub latest_reply_at: String,
}

/// 反馈追踪快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackHistorySnapshot {
    pub items: Vec<TrackedFeedbackItem>,
    pub unread_count: i32,
    pub last_checked_at: String,
    pub refreshed: bool,
    pub throttled: bool,
    pub source: String,
    pub error_message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredHistoryState {
    version: u32,
    last_checked_at: String,
    last_checked_epoch_sec: i64,
    items: Vec<TrackedFeedbackItem>,
}

/// 从 `explicit_issue_number` / `tracking_id` (`#377`) / `issue_url` 安全提取正整数单号。
pub fn extract_issue_number(explicit: i32, tracking_id: &str, issue_url: &str) -> i32 {
    if explicit > 0 && explicit <= MAX_ISSUE_NUMBER {
        return explicit;
    }
    let trimmed_id = tracking_id.trim();
    let num_part = trimmed_id.strip_prefix('#').unwrap_or(trimmed_id);
    if !num_part.is_empty()
        && num_part.len() <= 7
        && num_part.bytes().all(|b| b.is_ascii_digit())
        && let Ok(parsed) = num_part.parse::<i32>()
        && parsed > 0
        && parsed <= MAX_ISSUE_NUMBER
    {
        return parsed;
    }
    if let Some(pos) = issue_url.rfind("/issues/") {
        let digits: String = issue_url[pos + 8..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .take(7)
            .collect();
        if let Ok(parsed) = digits.parse::<i32>()
            && parsed > 0
            && parsed <= MAX_ISSUE_NUMBER
        {
            return parsed;
        }
    }
    0
}

/// 构造边缘状态查询 URL（`force == true` 时追加 `&fresh=1` 绕过边缘缓存）。
pub fn build_gateway_status_url(
    status_endpoint: &str,
    issue_numbers: &[i32],
    force: bool,
) -> String {
    let base = status_endpoint.trim();
    if base.is_empty() {
        return String::new();
    }
    let ids: Vec<String> = issue_numbers
        .iter()
        .copied()
        .filter(|&id| id > 0 && id <= MAX_ISSUE_NUMBER)
        .take(MAX_GATEWAY_BATCH_IDS)
        .map(|id| id.to_string())
        .collect();
    if ids.is_empty() {
        return String::new();
    }
    let sep = if base.contains('?') { "&ids=" } else { "?ids=" };
    let mut url = format!("{base}{sep}{}", ids.join(","));
    if force {
        url.push_str("&fresh=1");
    }
    url
}

/// 解析 UTC ISO-8601 时间字符串为 Unix epoch 秒。
pub fn parse_utc_iso8601_epoch_seconds(iso_utc: &str) -> Option<i64> {
    let s = iso_utc.trim();
    if s.len() < 20 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year: i32 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let minute: i64 = s[14..16].parse().ok()?;
    let second: i64 = s[17..19].parse().ok()?;
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second.min(59))
}

/// 判定强制刷新时网关 `checkedAt` 快照是否已过期（默认 `> 15s`）。
pub fn is_gateway_snapshot_stale_for_forced_refresh(
    checked_at_iso: &str,
    now_epoch_sec: i64,
) -> bool {
    let Some(checked) = parse_utc_iso8601_epoch_seconds(checked_at_iso) else {
        return true;
    };
    (now_epoch_sec - checked) > FORCED_REFRESH_MAX_GATEWAY_AGE_SECS
}

fn build_canonical_issue_url(issue_number: i32, candidate: &str) -> String {
    let trimmed = candidate.trim();
    if trimmed
        .to_ascii_lowercase()
        .starts_with(TRUSTED_GITHUB_ISSUE_PREFIX)
    {
        return trimmed.to_string();
    }
    format!("https://github.com/{GITHUB_REPO_OWNER}/{GITHUB_REPO_NAME}/issues/{issue_number}")
}

fn compute_item_has_unread(item: &TrackedFeedbackItem) -> bool {
    let has_new_reply = !item.latest_reply_body.is_empty()
        && !item.latest_reply_at.is_empty()
        && item.latest_reply_at != item.last_seen_reply_at;
    let state_changed = !item.state.is_empty()
        && !item.last_seen_state.is_empty()
        && item.state != item.last_seen_state;
    has_new_reply || state_changed
}

/// 本机反馈单号追踪仓（支持磁盘原子持久化或纯内存测试模式）。
pub struct FeedbackHistoryStore {
    storage_path: Option<PathBuf>,
    state: Mutex<StoredHistoryState>,
}

impl FeedbackHistoryStore {
    pub fn in_memory() -> Self {
        Self {
            storage_path: None,
            state: Mutex::new(StoredHistoryState {
                version: 1,
                ..Default::default()
            }),
        }
    }

    pub fn with_file(path: PathBuf) -> Self {
        let loaded = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<StoredHistoryState>(&raw).ok())
            .unwrap_or(StoredHistoryState {
                version: 1,
                ..Default::default()
            });
        Self {
            storage_path: Some(path),
            state: Mutex::new(loaded),
        }
    }

    fn persist_locked(&self, st: &StoredHistoryState) -> Result<(), String> {
        let Some(path) = &self.storage_path else {
            return Ok(());
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_failed: {e}"))?;
        }
        let body = serde_json::to_string_pretty(st).map_err(|e| e.to_string())?;
        atomic_write_str(path, &body).map_err(|e| e.to_string())
    }

    /// 记录一条刚提交成功的反馈（去重、置顶最新、上限 30 条、原子写盘）。
    pub fn record_submitted(
        &self,
        explicit_issue_number: i32,
        tracking_id: &str,
        issue_url: &str,
        title: &str,
        feedback_type: &str,
        submitted_at_iso: &str,
    ) -> Result<bool, String> {
        let issue_num = extract_issue_number(explicit_issue_number, tracking_id, issue_url);
        if issue_num <= 0 {
            return Ok(false);
        }
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.items.retain(|it| it.issue_number != issue_num);
        guard.items.insert(
            0,
            TrackedFeedbackItem {
                issue_number: issue_num,
                tracking_id: if tracking_id.trim().is_empty() {
                    format!("#{issue_num}")
                } else {
                    tracking_id.trim().to_string()
                },
                issue_url: build_canonical_issue_url(issue_num, issue_url),
                title: title.trim().to_string(),
                feedback_type: normalize_feedback_type(feedback_type).to_string(),
                submitted_at: submitted_at_iso.to_string(),
                state: "open".to_string(),
                state_reason: String::new(),
                comments_count: 0,
                updated_at: submitted_at_iso.to_string(),
                latest_reply_author: String::new(),
                latest_reply_is_maintainer: false,
                latest_reply_body: String::new(),
                latest_reply_at: String::new(),
                last_seen_comments_count: 0,
                last_seen_state: "open".to_string(),
                last_seen_reply_at: String::new(),
                has_unread: false,
            },
        );
        guard.items.truncate(MAX_STORED_HISTORY_ITEMS);
        self.persist_locked(&guard)?;
        Ok(true)
    }

    /// 读取本机缓存快照（纯本地 0 网络请求）。
    pub fn get_history(&self) -> FeedbackHistorySnapshot {
        let guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let unread_count = guard.items.iter().filter(|i| i.has_unread).count() as i32;
        FeedbackHistorySnapshot {
            items: guard.items.clone(),
            unread_count,
            last_checked_at: guard.last_checked_at.clone(),
            refreshed: false,
            throttled: false,
            source: if guard.items.is_empty() {
                "empty".to_string()
            } else {
                "cache".to_string()
            },
            error_message: String::new(),
        }
    }

    /// 应用远端拉取的状态更新并计算未读红点（非 `force` 遵守 5 分钟冷却节流）。
    pub fn apply_remote_updates(
        &self,
        updates: &HashMap<i32, RemoteFeedbackStatusUpdate>,
        source: &str,
        checked_at_iso: &str,
        now_epoch_sec: i64,
        force: bool,
    ) -> Result<FeedbackHistorySnapshot, String> {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if !force
            && guard.last_checked_epoch_sec > 0
            && (now_epoch_sec - guard.last_checked_epoch_sec) < REFRESH_COOLDOWN_SECS
        {
            let unread = guard.items.iter().filter(|i| i.has_unread).count() as i32;
            return Ok(FeedbackHistorySnapshot {
                items: guard.items.clone(),
                unread_count: unread,
                last_checked_at: guard.last_checked_at.clone(),
                refreshed: false,
                throttled: true,
                source: "cache".to_string(),
                error_message: String::new(),
            });
        }

        for item in &mut guard.items {
            if let Some(upd) = updates.get(&item.issue_number) {
                item.state = if upd.state.eq_ignore_ascii_case("closed") {
                    "closed".to_string()
                } else {
                    "open".to_string()
                };
                item.state_reason = upd.state_reason.clone();
                if !upd.title.is_empty() {
                    item.title = upd.title.clone();
                }
                if !upd.issue_url.is_empty() {
                    item.issue_url = build_canonical_issue_url(item.issue_number, &upd.issue_url);
                }
                item.comments_count = upd.comments_count.max(0);
                item.updated_at = upd.updated_at.clone();
                item.latest_reply_author = upd.latest_reply_author.clone();
                item.latest_reply_is_maintainer = upd.latest_reply_is_maintainer;
                item.latest_reply_body = upd.latest_reply_body.clone();
                item.latest_reply_at = upd.latest_reply_at.clone();
                item.has_unread = compute_item_has_unread(item);
            }
        }
        guard.last_checked_at = checked_at_iso.to_string();
        guard.last_checked_epoch_sec = now_epoch_sec;
        self.persist_locked(&guard)?;

        let unread = guard.items.iter().filter(|i| i.has_unread).count() as i32;
        Ok(FeedbackHistorySnapshot {
            items: guard.items.clone(),
            unread_count: unread,
            last_checked_at: guard.last_checked_at.clone(),
            refreshed: true,
            throttled: false,
            source: source.to_string(),
            error_message: String::new(),
        })
    }

    /// 标记指定单号（或 `issue_number <= 0` 时标记全部）为已读并推进已读游标。
    pub fn mark_read(&self, issue_number: i32) -> Result<FeedbackHistorySnapshot, String> {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        for item in &mut guard.items {
            if issue_number <= 0 || item.issue_number == issue_number {
                item.last_seen_comments_count = item.comments_count;
                item.last_seen_state = item.state.clone();
                item.last_seen_reply_at = item.latest_reply_at.clone();
                item.has_unread = false;
            }
        }
        self.persist_locked(&guard)?;
        let unread = guard.items.iter().filter(|i| i.has_unread).count() as i32;
        Ok(FeedbackHistorySnapshot {
            items: guard.items.clone(),
            unread_count: unread,
            last_checked_at: guard.last_checked_at.clone(),
            refreshed: false,
            throttled: false,
            source: "cache".to_string(),
            error_message: String::new(),
        })
    }

    /// 删除单条记录或清空全部历史。
    pub fn clear_history(&self, issue_number: i32) -> Result<FeedbackHistorySnapshot, String> {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if issue_number > 0 {
            guard.items.retain(|i| i.issue_number != issue_number);
        } else {
            guard.items.clear();
            guard.last_checked_at.clear();
            guard.last_checked_epoch_sec = 0;
        }
        self.persist_locked(&guard)?;
        let unread = guard.items.iter().filter(|i| i.has_unread).count() as i32;
        Ok(FeedbackHistorySnapshot {
            items: guard.items.clone(),
            unread_count: unread,
            last_checked_at: guard.last_checked_at.clone(),
            refreshed: false,
            throttled: false,
            source: if guard.items.is_empty() {
                "empty".to_string()
            } else {
                "cache".to_string()
            },
            error_message: String::new(),
        })
    }
}

pub fn current_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
