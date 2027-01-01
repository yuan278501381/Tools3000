//! 纯内存 RTF 富文本提取器（1:1 对齐 `main:src/service/content/PlainTextExtractor.cpp:460-760`）。
//!
//! 完整支持：
//! - `\ansicpgN` 动态代码页切换与默认 CP936/GBK 代码页；
//! - `\'xx` 连续代码页多字节序列累积，经 Win32 `MultiByteToWideChar` 精确还原中文等多语言正文；
//! - `\ucN` Unicode 回退字节数状态栈与 `\uNNNN` 有符号 16 位 Unicode 码点（含代理对组合）及精确跳过后续 `uc` 个回退单元；
//! - 严格跳过 `\*\...` 可忽略目标及 `\fonttbl`/`\colortbl`/`\stylesheet`/`\pict`/`\object`/`\info` 等 16 类元数据组；
//! - `\par`/`\pard`/`\line`/`\cell`/`\row`/`\sect`/`\page` 转换行、`\tab` 转制表、常用标点与转义符号还原。

use windows::Win32::Globalization::{CP_ACP, IsValidCodePage, MultiByteToWideChar};

const MAX_RTF_EXTRACTED_CHARS: usize = 15 * 1024 * 1024;

#[inline]
fn rtf_hex_val(ch: u8) -> Option<u8> {
    match ch {
        b'0'..=b'9' => Some(ch - b'0'),
        b'a'..=b'f' => Some(ch - b'a' + 10),
        b'A'..=b'F' => Some(ch - b'A' + 10),
        _ => None,
    }
}

fn get_gbk_code_page() -> u32 {
    if unsafe { IsValidCodePage(936) }.as_bool() {
        936
    } else if unsafe { IsValidCodePage(54936) }.as_bool() {
        54936
    } else {
        CP_ACP
    }
}

fn is_rtf_skipped_destination(word: &[u8]) -> bool {
    matches!(
        word,
        b"fonttbl"
            | b"colortbl"
            | b"stylesheet"
            | b"pict"
            | b"object"
            | b"info"
            | b"fldinst"
            | b"themedata"
            | b"colorschememapping"
            | b"latentstyles"
            | b"datastore"
            | b"xmlopen"
            | b"listtable"
            | b"listoverridetable"
            | b"rsidtbl"
            | b"generator"
    )
}

/// 判断字节缓冲头是否以 `{\rtf` 开头（跳过可选 UTF-8 BOM 与前导空白）。
pub fn has_rtf_header(data: &[u8]) -> bool {
    if data.len() < 5 {
        return false;
    }
    let mut pos = if data.len() >= 3 && data[0] == 0xEF && data[1] == 0xBB && data[2] == 0xBF {
        3
    } else {
        0
    };
    while pos < data.len() && matches!(data[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos + 5 <= data.len() && &data[pos..pos + 5] == b"{\\rtf"
}

fn decode_codepage_with_win32(bytes: &[u8], code_page: u32) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let cp = if unsafe { IsValidCodePage(code_page) }.as_bool() {
        code_page
    } else {
        get_gbk_code_page()
    };
    let needed = unsafe { MultiByteToWideChar(cp, Default::default(), bytes, None) };
    if needed <= 0 {
        return String::new();
    }
    let mut wide = vec![0u16; needed as usize];
    let written =
        unsafe { MultiByteToWideChar(cp, Default::default(), bytes, Some(wide.as_mut_slice())) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&wide[..written as usize])
}

#[derive(Clone, Copy)]
struct RtfGroupState {
    uc_count: usize,
    skip_dest: bool,
    just_opened: bool,
}

fn push_u16_with_surrogate_state(
    u16_val: u16,
    pending_high_surrogate: &mut Option<u16>,
    out: &mut String,
) {
    if u16_val == 0 || out.len() >= MAX_RTF_EXTRACTED_CHARS {
        return;
    }
    if (0xD800..=0xDBFF).contains(&u16_val) {
        *pending_high_surrogate = Some(u16_val);
        return;
    }
    if (0xDC00..=0xDFFF).contains(&u16_val) {
        if let Some(hi) = pending_high_surrogate.take() {
            let units = [hi, u16_val];
            out.push_str(&String::from_utf16_lossy(&units));
        }
        return;
    }
    *pending_high_surrogate = None;
    if let Some(ch) = char::from_u32(u16_val as u32) {
        out.push(ch);
    }
}

fn skip_unicode_replacement_units(data: &[u8], idx: &mut usize, to_skip: usize) {
    let mut skipped = 0usize;
    while skipped < to_skip && *idx < data.len() {
        let c = data[*idx];
        if c == b'\r' || c == b'\n' {
            *idx += 1;
            continue;
        }
        if c == b'{' || c == b'}' {
            break;
        }
        if c == b'\\' {
            if *idx + 3 < data.len()
                && data[*idx + 1] == b'\''
                && rtf_hex_val(data[*idx + 2]).is_some()
                && rtf_hex_val(data[*idx + 3]).is_some()
            {
                *idx += 4;
                skipped += 1;
                continue;
            }
            // 其他控制字（如代理对低半字 \u-9165）不是回退字符，立即停止跳过
            break;
        }
        *idx += 1;
        skipped += 1;
    }
}

/// 从原始 RTF 字节流提取纯文本（支持可取消检查）。
pub fn extract_rtf_from_bytes<F>(data: &[u8], is_cancelled: &F) -> Option<String>
where
    F: Fn() -> bool,
{
    if data.is_empty() || is_cancelled() {
        return None;
    }

    let mut default_code_page = get_gbk_code_page();
    let mut explicit_code_page_set = false;
    let mut stack = Vec::with_capacity(32);
    stack.push(RtfGroupState {
        uc_count: 1,
        skip_dest: false,
        just_opened: false,
    });

    let mut out = String::with_capacity(data.len() / 2);
    let mut pending_mb: Vec<u8> = Vec::with_capacity(64);
    let mut pending_from_raw_high_bytes = false;
    let mut pending_high_surrogate: Option<u16> = None;

    let flush_pending_mb = |pending: &mut Vec<u8>,
                            from_raw_high: &mut bool,
                            skip_dest: bool,
                            cp: u32,
                            explicit_cp: bool,
                            pending_hi: &mut Option<u16>,
                            out_buf: &mut String| {
        if pending.is_empty() {
            return;
        }
        *pending_hi = None;
        if !skip_dest && out_buf.len() < MAX_RTF_EXTRACTED_CHARS {
            // 若字节完全来自非 \'xx 原始高位字节且本身是合法 UTF-8 且未显式声明非 UTF-8 代码页，优先保留 UTF-8
            let decoded = if *from_raw_high && !explicit_cp {
                match std::str::from_utf8(pending) {
                    Ok(valid_utf8) => valid_utf8.to_string(),
                    Err(_) => decode_codepage_with_win32(pending, cp),
                }
            } else {
                decode_codepage_with_win32(pending, cp)
            };
            if !decoded.is_empty() {
                let remain = MAX_RTF_EXTRACTED_CHARS.saturating_sub(out_buf.len());
                if decoded.len() <= remain {
                    out_buf.push_str(&decoded);
                } else {
                    let mut cut = remain;
                    while cut > 0 && !decoded.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    out_buf.push_str(&decoded[..cut]);
                }
            }
        }
        pending.clear();
        *from_raw_high = false;
    };

    let mut i = 0usize;
    let size = data.len();
    while i < size && out.len() < MAX_RTF_EXTRACTED_CHARS {
        if (i & 0xFFFF) == 0 && is_cancelled() {
            return None;
        }

        let ch = data[i];
        if ch == b'{' {
            let skip = stack.last().map(|s| s.skip_dest).unwrap_or(false);
            flush_pending_mb(
                &mut pending_mb,
                &mut pending_from_raw_high_bytes,
                skip,
                default_code_page,
                explicit_code_page_set,
                &mut pending_high_surrogate,
                &mut out,
            );
            let mut child = *stack.last().unwrap();
            child.just_opened = true;
            stack.push(child);
            i += 1;
            continue;
        }
        if ch == b'}' {
            let skip = stack.last().map(|s| s.skip_dest).unwrap_or(false);
            flush_pending_mb(
                &mut pending_mb,
                &mut pending_from_raw_high_bytes,
                skip,
                default_code_page,
                explicit_code_page_set,
                &mut pending_high_surrogate,
                &mut out,
            );
            if stack.len() > 1 {
                stack.pop();
            }
            i += 1;
            continue;
        }
        if ch == b'\r' || ch == b'\n' {
            i += 1;
            continue;
        }

        if ch == b'\\' {
            i += 1;
            if i >= size {
                break;
            }
            let next = data[i];

            // 可忽略目标组 {\*\dest ...}
            if next == b'*' {
                let skip = stack.last().map(|s| s.skip_dest).unwrap_or(false);
                flush_pending_mb(
                    &mut pending_mb,
                    &mut pending_from_raw_high_bytes,
                    skip,
                    default_code_page,
                    explicit_code_page_set,
                    &mut pending_high_surrogate,
                    &mut out,
                );
                if let Some(top) = stack.last_mut()
                    && top.just_opened
                {
                    top.skip_dest = true;
                }
                i += 1;
                continue;
            }

            // 十六进制代码页字节转义 \'hh
            if next == b'\'' {
                if i + 2 < size
                    && let (Some(hi), Some(lo)) = (rtf_hex_val(data[i + 1]), rtf_hex_val(data[i + 2]))
                {
                    let top = stack.last_mut().unwrap();
                    if !top.skip_dest {
                        if pending_from_raw_high_bytes && !pending_mb.is_empty() {
                            flush_pending_mb(
                                &mut pending_mb,
                                &mut pending_from_raw_high_bytes,
                                false,
                                default_code_page,
                                explicit_code_page_set,
                                &mut pending_high_surrogate,
                                &mut out,
                            );
                        }
                        pending_mb.push((hi << 4) | lo);
                    }
                    top.just_opened = false;
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }

            // 转义符号 \{ \} \\ \~ \_ \n \r
            if !next.is_ascii_alphabetic() {
                let top = stack.last_mut().unwrap();
                let skip = top.skip_dest;
                flush_pending_mb(
                    &mut pending_mb,
                    &mut pending_from_raw_high_bytes,
                    skip,
                    default_code_page,
                    explicit_code_page_set,
                    &mut pending_high_surrogate,
                    &mut out,
                );
                top.just_opened = false;
                if !skip {
                    match next {
                        b'\\' | b'{' | b'}' => out.push(next as char),
                        b'~' => out.push(' '),
                        b'_' => out.push('-'),
                        b'\n' | b'\r' => out.push('\n'),
                        _ => {}
                    }
                }
                i += 1;
                continue;
            }

            // 字母控制字 \word[[-]N][ ]
            let skip_before = stack.last().map(|s| s.skip_dest).unwrap_or(false);
            flush_pending_mb(
                &mut pending_mb,
                &mut pending_from_raw_high_bytes,
                skip_before,
                default_code_page,
                explicit_code_page_set,
                &mut pending_high_surrogate,
                &mut out,
            );

            let word_start = i;
            while i < size && data[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word = &data[word_start..i];

            let mut has_number = false;
            let mut num_value: i32 = 0;
            if i < size && (data[i] == b'-' || data[i].is_ascii_digit()) {
                has_number = true;
                let mut sign: i64 = 1;
                if data[i] == b'-' {
                    sign = -1;
                    i += 1;
                }
                let mut acc: i64 = 0;
                while i < size && data[i].is_ascii_digit() {
                    acc = acc * 10 + (data[i] - b'0') as i64;
                    if acc > i32::MAX as i64 {
                        acc = i32::MAX as i64;
                    }
                    i += 1;
                }
                num_value = (acc * sign) as i32;
            }

            if i < size && data[i] == b' ' {
                i += 1;
            }

            let top = stack.last_mut().unwrap();
            let at_group_head = top.just_opened;
            top.just_opened = false;

            if at_group_head && is_rtf_skipped_destination(word) {
                top.skip_dest = true;
                continue;
            }

            if word == b"ansicpg" && has_number && num_value > 0 {
                let candidate_cp = num_value as u32;
                if unsafe { IsValidCodePage(candidate_cp) }.as_bool() {
                    default_code_page = candidate_cp;
                    explicit_code_page_set = true;
                }
                continue;
            }
            if word == b"uc" && has_number && (0..=16).contains(&num_value) {
                top.uc_count = num_value as usize;
                continue;
            }
            if word == b"bin" && has_number && num_value > 0 {
                let skip_bytes = num_value as usize;
                i = i.saturating_add(skip_bytes).min(size);
                continue;
            }

            if word == b"u" && has_number {
                let uc_count = top.uc_count;
                if !top.skip_dest {
                    if num_value < 0 {
                        let u16_val = (num_value as i16) as u16;
                        push_u16_with_surrogate_state(
                            u16_val,
                            &mut pending_high_surrogate,
                            &mut out,
                        );
                    } else if num_value <= 0xFFFF {
                        let u16_val = num_value as u16;
                        push_u16_with_surrogate_state(
                            u16_val,
                            &mut pending_high_surrogate,
                            &mut out,
                        );
                    } else if num_value <= 0x10_FFFF {
                        pending_high_surrogate = None;
                        if let Some(ch) = char::from_u32(num_value as u32) {
                            out.push(ch);
                        }
                    }
                }
                skip_unicode_replacement_units(data, &mut i, uc_count);
                continue;
            }

            if !top.skip_dest {
                pending_high_surrogate = None;
                match word {
                    b"par" | b"line" | b"cell" | b"row" | b"sect" | b"page" => {
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    b"pard" => {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    b"tab" => out.push('\t'),
                    b"emdash" => out.push('\u{2014}'),
                    b"endash" => out.push('\u{2013}'),
                    b"lquote" => out.push('\u{2018}'),
                    b"rquote" => out.push('\u{2019}'),
                    b"ldblquote" => out.push('\u{201C}'),
                    b"rdblquote" => out.push('\u{201D}'),
                    b"bullet" => out.push('\u{2022}'),
                    _ => {}
                }
            }
            continue;
        }

        // 组内普通字节
        let top = stack.last_mut().unwrap();
        top.just_opened = false;
        if !top.skip_dest {
            if ch >= 0x80 {
                if !pending_from_raw_high_bytes && !pending_mb.is_empty() {
                    flush_pending_mb(
                        &mut pending_mb,
                        &mut pending_from_raw_high_bytes,
                        false,
                        default_code_page,
                        explicit_code_page_set,
                        &mut pending_high_surrogate,
                        &mut out,
                    );
                }
                pending_from_raw_high_bytes = true;
                pending_mb.push(ch);
            } else {
                flush_pending_mb(
                    &mut pending_mb,
                    &mut pending_from_raw_high_bytes,
                    false,
                    default_code_page,
                    explicit_code_page_set,
                    &mut pending_high_surrogate,
                    &mut out,
                );
                if ch >= 0x20 || ch == b'\t' {
                    out.push(ch as char);
                }
            }
        }
        i += 1;
    }

    let skip_final = stack.last().map(|s| s.skip_dest).unwrap_or(false);
    flush_pending_mb(
        &mut pending_mb,
        &mut pending_from_raw_high_bytes,
        skip_final,
        default_code_page,
        explicit_code_page_set,
        &mut pending_high_surrogate,
        &mut out,
    );

    if out.is_empty() { None } else { Some(out) }
}

/// 剥离 RTF 控制字并还原可读正文（保持既有公共签名兼容）。
pub fn extract_rtf_plain_text(raw: &str) -> String {
    extract_rtf_from_bytes(raw.as_bytes(), &|| false).unwrap_or_default()
}
