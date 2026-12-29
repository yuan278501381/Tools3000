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

/// 反馈单条多媒体附件输入（对齐前端 `feedback.rs:1225-1235` `screenshots` 与 `FeedbackMediaRpc.h`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackAttachmentInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default, alias = "dataUrl")]
    pub data_uri: String,
    #[serde(default)]
    pub size: usize,
    #[serde(default)]
    pub duration_sec: f64,
}

/// 反馈提交输入。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackSubmissionInput {
    #[serde(default)]
    pub feedback_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub steps_to_reproduce: String,
    #[serde(default)]
    pub contact: String,
    #[serde(default)]
    pub include_logs: bool,
    #[serde(default)]
    pub submit_channel: String,
    #[serde(default)]
    pub main_log_excerpt: String,
    #[serde(default)]
    pub service_log_excerpt: String,
    #[serde(default)]
    pub window_kit_log_excerpt: String,
    #[serde(default)]
    pub latest_crash_excerpt: String,
    #[serde(default)]
    pub screenshot_data_uri: String,
    #[serde(default)]
    pub screenshots: Vec<FeedbackAttachmentInput>,
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
}

/// 脱敏诊断包预览结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackBundlePreview {
    pub environment: Value,
    pub redacted_main_log: String,
    pub redacted_service_log: String,
    #[serde(default)]
    pub redacted_window_kit_log: String,
    #[serde(default)]
    pub redacted_latest_crash: String,
    #[serde(default)]
    pub redacted_last_unclean_tail: String,
    #[serde(default)]
    pub redacted_wer_crash_events: String,
    #[serde(default)]
    pub attachments: Vec<Value>,
    pub markdown_report: String,
    pub github_issue_url: String,
    pub total_redactions: u32,
    pub relay_configured: bool,
    pub relay_endpoint: String,
    pub bundle_required: bool,
}

/// 已解码且通过体积/扩展名安全校验的反馈附件。
#[derive(Debug, Clone)]
pub struct DecodedFeedbackAttachment {
    pub zip_entry_name: String,
    pub display_name: String,
    pub kind: String,
    pub mime_type: String,
    pub data_uri: String,
    pub raw_bytes: Vec<u8>,
    pub duration_sec: f64,
}

const MAX_LOG_TAIL_LINES: usize = 250;
const MAX_LOG_TAIL_READ_BYTES: usize = 256 * 1024;
const MAX_UNCLEAN_TAIL_BYTES: usize = 16 * 1024;
const MAX_SINGLE_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
const MAX_TOTAL_ATTACHMENTS_BYTES: usize = 12 * 1024 * 1024;
const MAX_ATTACHMENT_COUNT: usize = 8;

/// 归一化反馈类别。
pub fn normalize_feedback_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "feature" => "feature",
        "performance" => "performance",
        "other" => "other",
        _ => "bug",
    }
}

fn resolve_feedback_data_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit
        && !p.as_os_str().is_empty()
    {
        return Some(p.to_path_buf());
    }
    for key in ["TOOLS3000_DATA_ROOT", "TOOLS3000_DATA_DIR"] {
        if let Some(v) = std::env::var_os(key)
            && !v.is_empty()
        {
            return Some(PathBuf::from(v));
        }
    }
    Some(t3k_system::paths::resolve_current_app_data_directory().path)
}

fn read_tail_lines_utf8(path: &Path, max_lines: usize, max_bytes: usize) -> String {
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    let Ok(meta) = f.metadata() else {
        return String::new();
    };
    let len = meta.len() as usize;
    if len == 0 {
        return String::new();
    }
    let to_read = len.min(max_bytes);
    if len > to_read {
        use std::io::Seek;
        let _ = f.seek(std::io::SeekFrom::End(-(to_read as i64)));
    }
    let mut buf = vec![0u8; to_read];
    let Ok(n) = f.read(&mut buf) else {
        return String::new();
    };
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

fn read_latest_crash_summary_utf8(crashes_dir: &Path) -> (String, String) {
    let Ok(entries) = fs::read_dir(crashes_dir) else {
        return (String::new(), String::new());
    };
    let now = SystemTime::now();
    let seven_days = std::time::Duration::from_secs(7 * 24 * 3600);

    let mut latest_crash: Option<(SystemTime, PathBuf)> = None;
    let mut latest_unclean: Option<(SystemTime, PathBuf)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        let name_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let is_text_report = name_lower.ends_with(".txt")
            || name_lower.ends_with(".log")
            || name_lower.ends_with(".json");
        if !is_text_report {
            continue;
        }
        if name_lower.contains("unclean") || name_lower.contains("last_session") {
            let within_7d = now
                .duration_since(modified)
                .map(|d| d <= seven_days)
                .unwrap_or(false);
            if within_7d
                && latest_unclean
                    .as_ref()
                    .is_none_or(|(prev_t, _)| modified > *prev_t)
            {
                latest_unclean = Some((modified, path));
            }
        } else if latest_crash
            .as_ref()
            .is_none_or(|(prev_t, _)| modified > *prev_t)
        {
            latest_crash = Some((modified, path));
        }
    }

    let crash_text = latest_crash
        .map(|(_, p)| read_tail_lines_utf8(&p, 160, 32 * 1024))
        .unwrap_or_default();
    let unclean_text = latest_unclean
        .map(|(_, p)| read_tail_lines_utf8(&p, 120, MAX_UNCLEAN_TAIL_BYTES))
        .unwrap_or_default();
    (crash_text, unclean_text)
}

/// 纯只读查询本机近 24 小时 Windows Application Event Log 中的 Tools3000 WER 1000/1001 崩溃事件摘要。
pub fn query_recent_wer_crash_events_utf8() -> String {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryExW(
                lp_lib_file_name: *const u16,
                h_file: *mut c_void,
                dw_flags: u32,
            ) -> *mut c_void;
            fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
            fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        }

        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
        const EVT_QUERY_CHANNEL_PATH: u32 = 0x1;
        const EVT_QUERY_REVERSE_DIRECTION: u32 = 0x200;
        const EVT_RENDER_EVENT_XML: u32 = 1;

        type FnEvtQuery = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, u32) -> *mut c_void;
        type FnEvtNext =
            unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, u32, u32, *mut u32) -> i32;
        type FnEvtRender = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            u32,
            u32,
            *mut c_void,
            *mut u32,
            *mut u32,
        ) -> i32;
        type FnEvtClose = unsafe extern "system" fn(*mut c_void) -> i32;

        let dll_w: Vec<u16> = "wevtapi.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            LoadLibraryExW(
                dll_w.as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if hmod.is_null() {
            return String::new();
        }

        let out = (|| -> String {
            let p_query = unsafe { GetProcAddress(hmod, c"EvtQuery".as_ptr() as *const u8) };
            let p_next = unsafe { GetProcAddress(hmod, c"EvtNext".as_ptr() as *const u8) };
            let p_render = unsafe { GetProcAddress(hmod, c"EvtRender".as_ptr() as *const u8) };
            let p_close = unsafe { GetProcAddress(hmod, c"EvtClose".as_ptr() as *const u8) };
            if p_query.is_null() || p_next.is_null() || p_render.is_null() || p_close.is_null() {
                return String::new();
            }
            let evt_query: FnEvtQuery = unsafe { core::mem::transmute(p_query) };
            let evt_next: FnEvtNext = unsafe { core::mem::transmute(p_next) };
            let evt_render: FnEvtRender = unsafe { core::mem::transmute(p_render) };
            let evt_close: FnEvtClose = unsafe { core::mem::transmute(p_close) };

            let channel_w: Vec<u16> = "Application\0".encode_utf16().collect();
            let xpath_w: Vec<u16> = "*[System[(EventID=1000 or EventID=1001) and TimeCreated[timediff(@SystemTime) <= 86400000]]]\0"
                .encode_utf16()
                .collect();
            let h_results = unsafe {
                evt_query(
                    core::ptr::null_mut(),
                    channel_w.as_ptr(),
                    xpath_w.as_ptr(),
                    EVT_QUERY_CHANNEL_PATH | EVT_QUERY_REVERSE_DIRECTION,
                )
            };
            if h_results.is_null() {
                return String::new();
            }

            let mut matched_lines = Vec::new();
            let mut scanned = 0usize;
            let mut handles = [core::ptr::null_mut::<c_void>(); 16];
            while scanned < 64 && matched_lines.len() < 5 {
                let mut returned = 0u32;
                let ok = unsafe {
                    evt_next(
                        h_results,
                        handles.len() as u32,
                        handles.as_mut_ptr(),
                        500,
                        0,
                        &mut returned,
                    )
                };
                if ok == 0 || returned == 0 {
                    break;
                }
                for &hevt in &handles[..returned as usize] {
                    scanned += 1;
                    let mut used = 0u32;
                    let mut props = 0u32;
                    let _ = unsafe {
                        evt_render(
                            core::ptr::null_mut(),
                            hevt,
                            EVT_RENDER_EVENT_XML,
                            0,
                            core::ptr::null_mut(),
                            &mut used,
                            &mut props,
                        )
                    };
                    if used > 0 && used <= 65_536 {
                        let mut buf = vec![0u16; (used as usize / 2) + 2];
                        let mut actual = 0u32;
                        if unsafe {
                            evt_render(
                                core::ptr::null_mut(),
                                hevt,
                                EVT_RENDER_EVENT_XML,
                                (buf.len() * 2) as u32,
                                buf.as_mut_ptr() as *mut c_void,
                                &mut actual,
                                &mut props,
                            )
                        } != 0
                        {
                            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                            let xml = String::from_utf16_lossy(&buf[..end]);
                            if xml.to_ascii_lowercase().contains("tools3000") {
                                let snippet: String = xml.chars().take(1200).collect();
                                matched_lines.push(snippet);
                            }
                        }
                    }
                    unsafe {
                        let _ = evt_close(hevt);
                    }
                    if matched_lines.len() >= 5 {
                        break;
                    }
                }
            }
            unsafe {
                let _ = evt_close(h_results);
            }
            matched_lines.join("\n---\n")
        })();

        unsafe {
            let _ = FreeLibrary(hmod);
        }
        out
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// 采集本机真实 OS 版本/Build、物理内存、DPI/分辨率、CPU 核数与系统区域环境快照。
pub fn collect_real_environment_snapshot() -> Value {
    let arch = if cfg!(target_arch = "aarch64") {
        "ARM64"
    } else {
        "x64"
    };
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(0);

    let mut os_name = "Windows".to_string();
    let mut os_version = String::new();
    let mut os_build = 0u32;
    let mut ram_total_mb = 0u64;
    let mut ram_avail_mb = 0u64;
    let mut memory_load_pct = 0u32;
    let mut system_dpi = 96u32;
    #[allow(unused_assignments)]
    let mut monitor_count = 1i32;
    #[allow(unused_assignments)]
    let mut screen_width = 0i32;
    #[allow(unused_assignments)]
    let mut screen_height = 0i32;

    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut ms = MEMORYSTATUSEX {
            dwLength: core::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok() {
            ram_total_mb = ms.ullTotalPhys / (1024 * 1024);
            ram_avail_mb = ms.ullAvailPhys / (1024 * 1024);
            memory_load_pct = ms.dwMemoryLoad;
        }

        #[repr(C)]
        struct RtlOsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(lp_module_name: *const u16) -> *mut core::ffi::c_void;
            fn GetProcAddress(
                h_module: *mut core::ffi::c_void,
                lp_proc_name: *const u8,
            ) -> *mut core::ffi::c_void;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetSystemMetrics(n_index: i32) -> i32;
        }

        let ntdll_w: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        let h_ntdll = unsafe { GetModuleHandleW(ntdll_w.as_ptr()) };
        if !h_ntdll.is_null() {
            let p = unsafe { GetProcAddress(h_ntdll, c"RtlGetVersion".as_ptr() as *const u8) };
            if !p.is_null() {
                let rtl_ver: unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32 =
                    unsafe { core::mem::transmute(p) };
                let mut vi = RtlOsVersionInfoW {
                    dw_os_version_info_size: core::mem::size_of::<RtlOsVersionInfoW>() as u32,
                    dw_major_version: 0,
                    dw_minor_version: 0,
                    dw_build_number: 0,
                    dw_platform_id: 0,
                    sz_csd_version: [0u16; 128],
                };
                if unsafe { rtl_ver(&mut vi) } == 0 {
                    os_build = vi.dw_build_number;
                    os_version = format!(
                        "{}.{}.{}",
                        vi.dw_major_version, vi.dw_minor_version, vi.dw_build_number
                    );
                    os_name = if vi.dw_major_version >= 10 && vi.dw_build_number >= 22000 {
                        format!("Windows 11 (Build {})", vi.dw_build_number)
                    } else {
                        format!(
                            "Windows {}.{} (Build {})",
                            vi.dw_major_version, vi.dw_minor_version, vi.dw_build_number
                        )
                    };
                }
            }
        }

        screen_width = unsafe { GetSystemMetrics(0) }; // SM_CXSCREEN
        screen_height = unsafe { GetSystemMetrics(1) }; // SM_CYSCREEN
        monitor_count = unsafe { GetSystemMetrics(80) }.max(1); // SM_CMONITORS

        let user32_w: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let h_user32 = unsafe { GetModuleHandleW(user32_w.as_ptr()) };
        if !h_user32.is_null() {
            let p = unsafe { GetProcAddress(h_user32, c"GetDpiForSystem".as_ptr() as *const u8) };
            if !p.is_null() {
                let get_dpi: unsafe extern "system" fn() -> u32 = unsafe { core::mem::transmute(p) };
                let dpi = unsafe { get_dpi() };
                if dpi >= 72 {
                    system_dpi = dpi;
                }
            }
        }
    }

    let dpi_scale_percent = ((system_dpi as u64) * 100 + 48) / 96;
    json!({
        "appVersion": CURRENT_APP_VERSION,
        "arch": arch,
        "os": os_name,
        "osVersion": os_version,
        "osBuild": os_build,
        "ramTotalMb": ram_total_mb,
        "ramAvailMb": ram_avail_mb,
        "memoryLoadPercent": memory_load_pct,
        "dpi": system_dpi,
        "dpiScalePercent": dpi_scale_percent,
        "monitorCount": monitor_count,
        "primaryScreen": format!("{screen_width}x{screen_height}"),
        "cpuCores": cpu_cores,
    })
}

fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn parse_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let trimmed = uri.trim();
    let rest = trimmed.strip_prefix("data:")?;
    let comma = rest.find(',')?;
    let meta = &rest[..comma];
    let payload = &rest[comma + 1..];
    if !meta.to_ascii_lowercase().contains(";base64") {
        return None;
    }
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("application/octet-stream")
        .trim()
        .to_ascii_lowercase();
    let bytes = decode_base64_standard(payload)?;
    if bytes.is_empty() || bytes.len() > MAX_SINGLE_ATTACHMENT_BYTES {
        return None;
    }
    Some((mime, bytes))
}

fn extension_for_mime_and_name(mime: &str, name: &str) -> (&'static str, &'static str) {
    match mime {
        "image/png" => ("png", "image"),
        "image/jpeg" | "image/jpg" => ("jpg", "image"),
        "image/webp" => ("webp", "image"),
        "image/gif" => ("gif", "image"),
        "video/mp4" => ("mp4", "video"),
        "video/webm" => ("webm", "video"),
        _ => {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
                ("jpg", "image")
            } else if lower.ends_with(".webp") {
                ("webp", "image")
            } else if lower.ends_with(".gif") {
                ("gif", "image")
            } else if lower.ends_with(".mp4") {
                ("mp4", "video")
            } else if lower.ends_with(".webm") {
                ("webm", "video")
            } else {
                ("png", "image")
            }
        }
    }
}

/// 解码反馈携带的图片/视频附件列表（含历史单图 `screenshot_data_uri` 回退与安全体积护栏）。
pub fn collect_decoded_attachments(input: &FeedbackSubmissionInput) -> Vec<DecodedFeedbackAttachment> {
    let mut out = Vec::new();
    let mut total_bytes = 0usize;

    let push_one = |out: &mut Vec<DecodedFeedbackAttachment>,
                    total_bytes: &mut usize,
                    name: &str,
                    kind_hint: &str,
                    uri: &str,
                    duration_sec: f64| {
        if out.len() >= MAX_ATTACHMENT_COUNT || uri.trim().is_empty() {
            return;
        }
        let Some((mime, bytes)) = parse_data_uri(uri) else {
            return;
        };
        if total_bytes.saturating_add(bytes.len()) > MAX_TOTAL_ATTACHMENTS_BYTES {
            return;
        }
        let (ext, inferred_kind) = extension_for_mime_and_name(&mime, name);
        let idx = out.len() + 1;
        let zip_entry_name = format!("attachments/attachment_{idx:02}.{ext}");
        let display_name = if name.trim().is_empty() {
            format!("attachment_{idx:02}.{ext}")
        } else {
            name.trim().to_string()
        };
        let kind = if kind_hint.trim().is_empty() {
            inferred_kind.to_string()
        } else {
            kind_hint.trim().to_string()
        };
        *total_bytes += bytes.len();
        out.push(DecodedFeedbackAttachment {
            zip_entry_name,
            display_name,
            kind,
            mime_type: mime,
            data_uri: uri.trim().to_string(),
            raw_bytes: bytes,
            duration_sec,
        });
    };

    for item in &input.screenshots {
        push_one(
            &mut out,
            &mut total_bytes,
            &item.name,
            &item.kind,
            &item.data_uri,
            item.duration_sec,
        );
    }
    if out.is_empty() && !input.screenshot_data_uri.trim().is_empty() {
        push_one(
            &mut out,
            &mut total_bytes,
            "screenshot.png",
            "image",
            &input.screenshot_data_uri,
            0.0,
        );
    }
    out
}

/// 构造脱敏诊断预览报告（自动读取本机真实磁盘日志/崩溃/WER 事件、真实 OS/RAM/DPI 快照并执行 10 维隐私脱敏）。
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

    let data_dir = resolve_feedback_data_dir(input.data_dir.as_deref());
    let mut raw_main = input.main_log_excerpt.clone();
    let mut raw_service = input.service_log_excerpt.clone();
    let mut raw_window_kit = input.window_kit_log_excerpt.clone();
    let mut raw_latest_crash = input.latest_crash_excerpt.clone();
    let mut raw_unclean_tail = String::new();
    let mut raw_wer_events = String::new();

    if input.include_logs {
        if let Some(ref dd) = data_dir {
            let logs_dir = dd.join("logs");
            if raw_main.is_empty() {
                raw_main = read_tail_lines_utf8(
                    &logs_dir.join("tools3000.log"),
                    MAX_LOG_TAIL_LINES,
                    MAX_LOG_TAIL_READ_BYTES,
                );
            }
            if raw_window_kit.is_empty() {
                raw_window_kit = read_tail_lines_utf8(
                    &logs_dir.join("window_kit.log"),
                    MAX_LOG_TAIL_LINES,
                    MAX_LOG_TAIL_READ_BYTES,
                );
            }
            let (crash_disk, unclean_disk) = read_latest_crash_summary_utf8(&dd.join("crashes"));
            if raw_latest_crash.is_empty() {
                raw_latest_crash = crash_disk;
            }
            raw_unclean_tail = unclean_disk;
        }
        if raw_service.is_empty()
            && let Some(pd) = std::env::var_os("ProgramData")
        {
            let svc_log = PathBuf::from(pd)
                .join("Tools3000")
                .join("logs")
                .join("Tools3000_Service.log");
            raw_service =
                read_tail_lines_utf8(&svc_log, MAX_LOG_TAIL_LINES, MAX_LOG_TAIL_READ_BYTES);
        }
        if input.main_log_excerpt.is_empty() && input.latest_crash_excerpt.is_empty() {
            raw_wer_events = query_recent_wer_crash_events_utf8();
        }
    }

    let redacted_main = if input.include_logs && !raw_main.is_empty() {
        let r = redact_sensitive_text(&raw_main);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let redacted_service = if input.include_logs && !raw_service.is_empty() {
        let r = redact_sensitive_text(&raw_service);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let redacted_window_kit = if input.include_logs && !raw_window_kit.is_empty() {
        let r = redact_sensitive_text(&raw_window_kit);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let redacted_unclean = if input.include_logs && !raw_unclean_tail.is_empty() {
        let r = redact_sensitive_text(&raw_unclean_tail);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let redacted_wer = if input.include_logs && !raw_wer_events.is_empty() {
        let r = redact_sensitive_text(&raw_wer_events);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };

    let mut redacted_crash = if input.include_logs && !raw_latest_crash.is_empty() {
        let r = redact_sensitive_text(&raw_latest_crash);
        total_redactions += r.total_replacements;
        r.redacted_text
    } else {
        String::new()
    };
    if !redacted_wer.is_empty() {
        if !redacted_crash.is_empty() {
            redacted_crash.push_str("\n\n");
        }
        redacted_crash.push_str(&redacted_wer);
    }

    let env = collect_real_environment_snapshot();
    let decoded_attachments = collect_decoded_attachments(input);
    let attachments_meta: Vec<Value> = decoded_attachments
        .iter()
        .map(|att| {
            let redacted_name = redact_sensitive_text(&att.display_name).redacted_text;
            json!({
                "name": att.zip_entry_name,
                "originalName": redacted_name,
                "kind": att.kind,
                "mimeType": att.mime_type,
                "size": att.raw_bytes.len(),
                "durationSec": att.duration_sec,
            })
        })
        .collect();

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
    if !attachments_meta.is_empty() {
        md.push_str(&format!("### Attachments ({})\n", attachments_meta.len()));
        for att in &attachments_meta {
            md.push_str(&format!(
                "- `{}` ({}, {} bytes)\n",
                att["name"].as_str().unwrap_or(""),
                att["kind"].as_str().unwrap_or("image"),
                att["size"].as_u64().unwrap_or(0)
            ));
        }
        md.push('\n');
    }
    md.push_str("### Environment Snapshot\n```json\n");
    md.push_str(&serde_json::to_string_pretty(&env).unwrap_or_else(|_| "{}".to_string()));
    md.push_str("\n```\n");
    if !redacted_main.is_empty() {
        md.push_str("\n### Redacted Log Excerpt\n```text\n");
        md.push_str(&redacted_main);
        md.push_str("\n```\n");
    }
    if !redacted_crash.is_empty() {
        md.push_str("\n### Crash / WER Diagnostics\n```text\n");
        md.push_str(&redacted_crash);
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
        redacted_window_kit_log: redacted_window_kit,
        redacted_latest_crash: redacted_crash,
        redacted_last_unclean_tail: redacted_unclean,
        redacted_wer_crash_events: redacted_wer,
        attachments: attachments_meta,
        markdown_report: md,
        github_issue_url,
        total_redactions,
        relay_configured,
        relay_endpoint,
        bundle_required: input.include_logs || !decoded_attachments.is_empty(),
    }
}

/// 打包脱敏诊断 `.zip`（`report.md` + `environment.json` + 脱敏日志/崩溃/WER + 截图/视频附件）。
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
    if !preview.redacted_window_kit_log.is_empty() {
        entries.push(ZipEntry::deflate_utf8(
            "window_kit_redacted.log",
            &preview.redacted_window_kit_log,
        ));
    }
    if !preview.redacted_latest_crash.is_empty() {
        entries.push(ZipEntry::deflate_utf8(
            "latest_crash_redacted.txt",
            &preview.redacted_latest_crash,
        ));
    }
    if !preview.redacted_last_unclean_tail.is_empty() {
        entries.push(ZipEntry::deflate_utf8(
            "last_unclean_tail_redacted.log",
            &preview.redacted_last_unclean_tail,
        ));
    }
    for att in collect_decoded_attachments(input) {
        entries.push(ZipEntry::store_bytes(att.zip_entry_name, att.raw_bytes));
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
