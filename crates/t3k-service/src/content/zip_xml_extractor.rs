//! 纯内存 ZipXml 文档文本提取器（对齐 `main:src/service/content/ZipXmlExtractor.cpp` 并完整支持
//! `.xlsx`/`.xlsm`/`.xltx`/`.et` 共享字符串还原、`.ofd`、`.xps`、`.cdr`、EPUB/HTML `<script>`/`<style>` 跳过）。
//!
//! 安全红线：
//! - 加密 OLE2 魔数伪装的现代 OOXML 容器 (`.docx`/`.xlsx`/`.pptx` 等) 0 COM 直接跳过；
//! - 支持 Central Directory 主路径与损坏/流式 Data Descriptor ZIP Local Header 回退路径；
//! - 严格限定单条 XML 与整文档解压体积及输出字符预算，防止 ZIP 炸弹耗尽内存。

use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::content::policy::{is_modern_ooxml_container_extension, normalize_extension};

pub const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_CENTRAL_DIRECTORY_BYTES: usize = 16 * 1024 * 1024;
const MAX_SINGLE_XML_UNCOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
const MAX_DOC_UNCOMPRESSED_TOTAL_BYTES: usize = 48 * 1024 * 1024;
const MAX_DOC_EXTRACTED_CHARS: usize = 15 * 1024 * 1024;

/// 判断字节头是否为 OLE2 复合文档魔数 (`D0 CF 11 E0 A1 B1 1A E1`)。
#[inline]
pub fn has_ole2_compound_header(data: &[u8]) -> bool {
    data.len() >= OLE2_MAGIC.len() && data[..OLE2_MAGIC.len()] == OLE2_MAGIC
}

/// 判定是否为加密 OLE2 伪装的现代 OOXML 容器（必须 0 COM 直接跳过）。
pub fn should_skip_encrypted_ooxml_without_com(ext: &str, data: &[u8]) -> bool {
    has_ole2_compound_header(data) && is_modern_ooxml_container_extension(ext)
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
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
            let mut num =
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    ent[1..].parse::<u32>().ok()?
                };
            if num == 0xA0 {
                num = 0x20;
            }
            if num == 0 {
                return None;
            }
            char::from_u32(num).map(|c| c.to_string())
        }
        _ => None,
    }
}

fn append_xml_decoded_text(raw: &str, out: &mut String) {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(semi) = raw[i + 1..].find(';').filter(|&p| p <= 12)
        {
            let ent = &raw[i + 1..i + 1 + semi];
            if let Some(decoded) = decode_xml_entity(ent) {
                out.push_str(&decoded);
                i += semi + 2;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
}

fn is_block_newline_tag(tag_name: &str) -> bool {
    let tag = tag_name.strip_suffix('/').unwrap_or(tag_name);
    matches!(
        tag,
        "/si"
            | "/row"
            | "/p"
            | "/w:p"
            | "/a:p"
            | "/text:p"
            | "/p:sp"
            | "/tr"
            | "/w:tr"
            | "/table:table-row"
            | "br"
            | "/br"
            | "w:br"
            | "a:br"
            | "w:cr"
            | "/div"
            | "/li"
            | "/h1"
            | "/h2"
            | "/h3"
            | "/h4"
            | "/h5"
            | "/h6"
    )
}

fn is_cell_separator_tag(tag_name: &str) -> bool {
    let tag = tag_name.strip_suffix('/').unwrap_or(tag_name);
    // 注意：绝不对 `/w:t` 或 `/a:t` 插空格，保持 Word/PPT 拆分的中文 run 无缝拼接。
    matches!(
        tag,
        "/c" | "/t" | "/tc" | "/w:tc" | "/a:tc" | "/table:table-cell" | "w:tab" | "a:tab"
    )
}

/// 剥离 XML / XHTML / HTML 标签，保留段落换行与单元格分隔，并严格跳过注释、`<script>` 与 `<style>` 块。
pub fn strip_xml_tags_preserving_paragraphs<F>(xml: &str, is_cancelled: &F) -> String
where
    F: Fn() -> bool,
{
    let mut out = String::with_capacity(xml.len() / 2);
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    let mut next_cancel_check = 16_384usize;

    while i < bytes.len() {
        if i >= next_cancel_check {
            if is_cancelled() {
                return String::new();
            }
            next_cancel_check = i.saturating_add(16_384);
        }

        if bytes[i] == b'<' {
            // 跳过 XML 注释 <!-- ... -->
            if xml[i..].starts_with("<!--") {
                if let Some(rel) = xml[i + 4..].find("-->") {
                    i += 4 + rel + 3;
                } else {
                    break;
                }
                continue;
            }
            // 提取 CDATA 原始内容 <![CDATA[ ... ]]>
            if xml[i..].starts_with("<![CDATA[") {
                if let Some(rel) = xml[i + 9..].find("]]>") {
                    out.push_str(&xml[i + 9..i + 9 + rel]);
                    i += 9 + rel + 3;
                } else {
                    out.push_str(&xml[i + 9..]);
                    break;
                }
                continue;
            }

            let Some(close_rel) = xml[i + 1..].find('>') else {
                break;
            };
            let close_tag = i + 1 + close_rel;

            let mut t = i + 1;
            while t < close_tag && bytes[t].is_ascii_whitespace() {
                t += 1;
            }
            let name_start = t;
            while t < close_tag && !bytes[t].is_ascii_whitespace() {
                t += 1;
            }
            let mut tag_name = xml[name_start..t].to_ascii_lowercase();
            if close_tag > i + 1 && bytes[close_tag - 1] == b'/' && !tag_name.ends_with('/') {
                tag_name.push('/');
            }

            // HTML / XHTML / EPUB 严格跳过 <script>...</script> 与 <style>...</style> 块
            if tag_name == "script" || tag_name == "style" {
                let end_needle = if tag_name == "script" {
                    b"</script".as_slice()
                } else {
                    b"</style".as_slice()
                };
                let mut scan = close_tag + 1;
                while scan < bytes.len() {
                    let Some(lt_rel) = xml[scan..].find('<') else {
                        scan = bytes.len();
                        break;
                    };
                    let lt = scan + lt_rel;
                    if lt + end_needle.len() <= bytes.len()
                        && bytes[lt..lt + end_needle.len()].eq_ignore_ascii_case(end_needle)
                    {
                        if let Some(gt_rel) = xml[lt + end_needle.len()..].find('>') {
                            scan = lt + end_needle.len() + gt_rel + 1;
                        } else {
                            scan = bytes.len();
                        }
                        break;
                    }
                    scan = lt + 1;
                }
                i = scan;
                continue;
            }

            if is_block_newline_tag(&tag_name) {
                while out.ends_with([' ', '\t']) {
                    out.pop();
                }
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            } else if is_cell_separator_tag(&tag_name)
                && !out.is_empty()
                && !out.ends_with(['\n', '\t', ' '])
            {
                out.push('\t');
            }

            i = close_tag + 1;
            continue;
        }

        if bytes[i] == b'&'
            && let Some(semi) = xml[i + 1..].find(';').filter(|&p| p <= 12)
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

    while out.ends_with([' ', '\t']) {
        out.pop();
    }
    out
}

struct XmlTagInfo {
    local_lower: String,
    is_closing: bool,
    is_self_closing: bool,
    attr_start: usize,
    close_bracket: usize,
}

fn parse_xml_tag_at(xml: &str, lt_pos: usize) -> Option<XmlTagInfo> {
    let bytes = xml.as_bytes();
    if lt_pos >= bytes.len() || bytes[lt_pos] != b'<' {
        return None;
    }
    let close_rel = xml[lt_pos + 1..].find('>')?;
    let close_bracket = lt_pos + 1 + close_rel;

    let mut p = lt_pos + 1;
    while p < close_bracket && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if p >= close_bracket || bytes[p] == b'!' || bytes[p] == b'?' {
        return None;
    }

    let mut is_closing = false;
    if bytes[p] == b'/' {
        is_closing = true;
        p += 1;
        while p < close_bracket && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
    }

    let name_start = p;
    while p < close_bracket
        && !bytes[p].is_ascii_whitespace()
        && bytes[p] != b'/'
        && bytes[p] != b'>'
    {
        p += 1;
    }
    if p == name_start {
        return None;
    }

    let full_name = &xml[name_start..p];
    let local_part = match full_name.rfind(':') {
        Some(colon) => &full_name[colon + 1..],
        None => full_name,
    };
    let local_lower = local_part.to_ascii_lowercase();

    let mut back = close_bracket;
    while back > p && bytes[back - 1].is_ascii_whitespace() {
        back -= 1;
    }
    let is_self_closing = !is_closing && back > p && bytes[back - 1] == b'/';

    Some(XmlTagInfo {
        local_lower,
        is_closing,
        is_self_closing,
        attr_start: p,
        close_bracket,
    })
}

fn extract_xml_attr_value<'a>(
    xml: &'a str,
    attr_start: usize,
    close_bracket: usize,
    target_attr_lower: &str,
) -> Option<&'a str> {
    let bytes = xml.as_bytes();
    let mut p = attr_start;
    while p < close_bracket {
        while p < close_bracket && (bytes[p].is_ascii_whitespace() || bytes[p] == b'/') {
            p += 1;
        }
        if p >= close_bracket {
            break;
        }
        let name_start = p;
        while p < close_bracket
            && !bytes[p].is_ascii_whitespace()
            && bytes[p] != b'='
            && bytes[p] != b'/'
            && bytes[p] != b'>'
        {
            p += 1;
        }
        let mut raw_attr = &xml[name_start..p];
        if let Some(colon) = raw_attr.rfind(':') {
            raw_attr = &raw_attr[colon + 1..];
        }

        while p < close_bracket && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if p >= close_bracket || bytes[p] != b'=' {
            if p == name_start && p < close_bracket {
                p += 1;
            }
            continue;
        }
        p += 1;
        while p < close_bracket && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if p >= close_bracket {
            break;
        }

        let val = if bytes[p] == b'"' || bytes[p] == b'\'' {
            let quote = bytes[p] as char;
            p += 1;
            let end_rel = xml[p..close_bracket].find(quote)?;
            let v = &xml[p..p + end_rel];
            p = p + end_rel + 1;
            v
        } else {
            let val_start = p;
            while p < close_bracket && !bytes[p].is_ascii_whitespace() && bytes[p] != b'/' {
                p += 1;
            }
            &xml[val_start..p]
        };

        if raw_attr.eq_ignore_ascii_case(target_attr_lower) {
            return Some(val);
        }
    }
    None
}

/// 提取电子表格 XML 片段内的 `<t>...</t>` 文本，严格跳过 `<rPh>...</rPh>` 注音节点。
fn extract_spreadsheet_text_runs<F>(fragment: &str, out: &mut String, is_cancelled: &F)
where
    F: Fn() -> bool,
{
    let mut pos = 0usize;
    let mut next_cancel = 16_384usize;
    let mut in_t = false;
    let mut rph_depth: i32 = 0;

    while pos < fragment.len() {
        if pos >= next_cancel {
            if is_cancelled() {
                return;
            }
            next_cancel = pos.saturating_add(16_384);
        }
        let Some(lt_rel) = fragment[pos..].find('<') else {
            if in_t && rph_depth == 0 {
                append_xml_decoded_text(&fragment[pos..], out);
            }
            break;
        };
        let lt = pos + lt_rel;
        if in_t && rph_depth == 0 && lt > pos {
            append_xml_decoded_text(&fragment[pos..lt], out);
        }

        if fragment[lt..].starts_with("<![CDATA[")
            && let Some(close_rel) = fragment[lt + 9..].find("]]>")
        {
            if in_t && rph_depth == 0 {
                out.push_str(&fragment[lt + 9..lt + 9 + close_rel]);
            }
            pos = lt + 9 + close_rel + 3;
            continue;
        }
        if fragment[lt..].starts_with("<!--") {
            if let Some(close_rel) = fragment[lt + 4..].find("-->") {
                pos = lt + 4 + close_rel + 3;
            } else {
                break;
            }
            continue;
        }

        let Some(tag) = parse_xml_tag_at(fragment, lt) else {
            pos = lt + 1;
            continue;
        };

        if tag.local_lower == "rph" {
            if tag.is_closing {
                if rph_depth > 0 {
                    rph_depth -= 1;
                }
            } else if !tag.is_self_closing {
                rph_depth += 1;
            }
        } else if tag.local_lower == "t" {
            if tag.is_closing {
                in_t = false;
            } else if !tag.is_self_closing {
                in_t = true;
            }
        }

        pos = tag.close_bracket + 1;
    }
}

/// 解析 `xl/sharedStrings.xml`（逐 `<si>` 提取文本，严格跳过 `<rPh>` 注音节点）。
fn parse_xlsx_shared_strings<F>(xml: &str, out_shared: &mut Vec<String>, is_cancelled: &F)
where
    F: Fn() -> bool,
{
    let mut pos = 0usize;
    while pos < xml.len() {
        if (out_shared.len() & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        let Some(lt_rel) = xml[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        if xml[lt..].starts_with("<!--") {
            if let Some(close_rel) = xml[lt + 4..].find("-->") {
                pos = lt + 4 + close_rel + 3;
            } else {
                break;
            }
            continue;
        }

        let Some(tag) = parse_xml_tag_at(xml, lt) else {
            pos = lt + 1;
            continue;
        };

        if !tag.is_closing && tag.local_lower == "si" {
            if tag.is_self_closing {
                out_shared.push(String::new());
                pos = tag.close_bracket + 1;
                continue;
            }
            let mut scan = tag.close_bracket + 1;
            let mut si_close_start = xml.len();
            let mut si_after_close = xml.len();
            while scan < xml.len() {
                let Some(inner_rel) = xml[scan..].find('<') else {
                    break;
                };
                let inner_lt = scan + inner_rel;
                if let Some(inner_tag) = parse_xml_tag_at(xml, inner_lt) {
                    if inner_tag.is_closing && inner_tag.local_lower == "si" {
                        si_close_start = inner_lt;
                        si_after_close = inner_tag.close_bracket + 1;
                        break;
                    }
                    scan = inner_tag.close_bracket + 1;
                } else {
                    scan = inner_lt + 1;
                }
            }

            let mut item = String::new();
            extract_spreadsheet_text_runs(
                &xml[tag.close_bracket + 1..si_close_start],
                &mut item,
                is_cancelled,
            );
            if is_cancelled() {
                return;
            }
            out_shared.push(item);
            pos = si_after_close;
            continue;
        }

        pos = tag.close_bracket + 1;
    }
}

fn extract_spreadsheet_cell_value_text(
    cell_inner_xml: &str,
    cell_type: &str,
    shared_strings: &[String],
    referenced_shared: &mut [bool],
    out_cell: &mut String,
) {
    out_cell.clear();
    if cell_type.eq_ignore_ascii_case("inlineStr") {
        extract_spreadsheet_text_runs(cell_inner_xml, out_cell, &|| false);
        return;
    }

    // 提取 <v>...</v> 并严格跳过 <f>...</f> 公式节点
    let mut v_raw = String::new();
    let mut pos = 0usize;
    let mut in_v = false;
    let mut f_depth: i32 = 0;
    while pos < cell_inner_xml.len() {
        let Some(lt_rel) = cell_inner_xml[pos..].find('<') else {
            if in_v && f_depth == 0 {
                append_xml_decoded_text(&cell_inner_xml[pos..], &mut v_raw);
            }
            break;
        };
        let lt = pos + lt_rel;
        if in_v && f_depth == 0 && lt > pos {
            append_xml_decoded_text(&cell_inner_xml[pos..lt], &mut v_raw);
        }

        let Some(tag) = parse_xml_tag_at(cell_inner_xml, lt) else {
            pos = lt + 1;
            continue;
        };

        if tag.local_lower == "f" {
            if tag.is_closing {
                if f_depth > 0 {
                    f_depth -= 1;
                }
            } else if !tag.is_self_closing {
                f_depth += 1;
            }
        } else if tag.local_lower == "v" && f_depth == 0 {
            if tag.is_closing {
                in_v = false;
                break;
            } else if !tag.is_self_closing {
                in_v = true;
            }
        }
        pos = tag.close_bracket + 1;
    }

    if cell_type == "s" {
        // 共享字符串单元格：通过 shared_strings 还原文本，严禁输出裸整数索引！
        let trimmed = v_raw.trim();
        if let Ok(idx) = trimmed.parse::<usize>()
            && idx < shared_strings.len()
        {
            referenced_shared[idx] = true;
            out_cell.push_str(&shared_strings[idx]);
        }
        return;
    }

    if !v_raw.is_empty() {
        out_cell.push_str(&v_raw);
    } else {
        extract_spreadsheet_text_runs(cell_inner_xml, out_cell, &|| false);
    }
}

/// 解析 `xl/worksheets/sheet*.xml`：还原共享字符串与内联文本、跳公式、同行空格分隔、行末换行。
fn extract_xlsx_worksheet_text<F>(
    xml: &str,
    shared_strings: &[String],
    referenced_shared: &mut [bool],
    is_cancelled: &F,
) -> String
where
    F: Fn() -> bool,
{
    let mut out_sheet = String::with_capacity((xml.len() / 3).min(256 * 1024));
    let mut pos = 0usize;
    let mut row_counter = 0usize;
    let mut row_buf = String::new();
    let mut cell_text = String::new();

    while pos < xml.len() {
        if (row_counter & 0xFF) == 0 && is_cancelled() {
            return String::new();
        }
        let Some(lt_rel) = xml[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        if xml[lt..].starts_with("<!--") {
            if let Some(close_rel) = xml[lt + 4..].find("-->") {
                pos = lt + 4 + close_rel + 3;
            } else {
                break;
            }
            continue;
        }

        let Some(tag) = parse_xml_tag_at(xml, lt) else {
            pos = lt + 1;
            continue;
        };

        if !tag.is_closing && tag.local_lower == "row" {
            row_counter += 1;
            if tag.is_self_closing {
                pos = tag.close_bracket + 1;
                continue;
            }

            row_buf.clear();
            let mut scan = tag.close_bracket + 1;
            while scan < xml.len() {
                let Some(cell_rel) = xml[scan..].find('<') else {
                    scan = xml.len();
                    break;
                };
                let cell_lt = scan + cell_rel;
                let Some(inner_tag) = parse_xml_tag_at(xml, cell_lt) else {
                    scan = cell_lt + 1;
                    continue;
                };
                if inner_tag.is_closing && inner_tag.local_lower == "row" {
                    scan = inner_tag.close_bracket + 1;
                    break;
                }
                if !inner_tag.is_closing && inner_tag.local_lower == "c" {
                    if inner_tag.is_self_closing {
                        scan = inner_tag.close_bracket + 1;
                        continue;
                    }
                    let cell_type =
                        extract_xml_attr_value(xml, inner_tag.attr_start, inner_tag.close_bracket, "t")
                            .unwrap_or("");

                    let mut c_scan = inner_tag.close_bracket + 1;
                    let mut c_close_start = xml.len();
                    let mut c_after_close = xml.len();
                    while c_scan < xml.len() {
                        let Some(sub_rel) = xml[c_scan..].find('<') else {
                            break;
                        };
                        let sub_lt = c_scan + sub_rel;
                        if let Some(sub_tag) = parse_xml_tag_at(xml, sub_lt) {
                            if sub_tag.is_closing && sub_tag.local_lower == "c" {
                                c_close_start = sub_lt;
                                c_after_close = sub_tag.close_bracket + 1;
                                break;
                            }
                            c_scan = sub_tag.close_bracket + 1;
                        } else {
                            c_scan = sub_lt + 1;
                        }
                    }

                    extract_spreadsheet_cell_value_text(
                        &xml[inner_tag.close_bracket + 1..c_close_start],
                        cell_type,
                        shared_strings,
                        referenced_shared,
                        &mut cell_text,
                    );

                    while cell_text.ends_with([' ', '\t']) {
                        cell_text.pop();
                    }
                    if !cell_text.is_empty() {
                        if !row_buf.is_empty() {
                            row_buf.push(' ');
                        }
                        row_buf.push_str(&cell_text);
                    }
                    scan = c_after_close;
                    continue;
                }
                scan = inner_tag.close_bracket + 1;
            }

            if !row_buf.is_empty() {
                out_sheet.push_str(&row_buf);
                if !out_sheet.ends_with('\n') {
                    out_sheet.push('\n');
                }
                if out_sheet.len() >= MAX_DOC_EXTRACTED_CHARS {
                    break;
                }
            }
            pos = scan;
            continue;
        }

        pos = tag.close_bracket + 1;
    }

    out_sheet
}

/// 解析 OFD 页面 `Content.xml` 等 XML 中的 `<ofd:TextCode>` / `<TextCode>` 文本节点。
fn extract_ofd_xml_text<F>(xml: &str, is_cancelled: &F) -> String
where
    F: Fn() -> bool,
{
    let mut out = String::new();
    let mut pos = 0usize;
    let mut next_cancel = 16_384usize;
    let mut in_text_code = false;

    while pos < xml.len() {
        if pos >= next_cancel {
            if is_cancelled() {
                return String::new();
            }
            next_cancel = pos.saturating_add(16_384);
        }
        let Some(lt_rel) = xml[pos..].find('<') else {
            if in_text_code {
                append_xml_decoded_text(&xml[pos..], &mut out);
            }
            break;
        };
        let lt = pos + lt_rel;
        if in_text_code && lt > pos {
            append_xml_decoded_text(&xml[pos..lt], &mut out);
        }
        if xml[lt..].starts_with("<![CDATA[")
            && let Some(close_rel) = xml[lt + 9..].find("]]>")
        {
            if in_text_code {
                out.push_str(&xml[lt + 9..lt + 9 + close_rel]);
            }
            pos = lt + 9 + close_rel + 3;
            continue;
        }
        if xml[lt..].starts_with("<!--") {
            if let Some(close_rel) = xml[lt + 4..].find("-->") {
                pos = lt + 4 + close_rel + 3;
            } else {
                break;
            }
            continue;
        }

        let Some(tag) = parse_xml_tag_at(xml, lt) else {
            pos = lt + 1;
            continue;
        };

        if tag.local_lower == "textcode" {
            if tag.is_closing {
                in_text_code = false;
            } else if !tag.is_self_closing {
                in_text_code = true;
            }
        } else if tag.is_closing
            && tag.local_lower == "textobject"
            && !out.is_empty()
            && !out.ends_with('\n')
        {
            out.push('\n');
        }

        pos = tag.close_bracket + 1;
    }

    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 解析 XPS `*.fpage` 中的 `UnicodeString="..."` 属性值（含 XML 实体解码与 `{}` 前缀剥离）。
fn extract_xps_fpage_text<F>(xml: &str, is_cancelled: &F) -> String
where
    F: Fn() -> bool,
{
    let mut out = String::new();
    let mut pos = 0usize;
    let mut next_cancel = 16_384usize;
    let mut last_origin_y: Option<f64> = None;

    while pos < xml.len() {
        if pos >= next_cancel {
            if is_cancelled() {
                return String::new();
            }
            next_cancel = pos.saturating_add(16_384);
        }
        let Some(lt_rel) = xml[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        if xml[lt..].starts_with("<!--") {
            if let Some(close_rel) = xml[lt + 4..].find("-->") {
                pos = lt + 4 + close_rel + 3;
            } else {
                break;
            }
            continue;
        }
        let Some(tag) = parse_xml_tag_at(xml, lt) else {
            pos = lt + 1;
            continue;
        };

        if !tag.is_closing
            && let Some(raw_val) = extract_xml_attr_value(
                xml,
                tag.attr_start,
                tag.close_bracket,
                "unicodestring",
            )
            && !raw_val.is_empty()
        {
            // XPS XAML 转义前缀 `{}` 代表字面字符串，需剥离
            let cleaned = raw_val.strip_prefix("{}").unwrap_or(raw_val);
            let mut decoded = String::with_capacity(cleaned.len());
            append_xml_decoded_text(cleaned, &mut decoded);

            if !decoded.is_empty() {
                let cur_y = extract_xml_attr_value(
                    xml,
                    tag.attr_start,
                    tag.close_bracket,
                    "originy",
                )
                .and_then(|s| s.trim().parse::<f64>().ok());

                if let (Some(prev), Some(now)) = (last_origin_y, cur_y) {
                    if (now - prev).abs() > 2.0 && !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    } else if !out.is_empty()
                        && !out.ends_with(['\n', ' ', '\t'])
                        && !decoded.starts_with([' ', '\t', '\n'])
                    {
                        let prev_ascii = out
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_ascii_alphanumeric());
                        let next_ascii = decoded
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric());
                        if prev_ascii && next_ascii {
                            out.push(' ');
                        }
                    }
                } else if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if cur_y.is_some() {
                    last_origin_y = cur_y;
                }
                out.push_str(&decoded);
            }
        }

        pos = tag.close_bracket + 1;
    }

    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 从 CorelDRAW `content/riffData.cdr` 或旧版 RIFF `.cdr` 二进制载荷中提取可读 UTF-16LE 与 UTF-8/ASCII 文本。
fn extract_cdr_riff_binary_text<F>(data: &[u8], is_cancelled: &F) -> String
where
    F: Fn() -> bool,
{
    if data.is_empty() {
        return String::new();
    }
    let scan_len = data.len().min(8 * 1024 * 1024);
    let mut out = String::new();

    // 1. 扫描 UTF-16LE 文本段（双相位，兼容 CorelDRAW RIFF 文本块奇偶偏移）
    for phase in 0..=1usize {
        let mut i = phase;
        let mut run: Vec<u16> = Vec::with_capacity(64);
        while i + 1 < scan_len && out.len() < 1_048_576 {
            if (i & 0xFFFF) == 0 && is_cancelled() {
                return String::new();
            }
            let u = u16::from_le_bytes([data[i], data[i + 1]]);
            let printable = (0x0020..=0x007E).contains(&u)
                || (0x2000..=0x206F).contains(&u)
                || (0x3000..=0x30FF).contains(&u)
                || (0x3400..=0x4DBF).contains(&u)
                || (0x4E00..=0x9FFF).contains(&u)
                || (0xAC00..=0xD7AF).contains(&u)
                || (0xFF00..=0xFFEF).contains(&u);
            if printable {
                run.push(u);
            } else {
                if run.len() >= 3 {
                    let s = String::from_utf16_lossy(&run);
                    let trimmed = s.trim();
                    if trimmed.chars().count() >= 3
                        && trimmed
                            .chars()
                            .any(|c| c.is_alphanumeric() || (c as u32) >= 0x3000)
                    {
                        out.push_str(trimmed);
                        out.push('\n');
                    }
                }
                run.clear();
            }
            i += 2;
        }
        if run.len() >= 3 && out.len() < 1_048_576 {
            let s = String::from_utf16_lossy(&run);
            let trimmed = s.trim();
            if trimmed.chars().count() >= 3
                && trimmed
                    .chars()
                    .any(|c| c.is_alphanumeric() || (c as u32) >= 0x3000)
            {
                out.push_str(trimmed);
                out.push('\n');
            }
        }
    }

    // 2. 扫描连续 UTF-8 / 可打印 ASCII 片段（跳过 RIFF 4cc 标签碎片，要求至少 4 字符）
    let mut i = 0usize;
    while i < scan_len && out.len() < 1_048_576 {
        if (i & 0xFFFF) == 0 && is_cancelled() {
            return String::new();
        }
        if (0x20..=0x7E).contains(&data[i]) || data[i] >= 0xC2 {
            let start = i;
            while i < scan_len {
                let b = data[i];
                if (0x20..=0x7E).contains(&b) {
                    i += 1;
                } else if (0xC2..=0xDF).contains(&b)
                    && i + 1 < scan_len
                    && (data[i + 1] & 0xC0) == 0x80
                {
                    i += 2;
                } else if (0xE0..=0xEF).contains(&b)
                    && i + 2 < scan_len
                    && (data[i + 1] & 0xC0) == 0x80
                    && (data[i + 2] & 0xC0) == 0x80
                {
                    i += 3;
                } else if (0xF0..=0xF4).contains(&b)
                    && i + 3 < scan_len
                    && (data[i + 1] & 0xC0) == 0x80
                    && (data[i + 2] & 0xC0) == 0x80
                    && (data[i + 3] & 0xC0) == 0x80
                {
                    i += 4;
                } else {
                    break;
                }
            }
            if i - start >= 4
                && let Ok(s) = std::str::from_utf8(&data[start..i])
            {
                let trimmed = s.trim();
                let has_cjk = trimmed.chars().any(|c| (c as u32) >= 0x3000);
                if (has_cjk && trimmed.chars().count() >= 2)
                    || (trimmed.len() >= 5 && trimmed.chars().any(|c| c.is_ascii_alphabetic()))
                {
                    out.push_str(trimmed);
                    out.push('\n');
                }
            }
        } else {
            i += 1;
        }
    }

    out
}

fn normalize_zip_entry_path(raw_name: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw_name);
    let mut lower = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '\\' {
            lower.push('/');
        } else {
            lower.push(ch.to_ascii_lowercase());
        }
    }
    lower.trim_start_matches('/').to_string()
}

fn is_spreadsheet_extension(lower_ext: &str) -> bool {
    matches!(lower_ext, "xlsx" | "xlsm" | "xltx" | "et")
}

fn is_spreadsheet_shared_strings_entry(lower_name: &str) -> bool {
    lower_name == "xl/sharedstrings.xml"
        || lower_name == "et/sharedstrings.xml"
        || lower_name.ends_with("/sharedstrings.xml")
}

fn is_spreadsheet_worksheet_entry(lower_name: &str) -> bool {
    (lower_name.contains("xl/worksheets/") || lower_name.contains("et/worksheets/"))
        && lower_name.ends_with(".xml")
}

fn is_zip_noise_entry(lower_name: &str) -> bool {
    if lower_name.contains("_rels/")
        || lower_name.ends_with(".rels")
        || lower_name.contains("docprops/")
        || lower_name.contains("theme/")
        || lower_name.contains("slidemasters/")
        || lower_name.contains("slidelayouts/")
        || lower_name.contains("notesmasters/")
        || lower_name.contains("handoutmasters/")
        || lower_name.contains("customxml/")
    {
        return true;
    }

    let base_name = match lower_name.rfind('/') {
        Some(pos) => &lower_name[pos + 1..],
        None => lower_name,
    };

    matches!(
        base_name,
        "styles.xml"
            | "fonttable.xml"
            | "numbering.xml"
            | "settings.xml"
            | "websettings.xml"
            | "[content_types].xml"
            | "calcchain.xml"
            | "connections.xml"
            | "presprops.xml"
            | "viewprops.xml"
            | "tablestyles.xml"
    )
}

fn is_matching_normalized_zip_entry(lower_name: &str, lower_ext: &str) -> bool {
    if is_zip_noise_entry(lower_name) {
        return false;
    }

    match lower_ext {
        "docx" | "wps" | "dotx" | "docm" => {
            (lower_name.contains("word/") || lower_name.contains("wps/"))
                && lower_name.ends_with(".xml")
        }
        "xlsx" | "et" | "xlsm" | "xltx" => {
            (lower_name.contains("xl/") || lower_name.contains("et/"))
                && lower_name.ends_with(".xml")
        }
        "pptx" | "dps" | "pptm" | "potx" => {
            (lower_name.contains("ppt/") || lower_name.contains("dps/"))
                && lower_name.ends_with(".xml")
        }
        "epub" => {
            lower_name.ends_with(".xhtml")
                || lower_name.ends_with(".html")
                || lower_name.ends_with(".htm")
                || lower_name.ends_with(".opf")
        }
        "ofd" => lower_name.ends_with(".xml"),
        "xps" => lower_name.ends_with(".fpage") || lower_name.ends_with(".xml"),
        "cdr" => {
            lower_name.contains("content/")
                || lower_name == "metadata.xml"
                || lower_name.ends_with(".xml")
                || lower_name.ends_with(".xmp")
        }
        "xmind" => {
            lower_name == "content.json"
                || lower_name == "content.xml"
                || lower_name == "comments.xml"
        }
        "odt" | "ods" | "odp" => lower_name == "content.xml" || lower_name == "meta.xml",
        _ => {
            lower_name.ends_with(".xml")
                || lower_name.ends_with(".xhtml")
                || lower_name.ends_with(".html")
                || lower_name.ends_with(".htm")
        }
    }
}

struct ZipTargetEntry {
    lower_name: String,
    local_header_offset: usize,
    compressed_size: usize,
    compression_method: u16,
}

fn decompress_raw_deflate_bounded<F>(
    comp: &[u8],
    max_allowed: usize,
    is_cancelled: &F,
) -> Option<Vec<u8>>
where
    F: Fn() -> bool,
{
    if comp.is_empty() || max_allowed == 0 {
        return None;
    }
    let cap = max_allowed.min(MAX_SINGLE_XML_UNCOMPRESSED_BYTES);
    let mut dec = DeflateDecoder::new(comp);
    let mut out = Vec::with_capacity(comp.len().saturating_mul(3).min(cap).min(256 * 1024));
    let mut chunk = [0u8; 32_768];
    while out.len() < cap {
        if is_cancelled() {
            return None;
        }
        let ask = (cap - out.len()).min(chunk.len());
        match dec.read(&mut chunk[..ask]) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn append_plain_text_block(out: &mut String, plain: &str) -> bool {
    if plain.is_empty() {
        return true;
    }
    if out.len() + plain.len() + 1 > MAX_DOC_EXTRACTED_CHARS {
        let remain = MAX_DOC_EXTRACTED_CHARS.saturating_sub(out.len());
        if remain > 0 {
            let mut cut = remain.min(plain.len());
            while cut > 0 && !plain.is_char_boundary(cut) {
                cut -= 1;
            }
            out.push_str(&plain[..cut]);
        }
        return false;
    }
    out.push_str(plain);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    true
}

fn process_non_spreadsheet_entry<F>(
    lower_ext: &str,
    entry_name: &str,
    payload: &[u8],
    out: &mut String,
    ofd_fallback_xmls: &mut Vec<String>,
    is_cancelled: &F,
) -> bool
where
    F: Fn() -> bool,
{
    if payload.is_empty() || is_cancelled() {
        return !is_cancelled();
    }

    match lower_ext {
        "ofd" => {
            let xml_str = String::from_utf8_lossy(payload);
            let text_codes = extract_ofd_xml_text(&xml_str, is_cancelled);
            if is_cancelled() {
                return false;
            }
            if !text_codes.trim().is_empty() {
                return append_plain_text_block(out, &text_codes);
            }
            // 保留少量非页面元数据作兜底，仅当整份 OFD 无任何 TextCode 时回退
            if ofd_fallback_xmls.len() < 16 && payload.len() <= 256 * 1024 {
                ofd_fallback_xmls.push(xml_str.into_owned());
            }
            true
        }
        "xps" => {
            let xml_str = String::from_utf8_lossy(payload);
            if entry_name.ends_with(".fpage") {
                let text = extract_xps_fpage_text(&xml_str, is_cancelled);
                if is_cancelled() {
                    return false;
                }
                return append_plain_text_block(out, &text);
            }
            let plain = strip_xml_tags_preserving_paragraphs(&xml_str, is_cancelled);
            if is_cancelled() {
                return false;
            }
            append_plain_text_block(out, &plain)
        }
        "cdr" => {
            if entry_name.ends_with(".cdr") || payload.starts_with(b"RIFF") {
                let text = extract_cdr_riff_binary_text(payload, is_cancelled);
                if is_cancelled() {
                    return false;
                }
                return append_plain_text_block(out, &text);
            }
            let xml_str = String::from_utf8_lossy(payload);
            let plain = strip_xml_tags_preserving_paragraphs(&xml_str, is_cancelled);
            if is_cancelled() {
                return false;
            }
            append_plain_text_block(out, &plain)
        }
        "xmind" if entry_name == "content.json" => {
            let text = String::from_utf8_lossy(payload);
            append_plain_text_block(out, &text)
        }
        _ => {
            let xml_str = String::from_utf8_lossy(payload);
            let plain = strip_xml_tags_preserving_paragraphs(&xml_str, is_cancelled);
            if is_cancelled() {
                return false;
            }
            append_plain_text_block(out, &plain)
        }
    }
}

/// 纯内存 ZipXml 文档文本提取（支持可取消检查）。
pub fn extract_zip_xml_text_from_bytes_cancellable<F>(
    ext: &str,
    data: &[u8],
    is_cancelled: &F,
) -> Option<String>
where
    F: Fn() -> bool,
{
    let lower_ext = normalize_extension(ext);
    if should_skip_encrypted_ooxml_without_com(&lower_ext, data) || is_cancelled() {
        return None;
    }

    // 兼容旧版非 ZIP RIFF 容器 `.cdr` 文件
    if lower_ext == "cdr" && data.len() >= 12 && &data[0..4] == b"RIFF" {
        let text = extract_cdr_riff_binary_text(data, is_cancelled);
        return if text.trim().is_empty() {
            None
        } else {
            Some(text)
        };
    }

    if data.len() < 30 {
        return None;
    }

    let is_spreadsheet = is_spreadsheet_extension(&lower_ext);
    let mut extracted = String::new();
    let mut total_uncompressed = 0usize;
    let mut ofd_fallback_xmls: Vec<String> = Vec::new();

    let read_entry_by_cd = |entry: &ZipTargetEntry, total_uncomp: &mut usize| -> Option<Vec<u8>> {
        if *total_uncomp >= MAX_DOC_UNCOMPRESSED_TOTAL_BYTES || is_cancelled() {
            return None;
        }
        let budget = MAX_DOC_UNCOMPRESSED_TOTAL_BYTES - *total_uncomp;
        let lo = entry.local_header_offset;
        if lo + 30 > data.len() || data[lo..lo + 4] != [0x50, 0x4B, 0x03, 0x04] {
            return None;
        }
        let l_name = u16::from_le_bytes([data[lo + 26], data[lo + 27]]) as usize;
        let l_extra = u16::from_le_bytes([data[lo + 28], data[lo + 29]]) as usize;
        let payload_start = lo.checked_add(30)?.checked_add(l_name)?.checked_add(l_extra)?;
        let payload_end = payload_start.checked_add(entry.compressed_size)?;
        if payload_end > data.len() {
            return None;
        }
        let comp_slice = &data[payload_start..payload_end];
        let payload = match entry.compression_method {
            0 => {
                let take = comp_slice.len().min(budget);
                comp_slice[..take].to_vec()
            }
            8 => decompress_raw_deflate_bounded(comp_slice, budget, is_cancelled)?,
            _ => return None,
        };
        if payload.is_empty() {
            return None;
        }
        *total_uncomp = total_uncomp.saturating_add(payload.len());
        Some(payload)
    };

    // 路径 1：Central Directory 主路径
    if data.len() >= 22 {
        let search_start = data.len().saturating_sub(65_557);
        let mut valid_cd: Option<(usize, usize)> = None;
        for pos in (search_start..=data.len() - 22).rev() {
            if data[pos..pos + 4] == [0x50, 0x4B, 0x05, 0x06] {
                let cd_size = u32::from_le_bytes([
                    data[pos + 12],
                    data[pos + 13],
                    data[pos + 14],
                    data[pos + 15],
                ]) as usize;
                let cd_offset = u32::from_le_bytes([
                    data[pos + 16],
                    data[pos + 17],
                    data[pos + 18],
                    data[pos + 19],
                ]) as usize;
                let comment_len = u16::from_le_bytes([data[pos + 20], data[pos + 21]]) as usize;
                if pos.saturating_add(22).saturating_add(comment_len) <= data.len()
                    && cd_offset < data.len()
                    && cd_offset.saturating_add(cd_size) <= pos
                    && cd_size <= MAX_CENTRAL_DIRECTORY_BYTES
                {
                    valid_cd = Some((cd_offset, cd_size));
                    break;
                }
            }
        }

        if let Some((cd_offset, cd_size)) = valid_cd
            && cd_size > 0
        {
            let cd_end = cd_offset + cd_size;
            let mut cursor = cd_offset;
            let mut entries: Vec<ZipTargetEntry> = Vec::new();

            while cursor + 46 <= cd_end {
                if is_cancelled() {
                    return None;
                }
                if data[cursor..cursor + 4] != [0x50, 0x4B, 0x01, 0x02] {
                    break;
                }
                let method = u16::from_le_bytes([data[cursor + 10], data[cursor + 11]]);
                let comp_size = u32::from_le_bytes([
                    data[cursor + 20],
                    data[cursor + 21],
                    data[cursor + 22],
                    data[cursor + 23],
                ]) as usize;
                let name_len = u16::from_le_bytes([data[cursor + 28], data[cursor + 29]]) as usize;
                let extra_len = u16::from_le_bytes([data[cursor + 30], data[cursor + 31]]) as usize;
                let comment_len =
                    u16::from_le_bytes([data[cursor + 32], data[cursor + 33]]) as usize;
                let local_off = u32::from_le_bytes([
                    data[cursor + 42],
                    data[cursor + 43],
                    data[cursor + 44],
                    data[cursor + 45],
                ]) as usize;

                let advance = 46usize
                    .saturating_add(name_len)
                    .saturating_add(extra_len)
                    .saturating_add(comment_len);
                if cursor + advance > cd_end || cursor + 46 + name_len > cd_end {
                    break;
                }

                let lower_name = normalize_zip_entry_path(&data[cursor + 46..cursor + 46 + name_len]);
                cursor += advance;

                if is_matching_normalized_zip_entry(&lower_name, &lower_ext) {
                    entries.push(ZipTargetEntry {
                        lower_name,
                        local_header_offset: local_off,
                        compressed_size: comp_size,
                        compression_method: method,
                    });
                }
            }

            if is_spreadsheet {
                let mut shared_strings: Vec<String> = Vec::new();
                for entry in &entries {
                    if !is_spreadsheet_shared_strings_entry(&entry.lower_name) {
                        continue;
                    }
                    if let Some(xml_bytes) = read_entry_by_cd(entry, &mut total_uncompressed) {
                        let xml_str = String::from_utf8_lossy(&xml_bytes);
                        parse_xlsx_shared_strings(&xml_str, &mut shared_strings, is_cancelled);
                    }
                    if is_cancelled() {
                        return None;
                    }
                    break;
                }

                let mut referenced_shared = vec![false; shared_strings.len()];
                for entry in &entries {
                    if is_spreadsheet_shared_strings_entry(&entry.lower_name)
                        || !is_spreadsheet_worksheet_entry(&entry.lower_name)
                    {
                        continue;
                    }
                    if total_uncompressed >= MAX_DOC_UNCOMPRESSED_TOTAL_BYTES
                        || extracted.len() >= MAX_DOC_EXTRACTED_CHARS
                    {
                        break;
                    }
                    if let Some(xml_bytes) = read_entry_by_cd(entry, &mut total_uncompressed) {
                        let xml_str = String::from_utf8_lossy(&xml_bytes);
                        let sheet_text = extract_xlsx_worksheet_text(
                            &xml_str,
                            &shared_strings,
                            &mut referenced_shared,
                            is_cancelled,
                        );
                        if is_cancelled() {
                            return None;
                        }
                        if !append_plain_text_block(&mut extracted, &sheet_text) {
                            break;
                        }
                    }
                }

                for entry in &entries {
                    if is_spreadsheet_shared_strings_entry(&entry.lower_name)
                        || is_spreadsheet_worksheet_entry(&entry.lower_name)
                    {
                        continue;
                    }
                    if total_uncompressed >= MAX_DOC_UNCOMPRESSED_TOTAL_BYTES
                        || extracted.len() >= MAX_DOC_EXTRACTED_CHARS
                    {
                        break;
                    }
                    if let Some(xml_bytes) = read_entry_by_cd(entry, &mut total_uncompressed) {
                        let xml_str = String::from_utf8_lossy(&xml_bytes);
                        let plain = strip_xml_tags_preserving_paragraphs(&xml_str, is_cancelled);
                        if is_cancelled() {
                            return None;
                        }
                        if !append_plain_text_block(&mut extracted, &plain) {
                            break;
                        }
                    }
                }

                for (idx, s) in shared_strings.iter().enumerate() {
                    if !referenced_shared[idx]
                        && !s.is_empty()
                        && !append_plain_text_block(&mut extracted, s)
                    {
                        break;
                    }
                }
            } else {
                for entry in &entries {
                    if total_uncompressed >= MAX_DOC_UNCOMPRESSED_TOTAL_BYTES
                        || extracted.len() >= MAX_DOC_EXTRACTED_CHARS
                    {
                        break;
                    }
                    if let Some(payload) = read_entry_by_cd(entry, &mut total_uncompressed)
                        && !process_non_spreadsheet_entry(
                            &lower_ext,
                            &entry.lower_name,
                            &payload,
                            &mut extracted,
                            &mut ofd_fallback_xmls,
                            is_cancelled,
                        )
                    {
                        break;
                    }
                    if is_cancelled() {
                        return None;
                    }
                }
                if lower_ext == "ofd" && extracted.trim().is_empty() {
                    for xml_str in &ofd_fallback_xmls {
                        let plain = strip_xml_tags_preserving_paragraphs(xml_str, is_cancelled);
                        if !append_plain_text_block(&mut extracted, &plain) {
                            break;
                        }
                    }
                }
            }

            if !extracted.trim().is_empty() {
                return Some(extracted);
            }
        }
    }

    // 路径 2：Local File Header 回退扫描（适配截断或无 EOCD 的流式 ZIP）
    let mut fallback_shared: Vec<String> = Vec::new();
    let mut deferred_sheets: Vec<String> = Vec::new();
    let mut deferred_others: Vec<String> = Vec::new();
    ofd_fallback_xmls.clear();

    let mut offset = 0usize;
    while offset + 30 <= data.len() {
        if is_cancelled() {
            return None;
        }
        if data[offset..offset + 4] != [0x50, 0x4B, 0x03, 0x04] {
            break;
        }
        let bit_flag = u16::from_le_bytes([data[offset + 6], data[offset + 7]]);
        let method = u16::from_le_bytes([data[offset + 8], data[offset + 9]]);
        let comp_size = u32::from_le_bytes([
            data[offset + 18],
            data[offset + 19],
            data[offset + 20],
            data[offset + 21],
        ]) as usize;
        let name_len = u16::from_le_bytes([data[offset + 26], data[offset + 27]]) as usize;
        let extra_len = u16::from_le_bytes([data[offset + 28], data[offset + 29]]) as usize;

        let name_start = offset + 30;
        let Some(data_start) = name_start.checked_add(name_len).and_then(|v| v.checked_add(extra_len)) else {
            break;
        };
        if data_start > data.len() {
            break;
        }

        let has_data_descriptor = (bit_flag & 0x08) != 0 && comp_size == 0;
        if !has_data_descriptor && data_start.saturating_add(comp_size) > data.len() {
            break;
        }

        let lower_name = normalize_zip_entry_path(&data[name_start..name_start + name_len]);
        if is_matching_normalized_zip_entry(&lower_name, &lower_ext) {
            if total_uncompressed >= MAX_DOC_UNCOMPRESSED_TOTAL_BYTES
                || extracted.len() >= MAX_DOC_EXTRACTED_CHARS
            {
                break;
            }
            let budget = MAX_DOC_UNCOMPRESSED_TOTAL_BYTES - total_uncompressed;
            let payload_opt = match method {
                0 if comp_size > 0 => {
                    let take = comp_size.min(budget);
                    Some(data[data_start..data_start + take].to_vec())
                }
                8 => {
                    let comp_slice = if has_data_descriptor {
                        &data[data_start..]
                    } else {
                        &data[data_start..data_start + comp_size]
                    };
                    decompress_raw_deflate_bounded(comp_slice, budget, is_cancelled)
                }
                _ => None,
            };

            if let Some(payload) = payload_opt {
                total_uncompressed = total_uncompressed.saturating_add(payload.len());
                if is_spreadsheet {
                    let xml_str = String::from_utf8_lossy(&payload).into_owned();
                    if is_spreadsheet_shared_strings_entry(&lower_name) {
                        parse_xlsx_shared_strings(&xml_str, &mut fallback_shared, is_cancelled);
                    } else if is_spreadsheet_worksheet_entry(&lower_name) {
                        deferred_sheets.push(xml_str);
                    } else {
                        deferred_others.push(xml_str);
                    }
                } else if !process_non_spreadsheet_entry(
                    &lower_ext,
                    &lower_name,
                    &payload,
                    &mut extracted,
                    &mut ofd_fallback_xmls,
                    is_cancelled,
                ) {
                    break;
                }
            }
        }

        if has_data_descriptor {
            let search_from = data_start.saturating_add(1);
            if search_from + 4 > data.len() {
                break;
            }
            let Some(next_rel) = find_bytes(&data[search_from..], &[0x50, 0x4B, 0x03, 0x04]) else {
                break;
            };
            offset = search_from + next_rel;
        } else {
            offset = data_start + comp_size;
        }
    }

    if is_spreadsheet
        && (!fallback_shared.is_empty() || !deferred_sheets.is_empty() || !deferred_others.is_empty())
    {
        let mut referenced_shared = vec![false; fallback_shared.len()];
        for sheet_xml in &deferred_sheets {
            let sheet_text = extract_xlsx_worksheet_text(
                sheet_xml,
                &fallback_shared,
                &mut referenced_shared,
                is_cancelled,
            );
            if is_cancelled() {
                return None;
            }
            if !append_plain_text_block(&mut extracted, &sheet_text) {
                break;
            }
        }
        for other_xml in &deferred_others {
            let plain = strip_xml_tags_preserving_paragraphs(other_xml, is_cancelled);
            if is_cancelled() {
                return None;
            }
            if !append_plain_text_block(&mut extracted, &plain) {
                break;
            }
        }
        for (idx, s) in fallback_shared.iter().enumerate() {
            if !referenced_shared[idx]
                && !s.is_empty()
                && !append_plain_text_block(&mut extracted, s)
            {
                break;
            }
        }
    } else if lower_ext == "ofd" && extracted.trim().is_empty() {
        for xml_str in &ofd_fallback_xmls {
            let plain = strip_xml_tags_preserving_paragraphs(xml_str, is_cancelled);
            if !append_plain_text_block(&mut extracted, &plain) {
                break;
            }
        }
    }

    if extracted.trim().is_empty() {
        None
    } else {
        Some(extracted)
    }
}

/// 提取纯内存 ZipXml（`.docx/.xlsx/.pptx/.odt/.ods/.odp/.epub/.xmind/.ofd/.xps/.cdr`）纯文本。
pub fn extract_zip_xml_text_from_bytes(ext: &str, data: &[u8]) -> Option<String> {
    extract_zip_xml_text_from_bytes_cancellable(ext, data, &|| false)
}
