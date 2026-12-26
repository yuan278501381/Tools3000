//! 零 FFI 直调 `tools3000_content_rs` SIMD 内容搜索核 + 5 大纯内存文档提取器。
//!
//! 关键安全红线：
//! - 严格遵守 `SensitivePathGuard`（0 句柄触碰）与云占位文件跳过（0 云端回源水合）；
//! - 先打开只读句柄验证客户端 ACL 与 `(file_size, last_write_time)` 再查 `ContentTextCache`；
//! - `.eml` 走纯内存 `PlainText`（0 COM）；
//! - 加密 OLE2 魔数伪装的 OOXML (`.docx`/`.xlsx`/`.pptx`) 0 COM 直接跳过；
//! - 无 `%PDF-` 魔数或含 `/Encrypt` 加密标记的 PDF 0 COM 直接跳过；
//! - COM IFilter 格式严格走 `#540` `OutOfProcessIFilterRunner`，失败降级纯内存 OLE2 文本扫描。

use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;

use flate2::read::{DeflateDecoder, ZlibDecoder};
use tools3000_content_rs::encoding::{T3kDetectedEncoding, detect_encoding_slice, read_utf16_unit};
use tools3000_content_rs::matcher::RustMultiTermMatcher;
use tools3000_content_rs::simd::find_ascii_bytes_simd;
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
use crate::content::policy::{
    ContentSnippet, SlowFileCircuitBreaker, extract_extension_lower,
    is_modern_ooxml_container_extension, is_pure_memory_zip_xml_extension,
    is_windows_ifilter_extension, normalize_extension,
};
use crate::content::text_cache::ContentTextCache;
use crate::index::sensitive_guard::is_sensitive_credential_path;
use crate::win_utils::{
    OwnedHandle, filetime_to_u64, is_cloud_placeholder_attrs, to_wide_null,
};

pub const MAX_CONTENT_FILE_BYTES: u64 = 100 * 1024 * 1024;
pub const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_SINGLE_XML_UNCOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_DOC_EXTRACTED_CHARS: usize = 8 * 1024 * 1024;

/// 默认支持的纯文本扩展名集合（明确包含 `.eml`，0 COM 风险）。
pub const DEFAULT_PLAIN_TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "jsonc", "json5", "yaml", "yml", "toml",
    "xml", "xaml", "ini", "cfg", "conf", "properties", "eml", "rtf", "html", "htm", "css", "scss",
    "less", "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "rs", "c", "h", "cpp", "hpp",
    "cc", "cxx", "cs", "go", "java", "kt", "py", "rb", "php", "lua", "sh", "bash", "zsh", "ps1",
    "bat", "cmd", "sql", "proto", "graphql", "cmake", "gradle", "diff", "patch", "tex", "rst",
    "org", "adoc", "ch", "pld", "abap", "vue", "svelte", "astro",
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

    // 纯 ASCII 单/多词极速 SIMD 预检（不区分大小写且文本纯 ASCII 时直接秒拒无命中大文件）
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
    extern "C" fn collect_cb(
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

    let ok = matcher.finalize(
        Some(collect_cb),
        (&mut collected as *mut Vec<ContentSnippet>).cast(),
    );
    if ok { collected } else { Vec::new() }
}

/// 判断字节头是否为 OLE2 复合文档魔数 (`D0 CF 11 E0 A1 B1 1A E1`)。
#[inline]
pub fn has_ole2_compound_header(data: &[u8]) -> bool {
    data.len() >= OLE2_MAGIC.len() && data[..OLE2_MAGIC.len()] == OLE2_MAGIC
}

/// 判定是否为加密 OLE2 伪装的现代 OOXML 容器（必须 0 COM 直接跳过）。
pub fn should_skip_encrypted_ooxml_without_com(ext: &str, data: &[u8]) -> bool {
    has_ole2_compound_header(data) && is_modern_ooxml_container_extension(ext)
}

/// 判定 PDF 文件是否应 0 COM 跳过（无 `%PDF-` 魔数或含 `/Encrypt` 加密标记）。
pub fn should_skip_pdf_without_com(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return true;
    }
    data.windows(8).any(|w| w == b"/Encrypt")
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

fn decode_gbk_with_win32(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{CP_ACP, IsValidCodePage, MultiByteToWideChar};
    let cp = if unsafe { IsValidCodePage(936) }.as_bool() {
        936u32
    } else {
        CP_ACP
    };
    let needed = unsafe { MultiByteToWideChar(cp, Default::default(), bytes, None) };
    if needed <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe { MultiByteToWideChar(cp, Default::default(), bytes, Some(&mut wide)) };
    if written <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    String::from_utf16_lossy(&wide[..written as usize])
}

/// 提取纯内存 ZipXml（`.docx/.xlsx/.pptx/.odt/.ods/.odp/.epub/.xmind`）纯文本（使用 `flate2`）。
pub fn extract_zip_xml_text_from_bytes(ext: &str, data: &[u8]) -> Option<String> {
    // 加密 OLE2 伪装 OOXML 直接 0 COM 安全跳过
    if should_skip_encrypted_ooxml_without_com(ext, data) {
        return None;
    }
    if data.len() < 22 {
        return None;
    }

    // 定位 End of Central Directory (0x06054b50)
    let search_start = data.len().saturating_sub(65_557);
    let eocd_pos = (search_start..=data.len() - 22)
        .rev()
        .find(|&i| data[i..i + 4] == [0x50, 0x4B, 0x05, 0x06])?;

    let cd_size = u32::from_le_bytes(data[eocd_pos + 12..eocd_pos + 16].try_into().ok()?) as usize;
    let cd_offset = u32::from_le_bytes(data[eocd_pos + 16..eocd_pos + 20].try_into().ok()?) as usize;
    if cd_offset.saturating_add(cd_size) > data.len() {
        return None;
    }

    let mut extracted = String::new();
    let mut cursor = cd_offset;
    let cd_end = cd_offset + cd_size;

    while cursor + 46 <= cd_end && extracted.len() < MAX_TOTAL_DOC_EXTRACTED_CHARS {
        if data[cursor..cursor + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes([data[cursor + 10], data[cursor + 11]]);
        let comp_size = u32::from_le_bytes(data[cursor + 20..cursor + 24].try_into().ok()?) as usize;
        let name_len = u16::from_le_bytes([data[cursor + 28], data[cursor + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[cursor + 30], data[cursor + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[cursor + 32], data[cursor + 33]]) as usize;
        let local_off = u32::from_le_bytes(data[cursor + 42..cursor + 46].try_into().ok()?) as usize;

        if cursor + 46 + name_len > cd_end {
            break;
        }
        let entry_name = String::from_utf8_lossy(&data[cursor + 46..cursor + 46 + name_len])
            .to_ascii_lowercase();
        cursor += 46 + name_len + extra_len + comment_len;

        let want_entry = entry_name.ends_with(".xml")
            || entry_name.ends_with(".xhtml")
            || entry_name.ends_with(".html")
            || entry_name.ends_with(".htm")
            || entry_name == "content.json";
        if !want_entry || entry_name.contains("_rels/") || entry_name == "[content_types].xml" {
            continue;
        }

        if local_off + 30 > data.len() || data[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04] {
            continue;
        }
        let l_name = u16::from_le_bytes([data[local_off + 26], data[local_off + 27]]) as usize;
        let l_extra = u16::from_le_bytes([data[local_off + 28], data[local_off + 29]]) as usize;
        let payload_start = local_off + 30 + l_name + l_extra;
        if payload_start.saturating_add(comp_size) > data.len() {
            continue;
        }
        let comp_slice = &data[payload_start..payload_start + comp_size];

        let xml_bytes: Vec<u8> = match method {
            0 => comp_slice.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp_slice);
                let mut out = Vec::new();
                let mut limited = dec.by_ref().take(MAX_SINGLE_XML_UNCOMPRESSED_BYTES as u64);
                if limited.read_to_end(&mut out).is_err() {
                    continue;
                }
                out
            }
            _ => continue,
        };

        let xml_str = String::from_utf8_lossy(&xml_bytes);
        let plain = strip_xml_tags_preserving_paragraphs(&xml_str);
        if !plain.is_empty() {
            extracted.push_str(&plain);
            extracted.push('\n');
        }
    }

    if extracted.is_empty() {
        None
    } else {
        Some(extracted)
    }
}

fn strip_xml_tags_preserving_paragraphs(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let mut in_tag = false;
    let mut tag_buf = String::new();
    let bytes = xml.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'<' {
            in_tag = true;
            tag_buf.clear();
            i += 1;
            continue;
        }
        if b == b'>' && in_tag {
            in_tag = false;
            let tag = tag_buf
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            if matches!(
                tag,
                "/w:p" | "/a:p" | "/p" | "/si" | "/row" | "/tr" | "/w:tr" | "/div" | "/li" | "w:br" | "br"
            ) {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            } else if matches!(tag, "/c" | "/t" | "/tc" | "/w:tc" | "w:tab")
                && !out.ends_with([' ', '\n'])
            {
                out.push(' ');
            }
            i += 1;
            continue;
        }
        if in_tag {
            if tag_buf.len() < 32 {
                tag_buf.push(b as char);
            }
            i += 1;
            continue;
        }
        if b == b'&'
            && let Some(semi) = xml[i + 1..].find(';').filter(|&p| p <= 10)
        {
            let ent = &xml[i + 1..i + 1 + semi];
            if let Some(decoded) = decode_xml_entity(ent) {
                out.push_str(&decoded);
                i += semi + 2;
                continue;
            }
        }
        let ch = xml[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_xml_entity(ent: &str) -> Option<String> {
    match ent {
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "amp" => Some("&".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        "nbsp" => Some(" ".to_string()),
        _ if ent.starts_with('#') => {
            let num = if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                ent[1..].parse::<u32>().ok()?
            };
            char::from_u32(num).map(|c| c.to_string())
        }
        _ => None,
    }
}

/// 纯内存 PDF 文本提取（无 `%PDF-` 或含 `/Encrypt` 0 COM 直接返回 `None`；支持 `FlateDecode` 流与 `Tj`/`TJ` 操作符）。
pub fn extract_pdf_text_from_bytes(data: &[u8]) -> Option<String> {
    if should_skip_pdf_without_com(data) {
        return None;
    }
    let mut out = String::new();

    // 1. 直接扫描明文 PDF 流中的括号字符串（覆盖未压缩 PDF）
    extract_pdf_text_operators(data, &mut out);

    // 2. 解压全部 `stream ... endstream` FlateDecode 块（纯 Rust flate2 ZlibDecoder）
    let mut pos = 0usize;
    while pos + 6 < data.len() && out.len() < MAX_TOTAL_DOC_EXTRACTED_CHARS {
        let Some(rel) = find_bytes(&data[pos..], b"stream") else {
            break;
        };
        let mut s_start = pos + rel + 6;
        if s_start < data.len() && data[s_start] == b'\r' {
            s_start += 1;
        }
        if s_start < data.len() && data[s_start] == b'\n' {
            s_start += 1;
        }
        let Some(end_rel) = find_bytes(&data[s_start..], b"endstream") else {
            break;
        };
        let stream_bytes = &data[s_start..s_start + end_rel];
        let mut dec = ZlibDecoder::new(stream_bytes);
        let mut inflated = Vec::new();
        let mut limited = dec.by_ref().take(MAX_SINGLE_XML_UNCOMPRESSED_BYTES as u64);
        if limited.read_to_end(&mut inflated).is_ok() && !inflated.is_empty() {
            extract_pdf_text_operators(&inflated, &mut out);
        }
        pos = s_start + end_rel + 9;
    }

    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn extract_pdf_text_operators(stream: &[u8], out: &mut String) {
    let mut i = 0usize;
    while i < stream.len() && out.len() < MAX_TOTAL_DOC_EXTRACTED_CHARS {
        if stream[i] == b'(' {
            i += 1;
            let mut depth = 1usize;
            let mut buf = Vec::new();
            while i < stream.len() && depth > 0 {
                let b = stream[i];
                i += 1;
                if b == b'\\' && i < stream.len() {
                    let esc = stream[i];
                    i += 1;
                    match esc {
                        b'n' => buf.push(b'\n'),
                        b'r' => buf.push(b'\r'),
                        b't' => buf.push(b'\t'),
                        b'(' | b')' | b'\\' => buf.push(esc),
                        _ => buf.push(esc),
                    }
                } else if b == b'(' {
                    depth += 1;
                    buf.push(b'(');
                } else if b == b')' {
                    depth -= 1;
                    if depth > 0 {
                        buf.push(b')');
                    }
                } else {
                    buf.push(b);
                }
            }
            if !buf.is_empty() {
                if buf.len() >= 2 && buf[0] == 0xFE && buf[1] == 0xFF {
                    let units: Vec<u16> = buf[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes(*c))
                        .collect();
                    out.push_str(&String::from_utf16_lossy(&units));
                } else {
                    let s = String::from_utf8_lossy(&buf);
                    if s.chars().any(|c| !c.is_control()) {
                        out.push_str(&s);
                    }
                }
                out.push('\n');
            }
        } else {
            i += 1;
        }
    }
}

/// 纯内存 PSD / PSB / AI 文本提取（解析 XMP 与 `TySh` UTF-16BE 图层文本，跳过尾部像素区）。
pub fn extract_psd_ai_text_from_bytes(data: &[u8]) -> Option<String> {
    if data.len() < 12 {
        return None;
    }
    let mut scan_end = data.len();
    if data.len() >= 30 && &data[0..4] == b"8BPS" {
        let ver = u16::from_be_bytes([data[4], data[5]]);
        let mut pos = 26usize;
        if pos + 4 <= data.len() {
            let color_len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            pos = pos.saturating_add(4).saturating_add(color_len).min(data.len());
            if pos + 4 <= data.len() {
                let ir_len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
                pos = pos.saturating_add(4).saturating_add(ir_len).min(data.len());
                if ver == 1 && pos + 4 <= data.len() {
                    let lm_len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
                    scan_end = pos.saturating_add(4).saturating_add(lm_len).min(data.len());
                } else if ver == 2 && pos + 8 <= data.len() {
                    let lm_len = u64::from_be_bytes(data[pos..pos + 8].try_into().unwrap()) as usize;
                    scan_end = pos.saturating_add(8).saturating_add(lm_len).min(data.len());
                }
            }
        }
    }

    let head = &data[..scan_end];
    let mut out = String::new();
    if let Some(xs) = find_bytes(head, b"<?xpacket")
        && let Some(xe) = find_bytes(&head[xs..], b"</xpacket>")
    {
        let xmp = String::from_utf8_lossy(&head[xs..xs + xe + 10]);
        out.push_str(&strip_xml_tags_preserving_paragraphs(&xmp));
        out.push('\n');
    }

    let mut pos = 0usize;
    while pos + 4 < head.len() {
        let Some(rel) = find_bytes(&head[pos..], b"TySh") else {
            break;
        };
        let base = pos + rel + 4;
        let limit = (base + 8192).min(head.len());
        let mut k = base;
        let mut units = Vec::new();
        while k + 1 < limit {
            let u = u16::from_be_bytes([head[k], head[k + 1]]);
            if (0x0020..=0x007E).contains(&u) || (0x4E00..=0x9FFF).contains(&u) {
                units.push(u);
                k += 2;
            } else {
                if units.len() >= 3 {
                    out.push_str(&String::from_utf16_lossy(&units));
                    out.push('\n');
                }
                units.clear();
                k += 2;
            }
        }
        if units.len() >= 3 {
            out.push_str(&String::from_utf16_lossy(&units));
            out.push('\n');
        }
        pos = base;
    }

    if out.trim().is_empty() { None } else { Some(out) }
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

/// 剥离 RTF 控制字保留可读正文。
pub fn extract_rtf_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() / 2);
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'{' || b == b'}' {
            i += 1;
        } else if b == b'\\' {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'\'' && i + 2 < bytes.len() {
                i += 3;
                continue;
            }
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'-' {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
        } else {
            let ch = raw[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// 统一内容搜索引擎（协调缓存、毒丸熔断器、纯内存提取与进程外 IFilter 隔离）。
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
            || matches!(norm.as_str(), "pdf" | "psd" | "psb" | "ai" | "dxf" | "ofd" | "xps")
    }

    /// 在客户端权限上下文安全搜索单个文件内容（先打开句柄校验 ACL 与非云占位，再查缓存/提取）。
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

        // 校验通过后查 flate2 富文档压缩缓存
        let use_cache = is_pure_memory_zip_xml_extension(&ext)
            || is_windows_ifilter_extension(&ext)
            || matches!(ext.as_str(), "pdf" | "psd" | "psb" | "ai");

        if use_cache
            && let Some((cached_text, truncated)) =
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

        // 读取文件字节到内存（支持分块检查取消）
        let mut raw_bytes = Vec::with_capacity((file_size as usize).min(1024 * 1024));
        let mut chunk = [0u8; 65_536];
        loop {
            if is_cancelled() {
                return Vec::new();
            }
            let mut got = 0u32;
            let ok = unsafe { ReadFile(owned_file.raw(), Some(&mut chunk), Some(&mut got), None) };
            if ok.is_err() || got == 0 {
                break;
            }
            raw_bytes.extend_from_slice(&chunk[..got as usize]);
        }

        let extracted_opt: Option<String> = if is_pure_memory_zip_xml_extension(&ext) {
            extract_zip_xml_text_from_bytes(&ext, &raw_bytes)
        } else if ext == "pdf" {
            extract_pdf_text_from_bytes(&raw_bytes)
        } else if matches!(ext.as_str(), "psd" | "psb" | "ai") {
            extract_psd_ai_text_from_bytes(&raw_bytes)
        } else if ext == "dxf" {
            extract_dxf_text_from_bytes(&raw_bytes)
        } else if is_windows_ifilter_extension(&ext) {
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
                if fallback.is_empty() { None } else { Some(fallback) }
            } else {
                None
            }
        } else if ext == "rtf" {
            decode_plain_text_bytes(&raw_bytes).map(|s| extract_rtf_plain_text(&s))
        } else {
            decode_plain_text_bytes(&raw_bytes)
        };

        let extracted = extracted_opt.unwrap_or_default();
        if use_cache && !is_cancelled() {
            self.text_cache.put(file_path, file_size, last_write, &extracted);
        }
        if extracted.is_empty() {
            return Vec::new();
        }
        match_text_with_rust_simd_kernel(
            &extracted,
            query_terms,
            case_sensitive,
            max_snippets,
            is_cancelled,
        )
    }
}
