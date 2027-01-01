//! 纯 Rust MS-SHLLINK (`.lnk`) 二进制快捷方式解析器（零 COM / 零云占位符水合 / 零网络唤醒）。
//!
//! 严格对照原 C++ `src/core/utils/LnkBinaryParser.h`：
//! - 完整解析 MS-SHLLINK 76 字节头 + CLSID + `LinkFlags` + `IDList`（含 `0xBEEF0004` 长文件名扩展块）
//!   + `LinkInfo`（显式拒绝 `CommonNetworkRelativeLink` `0x02` 网络共享路径）+ `StringData`
//!   + `ExtraData`（`0xA0000001` 环境变量块、`0xA0000007` 图标环境变量块）；
//! - 全程只读字节切片，不调用 `IShellLinkW` / `CoCreateInstance`，不加载第三方 Shell 扩展；
//! - 文件存在性验证统一走 `crate::safe_path::probe_path_safe`，绝不触发云盘按需下载或 SMB 阻塞。

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::is_unc_or_device_path;
use crate::safe_path::{ProbeStatus, SafeProbeOptions, probe_path_safe};

/// MS-SHLLINK 固定头部长度（76 字节）。
pub const LNK_HEADER_SIZE: usize = 0x4C;
/// 安全读取上限（2 MiB）。
pub const LNK_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Shell Link 标准 CLSID `{00021401-0000-0000-C000-000000000046}` 小端字节序。
pub const LNK_CLSID_BYTES: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

pub const LINK_FLAG_HAS_LINK_TARGET_ID_LIST: u32 = 0x0000_0001;
pub const LINK_FLAG_HAS_LINK_INFO: u32 = 0x0000_0002;
pub const LINK_FLAG_HAS_NAME: u32 = 0x0000_0004;
pub const LINK_FLAG_HAS_RELATIVE_PATH: u32 = 0x0000_0008;
pub const LINK_FLAG_HAS_WORKING_DIR: u32 = 0x0000_0010;
pub const LINK_FLAG_HAS_ARGUMENTS: u32 = 0x0000_0020;
pub const LINK_FLAG_HAS_ICON_LOCATION: u32 = 0x0000_0040;
pub const LINK_FLAG_IS_UNICODE: u32 = 0x0000_0080;
pub const LINK_FLAG_FORCE_NO_LINK_INFO: u32 = 0x0000_0100;

pub const LINK_INFO_MIN_HEADER_SIZE: usize = 28;
pub const LINK_INFO_UNICODE_HEADER_SIZE: usize = 36;
pub const LINK_INFO_FLAG_VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x0000_0001;
pub const LINK_INFO_FLAG_COMMON_NETWORK_RELATIVE_LINK: u32 = 0x0000_0002;

pub const EXTRA_BLOCK_SIG_ENV_VAR: u32 = 0xA000_0001;
pub const EXTRA_BLOCK_SIG_ICON_ENV: u32 = 0xA000_0007;
pub const EXTRA_ENV_VAR_BLOCK_MIN_SIZE: usize = 788;
const EXTRA_ENV_VAR_ANSI_OFFSET: usize = 8;
const EXTRA_ENV_VAR_ANSI_BYTES: usize = 260;
const EXTRA_ENV_VAR_UNICODE_OFFSET: usize = 268;
const EXTRA_ENV_VAR_UNICODE_CHARS: usize = 260;
const LNK_HEADER_FILE_ATTRS_OFFSET: usize = 24;
const LNK_HEADER_ICON_INDEX_OFFSET: usize = 56;
const IDLIST_EXT_SIG_BEEF0004: u32 = 0xBEEF_0004;
const FILE_ATTRIBUTE_DIRECTORY_MASK: u32 = 0x0000_0010;

/// 纯二进制解析得到的快捷方式元数据（兼容 GPUI `LnkInfo` 与图标提示场景）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LnkMetadata {
    pub target_path: String,
    pub arguments: String,
    pub working_dir: String,
    pub description: String,
    pub icon_location: String,
    pub icon_index: i32,
    pub target_is_directory: bool,
    pub rejected_network_target: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LnkParseOptions<'a> {
    pub parent_dir: Option<&'a Path>,
    pub check_filesystem: bool,
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(buf: &[u8], off: usize) -> Option<i32> {
    let slice = buf.get(off..off.checked_add(4)?)?;
    Some(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_ansi_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                dw_flags: u32,
                lp_multi_byte_str: *const u8,
                cb_multi_byte: i32,
                lp_wide_char_str: *mut u16,
                cch_wide_char: i32,
            ) -> i32;
        }
        const CP_ACP_CODE: u32 = 0;
        let Ok(src_len) = i32::try_from(bytes.len()) else {
            return String::from_utf8_lossy(bytes).into_owned();
        };
        // SAFETY: 传入只读源字节与长度查询所需宽字符数。
        let needed = unsafe {
            MultiByteToWideChar(
                CP_ACP_CODE,
                0,
                bytes.as_ptr(),
                src_len,
                std::ptr::null_mut(),
                0,
            )
        };
        if needed > 0 {
            let mut wide = vec![0u16; needed as usize];
            let written = unsafe {
                MultiByteToWideChar(
                    CP_ACP_CODE,
                    0,
                    bytes.as_ptr(),
                    src_len,
                    wide.as_mut_ptr(),
                    needed,
                )
            };
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn read_nul_terminated_ansi(buf: &[u8], region_start: usize, region_end: usize, rel_off: usize) -> String {
    if region_start >= region_end || region_end > buf.len() || rel_off >= region_end - region_start {
        return String::new();
    }
    let start = region_start + rel_off;
    let slice = &buf[start..region_end];
    let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    if len == 0 {
        return String::new();
    }
    decode_ansi_bytes(&slice[..len])
}

fn read_nul_terminated_utf16(buf: &[u8], region_start: usize, region_end: usize, rel_off: usize) -> String {
    if region_start >= region_end || region_end > buf.len() || rel_off >= region_end - region_start {
        return String::new();
    }
    let start = region_start + rel_off;
    let mut u16s = Vec::new();
    let mut cur = start;
    while cur + 2 <= region_end {
        let ch = u16::from_le_bytes([buf[cur], buf[cur + 1]]);
        if ch == 0 {
            break;
        }
        u16s.push(ch);
        cur += 2;
    }
    String::from_utf16_lossy(&u16s)
}

fn read_string_data(buf: &[u8], cursor: &mut usize, is_unicode: bool) -> Option<String> {
    let char_count = read_u16_le(buf, *cursor)? as usize;
    *cursor += 2;
    if char_count == 0 {
        return Some(String::new());
    }
    let byte_len = if is_unicode {
        char_count.checked_mul(2)?
    } else {
        char_count
    };
    let end = cursor.checked_add(byte_len)?;
    if end > buf.len() {
        return None;
    }
    let slice = &buf[*cursor..end];
    *cursor = end;
    if is_unicode {
        let mut u16s = Vec::with_capacity(char_count);
        for chunk in slice.as_chunks::<2>().0 {
            let code = u16::from_le_bytes([chunk[0], chunk[1]]);
            if code == 0 {
                break;
            }
            u16s.push(code);
        }
        Some(String::from_utf16_lossy(&u16s))
    } else {
        let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(decode_ansi_bytes(&slice[..len]))
    }
}

fn read_fixed_utf16_buf(buf: &[u8], start: usize, max_chars: usize) -> String {
    let mut u16s = Vec::new();
    for i in 0..max_chars {
        let Some(ch) = read_u16_le(buf, start + i * 2) else {
            break;
        };
        if ch == 0 {
            break;
        }
        u16s.push(ch);
    }
    String::from_utf16_lossy(&u16s)
}

fn read_fixed_ansi_buf(buf: &[u8], start: usize, max_bytes: usize) -> String {
    let Some(slice) = buf.get(start..start.saturating_add(max_bytes).min(buf.len())) else {
        return String::new();
    };
    let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    decode_ansi_bytes(&slice[..len])
}

/// 展开 `%VAR%` Windows 环境变量（纯内存查询 `std::env::var`，0 注册表/0 网络开销）。
pub fn expand_env_vars(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(end_rel) = raw[i + 1..].find('%')
        {
            let name = &raw[i + 1..i + 1 + end_rel];
            if !name.is_empty()
                && !name.contains(['\\', '/', ' '])
                && let Some(val) = lookup_env_case_insensitive(name)
            {
                out.push_str(&val);
                i += 1 + end_rel + 1;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn lookup_env_case_insensitive(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name) {
        return Some(v);
    }
    for (k, v) in std::env::vars() {
        if k.eq_ignore_ascii_case(name) {
            return Some(v);
        }
    }
    None
}

fn extract_beef0004_long_name(item: &[u8]) -> Option<String> {
    if item.len() < 16 {
        return None;
    }
    // Windows Shell File Entry IDList 尾部带 u16 扩展块长度；同时兼容遍历潜在 BEEF0004 签名。
    let mut idx = 4usize;
    while idx + 8 <= item.len() {
        if let Some(sig) = read_u32_le(item, idx + 4)
            && sig == IDLIST_EXT_SIG_BEEF0004
        {
            let ext_size = read_u16_le(item, idx)? as usize;
            let version = read_u16_le(item, idx + 2)?;
            if ext_size >= 24 && idx + ext_size <= item.len() {
                let name_off = if version >= 9 {
                    46usize
                } else if version >= 7 {
                    42usize
                } else if version >= 3 {
                    38usize
                } else {
                    20usize
                };
                if idx + name_off + 2 <= idx + ext_size {
                    let s = read_nul_terminated_utf16(item, idx, idx + ext_size, name_off);
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
        idx += 1;
    }
    None
}

fn extract_short_name_from_fs_item(item: &[u8]) -> Option<String> {
    // 标准 File/Folder SHITEMID: cb(2) + type(1) + pad(1) + size(4) + date(2) + time(2) + attrs(2) + szName...
    if item.len() < 15 {
        return None;
    }
    let slice = &item[14..];
    let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    if len == 0 {
        return None;
    }
    let s = decode_ansi_bytes(&slice[..len]);
    (!s.is_empty()).then_some(s)
}

fn try_extract_idlist_local_path(buf: &[u8], id_start: usize, id_end: usize) -> Option<String> {
    if id_start >= id_end || id_end > buf.len() {
        return None;
    }
    let mut cur = id_start;
    let mut segments: Vec<String> = Vec::new();
    let mut root_drive: Option<String> = None;

    while cur + 2 <= id_end {
        let item_size = read_u16_le(buf, cur)? as usize;
        if item_size == 0 {
            break;
        }
        if item_size < 3 || cur + item_size > id_end {
            return None;
        }
        let item = &buf[cur..cur + item_size];
        cur += item_size;

        let item_type = item[2];
        // Volume Item (0x20..0x2F), e.g., 0x2F "C:\"
        if (0x20..=0x2F).contains(&item_type) && item.len() >= 6 {
            let candidate = &item[3..];
            let len = candidate.iter().position(|&b| b == 0).unwrap_or(candidate.len());
            if len >= 2 {
                let text = decode_ansi_bytes(&candidate[..len]);
                let b = text.as_bytes();
                if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                    root_drive = Some(format!("{}:\\", b[0].to_ascii_uppercase() as char));
                    segments.clear();
                    continue;
                }
            }
        }

        // File/Directory Item: bit 0x30 (0x31=dir, 0x32=file, 0x35=unicode dir, 0x36=unicode file)
        if (item_type & 0x70) == 0x30
            && let Some(name) =
                extract_beef0004_long_name(item).or_else(|| extract_short_name_from_fs_item(item))
        {
            segments.push(name);
        }
    }

    let root = root_drive?;
    if segments.is_empty() {
        return Some(root);
    }
    let mut path = PathBuf::from(root);
    for seg in segments {
        path.push(seg);
    }
    Some(path.to_string_lossy().into_owned())
}

fn normalize_candidate_path(raw: &str, parent_dir: Option<&Path>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut expanded = expand_env_vars(trimmed);
    if expanded.len() >= 2 && expanded.starts_with('"') && expanded.ends_with('"') {
        expanded = expanded[1..expanded.len() - 1].trim().to_string();
    }
    if expanded.is_empty() {
        return None;
    }
    let normalized = expanded.replace('/', "\\");
    if is_unc_or_device_path(&normalized) {
        return None;
    }
    let p = Path::new(&normalized);
    if p.is_absolute() {
        return Some(normalized);
    }
    if let Some(base) = parent_dir {
        let joined = base.join(p);
        return Some(joined.to_string_lossy().into_owned());
    }
    Some(normalized)
}

fn is_local_drive_or_relative_safe(candidate: &str) -> bool {
    if is_unc_or_device_path(candidate) {
        return false;
    }
    let b = candidate.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// 纯内存字节切片解析 MS-SHLLINK (`.lnk`) 快捷方式元数据（0 COM / 0 阻塞）。
pub fn parse_lnk_bytes(buf: &[u8], opts: LnkParseOptions<'_>) -> Option<LnkMetadata> {
    if buf.len() < LNK_HEADER_SIZE {
        return None;
    }
    let header_size = read_u32_le(buf, 0)? as usize;
    if header_size != LNK_HEADER_SIZE {
        return None;
    }
    if buf.get(4..20)? != LNK_CLSID_BYTES {
        return None;
    }

    let flags = read_u32_le(buf, 20)?;
    let file_attrs = read_u32_le(buf, LNK_HEADER_FILE_ATTRS_OFFSET).unwrap_or(0);
    let icon_index = read_i32_le(buf, LNK_HEADER_ICON_INDEX_OFFSET).unwrap_or(0);
    let is_unicode = (flags & LINK_FLAG_IS_UNICODE) != 0;

    let mut cursor = LNK_HEADER_SIZE;
    let mut id_list_start = 0usize;
    let mut id_list_end = 0usize;

    // 1. LinkTargetIDList
    if (flags & LINK_FLAG_HAS_LINK_TARGET_ID_LIST) != 0 {
        let id_size = read_u16_le(buf, cursor)? as usize;
        cursor += 2;
        if cursor + id_size > buf.len() {
            return None;
        }
        id_list_start = cursor;
        id_list_end = cursor + id_size;
        cursor += id_size;
    }

    // 2. LinkInfo（显式拒绝 CommonNetworkRelativeLink 0x02）
    let mut link_info_candidate = String::new();
    let mut network_only_link_info = false;
    if (flags & LINK_FLAG_HAS_LINK_INFO) != 0 && (flags & LINK_FLAG_FORCE_NO_LINK_INFO) == 0 {
        let info_start = cursor;
        let info_size = read_u32_le(buf, cursor)? as usize;
        if info_size < LINK_INFO_MIN_HEADER_SIZE || info_start + info_size > buf.len() {
            return None;
        }
        let info_end = info_start + info_size;
        let info_hdr_size = read_u32_le(buf, info_start + 4)? as usize;
        let info_flags = read_u32_le(buf, info_start + 8)?;

        let has_local = (info_flags & LINK_INFO_FLAG_VOLUME_ID_AND_LOCAL_BASE_PATH) != 0;
        let has_network = (info_flags & LINK_INFO_FLAG_COMMON_NETWORK_RELATIVE_LINK) != 0;
        if has_network && !has_local {
            network_only_link_info = true;
        }

        if has_local {
            let mut base = String::new();
            let mut suffix = String::new();
            if info_hdr_size >= LINK_INFO_UNICODE_HEADER_SIZE && info_start + 36 <= info_end {
                let u_base_off = read_u32_le(buf, info_start + 28).unwrap_or(0) as usize;
                let u_suf_off = read_u32_le(buf, info_start + 32).unwrap_or(0) as usize;
                if u_base_off >= LINK_INFO_MIN_HEADER_SIZE {
                    base = read_nul_terminated_utf16(buf, info_start, info_end, u_base_off);
                }
                if u_suf_off >= LINK_INFO_MIN_HEADER_SIZE {
                    suffix = read_nul_terminated_utf16(buf, info_start, info_end, u_suf_off);
                }
            }
            if base.is_empty() {
                let a_base_off = read_u32_le(buf, info_start + 16).unwrap_or(0) as usize;
                let a_suf_off = read_u32_le(buf, info_start + 24).unwrap_or(0) as usize;
                if a_base_off >= LINK_INFO_MIN_HEADER_SIZE {
                    base = read_nul_terminated_ansi(buf, info_start, info_end, a_base_off);
                }
                if suffix.is_empty() && a_suf_off >= LINK_INFO_MIN_HEADER_SIZE {
                    suffix = read_nul_terminated_ansi(buf, info_start, info_end, a_suf_off);
                }
            }
            if !base.is_empty() {
                link_info_candidate = if suffix.is_empty() {
                    base
                } else {
                    let sep = if base.ends_with(['\\', '/']) || suffix.starts_with(['\\', '/']) {
                        ""
                    } else {
                        "\\"
                    };
                    format!("{base}{sep}{suffix}")
                };
            }
        }
        cursor = info_end;
    }

    // 3. StringData（顺序固定：Name -> RelativePath -> WorkingDir -> Arguments -> IconLocation）
    let mut description = String::new();
    let mut relative_candidate = String::new();
    let mut working_dir = String::new();
    let mut arguments = String::new();
    let mut icon_candidate = String::new();

    if (flags & LINK_FLAG_HAS_NAME) != 0
        && let Some(v) = read_string_data(buf, &mut cursor, is_unicode)
    {
        description = v;
    }
    if (flags & LINK_FLAG_HAS_RELATIVE_PATH) != 0
        && let Some(v) = read_string_data(buf, &mut cursor, is_unicode)
    {
        relative_candidate = v;
    }
    if (flags & LINK_FLAG_HAS_WORKING_DIR) != 0
        && let Some(v) = read_string_data(buf, &mut cursor, is_unicode)
    {
        working_dir = expand_env_vars(v.trim());
    }
    if (flags & LINK_FLAG_HAS_ARGUMENTS) != 0
        && let Some(v) = read_string_data(buf, &mut cursor, is_unicode)
    {
        arguments = v;
    }
    if (flags & LINK_FLAG_HAS_ICON_LOCATION) != 0
        && let Some(v) = read_string_data(buf, &mut cursor, is_unicode)
    {
        icon_candidate = v;
    }

    // 4. ExtraData（0xA0000001 环境路径块 & 0xA0000007 图标环境路径块）
    let mut env_target_candidate = String::new();
    let mut env_icon_candidate = String::new();
    while cursor + 4 <= buf.len() {
        let block_size = read_u32_le(buf, cursor).unwrap_or(0) as usize;
        if block_size < 4 || cursor + block_size > buf.len() {
            break;
        }
        if block_size >= 8 {
            let sig = read_u32_le(buf, cursor + 4).unwrap_or(0);
            if sig == EXTRA_BLOCK_SIG_ENV_VAR && block_size >= EXTRA_ENV_VAR_BLOCK_MIN_SIZE {
                let uni = read_fixed_utf16_buf(
                    buf,
                    cursor + EXTRA_ENV_VAR_UNICODE_OFFSET,
                    EXTRA_ENV_VAR_UNICODE_CHARS,
                );
                let ansi = read_fixed_ansi_buf(
                    buf,
                    cursor + EXTRA_ENV_VAR_ANSI_OFFSET,
                    EXTRA_ENV_VAR_ANSI_BYTES,
                );
                env_target_candidate = if !uni.is_empty() { uni } else { ansi };
            } else if sig == EXTRA_BLOCK_SIG_ICON_ENV && block_size >= EXTRA_ENV_VAR_BLOCK_MIN_SIZE {
                let uni = read_fixed_utf16_buf(
                    buf,
                    cursor + EXTRA_ENV_VAR_UNICODE_OFFSET,
                    EXTRA_ENV_VAR_UNICODE_CHARS,
                );
                let ansi = read_fixed_ansi_buf(
                    buf,
                    cursor + EXTRA_ENV_VAR_ANSI_OFFSET,
                    EXTRA_ENV_VAR_ANSI_BYTES,
                );
                env_icon_candidate = if !uni.is_empty() { uni } else { ansi };
            }
        }
        cursor += block_size;
    }

    // 5. 候选筛选与安全校验（显式阻断网络目标）
    let mut meta = LnkMetadata {
        arguments,
        working_dir,
        description,
        icon_index,
        target_is_directory: (file_attrs & FILE_ATTRIBUTE_DIRECTORY_MASK) != 0,
        rejected_network_target: network_only_link_info,
        ..LnkMetadata::default()
    };

    let accept_icon = |raw: &str| -> Option<String> {
        let norm = normalize_candidate_path(raw, opts.parent_dir)?;
        if opts.check_filesystem {
            if !is_local_drive_or_relative_safe(&norm) {
                return None;
            }
            let probe = probe_path_safe(
                Path::new(&norm),
                &SafeProbeOptions {
                    block_cloud_placeholder: false,
                    ..SafeProbeOptions::default()
                },
            );
            if probe.status != ProbeStatus::Ok || probe.is_directory {
                return None;
            }
        }
        Some(norm)
    };
    if let Some(ic) = accept_icon(&env_icon_candidate).or_else(|| accept_icon(&icon_candidate)) {
        meta.icon_location = ic;
    }

    if !network_only_link_info {
        let id_candidate = if id_list_end > id_list_start {
            try_extract_idlist_local_path(buf, id_list_start, id_list_end).unwrap_or_default()
        } else {
            String::new()
        };

        let candidates = [
            link_info_candidate.as_str(),
            env_target_candidate.as_str(),
            id_candidate.as_str(),
            relative_candidate.as_str(),
        ];

        for raw in candidates {
            if raw.trim().is_empty() {
                continue;
            }
            if is_unc_or_device_path(raw.trim()) {
                meta.rejected_network_target = true;
                continue;
            }
            let Some(norm) = normalize_candidate_path(raw, opts.parent_dir) else {
                meta.rejected_network_target = true;
                continue;
            };
            if opts.check_filesystem {
                if !is_local_drive_or_relative_safe(&norm) {
                    continue;
                }
                let probe = probe_path_safe(
                    Path::new(&norm),
                    &SafeProbeOptions {
                        block_cloud_placeholder: false,
                        ..SafeProbeOptions::default()
                    },
                );
                if probe.status != ProbeStatus::Ok {
                    continue;
                }
                meta.target_is_directory = probe.is_directory;
            }
            meta.target_path = norm;
            meta.rejected_network_target = false;
            break;
        }
    }

    (!meta.target_path.is_empty()
        || !meta.icon_location.is_empty()
        || !meta.description.is_empty()
        || meta.rejected_network_target)
        .then_some(meta)
}

/// 纯只读二进制解析磁盘上的 `.lnk` 文件（经 `probe_path_safe` 防护云占位符与网络路径）。
pub fn parse_lnk_file(path: &Path, check_filesystem: bool) -> Option<LnkMetadata> {
    let ext = path.extension().and_then(|s| s.to_str())?;
    if !ext.eq_ignore_ascii_case("lnk") {
        return None;
    }
    let probe = probe_path_safe(path, &SafeProbeOptions::default());
    if probe.status != ProbeStatus::Ok || probe.is_directory {
        return None;
    }
    let meta = std::fs::metadata(&probe.resolved_path).ok()?;
    if meta.len() < LNK_HEADER_SIZE as u64 || meta.len() > LNK_MAX_FILE_BYTES {
        return None;
    }
    let mut file = File::open(&probe.resolved_path).ok()?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut buf).ok()?;
    parse_lnk_bytes(
        &buf,
        LnkParseOptions {
            parent_dir: path.parent(),
            check_filesystem,
        },
    )
}

/// 便捷解析 `.lnk` 指向的本地目录路径（供 `t3k-dialog` 等扫描 Recent 目录注入，0 COM / 0 网络唤醒）。
pub fn resolve_local_lnk_target_dir(lnk_path: &Path) -> Option<PathBuf> {
    let parsed = parse_lnk_file(lnk_path, true)?;
    if parsed.target_path.is_empty() || !parsed.target_is_directory {
        return None;
    }
    Some(PathBuf::from(parsed.target_path))
}

/// 解析 `.lnk` 指向的合法本地目标路径（兼容文件与目录目标，供 Recent 父目录聚合，0 COM / 0 网络唤醒）。
pub fn resolve_local_lnk_target(lnk_path: &Path) -> Option<String> {
    let parsed = parse_lnk_file(lnk_path, true)?;
    (!parsed.target_path.is_empty()).then_some(parsed.target_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_lnk(
        local_base_path: Option<&str>,
        network_share_only: bool,
        env_target: Option<&str>,
        working_dir: Option<&str>,
        arguments: Option<&str>,
        description: Option<&str>,
    ) -> Vec<u8> {
        let mut flags = LINK_FLAG_IS_UNICODE;
        if local_base_path.is_some() || network_share_only {
            flags |= LINK_FLAG_HAS_LINK_INFO;
        }
        if description.is_some() {
            flags |= LINK_FLAG_HAS_NAME;
        }
        if working_dir.is_some() {
            flags |= LINK_FLAG_HAS_WORKING_DIR;
        }
        if arguments.is_some() {
            flags |= LINK_FLAG_HAS_ARGUMENTS;
        }

        let mut buf = vec![0u8; LNK_HEADER_SIZE];
        buf[0..4].copy_from_slice(&(LNK_HEADER_SIZE as u32).to_le_bytes());
        buf[4..20].copy_from_slice(&LNK_CLSID_BYTES);
        buf[20..24].copy_from_slice(&flags.to_le_bytes());
        buf[24..28].copy_from_slice(&FILE_ATTRIBUTE_DIRECTORY_MASK.to_le_bytes());

        if local_base_path.is_some() || network_share_only {
            let mut info = Vec::new();
            let hdr_size = 36u32;
            info.extend_from_slice(&0u32.to_le_bytes()); // total size placeholder
            info.extend_from_slice(&hdr_size.to_le_bytes());
            let info_flags = if network_share_only {
                LINK_INFO_FLAG_COMMON_NETWORK_RELATIVE_LINK
            } else {
                LINK_INFO_FLAG_VOLUME_ID_AND_LOCAL_BASE_PATH
            };
            info.extend_from_slice(&info_flags.to_le_bytes());
            info.extend_from_slice(&0u32.to_le_bytes()); // VolumeIDOffset
            info.extend_from_slice(&0u32.to_le_bytes()); // LocalBasePathOffset
            info.extend_from_slice(&0u32.to_le_bytes()); // CommonNetworkRelativeLinkOffset
            info.extend_from_slice(&0u32.to_le_bytes()); // CommonPathSuffixOffset
            let u_base_off = if local_base_path.is_some() { hdr_size } else { 0 };
            info.extend_from_slice(&u_base_off.to_le_bytes());
            info.extend_from_slice(&0u32.to_le_bytes()); // CommonPathSuffixOffsetUnicode
            if let Some(local) = local_base_path {
                for ch in local.encode_utf16().chain(std::iter::once(0)) {
                    info.extend_from_slice(&ch.to_le_bytes());
                }
            }
            let total_len = info.len() as u32;
            info[0..4].copy_from_slice(&total_len.to_le_bytes());
            buf.extend_from_slice(&info);
        }

        let push_u16_str = |out: &mut Vec<u8>, text: &str| {
            let units: Vec<u16> = text.encode_utf16().collect();
            out.extend_from_slice(&(units.len() as u16).to_le_bytes());
            for u in units {
                out.extend_from_slice(&u.to_le_bytes());
            }
        };
        if let Some(d) = description {
            push_u16_str(&mut buf, d);
        }
        if let Some(w) = working_dir {
            push_u16_str(&mut buf, w);
        }
        if let Some(a) = arguments {
            push_u16_str(&mut buf, a);
        }

        if let Some(env_p) = env_target {
            let mut blk = vec![0u8; EXTRA_ENV_VAR_BLOCK_MIN_SIZE];
            blk[0..4].copy_from_slice(&(EXTRA_ENV_VAR_BLOCK_MIN_SIZE as u32).to_le_bytes());
            blk[4..8].copy_from_slice(&EXTRA_BLOCK_SIG_ENV_VAR.to_le_bytes());
            for (i, u) in env_p.encode_utf16().take(EXTRA_ENV_VAR_UNICODE_CHARS - 1).enumerate() {
                let off = EXTRA_ENV_VAR_UNICODE_OFFSET + i * 2;
                blk[off..off + 2].copy_from_slice(&u.to_le_bytes());
            }
            buf.extend_from_slice(&blk);
        }

        buf.extend_from_slice(&0u32.to_le_bytes()); // TerminalBlock
        buf
    }

    #[test]
    fn parses_local_lnk_with_string_data_and_extra_env_block() {
        let bytes = build_synthetic_lnk(
            Some(r"D:\Workspace\Tools3000"),
            false,
            Some(r"%SystemRoot%\System32"),
            Some(r"D:\Workspace"),
            Some("--verbose"),
            Some("Tools3000 Dev"),
        );
        let meta = parse_lnk_bytes(&bytes, LnkParseOptions::default()).expect("should parse local lnk");
        assert_eq!(meta.target_path, r"D:\Workspace\Tools3000");
        assert_eq!(meta.working_dir, r"D:\Workspace");
        assert_eq!(meta.arguments, "--verbose");
        assert_eq!(meta.description, "Tools3000 Dev");
        assert!(meta.target_is_directory);
        assert!(!meta.rejected_network_target);
    }

    #[test]
    fn rejects_common_network_relative_link_and_unc_extra_data() {
        let net_lnk = build_synthetic_lnk(None, true, None, None, None, Some("NetShare"));
        let meta = parse_lnk_bytes(&net_lnk, LnkParseOptions::default()).expect("metadata with rejection");
        assert!(meta.target_path.is_empty());
        assert!(meta.rejected_network_target);

        let unc_env = build_synthetic_lnk(
            None,
            false,
            Some(r"\\192.168.1.99\share\secret"),
            None,
            None,
            None,
        );
        let meta2 = parse_lnk_bytes(&unc_env, LnkParseOptions::default()).expect("metadata with unc rejection");
        assert!(meta2.target_path.is_empty());
        assert!(meta2.rejected_network_target);
    }

    #[test]
    fn resolve_local_lnk_target_accepts_both_file_and_directory_targets() {
        let dir = std::env::temp_dir().join(format!("t3k_lnk_file_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target_file = dir.join("recent_doc.txt");
        std::fs::write(&target_file, b"hello").unwrap();

        let mut lnk = build_synthetic_lnk(
            Some(&target_file.to_string_lossy()),
            false,
            None,
            None,
            None,
            None,
        );
        // 清除目录属性位，标记为普通文件目标
        lnk[24..28].copy_from_slice(&0x20u32.to_le_bytes());
        let lnk_path = dir.join("recent_doc.lnk");
        std::fs::write(&lnk_path, &lnk).unwrap();

        assert_eq!(
            resolve_local_lnk_target(&lnk_path),
            Some(target_file.to_string_lossy().into_owned())
        );
        assert_eq!(resolve_local_lnk_target_dir(&lnk_path), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
