//! 零 FFI 直调 `tools3000_content_rs` SIMD 内容搜索核 + 纯内存多格式文档提取与大纯文本流式分块引擎。
//!
//! 关键安全与性能红线：
//! - 严格遵守 `SensitivePathGuard`（0 句柄触碰）与云占位文件跳过（0 云端回源水合）；
//! - 先打开只读句柄验证客户端 ACL 与 `(file_size, last_write_time)` 再查 `SlowFileCircuitBreaker` 与 `ContentTextCache`；
//! - `.eml` 走纯内存流式 `PlainText`（0 COM）；
//! - 加密 OLE2 魔数伪装的 OOXML (`.docx`/`.xlsx`/`.pptx`) 0 COM 直接跳过；
//! - 无 `%PDF-` 魔数或含 `/Encrypt` 加密标记的 PDF 0 COM 直接跳过；
//! - 大纯文本文件（最高 100MB）严格采用 256KiB 流式分块 + 跨块残行拼接 + 逐行 SIMD 匹配，绝不一次性整文件读入内存；
//! - 全部格式（含慢 PDF / ZipXml / RTF / 纯文本）提取+匹配耗时 `>= SLOW_FILE_TRIP_THRESHOLD_MS` 时统一登记 `SlowFileCircuitBreaker`；
//! - COM IFilter 格式严格走 `#540` `OutOfProcessIFilterRunner`，失败降级纯内存 OLE2 文本扫描。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use tools3000_content_rs::encoding::{T3kDetectedEncoding, detect_encoding_slice, read_utf16_unit};
use tools3000_content_rs::matcher::RustMultiTermMatcher;
use tools3000_content_rs::simd::find_ascii_bytes_simd;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Globalization::{CP_ACP, IsValidCodePage, MultiByteToWideChar};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN, FILE_GENERIC_READ, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileInformationByHandle, GetFileType,
    OPEN_EXISTING, ReadFile,
};
use windows::core::PCWSTR;

use crate::content::ifilter_runner::{
    DEFAULT_IFILTER_WORKER_TIMEOUT_MS, OutOfProcessIFilterOutcome,
    extract_ole2_binary_text_fallback, run_out_of_process_ifilter_extraction,
};
use crate::content::pdf_extractor::{
    extract_pdf_text_from_bytes_cancellable, should_fallback_pdf_to_isolated_ifilter,
};
use crate::content::policy::{
    ContentSnippet, SLOW_FILE_TRIP_THRESHOLD_MS, SlowFileCircuitBreaker, extract_extension_lower,
    is_pure_memory_zip_xml_extension, is_windows_ifilter_extension, normalize_extension,
};
use crate::content::rtf_extractor::{extract_rtf_from_bytes, has_rtf_header};
use crate::content::text_cache::ContentTextCache;
use crate::content::zip_xml_extractor::{
    extract_zip_xml_text_from_bytes_cancellable, strip_xml_tags_preserving_paragraphs,
};
use crate::index::sensitive_guard::is_sensitive_credential_path;
use crate::win_utils::{
    OwnedHandle, filetime_to_u64, is_cloud_placeholder_attrs, monotonic_tick_ms, to_wide_null,
};

pub use crate::content::pdf_extractor::{
    extract_pdf_text_from_bytes, should_skip_pdf_without_com,
};
pub use crate::content::rtf_extractor::extract_rtf_plain_text;
pub use crate::content::zip_xml_extractor::{
    OLE2_MAGIC, extract_zip_xml_text_from_bytes, has_ole2_compound_header,
    should_skip_encrypted_ooxml_without_com,
};

pub const MAX_CONTENT_FILE_BYTES: u64 = 100 * 1024 * 1024;
const PLAIN_TEXT_STREAM_CHUNK_BYTES: usize = 256 * 1024;
const MAX_STREAM_LINE_BYTES: usize = 1024 * 1024;
const MAX_STREAM_LINE_OVERLAP_BYTES: usize = 4096;
const MAX_STREAM_LINE_UNITS: usize = 512 * 1024;
const MAX_STREAM_LINE_OVERLAP_UNITS: usize = 2048;

/// 默认支持的纯文本扩展名集合（明确包含 `.eml`，0 COM 风险）。
pub const DEFAULT_PLAIN_TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "jsonc", "json5", "yaml", "yml", "toml",
    "xml", "xaml", "ini", "cfg", "conf", "config", "properties", "env", "reg", "lock", "plist",
    "prefs", "eml", "rtf", "html", "htm", "xhtml", "css", "scss", "sass", "less", "js", "jsx",
    "mjs", "cjs", "ts", "tsx", "mts", "cts", "rs", "c", "h", "cpp", "hpp", "hxx", "inl", "cc",
    "cxx", "rc", "def", "cs", "go", "zig", "v", "nim", "odin", "java", "kt", "kts", "scala",
    "groovy", "dart", "swift", "m", "mm", "py", "pyw", "rb", "php", "pl", "pm", "lua", "sh",
    "bash", "zsh", "ps1", "psm1", "psd1", "bat", "cmd", "vbs", "ahk", "au3", "sql", "prc", "fnc",
    "trg", "pks", "pkb", "pls", "proto", "graphql", "gql", "thrift", "prisma", "schema", "avsc",
    "dbml", "cmake", "gradle", "diff", "patch", "tex", "bib", "rst", "org", "adoc", "ch", "pld",
    "abap", "vue", "svelte", "astro", "asm", "s", "glsl", "hlsl", "vert", "frag", "geom", "comp",
    "shader", "wgsl",
];

#[derive(Debug, Clone, Default)]
pub struct ContentFormatFilter {
    pub custom_exts: HashSet<String>,
    pub disabled_exts: HashSet<String>,
}

impl ContentFormatFilter {
    pub fn from_lists(custom: &[String], disabled: &[String]) -> Self {
        Self {
            custom_exts: custom
                .iter()
                .map(|s| normalize_extension(s))
                .filter(|s| !s.is_empty())
                .collect(),
            disabled_exts: disabled
                .iter()
                .map(|s| normalize_extension(s))
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }
}

extern "C" fn collect_snippet_cb(
    ctx: *mut core::ffi::c_void,
    line_number: u32,
    line_ptr: *const u16,
    line_len: usize,
    match_offset: u32,
    match_length: u32,
) {
    if ctx.is_null() || line_ptr.is_null() || line_len == 0 {
        return;
    }
    let out = unsafe { &mut *(ctx as *mut Vec<ContentSnippet>) };
    let slice = unsafe { std::slice::from_raw_parts(line_ptr, line_len) };
    out.push(ContentSnippet {
        line_number,
        line_content: String::from_utf16_lossy(slice),
        match_offset,
        match_length,
    });
}

/// 零 FFI 直接调用 `tools3000_content_rs::matcher::RustMultiTermMatcher` 匹配 UTF-16 文档并收集片段。
pub fn match_text_with_rust_simd_kernel<F>(
    full_text: &str,
    query_terms: &[String],
    case_sensitive: bool,
    max_snippets: usize,
    is_cancelled: &F,
) -> Vec<ContentSnippet>
where
    F: Fn() -> bool,
{
    if full_text.is_empty() || query_terms.is_empty() || is_cancelled() {
        return Vec::new();
    }

    // 纯 ASCII 单/多词极速 SIMD 预检（仅在文本与全部关键词均为纯 ASCII 时秒拒，绝不误拒拉丁变音/德文/土耳其文折叠）
    if !case_sensitive && full_text.is_ascii() && query_terms.iter().all(|t| t.is_ascii()) {
        let hay = full_text.as_bytes();
        for term in query_terms {
            if term.is_empty() {
                continue;
            }
            if find_ascii_bytes_simd(hay, term.as_bytes(), false).is_none() {
                return Vec::new();
            }
        }
    }

    let term_u16_owned: Vec<Vec<u16>> = query_terms
        .iter()
        .filter(|t| !t.is_empty())
        .map(|t| t.encode_utf16().collect())
        .collect();
    if term_u16_owned.is_empty() {
        return Vec::new();
    }
    let term_slices: Vec<&[u16]> = term_u16_owned.iter().map(Vec::as_slice).collect();

    let mut matcher = RustMultiTermMatcher::new(&term_slices, case_sensitive, max_snippets.max(1));
    if !matcher.has_valid_terms() {
        return Vec::new();
    }

    let mut line_buf: Vec<u16> = Vec::with_capacity(256);
    for (idx, line) in full_text.split('\n').enumerate() {
        if (idx & 0xFF) == 0 && is_cancelled() {
            return Vec::new();
        }
        line_buf.clear();
        line_buf.extend(line.encode_utf16());
        matcher.process_line((idx + 1) as u32, &line_buf);
        if matcher.can_stop_early() {
            break;
        }
    }

    let mut collected: Vec<ContentSnippet> = Vec::new();
    let ok = matcher.finalize(
        Some(collect_snippet_cb),
        (&mut collected as *mut Vec<ContentSnippet>).cast(),
    );
    if ok { collected } else { Vec::new() }
}

/// 解码原始文本字节（直接调用 `tools3000_content_rs::encoding::detect_encoding_slice`）。
pub fn decode_plain_text_bytes(data: &[u8]) -> Option<String> {
    if data.is_empty() {
        return None;
    }
    let (enc, bom_len) = detect_encoding_slice(data);
    let body = &data[bom_len.min(data.len())..];
    match enc {
        T3kDetectedEncoding::UnknownBinary => None,
        T3kDetectedEncoding::Utf8 | T3kDetectedEncoding::MixedText => {
            Some(String::from_utf8_lossy(body).into_owned())
        }
        T3kDetectedEncoding::Utf16Le => {
            let count = body.len() / 2;
            let mut units = Vec::with_capacity(count);
            for i in 0..count {
                units.push(read_utf16_unit(body, i, false));
            }
            Some(String::from_utf16_lossy(&units))
        }
        T3kDetectedEncoding::Utf16Be => {
            let count = body.len() / 2;
            let mut units = Vec::with_capacity(count);
            for i in 0..count {
                units.push(read_utf16_unit(body, i, true));
            }
            Some(String::from_utf16_lossy(&units))
        }
        T3kDetectedEncoding::Gbk => Some(decode_gbk_with_win32(body)),
    }
}

fn resolve_gbk_code_page() -> u32 {
    if unsafe { IsValidCodePage(936) }.as_bool() {
        936u32
    } else if unsafe { IsValidCodePage(54936) }.as_bool() {
        54936u32
    } else {
        CP_ACP
    }
}

fn decode_gbk_with_win32(bytes: &[u8]) -> String {
    let cp = resolve_gbk_code_page();
    let needed = unsafe { MultiByteToWideChar(cp, Default::default(), bytes, None) };
    if needed <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; needed as usize];
    let written =
        unsafe { MultiByteToWideChar(cp, Default::default(), bytes, Some(wide.as_mut_slice())) };
    if written <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    String::from_utf16_lossy(&wide[..written as usize])
}

/// 将单行原始字节高效解码为 UTF-16 码元并写入复用缓冲（0 中间 String 分配）。
fn decode_stream_line_to_u16(
    line_bytes: &[u8],
    enc: T3kDetectedEncoding,
    gbk_cp: u32,
    out_u16: &mut Vec<u16>,
) {
    out_u16.clear();
    let trimmed = line_bytes.strip_suffix(b"\r").unwrap_or(line_bytes);
    if trimmed.is_empty() {
        return;
    }

    // 极速纯 ASCII 路径
    if trimmed.is_ascii() {
        out_u16.reserve(trimmed.len());
        out_u16.extend(trimmed.iter().map(|&b| b as u16));
        return;
    }

    if matches!(enc, T3kDetectedEncoding::Utf8 | T3kDetectedEncoding::MixedText)
        && let Ok(s) = std::str::from_utf8(trimmed)
    {
        out_u16.extend(s.encode_utf16());
        return;
    }

    // GBK 或 MixedText 非法 UTF-8 行经 Win32 MultiByteToWideChar 还原
    let needed = unsafe { MultiByteToWideChar(gbk_cp, Default::default(), trimmed, None) };
    if needed > 0 {
        out_u16.resize(needed as usize, 0);
        let written = unsafe {
            MultiByteToWideChar(
                gbk_cp,
                Default::default(),
                trimmed,
                Some(out_u16.as_mut_slice()),
            )
        };
        if written > 0 {
            out_u16.truncate(written as usize);
            return;
        }
        out_u16.clear();
    }

    if CP_ACP != gbk_cp {
        let needed_acp = unsafe { MultiByteToWideChar(CP_ACP, Default::default(), trimmed, None) };
        if needed_acp > 0 {
            out_u16.resize(needed_acp as usize, 0);
            let written_acp = unsafe {
                MultiByteToWideChar(
                    CP_ACP,
                    Default::default(),
                    trimmed,
                    Some(out_u16.as_mut_slice()),
                )
            };
            if written_acp > 0 {
                out_u16.truncate(written_acp as usize);
                return;
            }
            out_u16.clear();
        }
    }

    let lossy = String::from_utf8_lossy(trimmed);
    out_u16.extend(lossy.encode_utf16());
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

#[inline]
fn is_psd_utf16_text_unit(u: u16) -> bool {
    (0x0020..=0x007E).contains(&u)
        || (0x2000..=0x206F).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0x3040..=0x30FF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || (0xAC00..=0xD7AF).contains(&u)
        || (0xFF00..=0xFFEF).contains(&u)
}

fn should_keep_psd_utf16_run(units: &[u16]) -> bool {
    if units.len() < 2 {
        return false;
    }
    let has_cjk_or_kana_or_hangul = units.iter().any(|&u| {
        (0x3040..=0x30FF).contains(&u)
            || (0x3400..=0x4DBF).contains(&u)
            || (0x4E00..=0x9FFF).contains(&u)
            || (0xAC00..=0xD7AF).contains(&u)
    });
    if has_cjk_or_kana_or_hangul {
        return true;
    }
    units.len() >= 3
        && units
            .iter()
            .any(|&u| (0x0030..=0x0039).contains(&u) || (0x0041..=0x005A).contains(&u) || (0x0061..=0x007A).contains(&u))
}

/// 纯内存 PSD / PSB / AI 文本提取（支持可取消检查）：
/// - 对含 `%PDF-` 头的 `.ai` 调用 `extract_pdf_text_from_bytes_cancellable` 合并提取；
/// - 跳过 PSD/PSB 尾部纯像素图像区；
/// - 解析 XMP 与 `TySh` UTF-16BE 图层文本，完整保留 CJK/假名/韩文/全角与常用标点。
pub fn extract_psd_ai_text_from_bytes_cancellable<F>(data: &[u8], is_cancelled: &F) -> Option<String>
where
    F: Fn() -> bool,
{
    if data.len() < 12 || is_cancelled() {
        return None;
    }

    let mut out = String::new();

    // 1. 若为 PDF 封装的现代 `.ai` 文件，先执行完整 PDF 文本提取并合并
    let header_probe = &data[..data.len().min(1024)];
    if find_bytes(header_probe, b"%PDF-").is_some()
        && let Some(pdf_text) = extract_pdf_text_from_bytes_cancellable(data, is_cancelled)
    {
        out.push_str(&pdf_text);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    if is_cancelled() {
        return None;
    }

    // 2. 计算 PSD/PSB 元数据与图层区终点，跳过尾部数十 MB 纯像素区
    let mut scan_end = data.len();
    if data.len() >= 30 && &data[0..4] == b"8BPS" {
        let ver = u16::from_be_bytes([data[4], data[5]]);
        let mut pos = 26usize;
        if pos + 4 <= data.len() {
            let color_len = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
            pos = pos.saturating_add(4).saturating_add(color_len).min(data.len());
            if pos + 4 <= data.len() {
                let ir_len = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
                pos = pos.saturating_add(4).saturating_add(ir_len).min(data.len());
                if ver == 1 && pos + 4 <= data.len() {
                    let lm_len =
                        u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
                    scan_end = pos.saturating_add(4).saturating_add(lm_len).min(data.len());
                } else if ver == 2 && pos + 8 <= data.len() {
                    let lm_len = u64::from_be_bytes([
                        data[pos],
                        data[pos + 1],
                        data[pos + 2],
                        data[pos + 3],
                        data[pos + 4],
                        data[pos + 5],
                        data[pos + 6],
                        data[pos + 7],
                    ]) as usize;
                    scan_end = pos.saturating_add(8).saturating_add(lm_len).min(data.len());
                }
            }
        }
    }

    let head = &data[..scan_end];
    if let Some(xs) = find_bytes(head, b"<?xpacket")
        && let Some(xe) = find_bytes(&head[xs..], b"</xpacket>")
    {
        let xmp = String::from_utf8_lossy(&head[xs..xs + xe + 10]);
        let xmp_plain = strip_xml_tags_preserving_paragraphs(&xmp, is_cancelled);
        if !xmp_plain.is_empty() {
            out.push_str(&xmp_plain);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
    }

    let mut pos = 0usize;
    let mut iter = 0usize;
    while pos + 4 < head.len() {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return None;
        }
        let Some(rel) = find_bytes(&head[pos..], b"TySh") else {
            break;
        };
        let base = pos + rel + 4;
        let limit = base.saturating_add(8192).min(head.len());
        let mut k = base;
        let mut units: Vec<u16> = Vec::with_capacity(64);
        while k + 1 < limit {
            let first_u = u16::from_be_bytes([head[k], head[k + 1]]);
            if is_psd_utf16_text_unit(first_u) {
                units.clear();
                while k + 1 < limit {
                    let u = u16::from_be_bytes([head[k], head[k + 1]]);
                    if is_psd_utf16_text_unit(u) {
                        units.push(u);
                        k += 2;
                    } else {
                        break;
                    }
                }
                if should_keep_psd_utf16_run(&units) {
                    let s = String::from_utf16_lossy(&units);
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        out.push_str(trimmed);
                        out.push('\n');
                    }
                }
            } else {
                k += 1;
            }
        }
        pos = base;
    }

    if out.trim().is_empty() { None } else { Some(out) }
}

/// 纯内存 PSD / PSB / AI 文本提取（保持既有公共签名兼容）。
pub fn extract_psd_ai_text_from_bytes(data: &[u8]) -> Option<String> {
    extract_psd_ai_text_from_bytes_cancellable(data, &|| false)
}

/// 纯内存 DXF CAD 文本实体提取（组码 `1` 与 `3` 后紧跟的文本行）。
pub fn extract_dxf_text_from_bytes(data: &[u8]) -> Option<String> {
    let text = decode_plain_text_bytes(data)?;
    let mut out = String::new();
    let mut next_is_text = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if next_is_text {
            next_is_text = false;
            if !trimmed.is_empty() {
                out.push_str(trimmed);
                out.push('\n');
            }
        } else if trimmed == "1" || trimmed == "3" {
            next_is_text = true;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn read_remaining_file_bytes<F>(
    handle: HANDLE,
    mut buf: Vec<u8>,
    file_size: u64,
    is_cancelled: &F,
) -> Option<Vec<u8>>
where
    F: Fn() -> bool,
{
    let cap = file_size.min(MAX_CONTENT_FILE_BYTES) as usize;
    let mut chunk = [0u8; 65_536];
    while buf.len() < cap {
        if is_cancelled() {
            return None;
        }
        let mut got = 0u32;
        let ok = unsafe { ReadFile(handle, Some(&mut chunk), Some(&mut got), None) };
        if ok.is_err() || got == 0 {
            break;
        }
        let take = (got as usize).min(cap - buf.len());
        buf.extend_from_slice(&chunk[..take]);
    }
    Some(buf)
}

/// 统一内容搜索引擎（协调缓存、毒丸熔断器、流式纯文本、纯内存多格式提取与进程外 IFilter 隔离）。
pub struct ContentSearchEngine {
    pub text_cache: Arc<ContentTextCache>,
    pub slow_breaker: Arc<SlowFileCircuitBreaker>,
}

impl Default for ContentSearchEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentSearchEngine {
    pub fn new() -> Self {
        Self {
            text_cache: Arc::new(ContentTextCache::default()),
            slow_breaker: Arc::new(SlowFileCircuitBreaker::default()),
        }
    }

    pub fn can_search_extension(ext: &str, filter: Option<&ContentFormatFilter>) -> bool {
        let norm = normalize_extension(ext);
        if norm.is_empty() {
            return false;
        }
        if let Some(f) = filter {
            if f.disabled_exts.contains(&norm) {
                return false;
            }
            if f.custom_exts.contains(&norm) {
                return true;
            }
        }
        DEFAULT_PLAIN_TEXT_EXTENSIONS.contains(&norm.as_str())
            || is_pure_memory_zip_xml_extension(&norm)
            || is_windows_ifilter_extension(&norm)
            || matches!(norm.as_str(), "pdf" | "psd" | "psb" | "ai" | "dxf" | "ofd" | "xps" | "cdr")
    }

    /// 流式分块搜索纯文本文件（256KiB 块 + 跨块残行拼接 + 编码探测 + 逐行 `RustMultiTermMatcher`），
    /// 严禁对最大 100MB 文本一次性分配全量 `Vec<u8>` + `String`。
    #[allow(clippy::too_many_arguments)]
    fn search_plain_text_streaming<F>(
        &self,
        handle: HANDLE,
        file_path: &str,
        file_size: u64,
        last_write: u64,
        query_terms: &[String],
        case_sensitive: bool,
        max_snippets: usize,
        is_cancelled: &F,
    ) -> Vec<ContentSnippet>
    where
        F: Fn() -> bool,
    {
        let mut chunk = vec![0u8; PLAIN_TEXT_STREAM_CHUNK_BYTES];
        let mut first_len = 0usize;
        while first_len < chunk.len() && (first_len as u64) < file_size {
            if is_cancelled() {
                return Vec::new();
            }
            let mut got = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle,
                    Some(&mut chunk[first_len..]),
                    Some(&mut got),
                    None,
                )
            };
            if ok.is_err() || got == 0 {
                break;
            }
            first_len += got as usize;
        }
        if first_len == 0 {
            return Vec::new();
        }

        // 无 `.rtf` 扩展名但文件头带 `{\rtf` 魔数时转入 RTF 富文本提取（并复用文本缓存）
        let header_sample_len = first_len.min(8192);
        if has_rtf_header(&chunk[..header_sample_len]) {
            if let Some((cached_text, truncated)) =
                self.text_cache.get_with_truncation(file_path, file_size, last_write)
            {
                let hits = match_text_with_rust_simd_kernel(
                    &cached_text,
                    query_terms,
                    case_sensitive,
                    max_snippets,
                    is_cancelled,
                );
                if !hits.is_empty() || !truncated {
                    return hits;
                }
            }
            let mut initial = Vec::with_capacity((file_size as usize).min(1024 * 1024));
            initial.extend_from_slice(&chunk[..first_len]);
            let Some(full_bytes) = read_remaining_file_bytes(handle, initial, file_size, is_cancelled)
            else {
                return Vec::new();
            };
            let extracted = extract_rtf_from_bytes(&full_bytes, is_cancelled).unwrap_or_default();
            if !is_cancelled() {
                self.text_cache.put(file_path, file_size, last_write, &extracted);
            }
            if extracted.is_empty() {
                return Vec::new();
            }
            return match_text_with_rust_simd_kernel(
                &extracted,
                query_terms,
                case_sensitive,
                max_snippets,
                is_cancelled,
            );
        }

        // 若整文件为偶数字节，首块样本长度向下对齐到偶数，确保无 BOM UTF-16 探测不被奇数读长误判
        let detect_len = if file_size.is_multiple_of(2) && first_len >= 2 {
            first_len & !1usize
        } else {
            first_len
        };
        let (enc, bom_len) = detect_encoding_slice(&chunk[..detect_len]);
        if enc == T3kDetectedEncoding::UnknownBinary {
            return Vec::new();
        }

        let single_chunk_whole_file = (first_len as u64) >= file_size;
        if single_chunk_whole_file
            && !matches!(enc, T3kDetectedEncoding::Utf16Le | T3kDetectedEncoding::Utf16Be)
            && !case_sensitive
            && query_terms.iter().all(|t| t.is_ascii())
        {
            let body = &chunk[bom_len.min(first_len)..first_len];
            if body.is_ascii() {
                for term in query_terms {
                    if term.is_empty() {
                        continue;
                    }
                    if find_ascii_bytes_simd(body, term.as_bytes(), false).is_none() {
                        return Vec::new();
                    }
                }
            }
        }

        let term_u16_owned: Vec<Vec<u16>> = query_terms
            .iter()
            .filter(|t| !t.is_empty())
            .map(|t| t.encode_utf16().collect())
            .collect();
        if term_u16_owned.is_empty() {
            return Vec::new();
        }
        let term_slices: Vec<&[u16]> = term_u16_owned.iter().map(Vec::as_slice).collect();
        let mut matcher =
            RustMultiTermMatcher::new(&term_slices, case_sensitive, max_snippets.max(1));
        if !matcher.has_valid_terms() {
            return Vec::new();
        }

        let mut line_number: u32 = 1;
        let mut stop_early = false;
        let mut cur_len = first_len;
        let mut start_in_chunk = bom_len.min(first_len);

        if matches!(enc, T3kDetectedEncoding::Utf16Le | T3kDetectedEncoding::Utf16Be) {
            let is_be = enc == T3kDetectedEncoding::Utf16Be;
            let mut odd_byte: Option<u8> = None;
            let mut carry_u16: Vec<u16> = Vec::with_capacity(256);

            loop {
                if is_cancelled() {
                    return Vec::new();
                }
                let slice = &chunk[start_in_chunk..cur_len];
                let mut i = 0usize;
                if let Some(prev_b) = odd_byte.take()
                    && !slice.is_empty()
                {
                    let cu = if is_be {
                        u16::from_be_bytes([prev_b, slice[0]])
                    } else {
                        u16::from_le_bytes([prev_b, slice[0]])
                    };
                    i = 1;
                    if cu == 0x000A {
                        if carry_u16.last() == Some(&0x000D) {
                            carry_u16.pop();
                        }
                        matcher.process_line(line_number, &carry_u16);
                        line_number = line_number.saturating_add(1);
                        carry_u16.clear();
                        if matcher.can_stop_early() {
                            stop_early = true;
                        }
                    } else {
                        carry_u16.push(cu);
                    }
                }

                while !stop_early && i + 1 < slice.len() {
                    let cu = if is_be {
                        u16::from_be_bytes([slice[i], slice[i + 1]])
                    } else {
                        u16::from_le_bytes([slice[i], slice[i + 1]])
                    };
                    i += 2;
                    if cu == 0x000A {
                        if carry_u16.last() == Some(&0x000D) {
                            carry_u16.pop();
                        }
                        matcher.process_line(line_number, &carry_u16);
                        line_number = line_number.saturating_add(1);
                        carry_u16.clear();
                        if matcher.can_stop_early() {
                            stop_early = true;
                            break;
                        }
                    } else {
                        carry_u16.push(cu);
                        if carry_u16.len() >= MAX_STREAM_LINE_UNITS {
                            matcher.process_line(line_number, &carry_u16);
                            if matcher.can_stop_early() {
                                stop_early = true;
                                break;
                            }
                            let keep = MAX_STREAM_LINE_OVERLAP_UNITS.min(carry_u16.len());
                            let drain_end = carry_u16.len() - keep;
                            carry_u16.drain(..drain_end);
                        }
                    }
                }

                if stop_early {
                    break;
                }
                if i < slice.len() {
                    odd_byte = Some(slice[i]);
                }
                if single_chunk_whole_file {
                    break;
                }

                let mut got = 0u32;
                let ok = unsafe { ReadFile(handle, Some(&mut chunk), Some(&mut got), None) };
                if ok.is_err() || got == 0 {
                    break;
                }
                cur_len = got as usize;
                start_in_chunk = 0;
            }

            if !stop_early && !carry_u16.is_empty() {
                if carry_u16.last() == Some(&0x000D) {
                    carry_u16.pop();
                }
                matcher.process_line(line_number, &carry_u16);
            }
        } else {
            let gbk_cp = resolve_gbk_code_page();
            let mut carry_bytes: Vec<u8> = Vec::new();
            let mut line_u16: Vec<u16> = Vec::with_capacity(256);

            loop {
                if is_cancelled() {
                    return Vec::new();
                }
                let slice = &chunk[start_in_chunk..cur_len];
                let mut line_start = 0usize;

                for (idx, &b) in slice.iter().enumerate() {
                    if b == b'\n' {
                        let seg = &slice[line_start..idx];
                        if carry_bytes.is_empty() {
                            decode_stream_line_to_u16(seg, enc, gbk_cp, &mut line_u16);
                        } else {
                            let remain = MAX_STREAM_LINE_BYTES.saturating_sub(carry_bytes.len());
                            let take = seg.len().min(remain);
                            carry_bytes.extend_from_slice(&seg[..take]);
                            decode_stream_line_to_u16(&carry_bytes, enc, gbk_cp, &mut line_u16);
                            carry_bytes.clear();
                        }
                        matcher.process_line(line_number, &line_u16);
                        line_number = line_number.saturating_add(1);
                        line_start = idx + 1;
                        if matcher.can_stop_early() {
                            stop_early = true;
                            break;
                        }
                    }
                }

                if stop_early {
                    break;
                }

                // 跨块残行拼接；若无换行的超长单行超过保护阈值，则保留重叠尾段后先行匹配，避免 OOM
                if line_start < slice.len() {
                    let rem = &slice[line_start..];
                    if carry_bytes.len() + rem.len() <= MAX_STREAM_LINE_BYTES {
                        carry_bytes.extend_from_slice(rem);
                    } else {
                        let take = MAX_STREAM_LINE_BYTES.saturating_sub(carry_bytes.len());
                        carry_bytes.extend_from_slice(&rem[..take.min(rem.len())]);
                        decode_stream_line_to_u16(&carry_bytes, enc, gbk_cp, &mut line_u16);
                        matcher.process_line(line_number, &line_u16);
                        if matcher.can_stop_early() {
                            stop_early = true;
                            break;
                        }
                        let keep = MAX_STREAM_LINE_OVERLAP_BYTES.min(carry_bytes.len());
                        let mut cut = carry_bytes.len() - keep;
                        if matches!(enc, T3kDetectedEncoding::Utf8 | T3kDetectedEncoding::MixedText) {
                            while cut < carry_bytes.len() && (carry_bytes[cut] & 0xC0) == 0x80 {
                                cut += 1;
                            }
                        }
                        carry_bytes.drain(..cut);
                        if take < rem.len() {
                            let tail = &rem[take..];
                            let allow = MAX_STREAM_LINE_BYTES.saturating_sub(carry_bytes.len());
                            carry_bytes.extend_from_slice(&tail[..tail.len().min(allow)]);
                        }
                    }
                }

                if single_chunk_whole_file {
                    break;
                }

                let mut got = 0u32;
                let ok = unsafe { ReadFile(handle, Some(&mut chunk), Some(&mut got), None) };
                if ok.is_err() || got == 0 {
                    break;
                }
                cur_len = got as usize;
                start_in_chunk = 0;
            }

            if !stop_early && !carry_bytes.is_empty() {
                decode_stream_line_to_u16(&carry_bytes, enc, gbk_cp, &mut line_u16);
                matcher.process_line(line_number, &line_u16);
            }
        }

        if is_cancelled() {
            return Vec::new();
        }
        let mut collected: Vec<ContentSnippet> = Vec::new();
        let ok = matcher.finalize(
            Some(collect_snippet_cb),
            (&mut collected as *mut Vec<ContentSnippet>).cast(),
        );
        if ok { collected } else { Vec::new() }
    }

    /// 在客户端权限上下文安全搜索单个文件内容（先打开句柄校验 ACL 与非云占位，再查熔断器/缓存/提取）。
    pub fn search_file<F>(
        &self,
        file_path: &str,
        query_terms: &[String],
        case_sensitive: bool,
        max_snippets: usize,
        is_cancelled: &F,
        filter: Option<&ContentFormatFilter>,
    ) -> Vec<ContentSnippet>
    where
        F: Fn() -> bool,
    {
        if query_terms.is_empty() || is_cancelled() || is_sensitive_credential_path(file_path) {
            return Vec::new();
        }
        let ext = extract_extension_lower(file_path);
        if !Self::can_search_extension(&ext, filter) {
            return Vec::new();
        }

        // 先打开只读句柄验证 ACL、文件类型与非云占位符（绝不先查缓存绕过 ACL！）
        let wide = to_wide_null(file_path);
        let raw_h = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        };
        let Ok(h) = raw_h else {
            return Vec::new();
        };
        let Some(owned_file) = OwnedHandle::new(h) else {
            return Vec::new();
        };

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            if GetFileType(owned_file.raw()) != FILE_TYPE_DISK
                || GetFileInformationByHandle(owned_file.raw(), &mut info).is_err()
            {
                return Vec::new();
            }
        }
        let attrs = info.dwFileAttributes;
        if (attrs & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)) != 0
            || is_cloud_placeholder_attrs(attrs)
        {
            return Vec::new();
        }

        let file_size = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);
        let last_write = filetime_to_u64(info.ftLastWriteTime);
        if file_size == 0 || file_size > MAX_CONTENT_FILE_BYTES {
            return Vec::new();
        }

        // 毒丸慢文件熔断器 O(1) 校验（按 path + file_size + last_write + TTL 自动失效）
        if self
            .slow_breaker
            .should_skip(file_path, file_size, last_write, monotonic_tick_ms())
        {
            return Vec::new();
        }

        let op_start = Instant::now();
        let is_zip_xml = is_pure_memory_zip_xml_extension(&ext);
        let is_ifilter = is_windows_ifilter_extension(&ext);
        let is_rich_doc = is_zip_xml
            || is_ifilter
            || matches!(ext.as_str(), "pdf" | "psd" | "psb" | "ai" | "dxf" | "rtf");

        let hits = if !is_rich_doc {
            // 非富文档纯文本路径：走 256KiB 流式分块读取与逐行 SIMD 匹配（不分配全量内存）
            self.search_plain_text_streaming(
                owned_file.raw(),
                file_path,
                file_size,
                last_write,
                query_terms,
                case_sensitive,
                max_snippets,
                is_cancelled,
            )
        } else {
            // 富文档路径：先查 flate2 压缩全文缓存
            let use_cache = is_zip_xml
                || is_ifilter
                || matches!(ext.as_str(), "pdf" | "psd" | "psb" | "ai" | "rtf");

            let mut cache_handled: Option<Vec<ContentSnippet>> = None;
            if use_cache
                && let Some((cached_text, truncated)) =
                    self.text_cache.get_with_truncation(file_path, file_size, last_write)
            {
                let cached_hits = match_text_with_rust_simd_kernel(
                    &cached_text,
                    query_terms,
                    case_sensitive,
                    max_snippets,
                    is_cancelled,
                );
                if !cached_hits.is_empty() || !truncated {
                    cache_handled = Some(cached_hits);
                }
            }

            if let Some(res) = cache_handled {
                res
            } else if let Some(raw_bytes) = read_remaining_file_bytes(
                owned_file.raw(),
                Vec::with_capacity((file_size as usize).min(1024 * 1024)),
                file_size,
                is_cancelled,
            ) {
                let extracted_opt: Option<String> = if is_zip_xml {
                    extract_zip_xml_text_from_bytes_cancellable(&ext, &raw_bytes, is_cancelled)
                } else if ext == "pdf" {
                    let pure = extract_pdf_text_from_bytes_cancellable(&raw_bytes, is_cancelled);
                    if pure.is_some() || is_cancelled() {
                        pure
                    } else if should_fallback_pdf_to_isolated_ifilter(&raw_bytes) {
                        // 合法非加密且含旧编码流（LZW/ASCII85/ASCIIHex）的 PDF 走进程外隔离 Worker
                        let worker_res = run_out_of_process_ifilter_extraction(
                            owned_file.raw(),
                            file_path,
                            &ext,
                            file_size,
                            last_write,
                            &self.slow_breaker,
                            is_cancelled,
                            DEFAULT_IFILTER_WORKER_TIMEOUT_MS,
                        );
                        if worker_res.outcome == OutOfProcessIFilterOutcome::ExtractedOk
                            && !worker_res.extracted_text.is_empty()
                        {
                            Some(worker_res.extracted_text)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else if matches!(ext.as_str(), "psd" | "psb" | "ai") {
                    extract_psd_ai_text_from_bytes_cancellable(&raw_bytes, is_cancelled)
                } else if ext == "dxf" {
                    extract_dxf_text_from_bytes(&raw_bytes)
                } else if ext == "rtf" {
                    extract_rtf_from_bytes(&raw_bytes, is_cancelled)
                } else if is_ifilter {
                    // 现代 ZIP 壳 WPS/ET/DPS 优先纯内存 ZipXml 提取，避免无谓触发 COM IFilter
                    let is_zip_wps = matches!(ext.as_str(), "wps" | "et" | "dps")
                        && raw_bytes.len() >= 4
                        && raw_bytes[0..2] == [0x50, 0x4B]
                        && !has_ole2_compound_header(&raw_bytes);
                    if is_zip_wps {
                        extract_zip_xml_text_from_bytes_cancellable(&ext, &raw_bytes, is_cancelled)
                    } else {
                        // 主进程硬禁 query.dll：统一委托 #540 进程外短命 Worker，失败优雅降级纯内存 OLE2 扫描
                        let worker_res = run_out_of_process_ifilter_extraction(
                            owned_file.raw(),
                            file_path,
                            &ext,
                            file_size,
                            last_write,
                            &self.slow_breaker,
                            is_cancelled,
                            DEFAULT_IFILTER_WORKER_TIMEOUT_MS,
                        );
                        if worker_res.outcome == OutOfProcessIFilterOutcome::ExtractedOk
                            && !worker_res.extracted_text.is_empty()
                        {
                            Some(worker_res.extracted_text)
                        } else if !is_cancelled() && has_ole2_compound_header(&raw_bytes) {
                            let fallback = extract_ole2_binary_text_fallback(&raw_bytes, 1_048_576);
                            if fallback.is_empty() {
                                None
                            } else {
                                Some(fallback)
                            }
                        } else {
                            None
                        }
                    }
                } else {
                    decode_plain_text_bytes(&raw_bytes)
                };

                let extracted = extracted_opt.unwrap_or_default();
                if use_cache && !is_cancelled() {
                    self.text_cache
                        .put(file_path, file_size, last_write, &extracted);
                }
                if extracted.is_empty() || is_cancelled() {
                    Vec::new()
                } else {
                    match_text_with_rust_simd_kernel(
                        &extracted,
                        query_terms,
                        case_sensitive,
                        max_snippets,
                        is_cancelled,
                    )
                }
            } else {
                Vec::new()
            }
        };

        // 全格式慢文件毒丸熔断记录（含慢 PDF / ZipXml / RTF / 超大纯文本，取消态绝不误熔断）
        if !is_cancelled() {
            let elapsed_ms = op_start.elapsed().as_millis() as u64;
            if elapsed_ms >= SLOW_FILE_TRIP_THRESHOLD_MS {
                self.slow_breaker.record_slow_file(
                    file_path,
                    file_size,
                    last_write,
                    elapsed_ms,
                    monotonic_tick_ms(),
                );
            }
        }

        hits
    }
}
