//! 服务端 Everything 1.4 兼容 IPC 协议宿主桥接器 (`EverythingIpcBridge`)。
//!
//! 严格对照原 C++ `src/search/EverythingIpcBridge.{h,cpp}`：
//! 1. **标准服务端兼容宿主**：注册 `EVERYTHING_TASKBAR_NOTIFICATION`（支持环境变量
//!    `TOOLS3000_EVERYTHING_IPC_CLASS_OVERRIDE` 或显式参数覆盖供隔离测试）隐藏窗口，
//!    为 Directory Opus、Total Commander、Listary 等第三方工具提供 Everything 1.4 IPC 服务；
//! 2. **原生冲突避让 (`conflictWithNativeEverything`)**：启动前扫描非本进程的既有窗口，
//!    存在原生 Everything.exe 即礼貌避让并返回 `false`；
//! 3. **严守 `DEMAND_START` 生命周期契约**：
//!    - `WM_USER` 状态与版本探测 (`0..=5`, `401..=419`) 在消息窗内直接即时响应，绝不唤醒搜索服务；
//!    - 仅收到真实 `WM_COPYDATA` (`1, 2, 17, 18`) 查询时才回调注入的 `QueryHandler` 并通过
//!      `SendMessageTimeoutW` (`SMTO_ABORTIFHUNG`) 回写 `LIST1`/`LIST2` 二进制响应；
//! 4. **全链路 x64/ARM64 兼容 + Gate 3 零裸 `GetFileAttributesW`/`SHGetFileInfoW`**。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::catalog::translate_external_everything_query;

pub const DEFAULT_EVERYTHING_WINDOW_CLASS: &str = "EVERYTHING_TASKBAR_NOTIFICATION";
pub const EVERYTHING_WINDOW_TITLE: &str = "Everything";
pub const ENV_EVERYTHING_IPC_CLASS_OVERRIDE: &str = "TOOLS3000_EVERYTHING_IPC_CLASS_OVERRIDE";

// Everything 1.4 WM_USER 命令号
pub const IPC_CMD_GET_MAJOR_VERSION: usize = 0;
pub const IPC_CMD_GET_MINOR_VERSION: usize = 1;
pub const IPC_CMD_GET_REVISION: usize = 2;
pub const IPC_CMD_GET_BUILD_NUMBER: usize = 3;
pub const IPC_CMD_GET_TARGET_MACHINE: usize = 5;
pub const IPC_CMD_IS_DB_LOADED: usize = 401;
pub const IPC_CMD_IS_DB_BUSY: usize = 402;
pub const IPC_CMD_IS_ADMIN: usize = 403;
pub const IPC_CMD_IS_APPDATA: usize = 404;
pub const IPC_CMD_IS_FAST_SORT: usize = 409;
pub const IPC_CMD_IS_FAST_PATH_SORT: usize = 410;
pub const IPC_CMD_IS_FAST_SIZE_SORT: usize = 411;
pub const IPC_CMD_IS_FAST_EXTENSION_SORT: usize = 412;
pub const IPC_CMD_IS_FAST_DATE_CREATED_SORT: usize = 413;
pub const IPC_CMD_IS_FAST_DATE_MODIFIED_SORT: usize = 414;
pub const IPC_CMD_IS_FAST_DATE_ACCESSED_SORT: usize = 415;
pub const IPC_CMD_IS_FILE_INFO_INDEXED: usize = 419;

pub const IPC_FILE_INFO_FILE_SIZE: isize = 1;
pub const IPC_FILE_INFO_FOLDER_SIZE: isize = 2;
pub const IPC_FILE_INFO_DATE_CREATED: isize = 3;
pub const IPC_FILE_INFO_DATE_MODIFIED: isize = 4;
pub const IPC_FILE_INFO_DATE_ACCESSED: isize = 5;
pub const IPC_FILE_INFO_ATTRIBUTES: isize = 6;

pub const COMPAT_MAJOR_VERSION: isize = 1;
pub const COMPAT_MINOR_VERSION: isize = 4;
pub const COMPAT_REVISION: isize = 1;
pub const COMPAT_BUILD_NUMBER: isize = 1026;

// WM_COPYDATA dwData 类型
pub const COPYDATA_QUERY_A: usize = 1;
pub const COPYDATA_QUERY_W: usize = 2;
pub const COPYDATA_QUERY2_A: usize = 17;
pub const COPYDATA_QUERY2_W: usize = 18;

// searchFlags 位掩码
pub const FLAG_MATCH_CASE: u32 = 0x0000_0001;
pub const FLAG_MATCH_WHOLE_WORD: u32 = 0x0000_0002;
pub const FLAG_MATCH_PATH: u32 = 0x0000_0004;
pub const FLAG_REGEX: u32 = 0x0000_0008;

// item flags 位掩码
pub const ITEM_FLAG_FOLDER: u32 = 0x0000_0001;
pub const ITEM_FLAG_DRIVE: u32 = 0x0000_0002;

// QUERY2 requestFlags 掩码（顺序即 LIST2 字段序列化顺序）
pub const REQ_FILE_NAME: u32 = 0x0000_0001;
pub const REQ_PATH: u32 = 0x0000_0002;
pub const REQ_FULL_PATH_AND_FILE_NAME: u32 = 0x0000_0004;
pub const REQ_EXTENSION: u32 = 0x0000_0008;
pub const REQ_SIZE: u32 = 0x0000_0010;
pub const REQ_DATE_CREATED: u32 = 0x0000_0020;
pub const REQ_DATE_MODIFIED: u32 = 0x0000_0040;
pub const REQ_DATE_ACCESSED: u32 = 0x0000_0080;
pub const REQ_ATTRIBUTES: u32 = 0x0000_0100;
pub const REQ_FILE_LIST_FILE_NAME: u32 = 0x0000_0200;
pub const REQ_RUN_COUNT: u32 = 0x0000_0400;
pub const REQ_DATE_RUN: u32 = 0x0000_0800;
pub const REQ_DATE_RECENTLY_CHANGED: u32 = 0x0000_1000;
pub const REQ_HIGHLIGHTED_FILE_NAME: u32 = 0x0000_2000;
pub const REQ_HIGHLIGHTED_PATH: u32 = 0x0000_4000;
pub const REQ_HIGHLIGHTED_FULL_PATH: u32 = 0x0000_8000;

// sortType 枚举
pub const SORT_NAME_ASC: u32 = 1;
pub const SORT_NAME_DESC: u32 = 2;
pub const SORT_PATH_ASC: u32 = 3;
pub const SORT_PATH_DESC: u32 = 4;
pub const SORT_SIZE_ASC: u32 = 5;
pub const SORT_SIZE_DESC: u32 = 6;
pub const SORT_EXTENSION_ASC: u32 = 7;
pub const SORT_EXTENSION_DESC: u32 = 8;
pub const SORT_TYPE_NAME_ASC: u32 = 9;
pub const SORT_TYPE_NAME_DESC: u32 = 10;
pub const SORT_DATE_CREATED_ASC: u32 = 11;
pub const SORT_DATE_CREATED_DESC: u32 = 12;
pub const SORT_DATE_MODIFIED_ASC: u32 = 13;
pub const SORT_DATE_MODIFIED_DESC: u32 = 14;
pub const SORT_DATE_ACCESSED_ASC: u32 = 15;
pub const SORT_DATE_ACCESSED_DESC: u32 = 16;

pub const MAX_SAFE_RESULTS_PER_QUERY: usize = 10_000;
pub const REPLY_TIMEOUT_MS: u32 = 10_000;

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawQuery1Header {
    pub reply_hwnd: u32,
    pub reply_copy_data_message: u32,
    pub search_flags: u32,
    pub offset: u32,
    pub max_results: u32,
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawQuery2Header {
    pub reply_hwnd: u32,
    pub reply_copy_data_message: u32,
    pub search_flags: u32,
    pub offset: u32,
    pub max_results: u32,
    pub request_flags: u32,
    pub sort_type: u32,
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawList1Header {
    pub totfolders: u32,
    pub totfiles: u32,
    pub totitems: u32,
    pub numfolders: u32,
    pub numfiles: u32,
    pub numitems: u32,
    pub offset: u32,
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawItem1 {
    pub flags: u32,
    pub filename_offset: u32,
    pub path_offset: u32,
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawList2Header {
    pub totitems: u32,
    pub numitems: u32,
    pub offset: u32,
    pub request_flags: u32,
    pub sort_type: u32,
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct RawItem2 {
    pub flags: u32,
    pub data_offset: u32,
}

const _: () = assert!(std::mem::size_of::<RawQuery1Header>() == 20);
const _: () = assert!(std::mem::size_of::<RawQuery2Header>() == 28);
const _: () = assert!(std::mem::size_of::<RawList1Header>() == 28);
const _: () = assert!(std::mem::size_of::<RawItem1>() == 12);
const _: () = assert!(std::mem::size_of::<RawList2Header>() == 20);
const _: () = assert!(std::mem::size_of::<RawItem2>() == 8);

/// 解析后的 Everything 1.4 IPC 请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EverythingIpcQuery {
    pub is_version2: bool,
    pub is_unicode: bool,
    pub reply_hwnd_raw: u32,
    pub reply_copy_data_message: u32,
    pub search_flags: u32,
    pub offset: u32,
    pub max_results: u32,
    pub request_flags: u32,
    pub sort_type: u32,
    pub search_string: String,
}

/// 返回给第三方客户端的单条检索结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EverythingIpcResultItem {
    pub file_name: String,
    pub path: String,
    pub full_path: String,
    pub is_directory: bool,
    pub file_size: u64,
    pub date_created: u64,
    pub date_modified: u64,
    pub date_accessed: u64,
    pub file_attributes: u32,
}

/// 查询回调响应载荷。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EverythingIpcQueryReply {
    pub total_folders: u32,
    pub total_files: u32,
    pub total_items: u32,
    pub items: Vec<EverythingIpcResultItem>,
}

/// 桥接器运行状态快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EverythingIpcStatus {
    pub enabled: bool,
    pub active: bool,
    pub conflict_with_native_everything: bool,
    pub handled_queries: u64,
}

pub type QueryHandler = Arc<dyn Fn(&EverythingIpcQuery) -> EverythingIpcQueryReply + Send + Sync>;
pub type AdminProbeHandler = Arc<dyn Fn() -> bool + Send + Sync>;

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let s = buf.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn decode_utf16_nul(bytes: &[u8]) -> String {
    let mut u16s = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if code == 0 {
            break;
        }
        u16s.push(code);
    }
    String::from_utf16_lossy(&u16s)
}

fn decode_ansi_nul(bytes: &[u8]) -> String {
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..len];
    if slice.is_empty() {
        return String::new();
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
        if let Ok(src_len) = i32::try_from(slice.len()) {
            let needed = unsafe {
                MultiByteToWideChar(
                    CP_ACP_CODE,
                    0,
                    slice.as_ptr(),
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
                        slice.as_ptr(),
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
    }
    String::from_utf8_lossy(slice).into_owned()
}

fn encode_ansi_bytes(s: &str) -> Vec<u8> {
    if s.is_empty() {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn WideCharToMultiByte(
                code_page: u32,
                dw_flags: u32,
                lp_wide_char_str: *const u16,
                cch_wide_char: i32,
                lp_multi_byte_str: *mut u8,
                cb_multi_byte: i32,
                lp_default_char: *const u8,
                lp_used_default_char: *mut i32,
            ) -> i32;
        }
        const CP_ACP_CODE: u32 = 0;
        let wide: Vec<u16> = s.encode_utf16().collect();
        if let Ok(src_len) = i32::try_from(wide.len())
            && src_len > 0
        {
            let needed = unsafe {
                WideCharToMultiByte(
                    CP_ACP_CODE,
                    0,
                    wide.as_ptr(),
                    src_len,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                )
            };
            if needed > 0 {
                let mut out = vec![0u8; needed as usize];
                let written = unsafe {
                    WideCharToMultiByte(
                        CP_ACP_CODE,
                        0,
                        wide.as_ptr(),
                        src_len,
                        out.as_mut_ptr(),
                        needed,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                    )
                };
                if written > 0 {
                    out.truncate(written as usize);
                    return out;
                }
            }
        }
    }
    s.as_bytes().to_vec()
}

fn append_wide_nul(buf: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
}

fn append_ansi_nul(buf: &mut Vec<u8>, s: &str) {
    let a = encode_ansi_bytes(s);
    buf.extend_from_slice(&a);
    buf.push(0);
}

fn append_counted_string(buf: &mut Vec<u8>, s: &str, unicode: bool) {
    if unicode {
        let units: Vec<u16> = s.encode_utf16().collect();
        buf.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
    } else {
        let b = encode_ansi_bytes(s);
        buf.extend_from_slice(&(b.len() as u32).to_le_bytes());
        buf.extend_from_slice(&b);
        buf.push(0);
    }
}

/// 拆分完整路径为 `(parent_dir, file_name)`（保留盘符根目录尾随反斜杠 `C:\`）。
pub fn split_full_path(full_path: &str) -> (String, String) {
    if full_path.is_empty() {
        return (String::new(), String::new());
    }
    let Some(pos) = full_path.rfind(['\\', '/']) else {
        return (String::new(), full_path.to_string());
    };
    let file_name = full_path[pos + 1..].to_string();
    let mut parent = full_path[..pos].to_string();
    let pb = parent.as_bytes();
    if pb.len() == 2 && pb[0].is_ascii_alphabetic() && pb[1] == b':' {
        parent.push('\\');
    }
    (parent, file_name)
}

fn extract_extension_without_dot(file_name: &str, is_directory: bool) -> &str {
    if is_directory || file_name.is_empty() {
        return "";
    }
    match file_name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < file_name.len() => &file_name[dot + 1..],
        _ => "",
    }
}

/// 解析外部 `WM_COPYDATA` 载荷 (`QUERY1`/`QUERY2` `A/W`)。
pub fn parse_copydata_query(dw_data: usize, raw: &[u8]) -> Option<EverythingIpcQuery> {
    match dw_data {
        COPYDATA_QUERY_A | COPYDATA_QUERY_W => {
            if raw.len() < 20 {
                return None;
            }
            let is_unicode = dw_data == COPYDATA_QUERY_W;
            let tail = &raw[20..];
            let search_string = if is_unicode {
                decode_utf16_nul(tail)
            } else {
                decode_ansi_nul(tail)
            };
            Some(EverythingIpcQuery {
                is_version2: false,
                is_unicode,
                reply_hwnd_raw: read_u32_le(raw, 0)?,
                reply_copy_data_message: read_u32_le(raw, 4)?,
                search_flags: read_u32_le(raw, 8)?,
                offset: read_u32_le(raw, 12)?,
                max_results: read_u32_le(raw, 16)?,
                request_flags: REQ_FILE_NAME | REQ_PATH,
                sort_type: SORT_NAME_ASC,
                search_string,
            })
        }
        COPYDATA_QUERY2_A | COPYDATA_QUERY2_W => {
            if raw.len() < 28 {
                return None;
            }
            let is_unicode = dw_data == COPYDATA_QUERY2_W;
            let tail = &raw[28..];
            let search_string = if is_unicode {
                decode_utf16_nul(tail)
            } else {
                decode_ansi_nul(tail)
            };
            Some(EverythingIpcQuery {
                is_version2: true,
                is_unicode,
                reply_hwnd_raw: read_u32_le(raw, 0)?,
                reply_copy_data_message: read_u32_le(raw, 4)?,
                search_flags: read_u32_le(raw, 8)?,
                offset: read_u32_le(raw, 12)?,
                max_results: read_u32_le(raw, 16)?,
                request_flags: read_u32_le(raw, 20)?,
                sort_type: read_u32_le(raw, 24)?,
                search_string,
            })
        }
        _ => None,
    }
}

/// 按 Everything SDK `sortType` 对结果进行排序（文件夹优先）。
pub fn sort_result_items(items: &mut [EverythingIpcResultItem], sort_type: u32) {
    items.sort_by(|a, b| {
        if a.is_directory != b.is_directory {
            return b.is_directory.cmp(&a.is_directory);
        }
        let cmp = match sort_type {
            SORT_NAME_ASC | SORT_NAME_DESC => a
                .file_name
                .to_ascii_lowercase()
                .cmp(&b.file_name.to_ascii_lowercase()),
            SORT_PATH_ASC | SORT_PATH_DESC => {
                a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase())
            }
            SORT_SIZE_ASC | SORT_SIZE_DESC => a.file_size.cmp(&b.file_size),
            SORT_EXTENSION_ASC | SORT_EXTENSION_DESC => {
                let ea = extract_extension_without_dot(&a.file_name, a.is_directory)
                    .to_ascii_lowercase();
                let eb = extract_extension_without_dot(&b.file_name, b.is_directory)
                    .to_ascii_lowercase();
                ea.cmp(&eb)
            }
            SORT_DATE_CREATED_ASC | SORT_DATE_CREATED_DESC => a.date_created.cmp(&b.date_created),
            SORT_DATE_MODIFIED_ASC | SORT_DATE_MODIFIED_DESC => {
                a.date_modified.cmp(&b.date_modified)
            }
            SORT_DATE_ACCESSED_ASC | SORT_DATE_ACCESSED_DESC => {
                a.date_accessed.cmp(&b.date_accessed)
            }
            _ => a
                .file_name
                .to_ascii_lowercase()
                .cmp(&b.file_name.to_ascii_lowercase()),
        };
        let desc = matches!(
            sort_type,
            SORT_NAME_DESC
                | SORT_PATH_DESC
                | SORT_SIZE_DESC
                | SORT_EXTENSION_DESC
                | SORT_TYPE_NAME_DESC
                | SORT_DATE_CREATED_DESC
                | SORT_DATE_MODIFIED_DESC
                | SORT_DATE_ACCESSED_DESC
        );
        if desc { cmp.reverse() } else { cmp }
    });
}

/// 序列化 `EVERYTHING_IPC_LIST1` (28B 头 + `RawItem1` 12B 表 + 字符串表)。
pub fn serialize_list1_response(
    query: &EverythingIpcQuery,
    reply: &EverythingIpcQueryReply,
) -> Vec<u8> {
    let num_items = reply.items.len() as u32;
    let mut num_folders = 0u32;
    let mut num_files = 0u32;
    for item in &reply.items {
        if item.is_directory {
            num_folders += 1;
        } else {
            num_files += 1;
        }
    }

    let table_end = 28usize + (num_items as usize) * 12;
    let mut buf = vec![0u8; table_end];
    buf[0..4].copy_from_slice(&reply.total_folders.to_le_bytes());
    buf[4..8].copy_from_slice(&reply.total_files.to_le_bytes());
    buf[8..12].copy_from_slice(&reply.total_items.to_le_bytes());
    buf[12..16].copy_from_slice(&num_folders.to_le_bytes());
    buf[16..20].copy_from_slice(&num_files.to_le_bytes());
    buf[20..24].copy_from_slice(&num_items.to_le_bytes());
    buf[24..28].copy_from_slice(&query.offset.to_le_bytes());

    for (i, item) in reply.items.iter().enumerate() {
        let (mut path, mut name) = (item.path.clone(), item.file_name.clone());
        if (path.is_empty() || name.is_empty()) && !item.full_path.is_empty() {
            let (p, n) = split_full_path(&item.full_path);
            if path.is_empty() {
                path = p;
            }
            if name.is_empty() {
                name = n;
            }
        }
        let flags = if item.is_directory { ITEM_FLAG_FOLDER } else { 0 };
        let fn_off = buf.len() as u32;
        if query.is_unicode {
            append_wide_nul(&mut buf, &name);
        } else {
            append_ansi_nul(&mut buf, &name);
        }
        let path_off = buf.len() as u32;
        if query.is_unicode {
            append_wide_nul(&mut buf, &path);
        } else {
            append_ansi_nul(&mut buf, &path);
        }

        let slot = 28 + i * 12;
        buf[slot..slot + 4].copy_from_slice(&flags.to_le_bytes());
        buf[slot + 4..slot + 8].copy_from_slice(&fn_off.to_le_bytes());
        buf[slot + 8..slot + 12].copy_from_slice(&path_off.to_le_bytes());
    }
    buf
}

/// 序列化 `EVERYTHING_IPC_LIST2` (`RawList2Header` 20B + `RawItem2` 8B 表 + 按位升序请求字段)。
pub fn serialize_list2_response(
    query: &EverythingIpcQuery,
    reply: &EverythingIpcQueryReply,
) -> Vec<u8> {
    let num_items = reply.items.len() as u32;
    let rf = query.request_flags;
    let table_end = 20usize + (num_items as usize) * 8;
    let mut buf = vec![0u8; table_end];

    buf[0..4].copy_from_slice(&reply.total_items.to_le_bytes());
    buf[4..8].copy_from_slice(&num_items.to_le_bytes());
    buf[8..12].copy_from_slice(&query.offset.to_le_bytes());
    buf[12..16].copy_from_slice(&rf.to_le_bytes());
    buf[16..20].copy_from_slice(&query.sort_type.to_le_bytes());

    for (i, item) in reply.items.iter().enumerate() {
        let (mut path, mut name) = (item.path.clone(), item.file_name.clone());
        let mut full = item.full_path.clone();
        if (path.is_empty() || name.is_empty()) && !full.is_empty() {
            let (p, n) = split_full_path(&full);
            if path.is_empty() {
                path = p;
            }
            if name.is_empty() {
                name = n;
            }
        } else if full.is_empty() {
            full = if !path.is_empty() && !path.ends_with('\\') {
                format!("{path}\\{name}")
            } else {
                format!("{path}{name}")
            };
        }

        let flags = if item.is_directory { ITEM_FLAG_FOLDER } else { 0 };
        let data_off = buf.len() as u32;

        if (rf & REQ_FILE_NAME) != 0 {
            append_counted_string(&mut buf, &name, query.is_unicode);
        }
        if (rf & REQ_PATH) != 0 {
            append_counted_string(&mut buf, &path, query.is_unicode);
        }
        if (rf & REQ_FULL_PATH_AND_FILE_NAME) != 0 {
            append_counted_string(&mut buf, &full, query.is_unicode);
        }
        if (rf & REQ_EXTENSION) != 0 {
            append_counted_string(
                &mut buf,
                extract_extension_without_dot(&name, item.is_directory),
                query.is_unicode,
            );
        }
        if (rf & REQ_SIZE) != 0 {
            let sz = if item.is_directory { u64::MAX } else { item.file_size };
            buf.extend_from_slice(&sz.to_le_bytes());
        }
        if (rf & REQ_DATE_CREATED) != 0 {
            buf.extend_from_slice(&item.date_created.to_le_bytes());
        }
        if (rf & REQ_DATE_MODIFIED) != 0 {
            buf.extend_from_slice(&item.date_modified.to_le_bytes());
        }
        if (rf & REQ_DATE_ACCESSED) != 0 {
            buf.extend_from_slice(&item.date_accessed.to_le_bytes());
        }
        if (rf & REQ_ATTRIBUTES) != 0 {
            let attr = if item.file_attributes != 0 {
                item.file_attributes
            } else if item.is_directory {
                0x10
            } else {
                0x80
            };
            buf.extend_from_slice(&attr.to_le_bytes());
        }
        if (rf & REQ_FILE_LIST_FILE_NAME) != 0 {
            append_counted_string(&mut buf, "", query.is_unicode);
        }
        if (rf & REQ_RUN_COUNT) != 0 {
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        if (rf & REQ_DATE_RUN) != 0 {
            buf.extend_from_slice(&0u64.to_le_bytes());
        }
        if (rf & REQ_DATE_RECENTLY_CHANGED) != 0 {
            buf.extend_from_slice(&item.date_modified.to_le_bytes());
        }
        if (rf & REQ_HIGHLIGHTED_FILE_NAME) != 0 {
            append_counted_string(&mut buf, &name, query.is_unicode);
        }
        if (rf & REQ_HIGHLIGHTED_PATH) != 0 {
            append_counted_string(&mut buf, &path, query.is_unicode);
        }
        if (rf & REQ_HIGHLIGHTED_FULL_PATH) != 0 {
            append_counted_string(&mut buf, &full, query.is_unicode);
        }

        let slot = 20 + i * 8;
        buf[slot..slot + 4].copy_from_slice(&flags.to_le_bytes());
        buf[slot + 4..slot + 8].copy_from_slice(&data_off.to_le_bytes());
    }
    buf
}

/// 将外部 Everything 1.4 IPC 查询归一化为 Tools3000 查询参数。
pub fn translate_external_query(query: &EverythingIpcQuery) -> crate::catalog::TranslatedEverythingQuery {
    translate_external_everything_query(&query.search_string, query.search_flags)
}

struct BridgeSharedState {
    query_handler: Option<QueryHandler>,
    admin_probe: Option<AdminProbeHandler>,
    handled_queries: AtomicU64,
    active: AtomicBool,
    hwnd_raw: Mutex<isize>,
}

/// 服务端 Everything 1.4 IPC 兼容宿主桥接器。
pub struct EverythingIpcBridge {
    ctrl_lock: Mutex<()>,
    shared: Arc<BridgeSharedState>,
    enabled: AtomicBool,
    conflict_with_native: AtomicBool,
    thread_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Default for EverythingIpcBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl EverythingIpcBridge {
    pub fn new() -> Self {
        Self {
            ctrl_lock: Mutex::new(()),
            shared: Arc::new(BridgeSharedState {
                query_handler: None,
                admin_probe: None,
                handled_queries: AtomicU64::new(0),
                active: AtomicBool::new(false),
                hwnd_raw: Mutex::new(0),
            }),
            enabled: AtomicBool::new(false),
            conflict_with_native: AtomicBool::new(false),
            thread_handle: Mutex::new(None),
        }
    }

    /// 检查系统中是否存在非本进程的原生 Everything 窗口。
    pub fn is_external_everything_running(window_class: Option<&str>) -> bool {
        let cls = resolve_window_class(window_class);
        #[cfg(windows)]
        {
            win_host::is_external_window_present(&cls)
        }
        #[cfg(not(windows))]
        {
            let _ = cls;
            false
        }
    }

    pub fn status(&self) -> EverythingIpcStatus {
        EverythingIpcStatus {
            enabled: self.enabled.load(Ordering::Acquire),
            active: self.shared.active.load(Ordering::Acquire),
            conflict_with_native_everything: self.conflict_with_native.load(Ordering::Acquire),
            handled_queries: self.shared.handled_queries.load(Ordering::Acquire),
        }
    }

    pub fn hwnd(&self) -> isize {
        *self.shared.hwnd_raw.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 启动兼容桥接消息线程（严格遵循 `DEMAND_START`：仅建隐藏窗，绝不唤醒搜索服务）。
    pub fn start(
        &mut self,
        query_handler: QueryHandler,
        admin_probe: Option<AdminProbeHandler>,
        custom_window_class: Option<&str>,
    ) -> bool {
        let _guard = self.ctrl_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_locked();

        let class_name = resolve_window_class(custom_window_class);
        self.enabled.store(true, Ordering::Release);

        if Self::is_external_everything_running(Some(&class_name)) {
            self.conflict_with_native.store(true, Ordering::Release);
            self.shared.active.store(false, Ordering::Release);
            return false;
        }
        self.conflict_with_native.store(false, Ordering::Release);

        let shared = Arc::new(BridgeSharedState {
            query_handler: Some(query_handler),
            admin_probe,
            handled_queries: AtomicU64::new(0),
            active: AtomicBool::new(false),
            hwnd_raw: Mutex::new(0),
        });
        self.shared = Arc::clone(&shared);

        #[cfg(windows)]
        {
            let (tx, rx) = std::sync::mpsc::channel::<bool>();
            let cls_clone = class_name.clone();
            let shared_clone = Arc::clone(&shared);
            let Ok(handle) = std::thread::Builder::new()
                .name("t3k-everything-ipc".to_string())
                .spawn(move || {
                    win_host::run_message_loop(cls_clone, shared_clone, tx);
                })
            else {
                return false;
            };
            *self.thread_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            let ok = rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or(false);
            if !ok {
                self.stop_locked();
            }
            ok
        }
        #[cfg(not(windows))]
        {
            let _ = class_name;
            false
        }
    }

    /// 停止兼容桥接并销毁隐藏窗口。
    pub fn stop(&self) {
        let _guard = self.ctrl_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_locked();
        self.enabled.store(false, Ordering::Release);
    }

    fn stop_locked(&self) {
        let hwnd_val = *self.shared.hwnd_raw.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(windows)]
        if hwnd_val != 0 {
            win_host::post_close_window(hwnd_val);
        }
        #[cfg(not(windows))]
        let _ = hwnd_val;

        if let Some(handle) = self
            .thread_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
        self.shared.active.store(false, Ordering::Release);
        *self.shared.hwnd_raw.lock().unwrap_or_else(|e| e.into_inner()) = 0;
    }
}

impl Drop for EverythingIpcBridge {
    fn drop(&mut self) {
        self.stop();
    }
}

fn resolve_window_class(custom_override: Option<&str>) -> String {
    if let Some(s) = custom_override.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    if let Ok(env_cls) = std::env::var(ENV_EVERYTHING_IPC_CLASS_OVERRIDE) {
        let t = env_cls.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    DEFAULT_EVERYTHING_WINDOW_CLASS.to_string()
}

fn handle_wm_user(wparam: usize, lparam: isize, shared: &BridgeSharedState) -> isize {
    match wparam {
        IPC_CMD_GET_MAJOR_VERSION => COMPAT_MAJOR_VERSION,
        IPC_CMD_GET_MINOR_VERSION => COMPAT_MINOR_VERSION,
        IPC_CMD_GET_REVISION => COMPAT_REVISION,
        IPC_CMD_GET_BUILD_NUMBER => COMPAT_BUILD_NUMBER,
        IPC_CMD_GET_TARGET_MACHINE => {
            #[cfg(target_arch = "aarch64")]
            {
                4
            }
            #[cfg(target_arch = "x86_64")]
            {
                2
            }
            #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
            {
                1
            }
        }
        IPC_CMD_IS_DB_LOADED => 1,
        IPC_CMD_IS_DB_BUSY => 0,
        IPC_CMD_IS_ADMIN => {
            if let Some(ref probe) = shared.admin_probe
                && probe()
            {
                1
            } else {
                0
            }
        }
        IPC_CMD_IS_APPDATA => 1,
        IPC_CMD_IS_FAST_SORT
        | IPC_CMD_IS_FAST_PATH_SORT
        | IPC_CMD_IS_FAST_SIZE_SORT
        | IPC_CMD_IS_FAST_EXTENSION_SORT
        | IPC_CMD_IS_FAST_DATE_CREATED_SORT
        | IPC_CMD_IS_FAST_DATE_MODIFIED_SORT
        | IPC_CMD_IS_FAST_DATE_ACCESSED_SORT => 1,
        IPC_CMD_IS_FILE_INFO_INDEXED => match lparam {
            IPC_FILE_INFO_FILE_SIZE
            | IPC_FILE_INFO_DATE_CREATED
            | IPC_FILE_INFO_DATE_MODIFIED
            | IPC_FILE_INFO_DATE_ACCESSED
            | IPC_FILE_INFO_ATTRIBUTES => 1,
            IPC_FILE_INFO_FOLDER_SIZE => 0,
            _ => 0,
        },
        _ => 0,
    }
}

#[cfg(windows)]
mod win_host {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::Sender;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        FindWindowW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId,
        IsWindow, MSG, PostMessageW, PostQuitMessage, SMTO_ABORTIFHUNG, SMTO_NORMAL,
        SendMessageTimeoutW, SetWindowLongPtrW, TranslateMessage, UnregisterClassW, WM_CLOSE,
        WM_COPYDATA, WM_CREATE, WM_DESTROY, WM_USER, WNDPROC, WS_POPUP,
    };
    use windows::core::PCWSTR;

    #[repr(C)]
    struct RawWndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: WNDPROC,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(lpwcx: *const RawWndClassExW) -> u16;
        fn ChangeWindowMessageFilterEx(
            hwnd: HWND,
            message: u32,
            action: u32,
            p_change_filter_struct: *mut c_void,
        ) -> i32;
    }

    const MSGFLT_ALLOW: u32 = 1;

    use super::{
        BridgeSharedState, EVERYTHING_WINDOW_TITLE, MAX_SAFE_RESULTS_PER_QUERY, REPLY_TIMEOUT_MS,
        handle_wm_user, parse_copydata_query, serialize_list1_response, serialize_list2_response,
        sort_result_items,
    };

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_external_window_present(class_name: &str) -> bool {
        let cls_w = to_wide_null(class_name);
        let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR(cls_w.as_ptr()), PCWSTR::null()) }) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid != 0 && pid != unsafe { GetCurrentProcessId() }
    }

    pub fn post_close_window(hwnd_raw: isize) {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }

    struct WindowContext {
        shared: Arc<BridgeSharedState>,
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ctx_ptr = unsafe { (*cs).lpCreateParams } as isize;
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr) };
            }
            return LRESULT(0);
        }

        let ctx_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowContext;
        if ctx_ptr.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let ctx = unsafe { &*ctx_ptr };

        match msg {
            WM_USER => LRESULT(handle_wm_user(wparam.0, lparam.0, &ctx.shared)),
            WM_COPYDATA => handle_copydata(hwnd, lparam, &ctx.shared),
            WM_CLOSE => {
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn handle_copydata(hwnd: HWND, lparam: LPARAM, shared: &BridgeSharedState) -> LRESULT {
        let cds_ptr = lparam.0 as *const COPYDATASTRUCT;
        if cds_ptr.is_null() {
            return LRESULT(0);
        }
        let cds = unsafe { &*cds_ptr };
        if cds.lpData.is_null() || cds.cbData == 0 || cds.cbData > 64 * 1024 {
            return LRESULT(0);
        }
        let raw = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
        let Some(query) = parse_copydata_query(cds.dwData, raw) else {
            return LRESULT(0);
        };
        let Some(ref handler) = shared.query_handler else {
            return LRESULT(0);
        };

        let mut reply = handler(&query);
        sort_result_items(&mut reply.items, query.sort_type);

        let total_all = if reply.total_items > 0 {
            reply.total_items
        } else {
            reply.items.len() as u32
        };
        if reply.total_folders == 0 && reply.total_files == 0 && !reply.items.is_empty() {
            for item in &reply.items {
                if item.is_directory {
                    reply.total_folders += 1;
                } else {
                    reply.total_files += 1;
                }
            }
        }
        reply.total_items = total_all;

        let off = query.offset as usize;
        if off >= reply.items.len() {
            reply.items.clear();
        } else {
            if off > 0 {
                reply.items.drain(..off);
            }
            let limit = if query.max_results == 0 || query.max_results == u32::MAX {
                MAX_SAFE_RESULTS_PER_QUERY
            } else {
                (query.max_results as usize).min(MAX_SAFE_RESULTS_PER_QUERY)
            };
            if reply.items.len() > limit {
                reply.items.truncate(limit);
            }
        }

        let payload = if query.is_version2 {
            serialize_list2_response(&query, &reply)
        } else {
            serialize_list1_response(&query, &reply)
        };

        let target_hwnd = HWND(query.reply_hwnd_raw as usize as *mut c_void);
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)) }.as_bool() {
            return LRESULT(0);
        }

        let reply_cds = COPYDATASTRUCT {
            dwData: query.reply_copy_data_message as usize,
            cbData: payload.len() as u32,
            lpData: payload.as_ptr() as *mut c_void,
        };
        let mut send_res = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                target_hwnd,
                WM_COPYDATA,
                WPARAM(hwnd.0 as usize),
                LPARAM(&reply_cds as *const COPYDATASTRUCT as isize),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                REPLY_TIMEOUT_MS,
                Some(&mut send_res),
            )
        };
        shared.handled_queries.fetch_add(1, Ordering::AcqRel);
        if ok.0 != 0 { LRESULT(1) } else { LRESULT(0) }
    }

    pub fn run_message_loop(
        class_name: String,
        shared: Arc<BridgeSharedState>,
        ready_tx: Sender<bool>,
    ) {
        let cls_w = to_wide_null(&class_name);
        let title_w = to_wide_null(EVERYTHING_WINDOW_TITLE);
        let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();

        let wc = RawWndClassExW {
            cb_size: std::mem::size_of::<RawWndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst.0,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls_w.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let _ = ready_tx.send(false);
            return;
        }

        let ctx = Box::new(WindowContext {
            shared: Arc::clone(&shared),
        });
        let ctx_ptr = Box::into_raw(ctx);

        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                Some(ctx_ptr as *const c_void),
            )
        };

        let Ok(hwnd) = hwnd else {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
                let _ = UnregisterClassW(PCWSTR(cls_w.as_ptr()), Some(hinst.into()));
            }
            let _ = ready_tx.send(false);
            return;
        };

        // 允许高权限进程客户端向 Medium-IL 桥接窗发送 WM_COPYDATA / WM_USER 查询（解除 UIPI 拦截）
        unsafe {
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_USER, MSGFLT_ALLOW, std::ptr::null_mut());
        }

        *shared.hwnd_raw.lock().unwrap_or_else(|e| e.into_inner()) = hwnd.0 as isize;
        shared.active.store(true, Ordering::Release);
        let _ = ready_tx.send(true);

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }

        shared.active.store(false, Ordering::Release);
        *shared.hwnd_raw.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        unsafe {
            drop(Box::from_raw(ctx_ptr));
            let _ = UnregisterClassW(PCWSTR(cls_w.as_ptr()), Some(hinst.into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn binary_query2_and_list2_roundtrip_matches_everything_sdk_layout() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // replyHwnd
        raw.extend_from_slice(&77u32.to_le_bytes()); // replyCopyDataMessage
        raw.extend_from_slice(&(FLAG_MATCH_CASE | FLAG_MATCH_PATH).to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes()); // offset
        raw.extend_from_slice(&50u32.to_le_bytes()); // maxResults
        raw.extend_from_slice(&(REQ_FILE_NAME | REQ_PATH | REQ_SIZE | REQ_ATTRIBUTES).to_le_bytes());
        raw.extend_from_slice(&SORT_NAME_ASC.to_le_bytes());
        for u in "Tools3000.rs".encode_utf16().chain(std::iter::once(0)) {
            raw.extend_from_slice(&u.to_le_bytes());
        }

        let q = parse_copydata_query(COPYDATA_QUERY2_W, &raw).expect("parse QUERY2W");
        assert!(q.is_version2 && q.is_unicode);
        assert_eq!(q.search_string, "Tools3000.rs");
        assert_eq!(q.max_results, 50);

        let reply = EverythingIpcQueryReply {
            total_folders: 0,
            total_files: 1,
            total_items: 1,
            items: vec![EverythingIpcResultItem {
                file_name: "Tools3000.rs".to_string(),
                path: r"C:\repo\src".to_string(),
                full_path: r"C:\repo\src\Tools3000.rs".to_string(),
                is_directory: false,
                file_size: 4096,
                file_attributes: 0x20,
                ..Default::default()
            }],
        };

        let list2 = serialize_list2_response(&q, &reply);
        assert_eq!(u32::from_le_bytes(list2[0..4].try_into().unwrap()), 1); // totitems
        assert_eq!(u32::from_le_bytes(list2[4..8].try_into().unwrap()), 1); // numitems
        let item_flags = u32::from_le_bytes(list2[20..24].try_into().unwrap());
        let data_off = u32::from_le_bytes(list2[24..28].try_into().unwrap()) as usize;
        assert_eq!(item_flags, 0);
        assert_eq!(data_off, 28);

        // 读取 REQ_FILE_NAME 长度与 UTF-16LE 内容
        let name_len = u32::from_le_bytes(list2[data_off..data_off + 4].try_into().unwrap()) as usize;
        assert_eq!(name_len, "Tools3000.rs".encode_utf16().count());
    }

    #[test]
    fn ansi_query_and_list_roundtrip_uses_cp_acp_for_non_ascii() {
        // 使用拉丁扩展/中文字符测试 encode_ansi_bytes -> decode_ansi_nul 往返一致性（0 UTF-8 错位）
        let sample = "café_文件_demo.txt";
        let ansi = encode_ansi_bytes(sample);
        assert!(!ansi.is_empty());

        let mut q1_raw = Vec::new();
        q1_raw.extend_from_slice(&0x100u32.to_le_bytes());
        q1_raw.extend_from_slice(&1u32.to_le_bytes());
        q1_raw.extend_from_slice(&0u32.to_le_bytes());
        q1_raw.extend_from_slice(&0u32.to_le_bytes());
        q1_raw.extend_from_slice(&10u32.to_le_bytes());
        q1_raw.extend_from_slice(&ansi);
        q1_raw.push(0);

        let q1 = parse_copydata_query(COPYDATA_QUERY_A, &q1_raw).expect("parse QUERY1A");
        assert!(!q1.is_unicode && !q1.is_version2);
        let decoded_expected = decode_ansi_nul(&ansi);
        assert_eq!(q1.search_string, decoded_expected);

        let reply = EverythingIpcQueryReply {
            total_folders: 0,
            total_files: 1,
            total_items: 1,
            items: vec![EverythingIpcResultItem {
                file_name: decoded_expected.clone(),
                path: r"D:\Docs".to_string(),
                full_path: format!(r"D:\Docs\{decoded_expected}"),
                is_directory: false,
                file_size: 42,
                ..Default::default()
            }],
        };
        let list1 = serialize_list1_response(&q1, &reply);
        let fn_off = u32::from_le_bytes(list1[32..36].try_into().unwrap()) as usize;
        assert_eq!(decode_ansi_nul(&list1[fn_off..]), decoded_expected);
    }

    #[cfg(windows)]
    #[test]
    fn host_bridge_answers_wm_user_without_waking_handler_and_yields_on_conflict() {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::DataExchange::COPYDATASTRUCT;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW,
            SMTO_ABORTIFHUNG, SendMessageTimeoutW, UnregisterClassW, WM_COPYDATA, WM_USER,
            WNDPROC, WS_POPUP,
        };
        use windows::core::PCWSTR;

        #[repr(C)]
        struct RawTestWndClassExW {
            cb_size: u32,
            style: u32,
            lpfn_wnd_proc: WNDPROC,
            cb_cls_extra: i32,
            cb_wnd_extra: i32,
            h_instance: *mut c_void,
            h_icon: *mut c_void,
            h_cursor: *mut c_void,
            hbr_background: *mut c_void,
            lpsz_menu_name: *const u16,
            lpsz_class_name: *const u16,
            h_icon_sm: *mut c_void,
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            #[link_name = "RegisterClassExW"]
            fn register_test_class_ex_w(lpwcx: *const RawTestWndClassExW) -> u16;
        }

        let cls = format!("T3K_EV_TEST_{}", std::process::id());
        let query_calls = Arc::new(AtomicUsize::new(0));
        let qc = Arc::clone(&query_calls);

        let mut bridge = EverythingIpcBridge::new();
        let started = bridge.start(
            Arc::new(move |q| {
                qc.fetch_add(1, Ordering::AcqRel);
                EverythingIpcQueryReply {
                    total_folders: 0,
                    total_files: 1,
                    total_items: 1,
                    items: vec![EverythingIpcResultItem {
                        file_name: format!("hit_{}.txt", q.search_string),
                        path: r"D:\Work".to_string(),
                        full_path: format!(r"D:\Work\hit_{}.txt", q.search_string),
                        is_directory: false,
                        file_size: 128,
                        ..Default::default()
                    }],
                }
            }),
            Some(Arc::new(|| false)),
            Some(&cls),
        );
        assert!(started);
        assert!(bridge.status().active);
        let hwnd = HWND(bridge.hwnd() as *mut c_void);

        // 1. WM_USER 探活绝不触发 query_handler (严守 DEMAND_START)
        let mut major = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_USER,
                WPARAM(IPC_CMD_GET_MAJOR_VERSION),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                2000,
                Some(&mut major),
            )
        };
        assert_eq!(major as isize, COMPAT_MAJOR_VERSION);

        let mut db_loaded = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_USER,
                WPARAM(IPC_CMD_IS_DB_LOADED),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                2000,
                Some(&mut db_loaded),
            )
        };
        assert_eq!(db_loaded, 1);
        assert_eq!(query_calls.load(Ordering::Acquire), 0);

        // 2. 创建客户端接收窗发送 WM_COPYDATA QUERY2W -> 验证 LIST2 回包
        static RECEIVED_TOT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        unsafe extern "system" fn client_proc(
            h: HWND,
            m: u32,
            w: WPARAM,
            l: LPARAM,
        ) -> LRESULT {
            if m == WM_COPYDATA {
                let cds = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
                if cds.cbData >= 20 {
                    let slice = unsafe {
                        std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                    };
                    let tot = u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
                    RECEIVED_TOT.store(tot, Ordering::Release);
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(h, m, w, l) }
        }

        let client_cls: Vec<u16> = format!("T3K_EV_CLI_{}\0", std::process::id())
            .encode_utf16()
            .collect();
        let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let wc = RawTestWndClassExW {
            cb_size: std::mem::size_of::<RawTestWndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(client_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst.0,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: client_cls.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        assert_ne!(unsafe { register_test_class_ex_w(&wc) }, 0);
        let cli_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(client_cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        }
        .unwrap();

        let mut qbuf = Vec::new();
        qbuf.extend_from_slice(&(cli_hwnd.0 as usize as u32).to_le_bytes());
        qbuf.extend_from_slice(&900u32.to_le_bytes());
        qbuf.extend_from_slice(&0u32.to_le_bytes());
        qbuf.extend_from_slice(&0u32.to_le_bytes());
        qbuf.extend_from_slice(&20u32.to_le_bytes());
        qbuf.extend_from_slice(&(REQ_FILE_NAME | REQ_PATH).to_le_bytes());
        qbuf.extend_from_slice(&SORT_NAME_ASC.to_le_bytes());
        for u in "demo".encode_utf16().chain(std::iter::once(0)) {
            qbuf.extend_from_slice(&u.to_le_bytes());
        }

        let req_cds = COPYDATASTRUCT {
            dwData: COPYDATA_QUERY2_W,
            cbData: qbuf.len() as u32,
            lpData: qbuf.as_ptr() as *mut c_void,
        };
        let mut copy_res = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                WPARAM(cli_hwnd.0 as usize),
                LPARAM(&req_cds as *const COPYDATASTRUCT as isize),
                SMTO_ABORTIFHUNG,
                3000,
                Some(&mut copy_res),
            )
        };
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, Some(cli_hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
                windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
            }
        }
        assert_eq!(copy_res, 1);
        assert_eq!(query_calls.load(Ordering::Acquire), 1);
        assert_eq!(RECEIVED_TOT.load(Ordering::Acquire), 1);
        assert_eq!(bridge.status().handled_queries, 1);

        unsafe {
            let _ = DestroyWindow(cli_hwnd);
            let _ = UnregisterClassW(PCWSTR(client_cls.as_ptr()), Some(hinst.into()));
        }
        bridge.stop();
        assert!(!bridge.status().active);
    }
}
