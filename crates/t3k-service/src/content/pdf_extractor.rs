//! 纯内存 PDF 文本提取器（1:1 对齐 `main:src/service/content/PdfExtractor.cpp`）。
//!
//! 核心能力与安全红线：
//! - 严格保留 `%PDF-` 魔数检查与 `/Encrypt` 0 COM 直接跳过红线；
//! - 完整实现 `PdfCMap`（解析 `/ToUnicode` 中 `beginbfchar`/`endbfchar` 与
//!   `beginbfrange`/`endbfrange` 的数组映射与递增映射、UTF-16BE 多字节与代理对）；
//! - 完整建立 PDF 间接对象索引、`/ObjStm` 压缩对象流索引与每页 `/Resources` 字体作用域
//!   CMap 映射，在内容流中跟踪 `/FontName size Tf` 切换当前字体 CMap；
//! - 完整实现 `<hex>` 十六进制字符串与 `(...)` 字面量字符串解码（CMap 优先，回退 UTF-16BE /
//!   UTF-8 / CP936 GBK / PDFDocEncoding）；
//! - 完整实现 `/DecodeParms` PNG Predictor (`10..=15`: None/Sub/Up/Average/Paeth) 与
//!   TIFF Predictor 2 反滤波；
//! - 完整还原 `Tj` / `TJ`（负偏移插空格）/ `'` / `"` / `Td` / `TD` / `T*` / `Tm` 排版与内联图跳过。

use std::collections::{HashMap, HashSet};
use std::io::Read;

use flate2::read::{DeflateDecoder, ZlibDecoder};
use windows::Win32::Globalization::{CP_ACP, IsValidCodePage, MultiByteToWideChar};

const MAX_SINGLE_STREAM_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_PDF_DECOMPRESSED_BYTES: usize = 48 * 1024 * 1024;
const MAX_PDF_EXTRACTED_CHARS: usize = 15 * 1024 * 1024;
const MAX_BF_RANGE_SPAN: u32 = 65_536;

/// 判定 PDF 文件是否应 0 COM 跳过（无 `%PDF-` 魔数或含 `/Encrypt` 加密标记）。
pub fn should_skip_pdf_without_com(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return true;
    }
    data.windows(8).any(|w| w == b"/Encrypt")
}

/// 判断合法非加密 PDF 是否包含纯内存提取器暂不支持的旧编码流滤镜，可回退进程外隔离 IFilter Worker。
pub fn should_fallback_pdf_to_isolated_ifilter(data: &[u8]) -> bool {
    if should_skip_pdf_without_com(data) {
        return false;
    }
    has_pdf_name_token(data, b"/LZWDecode")
        || has_pdf_name_token(data, b"/ASCII85Decode")
        || has_pdf_name_token(data, b"/ASCIIHexDecode")
}

#[inline]
fn is_pdf_whitespace(ch: u8) -> bool {
    matches!(ch, 0x00 | 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

#[inline]
fn is_pdf_delimiter(ch: u8) -> bool {
    matches!(
        ch,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

#[inline]
fn is_pdf_token_boundary_at(src: &[u8], idx: usize) -> bool {
    if idx >= src.len() {
        return true;
    }
    let ch = src[idx];
    is_pdf_whitespace(ch) || is_pdf_delimiter(ch)
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).rposition(|w| w == needle)
}

fn find_bytes_from(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    find_bytes(&hay[from..], needle).map(|rel| from + rel)
}

fn has_pdf_name_token(src: &[u8], token: &[u8]) -> bool {
    let mut search_from = 0usize;
    while let Some(pos) = find_bytes_from(src, token, search_from) {
        if is_pdf_token_boundary_at(src, pos + token.len()) {
            return true;
        }
        search_from = pos + token.len();
    }
    false
}

#[inline]
fn hex_nibble(ch: u8) -> Option<u8> {
    match ch {
        b'0'..=b'9' => Some(ch - b'0'),
        b'a'..=b'f' => Some(ch - b'a' + 10),
        b'A'..=b'F' => Some(ch - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_bytes(hex: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hex.len().div_ceil(2));
    let mut high: Option<u8> = None;
    for &ch in hex {
        let Some(nib) = hex_nibble(ch) else {
            continue;
        };
        if let Some(h) = high.take() {
            out.push((h << 4) | nib);
        } else {
            high = Some(nib);
        }
    }
    if let Some(h) = high {
        out.push(h << 4);
    }
    out
}

fn decode_utf16_be_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() == 1 {
        let b = bytes[0];
        return if b == 0 {
            String::new()
        } else {
            char::from(b).to_string()
        };
    }
    let start = if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        2
    } else {
        0
    };
    let mut units = Vec::with_capacity((bytes.len() - start) / 2);
    let mut i = start;
    while i + 1 < bytes.len() {
        let unit = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
        if unit != 0 {
            units.push(unit);
        }
        i += 2;
    }
    String::from_utf16_lossy(&units)
}

/// 递增 UTF-8 字符串末尾的 Unicode 码点（完整支持 BMP 及非 BMP 代理对编码字符）。
fn increment_unicode_string(s: &mut String, delta: u32) {
    if s.is_empty() || delta == 0 {
        return;
    }
    let Some(last) = s.pop() else {
        return;
    };
    let next_cp = (last as u32).saturating_add(delta);
    if next_cp <= 0x10_FFFF
        && let Some(ch) = char::from_u32(next_cp)
    {
        s.push(ch);
    } else {
        s.push(last);
    }
}

/// PDF `/ToUnicode` 字体字符码映射表（支持 1/2/4 字节字符码与多字符/代理对目标）。
#[derive(Default, Clone)]
pub struct PdfCMap {
    map_1byte: HashMap<u8, String>,
    map_2byte: HashMap<u16, String>,
    map_4byte: HashMap<u32, String>,
    prefers_two_byte: bool,
}

impl PdfCMap {
    pub fn is_empty(&self) -> bool {
        self.map_1byte.is_empty() && self.map_2byte.is_empty() && self.map_4byte.is_empty()
    }

    pub fn insert_code(&mut self, src_bytes: &[u8], target: String) {
        if src_bytes.is_empty() || target.is_empty() {
            return;
        }
        if src_bytes.len() == 1 {
            self.map_1byte.insert(src_bytes[0], target);
        } else if src_bytes.len() == 2 {
            let code = u16::from_be_bytes([src_bytes[0], src_bytes[1]]);
            self.map_2byte.insert(code, target);
            self.prefers_two_byte = true;
        } else {
            let mut code = 0u32;
            for &b in src_bytes.iter().take(4) {
                code = (code << 8) | (b as u32);
            }
            self.map_4byte.insert(code, target);
        }
    }

    pub fn merge_from(&mut self, other: &PdfCMap) {
        for (&k, v) in &other.map_1byte {
            self.map_1byte.entry(k).or_insert_with(|| v.clone());
        }
        for (&k, v) in &other.map_2byte {
            self.map_2byte.entry(k).or_insert_with(|| v.clone());
        }
        for (&k, v) in &other.map_4byte {
            self.map_4byte.entry(k).or_insert_with(|| v.clone());
        }
        if other.prefers_two_byte {
            self.prefers_two_byte = true;
        }
    }

    pub fn decode_bytes(&self, raw: &[u8], out: &mut String) -> bool {
        if raw.is_empty() || self.is_empty() {
            return false;
        }

        if (self.prefers_two_byte || !self.map_2byte.is_empty()) && raw.len().is_multiple_of(2) {
            let mut result = String::with_capacity(raw.len());
            let mut matched_units = 0usize;
            let mut i = 0usize;
            while i + 1 < raw.len() {
                let code = u16::from_be_bytes([raw[i], raw[i + 1]]);
                if let Some(mapped) = self.map_2byte.get(&code) {
                    result.push_str(mapped);
                    matched_units += 1;
                } else if !self.map_1byte.is_empty()
                    && let (Some(a), Some(b)) =
                        (self.map_1byte.get(&raw[i]), self.map_1byte.get(&raw[i + 1]))
                {
                    result.push_str(a);
                    result.push_str(b);
                    matched_units += 1;
                }
                i += 2;
            }
            if matched_units > 0 {
                out.push_str(&result);
                return true;
            }
        }

        if !self.map_1byte.is_empty() {
            let mut result = String::with_capacity(raw.len());
            let mut matched_units = 0usize;
            for &b in raw {
                if let Some(mapped) = self.map_1byte.get(&b) {
                    result.push_str(mapped);
                    matched_units += 1;
                } else if (0x20..=0x7E).contains(&b) {
                    result.push(b as char);
                }
            }
            if matched_units > 0 {
                out.push_str(&result);
                return true;
            }
        }

        if !self.map_4byte.is_empty() && raw.len().is_multiple_of(4) {
            let mut result = String::with_capacity(raw.len());
            let mut matched_units = 0usize;
            let mut i = 0usize;
            while i + 3 < raw.len() {
                let code = u32::from_be_bytes([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]]);
                if let Some(mapped) = self.map_4byte.get(&code) {
                    result.push_str(mapped);
                    matched_units += 1;
                }
                i += 4;
            }
            if matched_units > 0 {
                out.push_str(&result);
                return true;
            }
        }

        false
    }
}

fn read_next_hex_token(text: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    while *pos < text.len() {
        if text[*pos] == b'%' {
            while *pos < text.len() && text[*pos] != b'\n' && text[*pos] != b'\r' {
                *pos += 1;
            }
            continue;
        }
        if text[*pos] == b'<' && (*pos + 1 >= text.len() || text[*pos + 1] != b'<') {
            let close = find_bytes_from(text, b">", *pos + 1)?;
            let decoded = decode_hex_bytes(&text[*pos + 1..close]);
            *pos = close + 1;
            return Some(decoded);
        }
        *pos += 1;
    }
    None
}

/// 解析 PDF `/ToUnicode` CMap 流（`beginbfchar` / `beginbfrange`）。
pub fn parse_to_unicode_cmap<F>(cmap_bytes: &[u8], out_cmap: &mut PdfCMap, is_cancelled: &F)
where
    F: Fn() -> bool,
{
    let mut iter = 0usize;

    // 1. 解析 beginbfchar ... endbfchar
    let mut search_pos = 0usize;
    while let Some(bf_start) = find_bytes_from(cmap_bytes, b"beginbfchar", search_pos) {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        let Some(bf_end) = find_bytes_from(cmap_bytes, b"endbfchar", bf_start + 11) else {
            break;
        };
        let body = &cmap_bytes[bf_start + 11..bf_end];
        let mut cursor = 0usize;
        while let Some(src_bytes) = read_next_hex_token(body, &mut cursor) {
            iter = iter.wrapping_add(1);
            if (iter & 0xFFF) == 0 && is_cancelled() {
                return;
            }
            let Some(dst_bytes) = read_next_hex_token(body, &mut cursor) else {
                break;
            };
            let target = decode_utf16_be_bytes(&dst_bytes);
            out_cmap.insert_code(&src_bytes, target);
        }
        search_pos = bf_end + 9;
    }

    // 2. 解析 beginbfrange ... endbfrange
    search_pos = 0;
    while let Some(br_start) = find_bytes_from(cmap_bytes, b"beginbfrange", search_pos) {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        let Some(br_end) = find_bytes_from(cmap_bytes, b"endbfrange", br_start + 12) else {
            break;
        };
        let body = &cmap_bytes[br_start + 12..br_end];
        let mut cursor = 0usize;
        while let Some(start_bytes) = read_next_hex_token(body, &mut cursor) {
            iter = iter.wrapping_add(1);
            if (iter & 0xFFF) == 0 && is_cancelled() {
                return;
            }
            let Some(end_bytes) = read_next_hex_token(body, &mut cursor) else {
                break;
            };
            if start_bytes.is_empty()
                || start_bytes.len() != end_bytes.len()
                || start_bytes.len() > 4
            {
                continue;
            }

            let mut start_code = 0u64;
            let mut end_code = 0u64;
            for k in 0..start_bytes.len() {
                start_code = (start_code << 8) | (start_bytes[k] as u64);
                end_code = (end_code << 8) | (end_bytes[k] as u64);
            }
            if end_code < start_code {
                continue;
            }
            let span = end_code - start_code + 1;
            let count = span.min(MAX_BF_RANGE_SPAN as u64) as u32;

            while cursor < body.len() && is_pdf_whitespace(body[cursor]) {
                cursor += 1;
            }
            if cursor >= body.len() {
                break;
            }

            if body[cursor] == b'[' {
                cursor += 1;
                let mut code_vec = vec![0u8; start_bytes.len()];
                for offset in 0..count {
                    while cursor < body.len() && is_pdf_whitespace(body[cursor]) {
                        cursor += 1;
                    }
                    if cursor >= body.len() || body[cursor] == b']' {
                        if cursor < body.len() && body[cursor] == b']' {
                            cursor += 1;
                        }
                        break;
                    }
                    let Some(item_dst) = read_next_hex_token(body, &mut cursor) else {
                        break;
                    };
                    let cur_code = start_code + (offset as u64);
                    let width = start_bytes.len();
                    for (b_idx, slot) in code_vec.iter_mut().enumerate().take(width) {
                        let shift = (width - 1 - b_idx) * 8;
                        *slot = ((cur_code >> shift) & 0xFF) as u8;
                    }
                    out_cmap.insert_code(&code_vec, decode_utf16_be_bytes(&item_dst));
                }
                while cursor < body.len() && body[cursor] != b']' {
                    cursor += 1;
                }
                if cursor < body.len() && body[cursor] == b']' {
                    cursor += 1;
                }
            } else {
                let Some(base_dst_bytes) = read_next_hex_token(body, &mut cursor) else {
                    break;
                };
                let base_str = decode_utf16_be_bytes(&base_dst_bytes);
                if base_str.is_empty() {
                    continue;
                }
                let width = start_bytes.len();
                let mut code_vec = vec![0u8; width];
                for offset in 0..count {
                    let cur_code = start_code + (offset as u64);
                    for (b_idx, slot) in code_vec.iter_mut().enumerate().take(width) {
                        let shift = (width - 1 - b_idx) * 8;
                        *slot = ((cur_code >> shift) & 0xFF) as u8;
                    }
                    let mut mapped = base_str.clone();
                    increment_unicode_string(&mut mapped, offset);
                    out_cmap.insert_code(&code_vec, mapped);
                }
            }
        }
        search_pos = br_end + 10;
    }
}

#[inline]
fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let ai = a as i32;
    let bi = b as i32;
    let ci = c as i32;
    let p = ai + bi - ci;
    let pa = (p - ai).abs();
    let pb = (p - bi).abs();
    let pc = (p - ci).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// PNG Predictor 反滤波（PDF `/Predictor` 10..=15：None / Sub / Up / Average / Paeth）。
pub fn undo_png_predictor<F>(
    raw: &[u8],
    columns: i32,
    colors: i32,
    bits_per_component: i32,
    is_cancelled: &F,
) -> Vec<u8>
where
    F: Fn() -> bool,
{
    let columns = if columns <= 0 { 1 } else { columns };
    let colors = if colors <= 0 { 1 } else { colors };
    let bpc = if bits_per_component <= 0 {
        8
    } else {
        bits_per_component
    };
    if columns > 1024 * 1024 || colors > 64 || bpc > 32 {
        return raw.to_vec();
    }

    let cols64 = columns as u64;
    let colors64 = colors as u64;
    let bpc64 = bpc as u64;
    let bpp = (colors64 * bpc64).div_ceil(8).max(1) as usize;
    let row_bytes64 = (cols64 * colors64 * bpc64).div_ceil(8);
    if row_bytes64 == 0 || row_bytes64 > 1024 * 1024 {
        return raw.to_vec();
    }
    let row_bytes = row_bytes64 as usize;
    let stride = row_bytes + 1;
    if raw.len() < stride {
        return raw.to_vec();
    }

    let num_rows = raw.len() / stride;
    let mut decoded = vec![0u8; num_rows * row_bytes];
    let mut prev_row = vec![0u8; row_bytes];
    let mut cur_row = vec![0u8; row_bytes];

    for r in 0..num_rows {
        if (r & 0x3FF) == 0 && is_cancelled() {
            return Vec::new();
        }
        let src = &raw[r * stride..(r + 1) * stride];
        let filter_type = src[0];
        let row_in = &src[1..];

        for x in 0..row_bytes {
            let left = if x >= bpp { cur_row[x - bpp] } else { 0 };
            let up = prev_row[x];
            let up_left = if x >= bpp { prev_row[x - bpp] } else { 0 };

            cur_row[x] = match filter_type {
                0 => row_in[x],
                1 => row_in[x].wrapping_add(left),
                2 => row_in[x].wrapping_add(up),
                3 => row_in[x].wrapping_add((((left as u16) + (up as u16)) / 2) as u8),
                4 => row_in[x].wrapping_add(paeth_predictor(left, up, up_left)),
                _ => return raw.to_vec(),
            };
        }

        decoded[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(&cur_row);
        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    decoded
}

/// TIFF Predictor 2 水平差分反滤波（PDF `/Predictor 2`）。
pub fn undo_tiff_predictor_2<F>(
    raw: &[u8],
    columns: i32,
    colors: i32,
    bits_per_component: i32,
    is_cancelled: &F,
) -> Vec<u8>
where
    F: Fn() -> bool,
{
    let columns = if columns <= 0 { 1 } else { columns };
    let colors = if colors <= 0 { 1 } else { colors };
    let bpc = if bits_per_component <= 0 {
        8
    } else {
        bits_per_component
    };
    if columns > 1024 * 1024 || colors > 64 || bpc > 32 {
        return raw.to_vec();
    }

    let row_bytes64 = ((columns as u64) * (colors as u64) * (bpc as u64)).div_ceil(8);
    if row_bytes64 == 0 || row_bytes64 > 1024 * 1024 {
        return raw.to_vec();
    }
    let row_bytes = row_bytes64 as usize;
    if raw.len() < row_bytes {
        return raw.to_vec();
    }

    let mut out = raw.to_vec();
    let num_rows = out.len() / row_bytes;
    let color_cnt = colors as usize;

    match bpc {
        8 => {
            for r in 0..num_rows {
                if (r & 0x3FF) == 0 && is_cancelled() {
                    return Vec::new();
                }
                let row = &mut out[r * row_bytes..(r + 1) * row_bytes];
                for x in color_cnt..row_bytes {
                    row[x] = row[x].wrapping_add(row[x - color_cnt]);
                }
            }
        }
        16 => {
            let step = color_cnt * 2;
            for r in 0..num_rows {
                if (r & 0x3FF) == 0 && is_cancelled() {
                    return Vec::new();
                }
                let row = &mut out[r * row_bytes..(r + 1) * row_bytes];
                let mut x = step;
                while x + 1 < row_bytes {
                    let prev = u16::from_be_bytes([row[x - step], row[x - step + 1]]);
                    let cur = u16::from_be_bytes([row[x], row[x + 1]]);
                    let sum = cur.wrapping_add(prev).to_be_bytes();
                    row[x] = sum[0];
                    row[x + 1] = sum[1];
                    x += 2;
                }
            }
        }
        _ => {}
    }

    out
}

fn inflate_stream_bounded<F>(
    comp: &[u8],
    raw_deflate: bool,
    max_out: usize,
    is_cancelled: &F,
) -> Option<Vec<u8>>
where
    F: Fn() -> bool,
{
    if comp.is_empty() || max_out == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(comp.len().saturating_mul(2).min(max_out).min(256 * 1024));
    let mut chunk = [0u8; 32_768];

    if raw_deflate {
        let mut dec = DeflateDecoder::new(comp);
        while out.len() < max_out {
            if is_cancelled() {
                return None;
            }
            let ask = (max_out - out.len()).min(chunk.len());
            match dec.read(&mut chunk[..ask]) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
    } else {
        let mut dec = ZlibDecoder::new(comp);
        while out.len() < max_out {
            if is_cancelled() {
                return None;
            }
            let ask = (max_out - out.len()).min(chunk.len());
            match dec.read(&mut chunk[..ask]) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
    }

    if out.is_empty() { None } else { Some(out) }
}

fn parse_dict_int_value(dict: &[u8], key: &[u8], default_value: i32) -> i32 {
    let mut search_from = 0usize;
    let mut found_pos = None;
    while let Some(cand) = find_bytes_from(dict, key, search_from) {
        if is_pdf_token_boundary_at(dict, cand + key.len()) {
            found_pos = Some(cand);
            break;
        }
        search_from = cand + key.len();
    }
    let Some(pos) = found_pos else {
        return default_value;
    };

    let mut i = pos + key.len();
    while i < dict.len() && is_pdf_whitespace(dict[i]) {
        i += 1;
    }
    if i >= dict.len() || (!dict[i].is_ascii_digit() && dict[i] != b'-') {
        return default_value;
    }
    let mut sign: i64 = 1;
    if dict[i] == b'-' {
        sign = -1;
        i += 1;
    }
    let mut val: i64 = 0;
    let mut any = false;
    while i < dict.len() && dict[i].is_ascii_digit() {
        any = true;
        val = val * 10 + (dict[i] - b'0') as i64;
        if val > i32::MAX as i64 {
            return default_value;
        }
        i += 1;
    }
    if !any {
        return default_value;
    }

    // 排除间接对象引用 "N G R"
    let mut after = i;
    while after < dict.len() && is_pdf_whitespace(dict[after]) {
        after += 1;
    }
    if after < dict.len() && dict[after].is_ascii_digit() {
        let mut gen_end = after;
        while gen_end < dict.len() && dict[gen_end].is_ascii_digit() {
            gen_end += 1;
        }
        let mut r_pos = gen_end;
        while r_pos < dict.len() && is_pdf_whitespace(dict[r_pos]) {
            r_pos += 1;
        }
        if r_pos < dict.len() && dict[r_pos] == b'R' && is_pdf_token_boundary_at(dict, r_pos + 1) {
            return default_value;
        }
    }

    (val * sign) as i32
}

fn parse_preceding_object_id(before_dict: &[u8]) -> u32 {
    let window = before_dict.len().min(160);
    let tail = &before_dict[before_dict.len() - window..];
    let Some(obj_pos) = rfind_bytes(tail, b"obj") else {
        return 0;
    };

    let mut i = obj_pos;
    while i > 0 && is_pdf_whitespace(tail[i - 1]) {
        i -= 1;
    }
    if i == 0 || !tail[i - 1].is_ascii_digit() {
        return 0;
    }
    while i > 0 && tail[i - 1].is_ascii_digit() {
        i -= 1;
    }

    while i > 0 && is_pdf_whitespace(tail[i - 1]) {
        i -= 1;
    }
    if i == 0 || !tail[i - 1].is_ascii_digit() {
        return 0;
    }
    let num_end = i;
    while i > 0 && tail[i - 1].is_ascii_digit() {
        i -= 1;
    }

    let mut obj_id: u64 = 0;
    for &b in &tail[i..num_end] {
        obj_id = obj_id.saturating_mul(10).saturating_add((b - b'0') as u64);
        if obj_id > u32::MAX as u64 {
            return 0;
        }
    }
    obj_id as u32
}

/// PDF Spec Table D.2 PDFDocEncoding `0x80..=0x9F` 映射表。
fn pdf_doc_encoding_to_char(b: u8) -> Option<char> {
    match b {
        0x09 => Some('\t'),
        0x0A => Some('\n'),
        0x0D => Some('\r'),
        0x20..=0x7E => Some(b as char),
        0x80 => Some('\u{2022}'), // bullet
        0x81 => Some('\u{2020}'), // dagger
        0x82 => Some('\u{2021}'), // daggerdbl
        0x83 => Some('\u{2026}'), // ellipsis
        0x84 => Some('\u{2014}'), // emdash
        0x85 => Some('\u{2013}'), // endash
        0x86 => Some('\u{0192}'), // florin
        0x87 => Some('\u{2044}'), // fraction
        0x88 => Some('\u{2039}'), // guilsinglleft
        0x89 => Some('\u{203A}'), // guilsinglright
        0x8A => Some('\u{2212}'), // minus
        0x8B => Some('\u{2030}'), // perthousand
        0x8C => Some('\u{201E}'), // quotedblbase
        0x8D => Some('\u{201C}'), // quotedblleft
        0x8E => Some('\u{201D}'), // quotedblright
        0x8F => Some('\u{2018}'), // quoteleft
        0x90 => Some('\u{2019}'), // quoteright
        0x91 => Some('\u{201A}'), // quotesinglbase
        0x92 => Some('\u{2122}'), // trademark
        0x93 => Some('\u{FB01}'), // fi
        0x94 => Some('\u{FB02}'), // fl
        0x95 => Some('\u{0141}'), // Lslash
        0x96 => Some('\u{0152}'), // OE
        0x97 => Some('\u{0160}'), // Scaron
        0x98 => Some('\u{0178}'), // Ydieresis
        0x99 => Some('\u{017D}'), // Zcaron
        0x9A => Some('\u{0131}'), // dotlessi
        0x9B => Some('\u{0142}'), // lslash
        0x9C => Some('\u{0153}'), // oe
        0x9D => Some('\u{0161}'), // scaron
        0x9E => Some('\u{017E}'), // zcaron
        0xA0 => Some('\u{20AC}'), // Euro
        0xA1..=0xFF => char::from_u32(b as u32),
        _ => None,
    }
}

fn looks_like_strict_gbk_multibyte(bytes: &[u8]) -> bool {
    let mut i = 0usize;
    let mut multi_count = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        if c <= 0x7F {
            i += 1;
        } else if (0x81..=0xFE).contains(&c) {
            if i + 1 >= bytes.len() {
                return false;
            }
            let c2 = bytes[i + 1];
            if (0x40..=0x7E).contains(&c2) || (0x80..=0xFE).contains(&c2) {
                multi_count += 1;
                i += 2;
            } else {
                return false;
            }
        } else {
            return false;
        }
    }
    multi_count > 0
}

fn decode_codepage_bytes(bytes: &[u8], preferred_cp: u32) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let cp = if unsafe { IsValidCodePage(preferred_cp) }.as_bool() {
        preferred_cp
    } else {
        CP_ACP
    };
    let needed = unsafe { MultiByteToWideChar(cp, Default::default(), bytes, None) };
    if needed <= 0 {
        return None;
    }
    let mut wide = vec![0u16; needed as usize];
    let written =
        unsafe { MultiByteToWideChar(cp, Default::default(), bytes, Some(wide.as_mut_slice())) };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&wide[..written as usize]))
}

fn decode_fallback_single_byte_pdf_string(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        return decode_utf16_be_bytes(bytes);
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    if looks_like_strict_gbk_multibyte(bytes)
        && let Some(gbk) = decode_codepage_bytes(bytes, 936)
    {
        return gbk;
    }
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if let Some(ch) = pdf_doc_encoding_to_char(b) {
            out.push(ch);
        }
    }
    out
}

fn read_pdf_literal_string_bytes(src: &[u8], pos: &mut usize) -> Vec<u8> {
    // 假定 src[*pos] == b'('
    let mut out = Vec::new();
    *pos += 1;
    let mut depth: i32 = 1;
    while *pos < src.len() && depth > 0 {
        let ch = src[*pos];
        *pos += 1;
        if ch == b'\\' {
            if *pos >= src.len() {
                break;
            }
            let esc = src[*pos];
            *pos += 1;
            match esc {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'b' => out.push(0x08),
                b'f' => out.push(0x0C),
                b'(' => out.push(b'('),
                b')' => out.push(b')'),
                b'\\' => out.push(b'\\'),
                b'\r' => {
                    if *pos < src.len() && src[*pos] == b'\n' {
                        *pos += 1;
                    }
                }
                b'\n' => {}
                b'0'..=b'7' => {
                    let mut oct = (esc - b'0') as u32;
                    for _ in 0..2 {
                        if *pos < src.len() && (b'0'..=b'7').contains(&src[*pos]) {
                            oct = oct * 8 + (src[*pos] - b'0') as u32;
                            *pos += 1;
                        } else {
                            break;
                        }
                    }
                    out.push((oct & 0xFF) as u8);
                }
                _ => out.push(esc),
            }
        } else if ch == b'(' {
            depth += 1;
            out.push(b'(');
        } else if ch == b')' {
            depth -= 1;
            if depth > 0 {
                out.push(b')');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn decode_pdf_string_token(
    raw_bytes: &[u8],
    is_hex_token: bool,
    active_font_cmap: Option<&PdfCMap>,
    fallback_cmap: &PdfCMap,
) -> String {
    if raw_bytes.is_empty() {
        return String::new();
    }
    if raw_bytes.len() >= 2 && raw_bytes[0] == 0xFE && raw_bytes[1] == 0xFF {
        return decode_utf16_be_bytes(raw_bytes);
    }

    if let Some(cmap) = active_font_cmap
        && !cmap.is_empty()
    {
        let mut mapped = String::new();
        if cmap.decode_bytes(raw_bytes, &mut mapped) && !mapped.is_empty() {
            return mapped;
        }
    }

    if is_hex_token && !fallback_cmap.is_empty() {
        let mut mapped = String::new();
        if fallback_cmap.decode_bytes(raw_bytes, &mut mapped) && !mapped.is_empty() {
            return mapped;
        }
    }

    if is_hex_token && raw_bytes.len() >= 2 && raw_bytes.len().is_multiple_of(2) {
        let mut looks_utf16_be = false;
        let mut i = 0usize;
        while i + 1 < raw_bytes.len() {
            let u16_val = u16::from_be_bytes([raw_bytes[i], raw_bytes[i + 1]]);
            if (0x4E00..=0x9FFF).contains(&u16_val)
                || (0x3000..=0x30FF).contains(&u16_val)
                || (raw_bytes[i] == 0x00 && raw_bytes[i + 1] >= 0x20)
            {
                looks_utf16_be = true;
                break;
            }
            i += 2;
        }
        if looks_utf16_be {
            return decode_utf16_be_bytes(raw_bytes);
        }
    }

    decode_fallback_single_byte_pdf_string(raw_bytes)
}

fn skip_pdf_inline_image(content: &[u8], after_bi_pos: usize) -> usize {
    let id_search_limit = content.len().min(after_bi_pos.saturating_add(4096));
    let mut p = after_bi_pos;
    let mut data_start = None;
    while p + 2 <= id_search_limit {
        let Some(cand) = find_bytes_from(&content[..id_search_limit], b"ID", p) else {
            break;
        };
        let left_ok =
            cand == 0 || is_pdf_whitespace(content[cand - 1]) || is_pdf_delimiter(content[cand - 1]);
        let right_ok = cand + 2 < content.len() && is_pdf_whitespace(content[cand + 2]);
        if left_ok && right_ok {
            data_start = Some((cand + 3).min(content.len()));
            break;
        }
        p = cand + 2;
    }
    let Some(mut q) = data_start else {
        return after_bi_pos;
    };

    while q + 2 <= content.len() {
        let Some(ei_pos) = find_bytes_from(content, b"EI", q) else {
            return content.len();
        };
        let left_ws = ei_pos > 0 && is_pdf_whitespace(content[ei_pos - 1]);
        let right_bound = is_pdf_token_boundary_at(content, ei_pos + 2);
        if left_ws && right_bound {
            return ei_pos + 2;
        }
        q = ei_pos + 2;
    }
    content.len()
}

enum TjArrayElement {
    Number(f64),
    Text(String),
}

#[allow(clippy::too_many_arguments)]
fn parse_pdf_content_stream<F>(
    content: &[u8],
    scoped_font_name_to_cmap_obj: Option<&HashMap<String, u32>>,
    fallback_font_name_to_cmap_obj: &HashMap<String, u32>,
    cmaps_by_obj: &HashMap<u32, PdfCMap>,
    fallback_cmap: &PdfCMap,
    out_text: &mut String,
    is_cancelled: &F,
) where
    F: Fn() -> bool,
{
    if find_bytes(content, b"Tj").is_none()
        && find_bytes(content, b"TJ").is_none()
        && find_bytes(content, b"BT").is_none()
    {
        return;
    }

    let mut active_cmap: Option<&PdfCMap> = None;
    let mut pending_name = String::new();
    let mut num_stack: Vec<f64> = Vec::with_capacity(16);
    let mut last_string_operand = String::new();
    let mut last_array_operand: Vec<TjArrayElement> = Vec::new();
    let mut has_last_matrix_y = false;
    let mut last_matrix_y = 0.0f64;

    let emit_new_line = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('\n') && out.len() < MAX_PDF_EXTRACTED_CHARS {
            out.push('\n');
        }
    };

    let append_safe_text = |out: &mut String, s: &str| {
        for ch in s.chars() {
            if out.len() >= MAX_PDF_EXTRACTED_CHARS {
                break;
            }
            if ch == '\r' {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            } else if ch != '\0' {
                out.push(ch);
            }
        }
    };

    let mut pos = 0usize;
    let mut iter_count = 0usize;
    while pos < content.len() && out_text.len() < MAX_PDF_EXTRACTED_CHARS {
        iter_count = iter_count.wrapping_add(1);
        if (iter_count & 0x3FF) == 0 && is_cancelled() {
            return;
        }

        let ch = content[pos];
        if is_pdf_whitespace(ch) {
            pos += 1;
            continue;
        }
        if ch == b'%' {
            while pos < content.len() && content[pos] != b'\n' && content[pos] != b'\r' {
                pos += 1;
            }
            continue;
        }
        if ch == b'/' {
            pos += 1;
            let start = pos;
            while pos < content.len()
                && !is_pdf_whitespace(content[pos])
                && !is_pdf_delimiter(content[pos])
            {
                pos += 1;
            }
            pending_name.clear();
            pending_name.push_str(&String::from_utf8_lossy(&content[start..pos]));
            continue;
        }
        if ch == b'(' {
            let raw_bytes = read_pdf_literal_string_bytes(content, &mut pos);
            last_string_operand =
                decode_pdf_string_token(&raw_bytes, false, active_cmap, fallback_cmap);
            continue;
        }
        if ch == b'<' {
            if pos + 1 < content.len() && content[pos + 1] == b'<' {
                pos += 2;
                continue;
            }
            let Some(close) = find_bytes_from(content, b">", pos + 1) else {
                break;
            };
            let raw_bytes = decode_hex_bytes(&content[pos + 1..close]);
            pos = close + 1;
            last_string_operand =
                decode_pdf_string_token(&raw_bytes, true, active_cmap, fallback_cmap);
            continue;
        }
        if ch == b'>' && pos + 1 < content.len() && content[pos + 1] == b'>' {
            pos += 2;
            continue;
        }
        if ch == b'[' {
            pos += 1;
            last_array_operand.clear();
            let mut array_depth: i32 = 1;
            while pos < content.len() && array_depth > 0 {
                iter_count = iter_count.wrapping_add(1);
                if (iter_count & 0x3FF) == 0 && is_cancelled() {
                    return;
                }
                let ac = content[pos];
                if is_pdf_whitespace(ac) {
                    pos += 1;
                    continue;
                }
                if ac == b'%' {
                    while pos < content.len() && content[pos] != b'\n' && content[pos] != b'\r' {
                        pos += 1;
                    }
                    continue;
                }
                if ac == b'[' {
                    array_depth += 1;
                    pos += 1;
                    continue;
                }
                if ac == b']' {
                    array_depth -= 1;
                    pos += 1;
                    continue;
                }
                if ac == b'(' {
                    let raw_bytes = read_pdf_literal_string_bytes(content, &mut pos);
                    if array_depth == 1 {
                        last_array_operand.push(TjArrayElement::Text(decode_pdf_string_token(
                            &raw_bytes,
                            false,
                            active_cmap,
                            fallback_cmap,
                        )));
                    }
                    continue;
                }
                if ac == b'<' && (pos + 1 >= content.len() || content[pos + 1] != b'<') {
                    let Some(close) = find_bytes_from(content, b">", pos + 1) else {
                        pos = content.len();
                        break;
                    };
                    let raw_bytes = decode_hex_bytes(&content[pos + 1..close]);
                    pos = close + 1;
                    if array_depth == 1 {
                        last_array_operand.push(TjArrayElement::Text(decode_pdf_string_token(
                            &raw_bytes,
                            true,
                            active_cmap,
                            fallback_cmap,
                        )));
                    }
                    continue;
                }
                if ac.is_ascii_digit() || ac == b'-' || ac == b'+' || ac == b'.' {
                    let num_start = pos;
                    pos += 1;
                    while pos < content.len()
                        && (content[pos].is_ascii_digit() || content[pos] == b'.')
                    {
                        pos += 1;
                    }
                    if array_depth == 1
                        && let Ok(num_str) = std::str::from_utf8(&content[num_start..pos])
                        && let Ok(val) = num_str.parse::<f64>()
                    {
                        last_array_operand.push(TjArrayElement::Number(val));
                    }
                    continue;
                }
                pos += 1;
            }
            continue;
        }

        if ch.is_ascii_digit() || ch == b'-' || ch == b'+' || ch == b'.' {
            let num_start = pos;
            pos += 1;
            while pos < content.len() && (content[pos].is_ascii_digit() || content[pos] == b'.') {
                pos += 1;
            }
            if let Ok(num_str) = std::str::from_utf8(&content[num_start..pos])
                && let Ok(val) = num_str.parse::<f64>()
            {
                if num_stack.len() >= 16 {
                    num_stack.remove(0);
                }
                num_stack.push(val);
                continue;
            }
            pos = num_start;
        }

        // 操作符或关键字
        let op_start = pos;
        if ch == b'\'' || ch == b'"' {
            pos += 1;
        } else {
            while pos < content.len()
                && !is_pdf_whitespace(content[pos])
                && !is_pdf_delimiter(content[pos])
            {
                pos += 1;
            }
        }
        if pos == op_start {
            pos += 1;
            continue;
        }
        let op = &content[op_start..pos];

        if op == b"BI" {
            num_stack.clear();
            pos = skip_pdf_inline_image(content, pos);
            continue;
        }

        match op {
            b"Tf" => {
                if !pending_name.is_empty() {
                    let cmap_obj = scoped_font_name_to_cmap_obj
                        .and_then(|m| m.get(&pending_name).copied())
                        .or_else(|| fallback_font_name_to_cmap_obj.get(&pending_name).copied())
                        .unwrap_or(0);
                    active_cmap = if cmap_obj > 0 {
                        cmaps_by_obj.get(&cmap_obj)
                    } else {
                        None
                    };
                }
                num_stack.clear();
            }
            b"BT" | b"ET" => {
                num_stack.clear();
            }
            b"T*" => {
                emit_new_line(out_text);
                num_stack.clear();
            }
            b"Td" | b"TD" => {
                if num_stack.len() >= 2 {
                    let tx = num_stack[num_stack.len() - 2];
                    let ty = num_stack[num_stack.len() - 1];
                    if ty.abs() > 0.25 {
                        emit_new_line(out_text);
                        if has_last_matrix_y {
                            last_matrix_y += ty;
                        }
                    } else if tx > 8.0
                        && !out_text.is_empty()
                        && !out_text.ends_with(['\n', ' '])
                    {
                        out_text.push(' ');
                    }
                }
                num_stack.clear();
            }
            b"Tm" => {
                if num_stack.len() >= 6 {
                    let new_y = *num_stack.last().unwrap_or(&0.0);
                    if has_last_matrix_y && (new_y - last_matrix_y).abs() > 1.5 {
                        emit_new_line(out_text);
                    }
                    last_matrix_y = new_y;
                    has_last_matrix_y = true;
                }
                num_stack.clear();
            }
            b"Tj" => {
                append_safe_text(out_text, &last_string_operand);
                last_string_operand.clear();
                num_stack.clear();
            }
            b"'" | b"\"" => {
                emit_new_line(out_text);
                append_safe_text(out_text, &last_string_operand);
                last_string_operand.clear();
                num_stack.clear();
            }
            b"TJ" => {
                for elem in &last_array_operand {
                    match elem {
                        TjArrayElement::Number(num) => {
                            if *num < -180.0
                                && !out_text.is_empty()
                                && !out_text.ends_with([' ', '\n'])
                                && let Some(prev_ch) = out_text.chars().next_back()
                                && ((prev_ch as u32) < 0x3000 || *num < -600.0)
                            {
                                out_text.push(' ');
                            }
                        }
                        TjArrayElement::Text(t) => {
                            if !t.is_empty() {
                                append_safe_text(out_text, t);
                            }
                        }
                    }
                }
                last_array_operand.clear();
                num_stack.clear();
            }
            _ => {
                num_stack.clear();
            }
        }
    }

    emit_new_line(out_text);
}

fn parse_indirect_obj_ref(src: &[u8], cursor: &mut usize) -> Option<u32> {
    let mut p = *cursor;
    while p < src.len() && is_pdf_whitespace(src[p]) {
        p += 1;
    }
    if p >= src.len() || !src[p].is_ascii_digit() {
        return None;
    }
    let mut obj_num: u64 = 0;
    while p < src.len() && src[p].is_ascii_digit() {
        obj_num = obj_num * 10 + (src[p] - b'0') as u64;
        if obj_num > u32::MAX as u64 {
            return None;
        }
        p += 1;
    }
    if obj_num == 0 {
        return None;
    }
    while p < src.len() && is_pdf_whitespace(src[p]) {
        p += 1;
    }
    if p >= src.len() || !src[p].is_ascii_digit() {
        return None;
    }
    while p < src.len() && src[p].is_ascii_digit() {
        p += 1;
    }
    while p < src.len() && is_pdf_whitespace(src[p]) {
        p += 1;
    }
    if p >= src.len() || src[p] != b'R' || !is_pdf_token_boundary_at(src, p + 1) {
        return None;
    }
    *cursor = p + 1;
    Some(obj_num as u32)
}

fn parse_font_resource_dict_entries(
    font_dict: &[u8],
    owner_obj: u32,
    owner_obj_to_font_map: &mut HashMap<u32, HashMap<String, u32>>,
    fallback_font_name_to_font_obj: &mut HashMap<String, u32>,
) {
    let mut k = 0usize;
    while k < font_dict.len() {
        if font_dict[k] == b'/' {
            k += 1;
            let ns = k;
            while k < font_dict.len()
                && !is_pdf_whitespace(font_dict[k])
                && !is_pdf_delimiter(font_dict[k])
            {
                k += 1;
            }
            let fname = String::from_utf8_lossy(&font_dict[ns..k]).into_owned();
            if !fname.is_empty()
                && let Some(f_obj) = parse_indirect_obj_ref(font_dict, &mut k)
            {
                if owner_obj > 0 {
                    owner_obj_to_font_map
                        .entry(owner_obj)
                        .or_default()
                        .insert(fname.clone(), f_obj);
                }
                fallback_font_name_to_font_obj.entry(fname).or_insert(f_obj);
            }
        } else {
            k += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn harvest_font_to_unicode_links<F>(
    raw: &[u8],
    font_obj_to_tounicode_obj: &mut HashMap<u32, u32>,
    owner_obj_to_font_map: &mut HashMap<u32, HashMap<String, u32>>,
    stream_obj_to_resource_owner_obj: &mut HashMap<u32, u32>,
    resource_owner_to_font_dict_obj: &mut HashMap<u32, u32>,
    fallback_font_name_to_font_obj: &mut HashMap<String, u32>,
    is_cancelled: &F,
) where
    F: Fn() -> bool,
{
    let mut iter = 0usize;

    // 1. 扫描包含 "/ToUnicode M G R" 的字体对象
    let mut pos = 0usize;
    while let Some(tu_pos) = find_bytes_from(raw, b"/ToUnicode", pos) {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        if is_pdf_token_boundary_at(raw, tu_pos + 10) {
            let mut p = tu_pos + 10;
            if let Some(target_obj) = parse_indirect_obj_ref(raw, &mut p) {
                let owner_obj = parse_preceding_object_id(&raw[..tu_pos]);
                if owner_obj > 0 {
                    font_obj_to_tounicode_obj.insert(owner_obj, target_obj);
                }
            }
        }
        pos = tu_pos + 10;
    }

    // 2. 扫描 "/Font" 资源字典（内联 "<< /F1 K 0 R >>" 或间接 "/Font M 0 R"）
    pos = 0;
    while let Some(f_pos) = find_bytes_from(raw, b"/Font", pos) {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        if is_pdf_token_boundary_at(raw, f_pos + 5) {
            let owner_obj = parse_preceding_object_id(&raw[..f_pos]);
            let mut p = f_pos + 5;
            while p < raw.len() && is_pdf_whitespace(raw[p]) {
                p += 1;
            }
            if p + 1 < raw.len() && raw[p] == b'<' && raw[p + 1] == b'<' {
                p += 2;
                if let Some(close_dict) = find_bytes_from(raw, b">>", p)
                    && close_dict - p < 8192
                {
                    parse_font_resource_dict_entries(
                        &raw[p..close_dict],
                        owner_obj,
                        owner_obj_to_font_map,
                        fallback_font_name_to_font_obj,
                    );
                }
            } else if owner_obj > 0
                && let Some(indirect_font_dict_obj) = parse_indirect_obj_ref(raw, &mut p)
            {
                resource_owner_to_font_dict_obj.insert(owner_obj, indirect_font_dict_obj);
            }
        }
        pos = f_pos + 5;
    }

    // 2b. 解析间接 "/Font M 0 R" 指向的独立字典对象
    if !resource_owner_to_font_dict_obj.is_empty() {
        let mut attempted: HashSet<u32> = HashSet::new();
        let font_dict_objs: Vec<u32> = resource_owner_to_font_dict_obj.values().copied().collect();
        for font_dict_obj in font_dict_objs {
            if is_cancelled() {
                return;
            }
            if !attempted.insert(font_dict_obj)
                || owner_obj_to_font_map.contains_key(&font_dict_obj)
            {
                continue;
            }
            let needle = format!("{font_dict_obj} 0 obj");
            let needle_bytes = needle.as_bytes();
            let mut search_from = 0usize;
            while let Some(obj_pos) = find_bytes_from(raw, needle_bytes, search_from) {
                iter = iter.wrapping_add(1);
                if (iter & 0x3FF) == 0 && is_cancelled() {
                    return;
                }
                let left_boundary = obj_pos == 0 || !raw[obj_pos - 1].is_ascii_digit();
                if left_boundary {
                    let after_obj = obj_pos + needle_bytes.len();
                    let end_obj = find_bytes_from(raw, b"endobj", after_obj);
                    let limit = match end_obj {
                        Some(eo) => eo.min(after_obj.saturating_add(8192)),
                        None => raw.len().min(after_obj.saturating_add(8192)),
                    };
                    let slice = &raw[after_obj..limit];
                    if let Some(open_dict) = find_bytes(slice, b"<<")
                        && let Some(close_dict) = find_bytes_from(slice, b">>", open_dict + 2)
                    {
                        parse_font_resource_dict_entries(
                            &slice[open_dict + 2..close_dict],
                            font_dict_obj,
                            owner_obj_to_font_map,
                            fallback_font_name_to_font_obj,
                        );
                    }
                    break;
                }
                search_from = obj_pos + needle_bytes.len();
            }
        }
    }

    // 3. 将 Page "/Contents" 内容流对象 ID 关联到其所属 Page 或 "/Resources" 对象
    pos = 0;
    while let Some(c_pos) = find_bytes_from(raw, b"/Contents", pos) {
        iter = iter.wrapping_add(1);
        if (iter & 0x3FF) == 0 && is_cancelled() {
            return;
        }
        if is_pdf_token_boundary_at(raw, c_pos + 9) {
            let page_obj = parse_preceding_object_id(&raw[..c_pos]);
            let lookback = c_pos.saturating_sub(4096);
            let before_slice = &raw[lookback..c_pos];
            let obj_body_start = match rfind_bytes(before_slice, b"obj") {
                Some(kw) => lookback + kw + 3,
                None => lookback,
            };
            let end_obj_kw = find_bytes_from(raw, b"endobj", c_pos + 9);
            let obj_body_end = match end_obj_kw {
                Some(eo) => eo.min(c_pos.saturating_add(4096)),
                None => raw.len().min(c_pos.saturating_add(4096)),
            };
            let page_body = &raw[obj_body_start..obj_body_end];

            let mut resource_owner = page_obj;
            let mut r_search = 0usize;
            while let Some(r_pos) = find_bytes_from(page_body, b"/Resources", r_search) {
                if is_pdf_token_boundary_at(page_body, r_pos + 10) {
                    let mut rp = r_pos + 10;
                    if let Some(indirect_res_obj) = parse_indirect_obj_ref(page_body, &mut rp) {
                        resource_owner = indirect_res_obj;
                    }
                    break;
                }
                r_search = r_pos + 10;
            }

            if resource_owner > 0 {
                let mut p = c_pos + 9;
                while p < raw.len() && is_pdf_whitespace(raw[p]) {
                    p += 1;
                }
                if p < raw.len() && raw[p] == b'[' {
                    p += 1;
                    let close_bracket = find_bytes_from(raw, b"]", p);
                    let arr_limit = match close_bracket {
                        Some(cb) => cb.min(p.saturating_add(4096)),
                        None => raw.len().min(p.saturating_add(4096)),
                    };
                    let arr_view = &raw[p..arr_limit];
                    let mut ap = 0usize;
                    while ap < arr_view.len() {
                        iter = iter.wrapping_add(1);
                        if (iter & 0x3FF) == 0 && is_cancelled() {
                            return;
                        }
                        if let Some(stream_obj) = parse_indirect_obj_ref(arr_view, &mut ap) {
                            stream_obj_to_resource_owner_obj.insert(stream_obj, resource_owner);
                        } else {
                            ap += 1;
                        }
                    }
                } else if let Some(stream_obj) = parse_indirect_obj_ref(raw, &mut p) {
                    stream_obj_to_resource_owner_obj.insert(stream_obj, resource_owner);
                }
            }
        }
        pos = c_pos + 9;
    }
}

fn has_readable_pdf_text(text: &str) -> bool {
    text.chars().any(|ch| ch > ' ' && ch != '\u{FFFD}')
}

struct DecodedStreamEntry {
    obj_id: u32,
    is_cmap: bool,
    is_obj_stm: bool,
    payload: Vec<u8>,
}

/// 纯内存 PDF 文本提取（支持可取消检查）。
///
/// 无 `%PDF-` 魔数或含 `/Encrypt` 加密标记的 PDF 严格 0 COM 返回 `None`。
pub fn extract_pdf_text_from_bytes_cancellable<F>(data: &[u8], is_cancelled: &F) -> Option<String>
where
    F: Fn() -> bool,
{
    if data.len() < 16 || should_skip_pdf_without_com(data) || is_cancelled() {
        return None;
    }

    let mut font_obj_to_tounicode_obj: HashMap<u32, u32> = HashMap::new();
    let mut owner_obj_to_font_map: HashMap<u32, HashMap<String, u32>> = HashMap::new();
    let mut stream_obj_to_resource_owner_obj: HashMap<u32, u32> = HashMap::new();
    let mut resource_owner_to_font_dict_obj: HashMap<u32, u32> = HashMap::new();
    let mut fallback_font_name_to_font_obj: HashMap<String, u32> = HashMap::new();

    harvest_font_to_unicode_links(
        data,
        &mut font_obj_to_tounicode_obj,
        &mut owner_obj_to_font_map,
        &mut stream_obj_to_resource_owner_obj,
        &mut resource_owner_to_font_dict_obj,
        &mut fallback_font_name_to_font_obj,
        is_cancelled,
    );
    if is_cancelled() {
        return None;
    }

    let mut known_tounicode_objs: HashSet<u32> = font_obj_to_tounicode_obj
        .values()
        .copied()
        .filter(|&id| id > 0)
        .collect();

    let mut decoded_streams: Vec<DecodedStreamEntry> = Vec::new();
    let mut total_decompressed_bytes = 0usize;
    let mut search_pos = 0usize;
    let size = data.len();

    while search_pos < size && total_decompressed_bytes < MAX_TOTAL_PDF_DECOMPRESSED_BYTES {
        if is_cancelled() {
            return None;
        }
        let Some(stream_kw) = find_bytes_from(data, b"stream", search_pos) else {
            break;
        };

        // 确认是独立关键字 "stream"，排除 "endstream" 或 "/Bitstream"
        if stream_kw > 0 {
            let prev = data[stream_kw - 1];
            if prev.is_ascii_alphabetic() || prev == b'/' {
                search_pos = stream_kw + 6;
                continue;
            }
        }

        let mut data_start = stream_kw + 6;
        while data_start < size && (data[data_start] == b' ' || data[data_start] == b'\t') {
            data_start += 1;
        }
        if data_start < size && data[data_start] == b'\r' {
            data_start += 1;
            if data_start < size && data[data_start] == b'\n' {
                data_start += 1;
            }
        } else if data_start < size && data[data_start] == b'\n' {
            data_start += 1;
        } else {
            search_pos = stream_kw + 6;
            continue;
        }

        // 定位前导外层字典 "<< ... >>"
        let dict_lookback_start = stream_kw.saturating_sub(4096);
        let header_slice = &data[dict_lookback_start..stream_kw];
        let Some(dict_close) = rfind_bytes(header_slice, b">>") else {
            search_pos = data_start;
            continue;
        };
        let mut dict_depth: i32 = 0;
        let mut dict_open: Option<usize> = None;
        let mut k = dict_close + 2;
        while k >= 2 {
            if header_slice[k - 1] == b'>' && header_slice[k - 2] == b'>' {
                dict_depth += 1;
                k -= 2;
            } else if header_slice[k - 1] == b'<' && header_slice[k - 2] == b'<' {
                dict_depth -= 1;
                if dict_depth == 0 {
                    dict_open = Some(k - 2);
                    break;
                }
                k -= 2;
            } else {
                k -= 1;
            }
        }
        let Some(dict_open) = dict_open else {
            search_pos = data_start;
            continue;
        };

        let dict_view = &header_slice[dict_open..dict_close + 2];
        let obj_id = parse_preceding_object_id(&data[..dict_lookback_start + dict_open]);

        // 优先凭 /Length O(1) 定位流边界，否则回退查找 endstream
        let mut stream_len = 0usize;
        let mut after_end_stream: Option<usize> = None;
        let explicit_length = parse_dict_int_value(dict_view, b"/Length", -1);
        if explicit_length >= 0 {
            let exp_usize = explicit_length as usize;
            if data_start.saturating_add(exp_usize) <= size {
                let candidate_end = data_start + exp_usize;
                let tail_probe = &data[candidate_end..size.min(candidate_end + 32)];
                if let Some(es_rel) = find_bytes(tail_probe, b"endstream") {
                    stream_len = exp_usize;
                    after_end_stream = Some(candidate_end + es_rel + 9);
                }
            }
        }
        if after_end_stream.is_none() {
            let Some(es_abs) = find_bytes_from(data, b"endstream", data_start) else {
                break;
            };
            let mut end_trim = es_abs;
            if end_trim > data_start && data[end_trim - 1] == b'\n' {
                end_trim -= 1;
            }
            if end_trim > data_start && data[end_trim - 1] == b'\r' {
                end_trim -= 1;
            }
            stream_len = end_trim - data_start;
            after_end_stream = Some(es_abs + 9);
        }

        search_pos = after_end_stream.unwrap_or(size);
        if stream_len == 0 {
            continue;
        }

        // 被页面 /Contents 或字体 /ToUnicode 显式引用的流永不跳过
        let is_explicit_content_or_cmap_obj = obj_id > 0
            && (stream_obj_to_resource_owner_obj.contains_key(&obj_id)
                || known_tounicode_objs.contains(&obj_id));

        // 跳过图片、字体程序、交叉引用表、XML 元数据、ICC 色彩配置等二进制流
        let is_binary_non_text_stream = !is_explicit_content_or_cmap_obj
            && (find_bytes(dict_view, b"/Subtype /Image").is_some()
                || find_bytes(dict_view, b"/Subtype/Image").is_some()
                || has_pdf_name_token(dict_view, b"/Length1")
                || has_pdf_name_token(dict_view, b"/Length2")
                || has_pdf_name_token(dict_view, b"/Length3")
                || has_pdf_name_token(dict_view, b"/FontFile")
                || has_pdf_name_token(dict_view, b"/FontFile2")
                || has_pdf_name_token(dict_view, b"/FontFile3")
                || find_bytes(dict_view, b"/CIDFontType0C").is_some()
                || find_bytes(dict_view, b"/Type1C").is_some()
                || find_bytes(dict_view, b"/OpenType").is_some()
                || find_bytes(dict_view, b"/Type /XRef").is_some()
                || find_bytes(dict_view, b"/Type/XRef").is_some()
                || find_bytes(dict_view, b"/Type /Metadata").is_some()
                || find_bytes(dict_view, b"/Type/Metadata").is_some()
                || find_bytes(dict_view, b"/Subtype /XML").is_some()
                || find_bytes(dict_view, b"/Subtype/XML").is_some()
                || (has_pdf_name_token(dict_view, b"/Alternate")
                    && has_pdf_name_token(dict_view, b"/N")));
        if is_binary_non_text_stream {
            continue;
        }

        let has_flate = has_pdf_name_token(dict_view, b"/FlateDecode")
            || has_pdf_name_token(dict_view, b"/Fl");
        let has_unsupported_filter = !has_flate && has_pdf_name_token(dict_view, b"/Filter");
        if has_unsupported_filter {
            continue;
        }

        let max_allowed = MAX_SINGLE_STREAM_DECOMPRESSED_BYTES
            .min(MAX_TOTAL_PDF_DECOMPRESSED_BYTES - total_decompressed_bytes);
        let raw_slice = &data[data_start..data_start + stream_len];

        let mut payload = if has_flate {
            let mut inflated = inflate_stream_bounded(raw_slice, false, max_allowed, is_cancelled)
                .or_else(|| inflate_stream_bounded(raw_slice, true, max_allowed, is_cancelled));
            if inflated.is_none() {
                let mut trimmed = raw_slice;
                while let Some(&first) = trimmed.first() {
                    if is_pdf_whitespace(first) {
                        trimmed = &trimmed[1..];
                    } else {
                        break;
                    }
                }
                if !trimmed.is_empty() && trimmed.len() != raw_slice.len() {
                    inflated = inflate_stream_bounded(trimmed, false, max_allowed, is_cancelled)
                        .or_else(|| {
                            inflate_stream_bounded(trimmed, true, max_allowed, is_cancelled)
                        });
                }
            }
            let Some(mut buf) = inflated else {
                continue;
            };
            let predictor = parse_dict_int_value(dict_view, b"/Predictor", 1);
            if predictor >= 10 {
                let columns = parse_dict_int_value(dict_view, b"/Columns", 1);
                let colors = parse_dict_int_value(dict_view, b"/Colors", 1);
                let bpc = parse_dict_int_value(dict_view, b"/BitsPerComponent", 8);
                buf = undo_png_predictor(&buf, columns, colors, bpc, is_cancelled);
                if is_cancelled() {
                    return None;
                }
            } else if predictor == 2 {
                let columns = parse_dict_int_value(dict_view, b"/Columns", 1);
                let colors = parse_dict_int_value(dict_view, b"/Colors", 1);
                let bpc = parse_dict_int_value(dict_view, b"/BitsPerComponent", 8);
                buf = undo_tiff_predictor_2(&buf, columns, colors, bpc, is_cancelled);
                if is_cancelled() {
                    return None;
                }
            }
            buf
        } else {
            let take = stream_len.min(max_allowed);
            raw_slice[..take].to_vec()
        };

        if payload.is_empty() {
            continue;
        }
        total_decompressed_bytes += payload.len();

        let is_obj_stm = has_pdf_name_token(dict_view, b"/ObjStm");
        let is_cmap = find_bytes(&payload, b"begincmap").is_some()
            || find_bytes(&payload, b"beginbfchar").is_some()
            || find_bytes(&payload, b"beginbfrange").is_some();

        if is_obj_stm {
            harvest_font_to_unicode_links(
                &payload,
                &mut font_obj_to_tounicode_obj,
                &mut owner_obj_to_font_map,
                &mut stream_obj_to_resource_owner_obj,
                &mut resource_owner_to_font_dict_obj,
                &mut fallback_font_name_to_font_obj,
                is_cancelled,
            );
            for &cmap_obj in font_obj_to_tounicode_obj.values() {
                if cmap_obj > 0 {
                    known_tounicode_objs.insert(cmap_obj);
                }
            }
        }

        // 防止释放前冗余保留无用容量
        payload.shrink_to_fit();
        decoded_streams.push(DecodedStreamEntry {
            obj_id,
            is_cmap,
            is_obj_stm,
            payload,
        });
    }

    // Pass 1：构建按对象 ID 索引的 CMap 与全局回退 CMap
    let mut cmaps_by_obj: HashMap<u32, PdfCMap> = HashMap::new();
    let mut merged_fallback_cmap = PdfCMap::default();
    for entry in &decoded_streams {
        if !entry.is_cmap {
            continue;
        }
        if is_cancelled() {
            return None;
        }
        let mut cmap = PdfCMap::default();
        parse_to_unicode_cmap(&entry.payload, &mut cmap, is_cancelled);
        if !cmap.is_empty() {
            merged_fallback_cmap.merge_from(&cmap);
            if entry.obj_id > 0 {
                cmaps_by_obj.insert(entry.obj_id, cmap);
            }
        }
    }

    let mut owner_obj_to_font_cmap: HashMap<u32, HashMap<String, u32>> = HashMap::new();
    for (owner_obj, font_map) in &owner_obj_to_font_map {
        let resolved = owner_obj_to_font_cmap.entry(*owner_obj).or_default();
        for (font_name, font_obj) in font_map {
            if let Some(&cmap_obj) = font_obj_to_tounicode_obj.get(font_obj) {
                resolved.insert(font_name.clone(), cmap_obj);
            }
        }
    }

    let mut fallback_font_name_to_cmap_obj: HashMap<String, u32> = HashMap::new();
    for (font_name, font_obj) in &fallback_font_name_to_font_obj {
        if let Some(&cmap_obj) = font_obj_to_tounicode_obj.get(font_obj) {
            fallback_font_name_to_cmap_obj.insert(font_name.clone(), cmap_obj);
        }
    }

    // Pass 2：按页面 `/Resources` 作用域解析所有内容流文本
    let mut out_text = String::new();
    for entry in &decoded_streams {
        if entry.is_cmap || entry.is_obj_stm {
            continue;
        }
        if is_cancelled() {
            return None;
        }

        let scoped_map = if entry.obj_id > 0 {
            let mut target_owner = stream_obj_to_resource_owner_obj
                .get(&entry.obj_id)
                .copied()
                .unwrap_or(entry.obj_id);
            if let Some(&indirect_font_dict) = resource_owner_to_font_dict_obj.get(&target_owner) {
                target_owner = indirect_font_dict;
            }
            owner_obj_to_font_cmap
                .get(&target_owner)
                .filter(|m| !m.is_empty())
        } else {
            None
        };

        parse_pdf_content_stream(
            &entry.payload,
            scoped_map,
            &fallback_font_name_to_cmap_obj,
            &cmaps_by_obj,
            &merged_fallback_cmap,
            &mut out_text,
            is_cancelled,
        );
        if out_text.len() >= MAX_PDF_EXTRACTED_CHARS {
            break;
        }
    }

    if has_readable_pdf_text(&out_text) {
        Some(out_text)
    } else {
        None
    }
}

/// 纯内存 PDF 文本提取（保持既有公共签名兼容）。
pub fn extract_pdf_text_from_bytes(data: &[u8]) -> Option<String> {
    extract_pdf_text_from_bytes_cancellable(data, &|| false)
}
