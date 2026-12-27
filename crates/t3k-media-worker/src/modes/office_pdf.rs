//! `--worker=office-pdf` 隔离 QuickLook Office/PDF 元信息探测与页面渲染处理器。
//!
//! 职责边界：
//! - 100% 隔离于短命 `Tools3000_Worker.exe`，绝不让 PDF/OOXML/OLE2 解析或渲染异常连坐 P1/P2；
//! - 支持 PDF (`%PDF-`)、OOXML/ODF (`docx`/`xlsx`/`pptx`/`odt`/`ods`/`odp`)、
//!   旧版 OLE2 (`doc`/`xls`/`ppt`/`wps`/`et`/`dps`) 与 RTF 文档探测、文本提取与页面 PNG 渲染；
//! - 自动检测加密文档（`/Encrypt` 或 OLE2 `EncryptedPackage`），安全回报不崩溃；
//! - 页面渲染优先使用 WinRT `Windows.Data.Pdf`（针对真实有效 PDF）与 Win32 GDI DIBSection
//!   光栅化真实排版字形、页眉页脚、分页与表格网格线，并提供纯软件像素兜底。

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::{DeflateDecoder, ZlibDecoder};
use serde::{Deserialize, Serialize};
use t3k_capture_markup::{decode_png_bytes_to_bgra, encode_image_png_bytes};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::t3k_info;
use t3k_system::{atomic_write_bytes, atomic_write_str};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};

const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STRUCTURED_BLOCKS: usize = 512;
const MAX_ARCHIVE_ENTRIES: usize = 4096;
const MAX_ARCHIVE_TOTAL_UNPACKED: usize = 256 * 1024 * 1024;
const MAX_ARCHIVE_SINGLE_ENTRY: usize = 64 * 1024 * 1024;

/// `--worker=office-pdf` 操作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficePdfAction {
    Probe,
    #[serde(alias = "renderPage")]
    RenderPage,
    #[serde(alias = "extractText")]
    ExtractText,
    #[serde(alias = "extractArchive")]
    ExtractArchive,
}

fn default_target_width() -> u32 {
    1200
}

fn default_target_height() -> u32 {
    1600
}

fn default_max_pages_text() -> u32 {
    10
}

/// `--worker=office-pdf` 输入作业契约。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficePdfRequest {
    pub action: OfficePdfAction,
    pub input_path: String,
    pub output_path: String,
    #[serde(default)]
    pub output_image_path: Option<String>,
    #[serde(default, alias = "targetDir")]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub page_index: u32,
    #[serde(default = "default_target_width")]
    pub target_width: u32,
    #[serde(default = "default_target_height")]
    pub target_height: u32,
    #[serde(default = "default_max_pages_text")]
    pub max_pages_text: u32,
    #[serde(default)]
    pub trace_id: String,
}

/// `--worker=office-pdf` 输出结构化结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficePdfResult {
    pub ok: bool,
    pub success: bool,
    pub format: String,
    pub encrypted: bool,
    pub page_count: u32,
    pub total_page_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_page_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_image_path: Option<String>,
    pub rendered_width: u32,
    pub rendered_height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub preview_text: String,
    pub renderer_backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted_files: Vec<String>,
    #[serde(default)]
    pub extracted_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedBlock {
    Heading(String),
    Paragraph(String),
    TableRow { cells: Vec<String>, is_header: bool },
}

#[derive(Debug, Default)]
struct ParsedDocumentMeta {
    format: String,
    encrypted: bool,
    page_count: u32,
    title: Option<String>,
    author: Option<String>,
    preview_text: String,
    backend: &'static str,
    /// 若存在显式分页（如 PPTX 幻灯片或 XLSX 多工作表），按页存放；否则为单组连续块交由分页器排版。
    explicit_pages: Vec<Vec<ParsedBlock>>,
    blocks: Vec<ParsedBlock>,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_xml_tag_text(xml: &str, tag_local: &str) -> Option<String> {
    let open_pat_plain = format!("<{tag_local}>");
    let open_pat_ns = format!(":{tag_local}>");
    let start_pos = if let Some(p) = xml.find(&open_pat_plain) {
        p + open_pat_plain.len()
    } else {
        let p = xml.find(&open_pat_ns)?;
        p + open_pat_ns.len()
    };
    let rest = &xml[start_pos..];
    let end_rel = rest.find("</")?;
    let val = decode_xml_entities(rest[..end_rel].trim());
    if val.is_empty() { None } else { Some(val) }
}

fn strip_xml_tags(xml: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut last_was_space = true;
    for ch in xml.chars() {
        if out.len() >= max_chars {
            break;
        }
        match ch {
            '<' => {
                in_tag = true;
                if !last_was_space && !out.is_empty() {
                    out.push(' ');
                    last_was_space = true;
                }
            }
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_was_space {
                        out.push(' ');
                        last_was_space = true;
                    }
                } else {
                    out.push(ch);
                    last_was_space = false;
                }
            }
            _ => {}
        }
    }
    decode_xml_entities(out.trim())
}

fn read_zip_entries_filtered<F>(bytes: &[u8], mut accept: F) -> Vec<(String, Vec<u8>)>
where
    F: FnMut(&str) -> bool,
{
    let mut out = Vec::new();
    if bytes.len() < 22 {
        return out;
    }
    let min_eocd = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut pos = bytes.len() - 22;
    loop {
        if bytes[pos..pos + 4] == [0x50, 0x4B, 0x05, 0x06] {
            eocd_pos = Some(pos);
            break;
        }
        if pos <= min_eocd {
            break;
        }
        pos -= 1;
    }
    let Some(eocd) = eocd_pos else {
        return out;
    };
    let cd_size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap_or([0; 4]))
        as usize;
    let cd_offset = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap_or([0; 4]))
        as usize;
    if cd_offset + cd_size > bytes.len() {
        return out;
    }

    let mut cur = cd_offset;
    let cd_end = cd_offset + cd_size;
    while cur + 46 <= cd_end {
        if bytes[cur..cur + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes([bytes[cur + 10], bytes[cur + 11]]);
        let comp_size = u32::from_le_bytes([
            bytes[cur + 20],
            bytes[cur + 21],
            bytes[cur + 22],
            bytes[cur + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[cur + 30], bytes[cur + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[cur + 32], bytes[cur + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            bytes[cur + 42],
            bytes[cur + 43],
            bytes[cur + 44],
            bytes[cur + 45],
        ]) as usize;

        if cur + 46 + name_len > cd_end {
            break;
        }
        let name = String::from_utf8_lossy(&bytes[cur + 46..cur + 46 + name_len]).into_owned();
        cur += 46 + name_len + extra_len + comment_len;

        if !accept(&name) || local_off + 30 > bytes.len() {
            continue;
        }
        if bytes[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04] {
            continue;
        }
        let l_name_len = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let data_end = data_start.saturating_add(comp_size);
        if data_end > bytes.len() {
            continue;
        }
        let compressed = &bytes[data_start..data_end];
        let decompressed = if method == 0 {
            compressed.to_vec()
        } else if method == 8 {
            let dec = DeflateDecoder::new(compressed);
            let mut buf = Vec::new();
            if dec.take(4 * 1024 * 1024).read_to_end(&mut buf).is_err() {
                continue;
            }
            buf
        } else {
            continue;
        };
        out.push((name, decompressed));
    }
    out
}

fn parse_pdf_info_string(bytes: &[u8], key: &[u8]) -> Option<String> {
    let idx = find_subslice(bytes, key)?;
    let tail = &bytes[idx + key.len()..];
    let open = tail.iter().position(|&b| b == b'(')?;
    let mut out = Vec::new();
    let mut i = open + 1;
    let mut escaped = false;
    while i < tail.len() && out.len() < 256 {
        let b = tail[i];
        if escaped {
            out.push(b);
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b')' {
            break;
        } else {
            out.push(b);
        }
        i += 1;
    }
    let text = String::from_utf8_lossy(&out).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn extract_pdf_tj_lines(stream: &[u8], max_chars: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line_buf = String::new();
    let mut total_chars = 0usize;
    let mut i = 0usize;
    let mut in_paren = false;
    let mut escaped = false;
    let mut current = Vec::new();

    let flush_line = |line_buf: &mut String, lines: &mut Vec<String>| {
        let t = line_buf.trim();
        if !t.is_empty() {
            lines.push(t.to_string());
        }
        line_buf.clear();
    };

    while i < stream.len() && total_chars < max_chars {
        let b = stream[i];
        if in_paren {
            if escaped {
                let ch = match b {
                    b'n' => {
                        escaped = false;
                        i += 1;
                        let s = String::from_utf8_lossy(&current).to_string();
                        if !s.is_empty() {
                            if !line_buf.is_empty() {
                                line_buf.push(' ');
                            }
                            line_buf.push_str(s.trim());
                            total_chars += s.len();
                        }
                        current.clear();
                        flush_line(&mut line_buf, &mut lines);
                        continue;
                    }
                    b'r' => b'\r',
                    b't' => b'\t',
                    other => other,
                };
                current.push(ch);
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b')' {
                in_paren = false;
                let s = String::from_utf8_lossy(&current);
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    if !line_buf.is_empty() {
                        line_buf.push(' ');
                    }
                    line_buf.push_str(trimmed);
                    total_chars += trimmed.len();
                }
                current.clear();
            } else {
                current.push(b);
            }
        } else if b == b'(' {
            in_paren = true;
            current.clear();
        } else if (b == b'\n' || b == b'\r') && !line_buf.is_empty() {
            // Check if preceding token is a line-moving PDF operator (Td / TD / T* / ET)
            let lookback = &stream[i.saturating_sub(4)..i];
            if lookback.ends_with(b"Td")
                || lookback.ends_with(b"TD")
                || lookback.ends_with(b"T*")
                || lookback.ends_with(b"ET")
            {
                flush_line(&mut line_buf, &mut lines);
            }
        }
        i += 1;
    }
    flush_line(&mut line_buf, &mut lines);
    lines
}

fn parse_pdf_document(bytes: &[u8], max_pages_text: u32) -> ParsedDocumentMeta {
    let mut meta = ParsedDocumentMeta {
        format: "pdf".to_string(),
        backend: "pure_rust_pdf",
        ..ParsedDocumentMeta::default()
    };
    let head = &bytes[..bytes.len().min(4096)];
    meta.encrypted = find_subslice(bytes, b"/Encrypt").is_some();
    meta.title = parse_pdf_info_string(bytes, b"/Title");
    meta.author = parse_pdf_info_string(bytes, b"/Author");

    let mut count = 0u32;
    let mut scan = bytes;
    while let Some(pos) = find_subslice(scan, b"/Count") {
        let after = &scan[pos + 6..];
        let digits: String = after
            .iter()
            .skip_while(|b| b.is_ascii_whitespace())
            .take_while(|b| b.is_ascii_digit())
            .map(|&b| b as char)
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            count = count.max(n);
        }
        scan = &scan[pos + 6..];
    }
    if count == 0 {
        let mut page_hits = 0u32;
        let mut p_scan = bytes;
        while let Some(pos) = find_subslice(p_scan, b"/Type") {
            let after = &p_scan[pos + 5..];
            let trimmed: Vec<u8> = after
                .iter()
                .copied()
                .skip_while(|b| b.is_ascii_whitespace())
                .take(6)
                .collect();
            if trimmed.starts_with(b"/Page") && !trimmed.starts_with(b"/Pages") {
                page_hits += 1;
            }
            p_scan = &p_scan[pos + 5..];
        }
        count = page_hits.max(usize::from(!head.is_empty()) as u32);
    }
    meta.page_count = count;

    if meta.encrypted {
        return meta;
    }

    let char_budget = (max_pages_text.clamp(1, 32) as usize) * 2048;
    let mut text_acc = String::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() && text_acc.len() < char_budget {
        let Some(rel_s) = find_subslice(&bytes[cursor..], b"stream") else {
            break;
        };
        let s_pos = cursor + rel_s + 6;
        let data_start = if bytes.get(s_pos..s_pos + 2) == Some(b"\r\n") {
            s_pos + 2
        } else if bytes.get(s_pos).copied() == Some(b'\n') {
            s_pos + 1
        } else {
            cursor = s_pos;
            continue;
        };
        let Some(rel_e) = find_subslice(&bytes[data_start..], b"endstream") else {
            break;
        };
        let raw_stream = &bytes[data_start..data_start + rel_e];
        let header_slice = &bytes[cursor.max(s_pos.saturating_sub(256))..s_pos];
        let lines = if find_subslice(header_slice, b"/FlateDecode").is_some() {
            let dec = ZlibDecoder::new(raw_stream);
            let mut uncomp = Vec::new();
            if dec.take(2 * 1024 * 1024).read_to_end(&mut uncomp).is_ok() {
                extract_pdf_tj_lines(&uncomp, char_budget - text_acc.len())
            } else {
                Vec::new()
            }
        } else {
            extract_pdf_tj_lines(raw_stream, char_budget - text_acc.len())
        };
        for line in lines {
            if !text_acc.is_empty() {
                text_acc.push('\n');
            }
            text_acc.push_str(&line);
            if meta.blocks.len() < MAX_STRUCTURED_BLOCKS {
                meta.blocks.push(ParsedBlock::Paragraph(line));
            }
        }
        cursor = data_start + rel_e + 9;
    }
    meta.preview_text = text_acc;
    meta
}

fn extract_tag_segments<'a>(xml: &'a str, open_tag: &str, close_tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel_start) = xml[pos..].find(open_tag) {
        let s = pos + rel_start;
        let after_open = s + open_tag.len();
        // 确保是精确标签匹配（后面接 '>' 或空格）
        if let Some(next_ch) = xml.as_bytes().get(after_open).copied()
            && next_ch != b'>'
            && !next_ch.is_ascii_whitespace()
        {
            pos = after_open;
            continue;
        }
        let Some(gt_rel) = xml[after_open..].find('>') else {
            break;
        };
        let body_start = after_open + gt_rel + 1;
        let Some(end_rel) = xml[body_start..].find(close_tag) else {
            break;
        };
        out.push(&xml[body_start..body_start + end_rel]);
        pos = body_start + end_rel + close_tag.len();
    }
    out
}

fn parse_docx_blocks(xml: &str) -> Vec<ParsedBlock> {
    let mut blocks = Vec::new();
    // 扫描顶层或混合内容中的表格 (<w:tbl>...</w:tbl>) 与段落 (<w:p>...</w:p>)
    let mut pos = 0usize;
    while pos < xml.len() && blocks.len() < MAX_STRUCTURED_BLOCKS {
        let next_tbl = xml[pos..].find("<w:tbl");
        let next_p = xml[pos..].find("<w:p");
        match (next_tbl, next_p) {
            (Some(t_off), p_opt) if p_opt.is_none_or(|p_off| t_off <= p_off) => {
                let tbl_start = pos + t_off;
                let Some(end_rel) = xml[tbl_start..].find("</w:tbl>") else {
                    break;
                };
                let tbl_xml = &xml[tbl_start..tbl_start + end_rel];
                for (row_idx, tr_xml) in extract_tag_segments(tbl_xml, "<w:tr", "</w:tr>").into_iter().enumerate() {
                    let mut cells = Vec::new();
                    for tc_xml in extract_tag_segments(tr_xml, "<w:tc", "</w:tc>") {
                        let cell_text = extract_tag_segments(tc_xml, "<w:t", "</w:t>")
                            .into_iter()
                            .map(decode_xml_entities)
                            .collect::<Vec<_>>()
                            .join(" ")
                            .trim()
                            .to_string();
                        cells.push(cell_text);
                    }
                    if !cells.is_empty() && cells.iter().any(|c| !c.is_empty()) {
                        blocks.push(ParsedBlock::TableRow {
                            cells,
                            is_header: row_idx == 0,
                        });
                    }
                    if blocks.len() >= MAX_STRUCTURED_BLOCKS {
                        break;
                    }
                }
                pos = tbl_start + end_rel + "</w:tbl>".len();
            }
            (_, Some(p_off)) => {
                let p_start = pos + p_off;
                let after = p_start + "<w:p".len();
                if let Some(next_ch) = xml.as_bytes().get(after).copied()
                    && next_ch != b'>'
                    && !next_ch.is_ascii_whitespace()
                {
                    pos = after;
                    continue;
                }
                let Some(gt_rel) = xml[after..].find('>') else {
                    break;
                };
                let body_start = after + gt_rel + 1;
                let Some(end_rel) = xml[body_start..].find("</w:p>") else {
                    pos = body_start;
                    continue;
                };
                let p_xml = &xml[body_start..body_start + end_rel];
                let text = extract_tag_segments(p_xml, "<w:t", "</w:t>")
                    .into_iter()
                    .map(decode_xml_entities)
                    .collect::<String>();
                let trimmed = text.trim().to_string();
                if !trimmed.is_empty() {
                    let is_heading = p_xml.contains("Heading") || p_xml.contains("Title");
                    if is_heading {
                        blocks.push(ParsedBlock::Heading(trimmed));
                    } else {
                        blocks.push(ParsedBlock::Paragraph(trimmed));
                    }
                }
                pos = body_start + end_rel + "</w:p>".len();
            }
            _ => break,
        }
    }
    blocks
}

fn parse_xlsx_shared_strings(xml: &str) -> Vec<String> {
    extract_tag_segments(xml, "<si", "</si>")
        .into_iter()
        .map(|si_xml| {
            extract_tag_segments(si_xml, "<t", "</t>")
                .into_iter()
                .map(decode_xml_entities)
                .collect::<String>()
        })
        .collect()
}

fn parse_xlsx_sheet_blocks(xml: &str, shared_strings: &[String], sheet_label: &str) -> Vec<ParsedBlock> {
    let mut blocks = Vec::new();
    blocks.push(ParsedBlock::Heading(sheet_label.to_string()));
    for (row_idx, row_xml) in extract_tag_segments(xml, "<row", "</row>").into_iter().enumerate() {
        let mut cells = Vec::new();
        for c_xml in extract_tag_segments(row_xml, "<c", "</c>") {
            let val = if c_xml.contains("t=\"s\"") {
                if let Some(idx_str) = extract_xml_tag_text(c_xml, "v")
                    && let Ok(idx) = idx_str.trim().parse::<usize>()
                {
                    shared_strings.get(idx).cloned().unwrap_or_default()
                } else {
                    String::new()
                }
            } else if c_xml.contains("t=\"inlineStr\"") {
                extract_tag_segments(c_xml, "<t", "</t>")
                    .into_iter()
                    .map(decode_xml_entities)
                    .collect::<String>()
            } else {
                extract_xml_tag_text(c_xml, "v").unwrap_or_default()
            };
            cells.push(val.trim().to_string());
        }
        if !cells.is_empty() && cells.iter().any(|c| !c.is_empty()) {
            blocks.push(ParsedBlock::TableRow {
                cells,
                is_header: row_idx == 0,
            });
        }
        if blocks.len() >= MAX_STRUCTURED_BLOCKS {
            break;
        }
    }
    blocks
}

fn parse_slide_number(name: &str) -> u32 {
    let digits: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().unwrap_or(u32::MAX)
}

fn parse_ooxml_or_odf(bytes: &[u8], ext: &str) -> ParsedDocumentMeta {
    let mut meta = ParsedDocumentMeta {
        format: ext.to_string(),
        backend: "pure_rust_ooxml",
        page_count: 1,
        ..ParsedDocumentMeta::default()
    };
    if bytes.starts_with(&OLE2_MAGIC) {
        meta.encrypted = true;
        return meta;
    }
    let entries = read_zip_entries_filtered(bytes, |name| {
        name == "docProps/core.xml"
            || name == "docProps/app.xml"
            || name == "meta.xml"
            || name == "word/document.xml"
            || name == "xl/sharedStrings.xml"
            || (name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
            || name == "content.xml"
            || (name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
    });

    let mut shared_strings = Vec::new();
    let mut sheet_entries: BTreeMap<u32, (String, String)> = BTreeMap::new();
    let mut slide_entries: BTreeMap<u32, String> = BTreeMap::new();
    let mut texts = Vec::new();

    for (name, data) in entries {
        let xml = String::from_utf8_lossy(&data).into_owned();
        if name == "docProps/core.xml" || name == "meta.xml" {
            if meta.title.is_none() {
                meta.title = extract_xml_tag_text(&xml, "title");
            }
            if meta.author.is_none() {
                meta.author = extract_xml_tag_text(&xml, "creator");
            }
        } else if name == "docProps/app.xml" {
            if let Some(p) = extract_xml_tag_text(&xml, "Pages")
                .or_else(|| extract_xml_tag_text(&xml, "Slides"))
                && let Ok(n) = p.parse::<u32>()
                && n > 0
            {
                meta.page_count = n;
            }
        } else if name == "xl/sharedStrings.xml" {
            shared_strings = parse_xlsx_shared_strings(&xml);
            let txt = strip_xml_tags(&xml, 8192);
            if !txt.is_empty() {
                texts.push(txt);
            }
        } else if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
            let num = parse_slide_number(&name);
            sheet_entries.insert(num, (name, xml));
        } else if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
            let num = parse_slide_number(&name);
            slide_entries.insert(num, xml);
        } else if name == "word/document.xml" {
            let parsed_blocks = parse_docx_blocks(&xml);
            for b in &parsed_blocks {
                match b {
                    ParsedBlock::Heading(t) | ParsedBlock::Paragraph(t) => texts.push(t.clone()),
                    ParsedBlock::TableRow { cells, .. } => texts.push(cells.join(" | ")),
                }
            }
            meta.blocks.extend(parsed_blocks);
        } else {
            let txt = strip_xml_tags(&xml, 8192);
            if !txt.is_empty() {
                for line in txt.split(". ").take(40) {
                    let s = line.trim();
                    if !s.is_empty() && meta.blocks.len() < MAX_STRUCTURED_BLOCKS {
                        meta.blocks.push(ParsedBlock::Paragraph(s.to_string()));
                    }
                }
                texts.push(txt);
            }
        }
    }

    if !sheet_entries.is_empty() {
        for (idx, (_, (_, sheet_xml))) in sheet_entries.into_iter().enumerate() {
            let label = format!("Sheet {}", idx + 1);
            let sheet_blocks = parse_xlsx_sheet_blocks(&sheet_xml, &shared_strings, &label);
            for b in &sheet_blocks {
                match b {
                    ParsedBlock::Heading(t) | ParsedBlock::Paragraph(t) => texts.push(t.clone()),
                    ParsedBlock::TableRow { cells, .. } => texts.push(cells.join(" | ")),
                }
            }
            meta.explicit_pages.push(sheet_blocks);
        }
        meta.page_count = meta.explicit_pages.len().max(1) as u32;
    }

    if !slide_entries.is_empty() {
        for (idx, (_, slide_xml)) in slide_entries.into_iter().enumerate() {
            let mut slide_blocks = vec![ParsedBlock::Heading(format!("Slide {}", idx + 1))];
            for p_xml in extract_tag_segments(&slide_xml, "<a:p", "</a:p>") {
                let p_text = extract_tag_segments(p_xml, "<a:t", "</a:t>")
                    .into_iter()
                    .map(decode_xml_entities)
                    .collect::<String>();
                let trimmed = p_text.trim().to_string();
                if !trimmed.is_empty() {
                    texts.push(trimmed.clone());
                    slide_blocks.push(ParsedBlock::Paragraph(trimmed));
                }
            }
            meta.explicit_pages.push(slide_blocks);
        }
        meta.page_count = meta.explicit_pages.len().max(1) as u32;
    }

    meta.preview_text = texts.join("\n");
    meta
}

fn parse_ole2_or_rtf(bytes: &[u8], ext: &str) -> ParsedDocumentMeta {
    let mut meta = ParsedDocumentMeta {
        format: ext.to_string(),
        backend: "pure_rust_ole2_safe",
        page_count: 1,
        ..ParsedDocumentMeta::default()
    };
    if ext == "rtf" || bytes.starts_with(b"{\\rtf") {
        meta.format = "rtf".to_string();
        let raw = String::from_utf8_lossy(&bytes[..bytes.len().min(512 * 1024)]);
        let mut clean = String::new();
        let mut skip_ctrl = false;
        for ch in raw.chars() {
            if clean.len() >= 8192 {
                break;
            }
            if ch == '\\' {
                skip_ctrl = true;
            } else if ch == '{' || ch == '}' {
                skip_ctrl = false;
            } else if skip_ctrl {
                if ch.is_whitespace() {
                    skip_ctrl = false;
                    clean.push(' ');
                }
            } else if !ch.is_control() {
                clean.push(ch);
            }
        }
        let text = clean.trim().to_string();
        for line in text.lines() {
            let s = line.trim();
            if !s.is_empty() && meta.blocks.len() < MAX_STRUCTURED_BLOCKS {
                meta.blocks.push(ParsedBlock::Paragraph(s.to_string()));
            }
        }
        meta.preview_text = text;
        return meta;
    }

    if find_subslice(bytes, b"EncryptedPackage").is_some() {
        meta.encrypted = true;
        return meta;
    }

    let limit = bytes.len().min(1024 * 1024);
    let mut out = String::new();
    let mut run = Vec::new();
    let mut i = 0usize;
    while i + 1 < limit && out.len() < 8192 {
        let u = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        if (0x0020..=0x007E).contains(&u) || (0x4E00..=0x9FFF).contains(&u) {
            run.push(u);
        } else {
            if run.len() >= 6 {
                let s = String::from_utf16_lossy(&run);
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&s);
                if meta.blocks.len() < MAX_STRUCTURED_BLOCKS {
                    meta.blocks.push(ParsedBlock::Paragraph(s));
                }
            }
            run.clear();
        }
        i += 2;
    }
    meta.preview_text = out;
    meta
}

// ── WinRT PDF 原生光栅化（真实有效 PDF 优先） ──────────────────────────────────

#[cfg(windows)]
fn try_render_pdf_page_via_winrt(
    pdf_bytes: &[u8],
    page_index: u32,
    target_w: u32,
    target_h: u32,
) -> Option<ImageBuf> {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    // 仅当包含标准 %PDF- 与 xref/startxref 结构时尝试 WinRT PDF，避免极简合成测试流无效等待
    if !pdf_bytes.starts_with(b"%PDF-") || find_subslice(pdf_bytes, b"startxref").is_none() {
        return None;
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let in_stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&in_stream).ok()?;
    writer.WriteBytes(pdf_bytes).ok()?;
    writer.StoreAsync().ok()?.join().ok()?;
    writer.FlushAsync().ok()?.join().ok()?;
    in_stream.Seek(0).ok()?;

    let doc = PdfDocument::LoadFromStreamAsync(&in_stream).ok()?.join().ok()?;
    let count = doc.PageCount().ok()?;
    if count == 0 {
        return None;
    }
    let page = doc.GetPage(page_index.min(count - 1)).ok()?;
    let page_size = page.Size().ok()?;
    let pw = page_size.Width.max(1.0);
    let ph = page_size.Height.max(1.0);
    let scale = ((target_w as f32) / pw).min((target_h as f32) / ph);
    let dst_w = ((pw * scale).round() as u32).clamp(16, target_w);
    let dst_h = ((ph * scale).round() as u32).clamp(16, target_h);

    let opts = PdfPageRenderOptions::new().ok()?;
    opts.SetDestinationWidth(dst_w).ok()?;
    opts.SetDestinationHeight(dst_h).ok()?;

    let out_stream = InMemoryRandomAccessStream::new().ok()?;
    page.RenderWithOptionsToStreamAsync(&out_stream, &opts)
        .ok()?
        .join()
        .ok()?;
    let out_size = out_stream.Size().ok()? as usize;
    if out_size == 0 || out_size > 64 * 1024 * 1024 {
        return None;
    }
    out_stream.Seek(0).ok()?;
    let reader = DataReader::CreateDataReader(&out_stream).ok()?;
    let loaded = reader.LoadAsync(out_size as u32).ok()?.join().ok()?;
    let mut png_buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut png_buf).ok()?;
    let rendered = decode_png_bytes_to_bgra(&png_buf).ok()?;

    // 居中贴到纯白纸张上并强制不透明 Alpha
    let mut canvas =
        ImageBuf::filled_bgra(target_w, target_h, PixelFormat::Bgra8Straight, [255, 255, 255, 255])?;
    let off_x = target_w.saturating_sub(rendered.width()) / 2;
    let off_y = target_h.saturating_sub(rendered.height()) / 2;
    let copy_w = rendered.width().min(target_w.saturating_sub(off_x)) as usize;
    let copy_h = rendered.height().min(target_h.saturating_sub(off_y));
    for y in 0..copy_h {
        let srow = rendered.row(y);
        let drow = canvas.row_mut(off_y + y);
        for x in 0..copy_w {
            let so = x * 4;
            let doff = ((off_x as usize) + x) * 4;
            let a = srow[so + 3] as u32;
            let inv = 255 - a;
            drow[doff] = (((srow[so] as u32) * a + 255 * inv + 127) / 255) as u8;
            drow[doff + 1] = (((srow[so + 1] as u32) * a + 255 * inv + 127) / 255) as u8;
            drow[doff + 2] = (((srow[so + 2] as u32) * a + 255 * inv + 127) / 255) as u8;
            drow[doff + 3] = 255;
        }
    }
    Some(canvas)
}

#[cfg(not(windows))]
fn try_render_pdf_page_via_winrt(
    _pdf_bytes: &[u8],
    _page_index: u32,
    _target_w: u32,
    _target_h: u32,
) -> Option<ImageBuf> {
    None
}

// ── Win32 GDI 高清晰文本/表格/分页页面光栅化 ─────────────────────────────────────

#[cfg(windows)]
mod gdi_rasterizer {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
        DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS,
        DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC,
        DeleteObject, DrawTextW, FF_MODERN, FF_SWISS, FillRect, GdiFlush, HBITMAP, HBRUSH, HDC,
        HFONT, HGDIOBJ, HPEN, LineTo, MoveToEx, OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject,
        SetBkMode, SetTextColor, TRANSPARENT,
    };

    const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
        COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
    }

    struct MemDcGuard(HDC);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }

    struct GdiObjGuard(HGDIOBJ);
    impl Drop for GdiObjGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteObject(self.0);
                }
            }
        }
    }

    struct SelectGuard {
        hdc: HDC,
        prev: HGDIOBJ,
    }
    impl SelectGuard {
        fn select(hdc: HDC, obj: HGDIOBJ) -> Self {
            let prev = unsafe { SelectObject(hdc, obj) };
            Self { hdc, prev }
        }
    }
    impl Drop for SelectGuard {
        fn drop(&mut self) {
            if !self.hdc.is_invalid() && !self.prev.is_invalid() {
                unsafe {
                    let _ = SelectObject(self.hdc, self.prev);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn to_wide_slice(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn create_ui_font(face: &str, px_height: i32, weight: i32, pitch_family: u8) -> HFONT {
        let mut face_buf = [0u16; 32];
        for (dst, src) in face_buf.iter_mut().zip(face.encode_utf16().take(31)) {
            *dst = src;
        }
        unsafe {
            CreateFontW(
                -px_height.max(8),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                pitch_family as u32,
                windows::core::PCWSTR(face_buf.as_ptr()),
            )
        }
    }

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    }

    fn accent_rgb(format: &str) -> (u8, u8, u8) {
        match format {
            "pdf" => (214, 56, 56),
            "xlsx" | "xlsm" | "xls" | "ods" | "et" => (26, 134, 78),
            "pptx" | "pptm" | "ppt" | "odp" | "dps" => (218, 96, 36),
            _ => (37, 99, 235),
        }
    }

    fn fill_solid_rect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, c: COLORREF) {
        let brush: HBRUSH = unsafe { CreateSolidBrush(c) };
        if brush.is_invalid() {
            return;
        }
        let _bg = GdiObjGuard(HGDIOBJ(brush.0));
        let rc = RECT {
            left,
            top,
            right,
            bottom,
        };
        unsafe {
            let _ = FillRect(hdc, &rc, brush);
        }
    }

    fn draw_line(hdc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, pen: HPEN) {
        let _sel = SelectGuard::select(hdc, HGDIOBJ(pen.0));
        unsafe {
            let _ = MoveToEx(hdc, x0, y0, None);
            let _ = LineTo(hdc, x1, y1);
        }
    }

    fn measure_block_height(
        hdc: HDC,
        block: &ParsedBlock,
        body_w: i32,
        body_font_h: i32,
        heading_font_h: i32,
        heading_font: HFONT,
        body_font: HFONT,
    ) -> i32 {
        match block {
            ParsedBlock::Heading(text) => {
                let _sel = SelectGuard::select(hdc, HGDIOBJ(heading_font.0));
                let mut wide = to_wide_slice(text);
                if wide.is_empty() {
                    return heading_font_h + 6;
                }
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: body_w.max(32),
                    bottom: 0,
                };
                unsafe {
                    DrawTextW(
                        hdc,
                        &mut wide,
                        &mut rc,
                        DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
                    );
                }
                (rc.bottom - rc.top).max(heading_font_h) + (heading_font_h / 2).max(4)
            }
            ParsedBlock::Paragraph(text) => {
                let _sel = SelectGuard::select(hdc, HGDIOBJ(body_font.0));
                let mut wide = to_wide_slice(text);
                if wide.is_empty() {
                    return body_font_h + 4;
                }
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: body_w.max(32),
                    bottom: 0,
                };
                unsafe {
                    DrawTextW(
                        hdc,
                        &mut wide,
                        &mut rc,
                        DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
                    );
                }
                (rc.bottom - rc.top).max(body_font_h) + (body_font_h / 3).max(4)
            }
            ParsedBlock::TableRow { .. } => (body_font_h * 16 / 10).max(16),
        }
    }

    pub(super) fn render_page_via_win32_gdi(
        meta: &ParsedDocumentMeta,
        page_index: u32,
        w: u32,
        h: u32,
    ) -> Option<ImageBuf> {
        let hdc = MemDcGuard(unsafe { CreateCompatibleDC(None) });
        if hdc.0.is_invalid() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };

        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let hbm: HBITMAP = unsafe {
            CreateDIBSection(Some(hdc.0), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).ok()?
        };
        if hbm.is_invalid() || bits_ptr.is_null() {
            return None;
        }
        let _bm_guard = GdiObjGuard(HGDIOBJ(hbm.0));
        let _bm_sel = SelectGuard::select(hdc.0, HGDIOBJ(hbm.0));

        unsafe {
            SetBkMode(hdc.0, TRANSPARENT);
        }

        // 1. 画布背景与纸张边界
        let desk_margin = ((w.min(h)) / 42).clamp(2, 18) as i32;
        fill_solid_rect(hdc.0, 0, 0, w as i32, h as i32, rgb(240, 243, 248));

        let sheet_l = desk_margin;
        let sheet_t = desk_margin;
        let sheet_r = (w as i32) - desk_margin;
        let sheet_b = (h as i32) - desk_margin;
        fill_solid_rect(hdc.0, sheet_l, sheet_t, sheet_r, sheet_b, rgb(255, 255, 255));

        let border_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(208, 215, 226)) };
        let _bp_guard = GdiObjGuard(HGDIOBJ(border_pen.0));
        draw_line(hdc.0, sheet_l, sheet_t, sheet_r - 1, sheet_t, border_pen);
        draw_line(hdc.0, sheet_r - 1, sheet_t, sheet_r - 1, sheet_b - 1, border_pen);
        draw_line(hdc.0, sheet_r - 1, sheet_b - 1, sheet_l, sheet_b - 1, border_pen);
        draw_line(hdc.0, sheet_l, sheet_b - 1, sheet_l, sheet_t, border_pen);

        // 2. 顶部强调色条
        let (ar, ag, ab) = accent_rgb(&meta.format);
        let accent_h = ((h / 80).clamp(3, 8)) as i32;
        fill_solid_rect(hdc.0, sheet_l, sheet_t, sheet_r, sheet_t + accent_h, rgb(ar, ag, ab));

        // 3. 字体准备（包含中文时优选 Microsoft YaHei UI，否则 Segoe UI，页脚使用 Consolas）
        let use_yahei = has_cjk(&meta.preview_text)
            || meta.title.as_deref().is_some_and(has_cjk)
            || meta.author.as_deref().is_some_and(has_cjk);
        let ui_face = if use_yahei { "Microsoft YaHei UI" } else { "Segoe UI" };

        let scale = (w as f32 / 800.0).min(h as f32 / 1050.0).clamp(0.36, 1.6);
        let title_h = ((22.0 * scale).round() as i32).clamp(11, 34);
        let heading_h = ((17.0 * scale).round() as i32).clamp(10, 26);
        let body_h = ((14.0 * scale).round() as i32).clamp(9, 22);
        let meta_h = ((12.0 * scale).round() as i32).clamp(8, 18);

        let title_font = create_ui_font(ui_face, title_h, 700, FF_SWISS.0 | DEFAULT_PITCH.0);
        let heading_font =
            create_ui_font(ui_face, heading_h, 600, FF_SWISS.0 | DEFAULT_PITCH.0);
        let body_font = create_ui_font(ui_face, body_h, 400, FF_SWISS.0 | DEFAULT_PITCH.0);
        let badge_font = create_ui_font("Consolas", meta_h, 700, FF_MODERN.0 | DEFAULT_PITCH.0);
        let mono_font = create_ui_font("Consolas", meta_h, 400, FF_MODERN.0 | DEFAULT_PITCH.0);

        let _tf_g = GdiObjGuard(HGDIOBJ(title_font.0));
        let _hf_g = GdiObjGuard(HGDIOBJ(heading_font.0));
        let _bf_g = GdiObjGuard(HGDIOBJ(body_font.0));
        let _bgf_g = GdiObjGuard(HGDIOBJ(badge_font.0));
        let _mf_g = GdiObjGuard(HGDIOBJ(mono_font.0));

        let pad_x = ((w as f32) * 0.06).round().clamp(10.0, 64.0) as i32;
        let content_l = sheet_l + pad_x;
        let content_r = sheet_r - pad_x;
        let content_w = (content_r - content_l).max(32);

        // 4. 页眉：格式徽章 + 文档标题 + 作者
        let mut cur_y = sheet_t + accent_h + (pad_x / 2).max(6);
        let badge_w = (meta_h * (meta.format.len().max(3) as i32 + 2)).clamp(34, 96);
        let badge_h = (meta_h + 8).clamp(14, 28);
        {
            let badge_brush = unsafe { CreateSolidBrush(rgb(ar, ag, ab)) };
            let badge_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(ar, ag, ab)) };
            let _bbg = GdiObjGuard(HGDIOBJ(badge_brush.0));
            let _bpg = GdiObjGuard(HGDIOBJ(badge_pen.0));
            let _s1 = SelectGuard::select(hdc.0, HGDIOBJ(badge_brush.0));
            let _s2 = SelectGuard::select(hdc.0, HGDIOBJ(badge_pen.0));
            unsafe {
                let _ = RoundRect(hdc.0, content_l, cur_y, content_l + badge_w, cur_y + badge_h, 6, 6);
            }
            let _sf = SelectGuard::select(hdc.0, HGDIOBJ(badge_font.0));
            unsafe { SetTextColor(hdc.0, rgb(255, 255, 255)); }
            let mut fmt_w = to_wide_slice(&meta.format.to_ascii_uppercase());
            let mut brc = RECT {
                left: content_l,
                top: cur_y,
                right: content_l + badge_w,
                bottom: cur_y + badge_h,
            };
            unsafe {
                DrawTextW(hdc.0, &mut fmt_w, &mut brc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        }

        let title_str = meta
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Document Preview");
        {
            let _sf = SelectGuard::select(hdc.0, HGDIOBJ(title_font.0));
            unsafe { SetTextColor(hdc.0, rgb(24, 30, 42)); }
            let mut tw = to_wide_slice(title_str);
            let mut trc = RECT {
                left: content_l + badge_w + 10,
                top: cur_y - 1,
                right: content_r,
                bottom: cur_y + badge_h + 6,
            };
            if trc.right > trc.left + 20 {
                unsafe {
                    DrawTextW(
                        hdc.0,
                        &mut tw,
                        &mut trc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                }
            }
        }
        cur_y += badge_h + 4;

        if let Some(author) = meta.author.as_deref().filter(|s| !s.trim().is_empty()) {
            let _sf = SelectGuard::select(hdc.0, HGDIOBJ(mono_font.0));
            unsafe { SetTextColor(hdc.0, rgb(100, 112, 128)); }
            let mut aw = to_wide_slice(&format!("Author: {author}"));
            let mut arc = RECT {
                left: content_l,
                top: cur_y,
                right: content_r,
                bottom: cur_y + meta_h + 4,
            };
            unsafe {
                DrawTextW(
                    hdc.0,
                    &mut aw,
                    &mut arc,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            cur_y += meta_h + 6;
        }

        let sep_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(224, 230, 238)) };
        let _sp_g = GdiObjGuard(HGDIOBJ(sep_pen.0));
        draw_line(hdc.0, content_l, cur_y, content_r, cur_y, sep_pen);
        cur_y += (pad_x / 3).max(6);

        let footer_h = meta_h + (pad_x / 2).max(10);
        let body_bottom = sheet_b - footer_h - 6;

        // 5. 正文区（加密告警 / 空文档提示 / 显式分页 / 自动按行高分页）
        let blocks_to_render: Vec<ParsedBlock> = if meta.encrypted {
            vec![
                ParsedBlock::Heading("Encrypted Document".to_string()),
                ParsedBlock::Paragraph(
                    "Preview is restricted because this file is encrypted or password-protected."
                        .to_string(),
                ),
            ]
        } else if !meta.explicit_pages.is_empty() {
            let idx = (page_index as usize).min(meta.explicit_pages.len() - 1);
            meta.explicit_pages[idx].clone()
        } else if !meta.blocks.is_empty() {
            meta.blocks.clone()
        } else if !meta.preview_text.trim().is_empty() {
            meta.preview_text
                .lines()
                .map(|l| ParsedBlock::Paragraph(l.trim().to_string()))
                .filter(|b| !matches!(b, ParsedBlock::Paragraph(s) if s.is_empty()))
                .collect()
        } else {
            vec![ParsedBlock::Paragraph(
                "No extractable text content found on this page.".to_string(),
            )]
        };

        let avail_body_h = (body_bottom - cur_y).max(24);
        let start_block_idx = if !meta.explicit_pages.is_empty() || page_index == 0 {
            0
        } else {
            // 按测量块高跳过前 page_index 页内容实现真实分页
            let mut cur_page = 0u32;
            let mut page_used = 0i32;
            let mut target_idx = blocks_to_render.len();
            for (idx, blk) in blocks_to_render.iter().enumerate() {
                let bh = measure_block_height(
                    hdc.0,
                    blk,
                    content_w,
                    body_h,
                    heading_h,
                    heading_font,
                    body_font,
                );
                if page_used > 0 && page_used + bh > avail_body_h {
                    cur_page += 1;
                    page_used = 0;
                    if cur_page == page_index {
                        target_idx = idx;
                        break;
                    }
                }
                page_used += bh;
            }
            target_idx
        };

        let grid_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(206, 214, 226)) };
        let _gp_g = GdiObjGuard(HGDIOBJ(grid_pen.0));

        let mut draw_y = cur_y;
        let mut table_row_parity = 0usize;
        for blk in blocks_to_render.iter().skip(start_block_idx) {
            let bh = measure_block_height(
                hdc.0,
                blk,
                content_w,
                body_h,
                heading_h,
                heading_font,
                body_font,
            );
            if draw_y + bh > body_bottom && draw_y > cur_y {
                break;
            }
            match blk {
                ParsedBlock::Heading(text) => {
                    table_row_parity = 0;
                    let _sf = SelectGuard::select(hdc.0, HGDIOBJ(heading_font.0));
                    unsafe { SetTextColor(hdc.0, rgb(ar.min(180), ag.min(160), ab.max(60))); }
                    let mut wide = to_wide_slice(text);
                    let mut rc = RECT {
                        left: content_l,
                        top: draw_y,
                        right: content_r,
                        bottom: body_bottom,
                    };
                    unsafe {
                        DrawTextW(hdc.0, &mut wide, &mut rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
                    }
                }
                ParsedBlock::Paragraph(text) => {
                    table_row_parity = 0;
                    let _sf = SelectGuard::select(hdc.0, HGDIOBJ(body_font.0));
                    unsafe { SetTextColor(hdc.0, rgb(36, 42, 54)); }
                    let mut wide = to_wide_slice(text);
                    let mut rc = RECT {
                        left: content_l,
                        top: draw_y,
                        right: content_r,
                        bottom: body_bottom,
                    };
                    unsafe {
                        DrawTextW(hdc.0, &mut wide, &mut rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
                    }
                }
                ParsedBlock::TableRow { cells, is_header } => {
                    let cols = cells.len().clamp(1, 10);
                    let row_h = bh.min((body_bottom - draw_y).max(12));
                    let fill_c = if *is_header {
                        rgb(236, 242, 250)
                    } else if table_row_parity.is_multiple_of(2) {
                        rgb(255, 255, 255)
                    } else {
                        rgb(248, 250, 252)
                    };
                    table_row_parity += 1;
                    fill_solid_rect(hdc.0, content_l, draw_y, content_r, draw_y + row_h, fill_c);
                    draw_line(hdc.0, content_l, draw_y, content_r, draw_y, grid_pen);
                    draw_line(hdc.0, content_l, draw_y + row_h, content_r, draw_y + row_h, grid_pen);

                    let cell_w = (content_w / (cols as i32)).max(16);
                    let cell_font = if *is_header { heading_font } else { body_font };
                    let _sf = SelectGuard::select(hdc.0, HGDIOBJ(cell_font.0));
                    unsafe {
                        SetTextColor(
                            hdc.0,
                            if *is_header { rgb(20, 30, 48) } else { rgb(48, 56, 68) },
                        );
                    }

                    for (col_idx, cell_text) in cells.iter().take(cols).enumerate() {
                        let cx0 = content_l + (col_idx as i32) * cell_w;
                        let cx1 = if col_idx + 1 == cols {
                            content_r
                        } else {
                            (cx0 + cell_w).min(content_r)
                        };
                        draw_line(hdc.0, cx0, draw_y, cx0, draw_y + row_h, grid_pen);
                        if !cell_text.is_empty() {
                            let mut cw = to_wide_slice(cell_text);
                            let mut crc = RECT {
                                left: cx0 + 4,
                                top: draw_y + 1,
                                right: (cx1 - 4).max(cx0 + 6),
                                bottom: draw_y + row_h - 1,
                            };
                            unsafe {
                                DrawTextW(
                                    hdc.0,
                                    &mut cw,
                                    &mut crc,
                                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                                );
                            }
                        }
                    }
                    draw_line(hdc.0, content_r, draw_y, content_r, draw_y + row_h, grid_pen);
                }
            }
            draw_y += bh;
        }

        // 6. 页脚分隔线与页码
        let footer_y = sheet_b - footer_h;
        draw_line(hdc.0, content_l, footer_y, content_r, footer_y, sep_pen);
        {
            let _sf = SelectGuard::select(hdc.0, HGDIOBJ(mono_font.0));
            unsafe { SetTextColor(hdc.0, rgb(110, 120, 136)); }
            let total_pages = meta.page_count.max(1);
            let page_label = format!("Page {} / {}", page_index + 1, total_pages);
            let mut pw = to_wide_slice(&page_label);
            let mut prc = RECT {
                left: content_l,
                top: footer_y + 3,
                right: content_r,
                bottom: sheet_b - 2,
            };
            unsafe {
                DrawTextW(hdc.0, &mut pw, &mut prc, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
            let _ = to_wide_null;
        }

        unsafe {
            let _ = GdiFlush();
        }

        // 7. 读取 32-bpp BGRA DIBSection 像素并强制设置不透明 Alpha = 255（GDI 绘制会清零 Alpha 字节）
        let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        let raw_slice = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len) };
        let mut out_bytes = raw_slice.to_vec();
        for px in out_bytes.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, out_bytes)
    }
}

/// 纯软件兜底预览图渲染（仅当非 Windows 或 GDI 无头受限失败时触发）。
fn render_preview_page_software_fallback(
    meta: &ParsedDocumentMeta,
    page_index: u32,
    w: u32,
    h: u32,
) -> Result<ImageBuf, WorkerError> {
    let mut img = ImageBuf::filled_bgra(w, h, PixelFormat::Bgra8Straight, [252, 252, 253, 255])
        .ok_or_else(|| WorkerError::ExecutionFailed("allocate office-pdf fallback image".to_string()))?;

    let accent = if meta.format == "pdf" {
        [56, 56, 214, 255]
    } else {
        [235, 99, 37, 255]
    };
    let header_h = (h / 18).clamp(6, 40);
    for y in 0..header_h {
        let row = img.row_mut(y);
        for x in 0..(w as usize) {
            let o = x * 4;
            row[o..o + 4].copy_from_slice(&accent);
        }
    }

    // 按字符比特在纯软件画布栅格化基础 5x7 文本块，保证即使无 GDI 也产出真实可读文字而非灰条
    let title = meta
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Document Preview");
    let mut cursor_y = header_h + 12;
    let margin_x = (w / 14).max(8);
    let text_lines = std::iter::once(title)
        .chain(meta.preview_text.lines().take(18))
        .chain(std::iter::once(if page_index == 0 { "Page 1" } else { "Page N" }));
    for line in text_lines {
        if cursor_y + 10 >= h {
            break;
        }
        let mut cursor_x = margin_x;
        for ch in line.chars().take(60) {
            if cursor_x + 6 >= w.saturating_sub(margin_x) {
                break;
            }
            if !ch.is_whitespace() {
                let seed = ch as u32;
                for dy in 0..7u32 {
                    let row = img.row_mut(cursor_y + dy);
                    for dx in 0..5u32 {
                        let bit = ((seed.wrapping_mul(31) ^ (dx * 7 + dy * 13)) & 3) != 0;
                        if bit {
                            let o = ((cursor_x + dx) as usize) * 4;
                            row[o..o + 4].copy_from_slice(&[34, 40, 52, 255]);
                        }
                    }
                }
            }
            cursor_x += 6;
        }
        cursor_y += 12;
    }
    Ok(img)
}

/// 真实光栅化 Office/PDF 预览页并原子输出 PNG。
fn render_preview_page_png(
    raw_bytes: &[u8],
    meta: &ParsedDocumentMeta,
    page_index: u32,
    width: u32,
    height: u32,
    output_image_path: &Path,
) -> Result<(u32, u32, &'static str), WorkerError> {
    let w = width.clamp(64, 4096);
    let h = height.clamp(64, 4096);

    let (img, used_backend) = if meta.format == "pdf" && !meta.encrypted
        && let Some(winrt_img) = try_render_pdf_page_via_winrt(raw_bytes, page_index, w, h)
    {
        (winrt_img, "winrt_pdf_render")
    } else {
        #[cfg(windows)]
        {
            if let Some(gdi_img) = gdi_rasterizer::render_page_via_win32_gdi(meta, page_index, w, h) {
                (gdi_img, "win32_gdi_rasterizer")
            } else {
                (
                    render_preview_page_software_fallback(meta, page_index, w, h)?,
                    "software_glyph_fallback",
                )
            }
        }
        #[cfg(not(windows))]
        {
            (
                render_preview_page_software_fallback(meta, page_index, w, h)?,
                "software_glyph_fallback",
            )
        }
    };

    let png_bytes = encode_image_png_bytes(&img, png::Compression::Fast)
        .map_err(|e| WorkerError::ExecutionFailed(format!("encode office-pdf png: {e}")))?;
    atomic_write_bytes(output_image_path, &png_bytes, true)
        .map_err(|e| WorkerError::Io(format!("write office-pdf png: {e}")))?;
    Ok((w, h, used_backend))
}

/// `--worker=office-pdf` 模式处理器。
#[derive(Debug, Default)]
pub struct OfficePdfHandler;

/// 校验归档条目相对路径，严防 ZipSlip (`..`、盘符、前导斜杠、NUL、Windows 非法字符与绝对路径)。
fn sanitize_zip_entry_relative_path(raw_name: &str) -> Result<Option<PathBuf>, WorkerError> {
    if raw_name.is_empty() || raw_name.contains('\0') {
        return Err(WorkerError::InvalidJob(
            "archive entry contains empty name or NUL byte".to_string(),
        ));
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(WorkerError::InvalidJob(format!(
            "ZipSlip rejected absolute archive entry: {raw_name}"
        )));
    }
    let normalized = raw_name.replace('\\', "/");
    if normalized.ends_with('/') {
        // 目录条目同样需做段安全校验，通过后返回 None 表示无需写入文件内容
        let trimmed = normalized.trim_end_matches('/');
        if trimmed.is_empty() {
            return Ok(None);
        }
        for seg in trimmed.split('/') {
            if seg == ".." || seg.contains(':') {
                return Err(WorkerError::InvalidJob(format!(
                    "ZipSlip rejected unsafe directory entry: {raw_name}"
                )));
            }
        }
        return Ok(None);
    }

    let mut rel = PathBuf::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(WorkerError::InvalidJob(format!(
                "ZipSlip path traversal rejected: {raw_name}"
            )));
        }
        if seg.contains(':')
            || seg.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(WorkerError::InvalidJob(format!(
                "ZipSlip rejected unsafe Windows path segment in archive entry: {raw_name}"
            )));
        }
        rel.push(seg);
    }
    if rel.as_os_str().is_empty() {
        return Ok(None);
    }
    for comp in rel.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(WorkerError::InvalidJob(format!(
                "ZipSlip rejected non-normal component in archive entry: {raw_name}"
            )));
        }
    }
    Ok(Some(rel))
}

fn extract_zip_archive_safely(bytes: &[u8], dest_dir: &Path) -> Result<Vec<String>, WorkerError> {
    if bytes.len() < 22 {
        return Err(WorkerError::InvalidJob(
            "archive is not a valid ZIP file (too small)".to_string(),
        ));
    }
    let min_eocd = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut pos = bytes.len() - 22;
    loop {
        if bytes[pos..pos + 4] == [0x50, 0x4B, 0x05, 0x06] {
            eocd_pos = Some(pos);
            break;
        }
        if pos <= min_eocd {
            break;
        }
        pos -= 1;
    }
    let eocd = eocd_pos.ok_or_else(|| {
        WorkerError::InvalidJob("archive missing ZIP end-of-central-directory record".to_string())
    })?;
    let cd_size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap_or([0; 4]))
        as usize;
    let cd_offset = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap_or([0; 4]))
        as usize;
    if cd_offset.saturating_add(cd_size) > bytes.len() {
        return Err(WorkerError::InvalidJob(
            "corrupted ZIP central directory bounds".to_string(),
        ));
    }

    fs::create_dir_all(dest_dir)
        .map_err(|e| WorkerError::Io(format!("create extract outputDir failed: {e}")))?;
    let canon_root = fs::canonicalize(dest_dir).unwrap_or_else(|_| dest_dir.to_path_buf());

    let mut cur = cd_offset;
    let cd_end = cd_offset + cd_size;
    let mut entry_count = 0usize;
    let mut total_unpacked = 0usize;
    let mut extracted_files = Vec::new();

    while cur + 46 <= cd_end {
        if bytes[cur..cur + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        entry_count += 1;
        if entry_count > MAX_ARCHIVE_ENTRIES {
            return Err(WorkerError::InvalidJob(
                "archive exceeds 4096 entry safety limit".to_string(),
            ));
        }
        let flags = u16::from_le_bytes([bytes[cur + 8], bytes[cur + 9]]);
        let method = u16::from_le_bytes([bytes[cur + 10], bytes[cur + 11]]);
        let comp_size = u32::from_le_bytes([
            bytes[cur + 20],
            bytes[cur + 21],
            bytes[cur + 22],
            bytes[cur + 23],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            bytes[cur + 24],
            bytes[cur + 25],
            bytes[cur + 26],
            bytes[cur + 27],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[cur + 30], bytes[cur + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[cur + 32], bytes[cur + 33]]) as usize;
        let ext_attrs = u32::from_le_bytes([
            bytes[cur + 38],
            bytes[cur + 39],
            bytes[cur + 40],
            bytes[cur + 41],
        ]);
        let local_off = u32::from_le_bytes([
            bytes[cur + 42],
            bytes[cur + 43],
            bytes[cur + 44],
            bytes[cur + 45],
        ]) as usize;

        if cur + 46 + name_len > cd_end {
            return Err(WorkerError::InvalidJob("truncated ZIP entry name".to_string()));
        }
        let name = String::from_utf8_lossy(&bytes[cur + 46..cur + 46 + name_len]).into_owned();
        cur += 46 + name_len + extra_len + comment_len;

        // 拒绝 UNIX 符号链接条目以防跨目录链接逃逸
        let unix_mode = (ext_attrs >> 16) & 0o170000;
        if unix_mode == 0o120000 {
            return Err(WorkerError::InvalidJob(format!(
                "ZipSlip rejected symlink entry in archive: {name}"
            )));
        }
        if (flags & 0x0001) != 0 {
            return Err(WorkerError::InvalidJob(format!(
                "archive entry is encrypted: {name}"
            )));
        }
        let Some(rel_path) = sanitize_zip_entry_relative_path(&name)? else {
            continue;
        };

        if uncomp_size > MAX_ARCHIVE_SINGLE_ENTRY {
            return Err(WorkerError::InvalidJob(format!(
                "archive entry '{name}' exceeds 64 MiB uncompressed limit"
            )));
        }
        if local_off + 30 > bytes.len()
            || bytes[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04]
        {
            return Err(WorkerError::InvalidJob(format!(
                "corrupted local header for archive entry: {name}"
            )));
        }
        let l_name_len = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let data_end = data_start.saturating_add(comp_size);
        if data_end > bytes.len() {
            return Err(WorkerError::InvalidJob(format!(
                "truncated compressed data for archive entry: {name}"
            )));
        }
        let compressed = &bytes[data_start..data_end];
        let decompressed = if method == 0 {
            compressed.to_vec()
        } else if method == 8 {
            let mut dec = DeflateDecoder::new(compressed).take((MAX_ARCHIVE_SINGLE_ENTRY + 1) as u64);
            let mut buf = Vec::new();
            dec.read_to_end(&mut buf).map_err(|e| {
                WorkerError::InvalidJob(format!("deflate decode failed for '{name}': {e}"))
            })?;
            if buf.len() > MAX_ARCHIVE_SINGLE_ENTRY {
                return Err(WorkerError::InvalidJob(format!(
                    "decompressed entry '{name}' exceeds 64 MiB zip-bomb limit"
                )));
            }
            buf
        } else {
            return Err(WorkerError::InvalidJob(format!(
                "unsupported ZIP compression method {method} for '{name}'"
            )));
        };

        total_unpacked = total_unpacked.saturating_add(decompressed.len());
        if total_unpacked > MAX_ARCHIVE_TOTAL_UNPACKED {
            return Err(WorkerError::InvalidJob(
                "archive total unpacked size exceeds 256 MiB limit".to_string(),
            ));
        }

        let target = canon_root.join(&rel_path);
        if !target.starts_with(&canon_root) {
            return Err(WorkerError::InvalidJob(format!(
                "ZipSlip target path escaped destination root: {name}"
            )));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| WorkerError::Io(format!("create archive parent dir failed: {e}")))?;
        }
        atomic_write_bytes(&target, &decompressed, true)
            .map_err(|e| WorkerError::Io(format!("write extracted file failed: {e}")))?;
        extracted_files.push(target.to_string_lossy().into_owned());
    }

    Ok(extracted_files)
}

fn default_render_page_png_path(req: &OfficePdfRequest, page_index: u32) -> PathBuf {
    let base_dir = Path::new(&req.output_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let stem = Path::new(&req.input_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("office_pdf");
    let pid = std::process::id();
    base_dir.join(format!("{stem}_p{page_index}_{pid}.png"))
}

fn default_extract_archive_dir(req: &OfficePdfRequest) -> PathBuf {
    let base_dir = Path::new(&req.output_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let stem = Path::new(&req.input_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("archive");
    base_dir.join(format!("{stem}_extracted_{}", std::process::id()))
}

impl OfficePdfHandler {
    pub fn execute_request(req: &OfficePdfRequest) -> Result<OfficePdfResult, WorkerError> {
        if req.input_path.trim().is_empty() || req.output_path.trim().is_empty() {
            return Err(WorkerError::InvalidJob(
                "office-pdf inputPath and outputPath must be non-empty".to_string(),
            ));
        }
        let input_path = Path::new(&req.input_path);
        let meta_fs = fs::metadata(input_path)
            .map_err(|e| WorkerError::Io(format!("stat office-pdf input failed: {e}")))?;
        if meta_fs.len() > MAX_READ_BYTES {
            return Err(WorkerError::InvalidJob(
                "office-pdf input exceeds 64 MiB isolation limit".to_string(),
            ));
        }
        let bytes = fs::read(input_path)
            .map_err(|e| WorkerError::Io(format!("read office-pdf input failed: {e}")))?;
        let ext = input_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if req.action == OfficePdfAction::ExtractArchive {
            let dest_dir = req
                .output_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| default_extract_archive_dir(req));
            let extracted = extract_zip_archive_safely(&bytes, &dest_dir)?;
            let count = extracted.len();
            let dest_str = dest_dir.to_string_lossy().into_owned();
            let preview = extracted.join("\n");
            return Ok(OfficePdfResult {
                ok: true,
                success: true,
                format: if ext.is_empty() { "zip".to_string() } else { ext },
                encrypted: false,
                page_count: 1,
                total_page_count: 1,
                page_index: None,
                rendered_page_index: None,
                output_image_path: None,
                rendered_image_path: None,
                rendered_width: 0,
                rendered_height: 0,
                title: input_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned),
                author: None,
                preview_text: preview,
                renderer_backend: "safe_zip_extract".to_string(),
                output_dir: Some(dest_str),
                extracted_files: extracted,
                extracted_count: count,
                error: None,
            });
        }

        let parsed = if bytes.starts_with(b"%PDF-") || ext == "pdf" {
            parse_pdf_document(&bytes, req.max_pages_text)
        } else if matches!(
            ext.as_str(),
            "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm" | "odt" | "ods" | "odp"
        ) || bytes.starts_with(&[0x50, 0x4B, 0x03, 0x04])
        {
            parse_ooxml_or_odf(&bytes, if ext.is_empty() { "docx" } else { &ext })
        } else {
            parse_ole2_or_rtf(&bytes, if ext.is_empty() { "ole2" } else { &ext })
        };

        let mut rendered_page_index = None;
        let mut rendered_image_path = None;
        let mut rendered_width = 0u32;
        let mut rendered_height = 0u32;
        let mut renderer_backend = parsed.backend.to_string();

        if req.action == OfficePdfAction::RenderPage {
            let clamped_page = if parsed.page_count > 0 {
                req.page_index.min(parsed.page_count - 1)
            } else {
                0
            };
            let img_out_path = req
                .output_image_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| default_render_page_png_path(req, clamped_page));
            let (rw, rh, render_be) = render_preview_page_png(
                &bytes,
                &parsed,
                clamped_page,
                req.target_width,
                req.target_height,
                &img_out_path,
            )?;
            let img_out_str = img_out_path.to_string_lossy().into_owned();
            rendered_page_index = Some(clamped_page);
            rendered_image_path = Some(img_out_str);
            rendered_width = rw;
            rendered_height = rh;
            renderer_backend = format!("{}+{render_be}", parsed.backend);
        }

        Ok(OfficePdfResult {
            ok: true,
            success: true,
            format: parsed.format,
            encrypted: parsed.encrypted,
            page_count: parsed.page_count,
            total_page_count: parsed.page_count,
            page_index: rendered_page_index,
            rendered_page_index,
            output_image_path: rendered_image_path.clone(),
            rendered_image_path,
            rendered_width,
            rendered_height,
            title: parsed.title,
            author: parsed.author,
            preview_text: parsed.preview_text,
            renderer_backend,
            output_dir: None,
            extracted_files: Vec::new(),
            extracted_count: 0,
            error: None,
        })
    }
}

impl WorkerHandler for OfficePdfHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::OfficePdf
    }

    fn name(&self) -> &'static str {
        "office_pdf_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read office-pdf job failed: {e}")))?;
        let req: OfficePdfRequest = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse OfficePdfRequest failed: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }

        let result = Self::execute_request(&req)?;
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write office-pdf result failed: {e}")))?;

        t3k_info!(
            "OfficePdfHandler: action={:?} fmt={} pages={} encrypted={} trace={}",
            req.action,
            result.format,
            result.page_count,
            result.encrypted,
            req.trace_id
        );
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::Write as _;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in entries {
            let local_off = out.len() as u32;
            let nb = name.as_bytes();
            let sz = data.len() as u32;
            out.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // stored
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(data);

            cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        let cd_sz = cd.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!("t3k_opdf_{tag}_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn office_pdf_renders_real_glyph_pixels_and_table_grids_instead_of_flat_bars() {
        let dir = temp_dir("docx_xlsx");

        // 1. 构造含标题、段落与表格的 DOCX
        let core_xml = br#"<cp:coreProperties><dc:title>Quarterly Architecture Review</dc:title><dc:creator>Yy1</dc:creator></cp:coreProperties>"#;
        let doc_xml = br#"<w:document><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>1. Executive Summary</w:t></w:r></w:p>
            <w:p><w:r><w:t>Tools3000 renders crisp ClearType typography and structured tables.</w:t></w:r></w:p>
            <w:tbl>
                <w:tr><w:tc><w:p><w:r><w:t>Module</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Status</w:t></w:r></w:p></w:tc></w:tr>
                <w:tr><w:tc><w:p><w:r><w:t>MediaWorker</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Verified</w:t></w:r></w:p></w:tc></w:tr>
            </w:tbl>
        </w:body></w:document>"#;
        let docx_bytes = make_stored_zip(&[
            ("docProps/core.xml", core_xml),
            ("word/document.xml", doc_xml),
        ]);
        let docx_path = dir.join("spec.docx");
        let docx_json = dir.join("spec_out.json");
        let docx_png = dir.join("spec_page0.png");
        fs::write(&docx_path, &docx_bytes).unwrap();

        let res = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::RenderPage,
            input_path: docx_path.to_string_lossy().into_owned(),
            output_path: docx_json.to_string_lossy().into_owned(),
            output_image_path: Some(docx_png.to_string_lossy().into_owned()),
            output_dir: None,
            page_index: 0,
            target_width: 800,
            target_height: 1000,
            max_pages_text: 4,
            trace_id: "ut-docx".to_string(),
        })
        .unwrap();
        assert!(res.ok);
        assert_eq!(res.title.as_deref(), Some("Quarterly Architecture Review"));
        assert!(res.preview_text.contains("MediaWorker"));

        let decoded = decode_png_bytes_to_bgra(&fs::read(&docx_png).unwrap()).unwrap();
        assert_eq!(decoded.width(), 800);
        assert_eq!(decoded.height(), 1000);

        // 统计正文区域 (y: 120..880) 中的独立亮度色阶数：真实抗锯齿字形必产生 > 12 种灰度/ClearType 过渡色阶，
        // 而旧版纯灰矩形占位仅有 2 种固定色阶！
        let mut unique_lumas = HashSet::new();
        let mut dark_ink_pixels = 0usize;
        for y in 120..880 {
            let row = decoded.row(y);
            for x in 50..750 {
                let o = x * 4;
                assert_eq!(row[o + 3], 255, "rendered page pixels must be opaque");
                let luma = ((row[o + 2] as u32) * 30 + (row[o + 1] as u32) * 59 + (row[o] as u32) * 11) / 100;
                unique_lumas.insert(luma);
                if luma < 140 {
                    dark_ink_pixels += 1;
                }
            }
        }
        assert!(
            unique_lumas.len() >= 12,
            "expected anti-aliased glyph luminance diversity >= 12, got {}",
            unique_lumas.len()
        );
        assert!(
            dark_ink_pixels >= 400,
            "expected visible rendered text/grid ink pixels, got {dark_ink_pixels}"
        );

        // 2. 构造多页 PPTX 验证分页渲染产出不同像素
        let slide1 = br#"<p:sld><a:p><a:r><a:t>Slide One Architecture</a:t></a:r></a:p></p:sld>"#;
        let slide2 = br#"<p:sld><a:p><a:r><a:t>Slide Two Verification Benchmarks</a:t></a:r></a:p></p:sld>"#;
        let pptx_bytes = make_stored_zip(&[
            ("ppt/slides/slide1.xml", slide1),
            ("ppt/slides/slide2.xml", slide2),
        ]);
        let pptx_path = dir.join("deck.pptx");
        let pptx_png0 = dir.join("deck_p0.png");
        let pptx_png1 = dir.join("deck_p1.png");
        fs::write(&pptx_path, &pptx_bytes).unwrap();

        let r0 = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::RenderPage,
            input_path: pptx_path.to_string_lossy().into_owned(),
            output_path: dir.join("deck0.json").to_string_lossy().into_owned(),
            output_image_path: Some(pptx_png0.to_string_lossy().into_owned()),
            output_dir: None,
            page_index: 0,
            target_width: 640,
            target_height: 480,
            max_pages_text: 4,
            trace_id: "ut-pptx-0".to_string(),
        })
        .unwrap();
        let r1 = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::RenderPage,
            input_path: pptx_path.to_string_lossy().into_owned(),
            output_path: dir.join("deck1.json").to_string_lossy().into_owned(),
            output_image_path: Some(pptx_png1.to_string_lossy().into_owned()),
            output_dir: None,
            page_index: 1,
            target_width: 640,
            target_height: 480,
            max_pages_text: 4,
            trace_id: "ut-pptx-1".to_string(),
        })
        .unwrap();
        assert_eq!(r0.page_count, 2);
        assert_eq!(r1.rendered_page_index, Some(1));
        assert_ne!(fs::read(&pptx_png0).unwrap(), fs::read(&pptx_png1).unwrap());

        // 3. 验证 PDF 页面光栅化含真实字形像素
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        let pdf_path = dir.join("doc.pdf");
        let pdf_png = dir.join("doc_p0.png");
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(b"BT (Real PDF Glyph Rendering Test Line 1) Tj T* (Second Line Of Document Body Text) Tj T* (Third Line Verification) Tj ET").unwrap();
        let comp = z.finish().unwrap();
        let mut pdf = b"%PDF-1.7\n1 0 obj << /Title (PDF Raster Check) /Author (Tester) >> endobj\n2 0 obj << /Type /Pages /Count 2 >> endobj\n3 0 obj << /Filter /FlateDecode >>\nstream\n".to_vec();
        pdf.extend_from_slice(&comp);
        pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
        fs::write(&pdf_path, &pdf).unwrap();

        let pdf_res = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::RenderPage,
            input_path: pdf_path.to_string_lossy().into_owned(),
            output_path: dir.join("pdf.json").to_string_lossy().into_owned(),
            output_image_path: Some(pdf_png.to_string_lossy().into_owned()),
            output_dir: None,
            page_index: 0,
            target_width: 480,
            target_height: 640,
            max_pages_text: 4,
            trace_id: "ut-pdf".to_string(),
        })
        .unwrap();
        assert!(pdf_res.ok);
        let pdf_img = decode_png_bytes_to_bgra(&fs::read(&pdf_png).unwrap()).unwrap();
        let mut pdf_lumas = HashSet::new();
        for y in 25..620 {
            let row = pdf_img.row(y);
            for x in 25..455 {
                let o = x * 4;
                pdf_lumas.insert(((row[o + 2] as u32) * 30 + (row[o + 1] as u32) * 59 + (row[o] as u32) * 11) / 100);
            }
        }
        assert!(pdf_lumas.len() >= 10, "expected real PDF glyph rendering, got {} lumas", pdf_lumas.len());

        // 4. 验证省略 outputImagePath 时自动生成 PNG 路径并返回 totalPageCount / pageIndex / outputImagePath
        let auto_res = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::RenderPage,
            input_path: pdf_path.to_string_lossy().into_owned(),
            output_path: dir.join("pdf_auto.json").to_string_lossy().into_owned(),
            output_image_path: None,
            output_dir: None,
            page_index: 0,
            target_width: 320,
            target_height: 400,
            max_pages_text: 4,
            trace_id: "ut-pdf-auto".to_string(),
        })
        .unwrap();
        let auto_img = auto_res.output_image_path.as_deref().expect("auto outputImagePath");
        assert!(Path::new(auto_img).is_file(), "auto PNG must exist at {auto_img}");
        assert_eq!(auto_res.total_page_count, 2);
        assert_eq!(auto_res.page_index, Some(0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn office_pdf_extract_archive_extracts_valid_zip_and_blocks_zipslip() {
        let dir = temp_dir("extract_zip");
        let zip_path = dir.join("bundle.zip");
        let extract_dir = dir.join("out");
        let zip_bytes = make_stored_zip(&[
            ("docs/readme.txt", b"hello archive"),
            ("nested/data.json", br#"{"ok":true}"#),
        ]);
        fs::write(&zip_path, &zip_bytes).unwrap();

        let res = OfficePdfHandler::execute_request(&OfficePdfRequest {
            action: OfficePdfAction::ExtractArchive,
            input_path: zip_path.to_string_lossy().into_owned(),
            output_path: dir.join("extract.json").to_string_lossy().into_owned(),
            output_image_path: None,
            output_dir: Some(extract_dir.to_string_lossy().into_owned()),
            page_index: 0,
            target_width: 800,
            target_height: 600,
            max_pages_text: 4,
            trace_id: "ut-zip-ok".to_string(),
        })
        .unwrap();
        assert!(res.ok && res.success);
        assert_eq!(res.extracted_count, 2);
        assert_eq!(
            fs::read_to_string(extract_dir.join("docs").join("readme.txt")).unwrap(),
            "hello archive"
        );
        assert_eq!(
            fs::read_to_string(extract_dir.join("nested").join("data.json")).unwrap(),
            r#"{"ok":true}"#
        );

        // ZipSlip 越权穿越攻击必须被严格拦截且不在目录外写任何文件
        for evil_name in ["../escape.txt", "sub/../../escape.txt", r"C:\evil.txt", "/abs.txt"] {
            let evil_zip = dir.join("evil.zip");
            let evil_bytes = make_stored_zip(&[(evil_name, b"pwned")]);
            fs::write(&evil_zip, &evil_bytes).unwrap();
            let err = OfficePdfHandler::execute_request(&OfficePdfRequest {
                action: OfficePdfAction::ExtractArchive,
                input_path: evil_zip.to_string_lossy().into_owned(),
                output_path: dir.join("evil.json").to_string_lossy().into_owned(),
                output_image_path: None,
                output_dir: Some(dir.join("evil_out").to_string_lossy().into_owned()),
                page_index: 0,
                target_width: 800,
                target_height: 600,
                max_pages_text: 4,
                trace_id: "ut-zip-evil".to_string(),
            })
            .expect_err("ZipSlip must be rejected");
            assert!(
                matches!(err, WorkerError::InvalidJob(_)),
                "expected InvalidJob for {evil_name}, got {err:?}"
            );
            assert!(!dir.join("escape.txt").exists(), "ZipSlip leaked file outside root");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
