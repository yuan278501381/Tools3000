//! 40B 紧凑 `StoredFileRecord`、双轨字符串池、只读基线 + CoW Delta 与目录树语义分层。
//!
//! 二进制布局与 C++ `src/service/FileIndexStore.h` 100% 字节同构（x64 与 ARM64 严格对齐）。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use windows::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};

use crate::query::expression_parsers::compute_pinyin_initials_ascii;
use crate::win_utils::{OwnedHandle, filetime_to_unix_sec, unix_sec_to_filetime};

const _: () = assert!(
    cfg!(target_endian = "little"),
    "EASYDB03 zero-copy mapped slices require little-endian target"
);

/// 语义路径排序层级（与 C++ `PathTier` 100% 对齐）。
pub const PATH_TIER_APP_LAUNCHER: u8 = 0;
pub const PATH_TIER_PRIMARY_USER: u8 = 1;
pub const PATH_TIER_CHAT_HISTORY: u8 = 2;
pub const PATH_TIER_SYSTEM_APP_DATA: u8 = 3;
pub const PATH_TIER_GENERIC_SHORTCUT: u8 = 4;
pub const PATH_TIER_TEMP_NOISE: u8 = 5;

pub const DIR_CLASS_RECYCLE_BIN: u8 = 1 << 0;
pub const DIR_CLASS_RECENT_DIR: u8 = 1 << 1;
pub const DIR_CLASS_CONTENT_SYS_PRUNED: u8 = 1 << 2;
pub const DIR_CLASS_BOTTOM_PRIORITY: u8 = 1 << 3;
pub const DIR_CLASS_CHAT_HISTORY: u8 = 1 << 4;
pub const DIR_CLASS_LOW_APP_PRIORITY: u8 = 1 << 5;
pub const DIR_CLASS_DEV_WORKSPACE: u8 = 1 << 6;
pub const DIR_CLASS_APP_LAUNCHER_DIR: u8 = 1 << 7;

pub const DIR_STATE_PARENT_WINDOWS: u8 = 1 << 0;
pub const DIR_STATE_PARENT_OFFICE: u8 = 1 << 1;
pub const DIR_STATE_SAW_USERS: u8 = 1 << 2;
pub const DIR_STATE_IN_START_MENU: u8 = 1 << 3;
pub const DIR_STATE_IN_PROGRAMS: u8 = 1 << 4;
pub const DIR_STATE_USER_DESKTOP: u8 = 1 << 5;
pub const DIR_STATE_USER_SHELL_DIR: u8 = 1 << 6;

pub const EMPTY_HASH_SLOT: u32 = u32::MAX;
pub const TOMBSTONE_HASH_SLOT: u32 = u32::MAX - 1;
pub const MAX_CREATION_TIME_CACHE_ENTRIES: usize = 65_536;

/// 单条文件/目录索引记录（严格 40 字节，与 EASYDB03 磁盘布局 100% 二进制同构）。
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct StoredFileRecord {
    pub frn: u64,
    pub parent_frn: u64,
    pub name_offset: u32,
    pub pinyin_slot: u32,
    pub file_size32: u32,
    pub last_write_sec: u32,
    pub attributes16: u16,
    pub name_len_and_flags: u16,
    pub prio_and_tier: u16,
    pub dir_class_flags: u8,
    pub dir_state_bits: u8,
}

const _: () = assert!(
    std::mem::size_of::<StoredFileRecord>() == 40,
    "StoredFileRecord must remain 40 bytes for EASYDB03 compatibility"
);

impl Default for StoredFileRecord {
    fn default() -> Self {
        Self {
            frn: 0,
            parent_frn: 0,
            name_offset: 0,
            pinyin_slot: 0,
            file_size32: 0,
            last_write_sec: 0,
            attributes16: 0,
            name_len_and_flags: 0,
            prio_and_tier: ((PATH_TIER_PRIMARY_USER as u16) << Self::TIER_SHIFT) | 200u16,
            dir_class_flags: 0,
            dir_state_bits: 0,
        }
    }
}

impl StoredFileRecord {
    pub const LARGE_SIZE_SENTINEL: u32 = u32::MAX;
    pub const NAME_LEN_MASK: u16 = 0x03FF;
    pub const FLAGS_SHIFT: u16 = 10;

    pub const FLAG_DIRECTORY: u8 = 1 << 0;
    pub const FLAG_DELETED: u8 = 1 << 1;
    pub const FLAG_METADATA_HYDRATED: u8 = 1 << 2;
    pub const FLAG_TIER_COMPUTED: u8 = 1 << 3;
    pub const FLAG_ASCII_NAME: u8 = 1 << 4;
    pub const FLAG_HAS_CREATION_TIME: u8 = 1 << 5;

    pub const PRIO_MASK: u16 = 0x1FFF;
    pub const TIER_SHIFT: u16 = 13;
    pub const ATTR16_CLOUD_RECALL_BIT: u16 = 0x0008;
    pub const WIN32_CLOUD_RECALL_MASK: u32 = 0x0004_0000 | 0x0040_0000;

    #[inline]
    pub const fn pack_attributes16(attrs: u32) -> u16 {
        let mut packed = ((attrs & 0xFFFF) as u16) & !Self::ATTR16_CLOUD_RECALL_BIT;
        if (attrs & Self::WIN32_CLOUD_RECALL_MASK) != 0 {
            packed |= Self::ATTR16_CLOUD_RECALL_BIT;
        }
        packed
    }

    #[inline]
    pub const fn unpack_attributes(&self) -> u32 {
        let mut attrs = (self.attributes16 & !Self::ATTR16_CLOUD_RECALL_BIT) as u32;
        if (self.attributes16 & Self::ATTR16_CLOUD_RECALL_BIT) != 0 {
            attrs |= 0x0040_0000;
        }
        attrs
    }

    #[inline]
    pub const fn name_length(&self) -> u16 {
        self.name_len_and_flags & Self::NAME_LEN_MASK
    }

    #[inline]
    pub fn set_name_length(&mut self, len: u16) {
        let clamped = len.min(Self::NAME_LEN_MASK);
        self.name_len_and_flags = (self.name_len_and_flags & !Self::NAME_LEN_MASK) | clamped;
    }

    #[inline]
    pub const fn flags(&self) -> u8 {
        (self.name_len_and_flags >> Self::FLAGS_SHIFT) as u8
    }

    #[inline]
    pub fn set_flags(&mut self, f: u8) {
        self.name_len_and_flags = (self.name_len_and_flags & Self::NAME_LEN_MASK)
            | (((f & 0x3F) as u16) << Self::FLAGS_SHIFT);
    }

    #[inline]
    pub fn add_flags(&mut self, f: u8) {
        self.set_flags(self.flags() | f);
    }

    #[inline]
    pub fn clear_flags(&mut self, f: u8) {
        self.set_flags(self.flags() & !f);
    }

    #[inline]
    pub const fn path_tier(&self) -> u8 {
        ((self.prio_and_tier >> Self::TIER_SHIFT) & 0x07) as u8
    }

    #[inline]
    pub fn set_path_tier(&mut self, tier: u8) {
        let t = (tier.min(7) as u16) << Self::TIER_SHIFT;
        self.prio_and_tier = (self.prio_and_tier & Self::PRIO_MASK) | t;
    }

    #[inline]
    pub const fn folder_priority(&self) -> i32 {
        (self.prio_and_tier & Self::PRIO_MASK) as i32
    }

    #[inline]
    pub fn set_folder_priority(&mut self, prio: i32) {
        let clamped = prio.clamp(0, Self::PRIO_MASK as i32) as u16;
        self.prio_and_tier = (self.prio_and_tier & !Self::PRIO_MASK) | clamped;
    }

    #[inline]
    pub const fn is_directory(&self) -> bool {
        (self.flags() & Self::FLAG_DIRECTORY) != 0
    }

    #[inline]
    pub const fn is_deleted(&self) -> bool {
        (self.flags() & Self::FLAG_DELETED) != 0
    }

    #[inline]
    pub const fn is_metadata_hydrated(&self) -> bool {
        (self.flags() & Self::FLAG_METADATA_HYDRATED) != 0
    }

    #[inline]
    pub const fn is_ascii_name(&self) -> bool {
        (self.flags() & Self::FLAG_ASCII_NAME) != 0
    }

    #[inline]
    pub const fn has_creation_time(&self) -> bool {
        (self.flags() & Self::FLAG_HAS_CREATION_TIME) != 0
    }

    /// 将 40 字节结构体以固定小端字节序列写出（完全兼容 x64/ARM64）。
    pub fn to_le_bytes(&self) -> [u8; 40] {
        let mut buf = [0u8; 40];
        buf[0..8].copy_from_slice(&self.frn.to_le_bytes());
        buf[8..16].copy_from_slice(&self.parent_frn.to_le_bytes());
        buf[16..20].copy_from_slice(&self.name_offset.to_le_bytes());
        buf[20..24].copy_from_slice(&self.pinyin_slot.to_le_bytes());
        buf[24..28].copy_from_slice(&self.file_size32.to_le_bytes());
        buf[28..32].copy_from_slice(&self.last_write_sec.to_le_bytes());
        buf[32..34].copy_from_slice(&self.attributes16.to_le_bytes());
        buf[34..36].copy_from_slice(&self.name_len_and_flags.to_le_bytes());
        buf[36..38].copy_from_slice(&self.prio_and_tier.to_le_bytes());
        buf[38] = self.dir_class_flags;
        buf[39] = self.dir_state_bits;
        buf
    }

    /// 从 40 字节小端字节序列安全反序列化（零未对齐风险）。
    pub fn from_le_bytes(buf: &[u8; 40]) -> Self {
        Self {
            frn: u64::from_le_bytes(buf[0..8].try_into().unwrap()),
            parent_frn: u64::from_le_bytes(buf[8..16].try_into().unwrap()),
            name_offset: u32::from_le_bytes(buf[16..20].try_into().unwrap()),
            pinyin_slot: u32::from_le_bytes(buf[20..24].try_into().unwrap()),
            file_size32: u32::from_le_bytes(buf[24..28].try_into().unwrap()),
            last_write_sec: u32::from_le_bytes(buf[28..32].try_into().unwrap()),
            attributes16: u16::from_le_bytes(buf[32..34].try_into().unwrap()),
            name_len_and_flags: u16::from_le_bytes(buf[34..36].try_into().unwrap()),
            prio_and_tier: u16::from_le_bytes(buf[36..38].try_into().unwrap()),
            dir_class_flags: buf[38],
            dir_state_bits: buf[39],
        }
    }
}

/// 写入索引的拥有型输入记录（对应 C++ `FileRecordInit`）。
#[derive(Debug, Clone, Default)]
pub struct FileRecordInit {
    pub frn: u64,
    pub parent_frn: u64,
    pub file_name: String,
    pub is_directory: bool,
    pub file_attributes: u32,
    pub file_size: u64,
    pub creation_time: u64,
    pub last_write_time: u64,
}

/// 单条物化搜索结果（用于 IPC 返回与排序）。
#[derive(Debug, Clone, Default)]
pub struct SearchResultItem {
    pub frn: u64,
    pub file_name: String,
    pub full_path: String,
    pub is_directory: bool,
    pub file_size: u64,
    pub creation_time: u64,
    pub last_write_time: u64,
    pub last_access_time: u64,
    pub file_attributes: u32,
    pub path_tier: u8,
    pub folder_priority: i32,
    pub match_rank: i32,
}

/// EASYDB03 映射拼音条目（严格 8 字节）。
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct MappedPinyinEntry {
    pub initials_offset: u32,
    pub initials_length: u16,
    pub is_ascii: u8,
    pub reserved: u8,
}

const _: () = assert!(std::mem::size_of::<MappedPinyinEntry>() == 8);

/// EASYDB03 大文件尺寸条目（严格 16 字节，存放 >= 4 GiB-1 的精确 64 位尺寸）。
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct MappedLargeSizeEntry {
    pub frn: u64,
    pub file_size: u64,
}

const _: () = assert!(std::mem::size_of::<MappedLargeSizeEntry>() == 16);

/// 零拷贝原始文件名只读引用（热扫描路径 0 堆分配、0 UTF-16 转码）。
///
/// - 纯 ASCII 记录直接引用 `ascii_pool` 字节切片；
/// - 宽字符（中文/CJK/Unicode）记录直接引用 `wide_pool` UTF-16 切片。
#[derive(Debug, Clone, Copy)]
pub enum RawNameRef<'a> {
    Ascii(&'a [u8]),
    Wide(&'a [u16]),
}

/// 线程局部复用扫描暂存缓冲（全程跨 356 万条记录复用，0 热路径堆分配）。
#[derive(Debug, Default)]
pub struct ScanScratch {
    pub wide_lower: Vec<u16>,
    pub utf8_buf: String,
    pub lower_utf8_buf: String,
    pub path_buf: String,
}

impl ScanScratch {
    pub fn with_default_cap() -> Self {
        Self {
            wide_lower: Vec::with_capacity(256),
            utf8_buf: String::with_capacity(256),
            lower_utf8_buf: String::with_capacity(256),
            path_buf: String::with_capacity(512),
        }
    }
}

/// 快速将单个 UTF-16 码元折叠为小写（ASCII 1 条指令，CJK `0x2000..=0x9FFF` 零分支直通）。
#[inline(always)]
pub fn fast_lower_u16(u: u16) -> u16 {
    if u < 0x80 {
        if (b'A' as u16..=b'Z' as u16).contains(&u) {
            u + 32
        } else {
            u
        }
    } else if (0x2000..=0x9FFF).contains(&u) {
        u
    } else if let Some(ch) = char::from_u32(u as u32) {
        let lower = ch.to_lowercase().next().unwrap_or(ch) as u32;
        if lower <= u16::MAX as u32 {
            lower as u16
        } else {
            u
        }
    } else {
        u
    }
}

/// 零堆分配判断 ASCII 字节切片是否包含已小写化的 ASCII 模式串（大小写不敏感）。
#[inline]
pub fn ascii_contains_ignore_case(hay: &[u8], lower_needle: &[u8]) -> bool {
    let nlen = lower_needle.len();
    if nlen == 0 {
        return true;
    }
    if hay.len() < nlen {
        return false;
    }
    let first = lower_needle[0];
    let first_upper = if first.is_ascii_lowercase() {
        first - 32
    } else {
        first
    };
    let last_start = hay.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        let b = hay[i];
        if b == first || b == first_upper {
            let mut matched = true;
            let mut j = 1usize;
            while j < nlen {
                if hay[i + j].to_ascii_lowercase() != lower_needle[j] {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 零堆分配判断 ASCII 字节切片是否包含精确大小写模式串。
#[inline]
pub fn ascii_contains_exact(hay: &[u8], needle: &[u8]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if hay.len() < nlen {
        return false;
    }
    let first = needle[0];
    let last_start = hay.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        if hay[i] == first && &hay[i..i + nlen] == needle {
            return true;
        }
        i += 1;
    }
    false
}

/// 零堆分配判断 UTF-16 切片是否包含精确模式切片（纯中文/CJK 零转小写直接直扫！）。
#[inline]
pub fn wide_contains_exact(hay: &[u16], needle: &[u16]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if hay.len() < nlen {
        return false;
    }
    let first = needle[0];
    let last_start = hay.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        if hay[i] == first && &hay[i..i + nlen] == needle {
            return true;
        }
        i += 1;
    }
    false
}

/// 零堆分配判断 UTF-16 切片是否包含已小写化的 UTF-16 模式切片（大小写不敏感）。
#[inline]
pub fn wide_contains_ignore_case(hay: &[u16], lower_needle: &[u16]) -> bool {
    let nlen = lower_needle.len();
    if nlen == 0 {
        return true;
    }
    if hay.len() < nlen {
        return false;
    }
    let first = lower_needle[0];
    let first_upper = if first < 0x80 && (b'a' as u16..=b'z' as u16).contains(&first) {
        first - 32
    } else {
        first
    };
    let last_start = hay.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        let u = hay[i];
        let first_ok = if first < 0x80 {
            u == first || u == first_upper
        } else {
            u == first || fast_lower_u16(u) == first
        };
        if first_ok {
            let mut matched = true;
            let mut j = 1usize;
            while j < nlen {
                let hu = hay[i + j];
                let nu = lower_needle[j];
                if hu != nu && fast_lower_u16(hu) != nu {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 零堆分配判断 UTF-16 切片是否包含纯 ASCII 已小写化的字节模式（用于中文名中含英文后缀/排除词）。
#[inline]
pub fn wide_contains_ascii_ignore_case(hay: &[u16], lower_ascii: &[u8]) -> bool {
    let nlen = lower_ascii.len();
    if nlen == 0 {
        return true;
    }
    if hay.len() < nlen {
        return false;
    }
    let first = lower_ascii[0] as u16;
    let first_upper = if lower_ascii[0].is_ascii_lowercase() {
        (lower_ascii[0] - 32) as u16
    } else {
        first
    };
    let last_start = hay.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        let u = hay[i];
        if u == first || u == first_upper {
            let mut matched = true;
            let mut j = 1usize;
            while j < nlen {
                let hu = hay[i + j];
                if hu >= 0x80 || (hu as u8).to_ascii_lowercase() != lower_ascii[j] {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

impl<'a> RawNameRef<'a> {
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Ascii(b) => b.is_empty(),
            Self::Wide(w) => w.is_empty(),
        }
    }

    #[inline(always)]
    pub fn unit_len(&self) -> usize {
        match self {
            Self::Ascii(b) => b.len(),
            Self::Wide(w) => w.len(),
        }
    }

    #[inline(always)]
    pub fn is_ascii(&self) -> bool {
        matches!(self, Self::Ascii(_))
    }

    #[inline]
    pub fn is_dot_only(&self) -> bool {
        match self {
            Self::Ascii(b) => b == b".",
            Self::Wide(w) => w.len() == 1 && w[0] == b'.' as u16,
        }
    }

    #[inline]
    pub fn eq_ascii_ignore_case(&self, lower_ascii: &[u8]) -> bool {
        match self {
            Self::Ascii(b) => {
                b.len() == lower_ascii.len()
                    && b.iter()
                        .zip(lower_ascii.iter())
                        .all(|(&x, &y)| x.to_ascii_lowercase() == y)
            }
            Self::Wide(w) => {
                w.len() == lower_ascii.len()
                    && w.iter()
                        .zip(lower_ascii.iter())
                        .all(|(&x, &y)| x < 0x80 && (x as u8).to_ascii_lowercase() == y)
            }
        }
    }

    #[inline]
    pub fn ends_with_ascii_ignore_case(&self, lower_suffix: &[u8]) -> bool {
        let slen = lower_suffix.len();
        match self {
            Self::Ascii(b) => {
                b.len() >= slen
                    && b[b.len() - slen..]
                        .iter()
                        .zip(lower_suffix.iter())
                        .all(|(&x, &y)| x.to_ascii_lowercase() == y)
            }
            Self::Wide(w) => {
                w.len() >= slen
                    && w[w.len() - slen..]
                        .iter()
                        .zip(lower_suffix.iter())
                        .all(|(&x, &y)| x < 0x80 && (x as u8).to_ascii_lowercase() == y)
            }
        }
    }

    #[inline]
    pub fn contains_ascii_ignore_case(&self, lower_ascii: &[u8]) -> bool {
        match self {
            Self::Ascii(b) => ascii_contains_ignore_case(b, lower_ascii),
            Self::Wide(w) => wide_contains_ascii_ignore_case(w, lower_ascii),
        }
    }

    /// 零分配提取纯 ASCII 扩展名小写字节到栈缓冲（返回长度；无扩展名或非 ASCII/过长返回 `None`）。
    #[inline]
    pub fn extract_ascii_ext_lower(&self, out: &mut [u8; 32]) -> Option<usize> {
        match self {
            Self::Ascii(b) => {
                let dot = b.iter().rposition(|&c| c == b'.')?;
                let ext = &b[dot + 1..];
                if ext.is_empty() || ext.len() > out.len() {
                    return None;
                }
                for (dst, &src) in out.iter_mut().zip(ext.iter()) {
                    *dst = src.to_ascii_lowercase();
                }
                Some(ext.len())
            }
            Self::Wide(w) => {
                let dot = w.iter().rposition(|&c| c == b'.' as u16)?;
                let ext = &w[dot + 1..];
                if ext.is_empty() || ext.len() > out.len() {
                    return None;
                }
                for (dst, &src) in out.iter_mut().zip(ext.iter()) {
                    if src >= 0x80 {
                        return None;
                    }
                    *dst = (src as u8).to_ascii_lowercase();
                }
                Some(ext.len())
            }
        }
    }

    /// 复用调用方 `String` 缓冲将名称解码为 UTF-8（ASCII 直接零分配 `from_utf8`）。
    #[inline]
    pub fn as_str_with_buf<'b>(&'a self, buf: &'b mut String) -> &'b str
    where
        'a: 'b,
    {
        match self {
            Self::Ascii(b) => match std::str::from_utf8(b) {
                Ok(s) => s,
                Err(_) => {
                    buf.clear();
                    buf.push_str(&String::from_utf8_lossy(b));
                    buf.as_str()
                }
            },
            Self::Wide(w) => {
                buf.clear();
                for decoded in char::decode_utf16(w.iter().copied()) {
                    buf.push(decoded.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                buf.as_str()
            }
        }
    }
}

/// 双轨字符串池（纯 ASCII 走 1B 轨道，非 ASCII 走 UTF-16 2B 轨道）。
#[derive(Debug, Clone, Default)]
pub struct DualTrackStringPool {
    pub ascii_pool: Vec<u8>,
    pub wide_pool: Vec<u16>,
}

impl DualTrackStringPool {
    pub fn try_intern(&mut self, name: &str) -> Option<(u32, u16, bool)> {
        self.try_intern_with_limit(name, u32::MAX as usize)
    }

    fn try_intern_with_limit(
        &mut self,
        name: &str,
        max_pool_units: usize,
    ) -> Option<(u32, u16, bool)> {
        let max_units = max_pool_units.min(u32::MAX as usize);
        if name.is_ascii() {
            let bytes = name.as_bytes();
            let clamped = bytes.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
            let cur_len = self.ascii_pool.len();
            let end = cur_len.checked_add(clamped)?;
            if end > max_units {
                return None;
            }
            let offset = u32::try_from(cur_len).ok()?;
            self.ascii_pool.extend_from_slice(&bytes[..clamped]);
            Some((offset, clamped as u16, true))
        } else {
            let units: Vec<u16> = name
                .encode_utf16()
                .take(StoredFileRecord::NAME_LEN_MASK as usize)
                .collect();
            let clamped = units.len();
            let cur_len = self.wide_pool.len();
            let end = cur_len.checked_add(clamped)?;
            if end > max_units {
                return None;
            }
            let offset = u32::try_from(cur_len).ok()?;
            self.wide_pool.extend_from_slice(&units);
            Some((offset, clamped as u16, false))
        }
    }

    pub fn intern(&mut self, name: &str) -> (u32, u16, bool) {
        self.try_intern(name).unwrap_or((0, 0, name.is_ascii()))
    }

    pub fn try_intern_ascii_bytes(&mut self, ascii: &str) -> Option<(u32, u16)> {
        self.try_intern_ascii_bytes_with_limit(ascii, u32::MAX as usize)
    }

    fn try_intern_ascii_bytes_with_limit(
        &mut self,
        ascii: &str,
        max_pool_units: usize,
    ) -> Option<(u32, u16)> {
        let max_units = max_pool_units.min(u32::MAX as usize);
        let bytes = ascii.as_bytes();
        let clamped = bytes.len().min(u16::MAX as usize);
        let cur_len = self.ascii_pool.len();
        let end = cur_len.checked_add(clamped)?;
        if end > max_units {
            return None;
        }
        let offset = u32::try_from(cur_len).ok()?;
        self.ascii_pool.extend_from_slice(&bytes[..clamped]);
        Some((offset, clamped as u16))
    }

    pub fn intern_ascii_bytes(&mut self, ascii: &str) -> (u32, u16) {
        self.try_intern_ascii_bytes(ascii).unwrap_or((0, 0))
    }

    pub fn raw_ascii_slice(&self, offset: u32, len: u16) -> Option<&str> {
        let start = offset as usize;
        let count = len as usize;
        let slice = self.ascii_pool.get(start..start.saturating_add(count))?;
        std::str::from_utf8(slice).ok()
    }

    pub fn get_name_cow(&self, offset: u32, len: u16, is_ascii: bool) -> Cow<'_, str> {
        let start = offset as usize;
        let count = len as usize;
        if is_ascii {
            if let Some(slice) = self.ascii_pool.get(start..start.saturating_add(count)) {
                return match std::str::from_utf8(slice) {
                    Ok(s) => Cow::Borrowed(s),
                    Err(_) => Cow::Owned(String::from_utf8_lossy(slice).into_owned()),
                };
            }
        } else if let Some(slice) = self.wide_pool.get(start..start.saturating_add(count)) {
            return Cow::Owned(String::from_utf16_lossy(slice));
        }
        Cow::Borrowed("")
    }

    #[inline]
    pub fn get_raw_name(&self, offset: u32, len: u16, is_ascii: bool) -> RawNameRef<'_> {
        let start = offset as usize;
        let count = len as usize;
        if is_ascii {
            RawNameRef::Ascii(
                self.ascii_pool
                    .get(start..start.saturating_add(count))
                    .unwrap_or(&[]),
            )
        } else {
            RawNameRef::Wide(
                self.wide_pool
                    .get(start..start.saturating_add(count))
                    .unwrap_or(&[]),
            )
        }
    }

    pub fn get_name(&self, offset: u32, len: u16, is_ascii: bool) -> String {
        self.get_name_cow(offset, len, is_ascii).into_owned()
    }

    pub fn clear(&mut self) {
        self.ascii_pool.clear();
        self.wide_pool.clear();
    }

    pub fn approx_bytes(&self) -> u64 {
        (self.ascii_pool.capacity() + self.wide_pool.capacity() * 2) as u64
    }
}

/// RAII 托管 Win32 只读内存映射视图（`CreateFileMappingW` + `MapViewOfFile(FILE_MAP_READ)`）。
///
/// 字段顺序严格保证 Drop 时先执行 `UnmapViewOfFile`，再关闭 mapping 句柄，最后关闭文件句柄。
pub struct MappedSnapshotBacking {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    _mapping: OwnedHandle,
    _file: OwnedHandle,
}

// SAFETY: 映射以 PAGE_READONLY + FILE_MAP_READ 且无 FILE_SHARE_WRITE 方式建立，
// 在对象存活期内地址和只读字节内容完全不可变，跨线程只读共享与转移均线程安全。
unsafe impl Send for MappedSnapshotBacking {}
unsafe impl Sync for MappedSnapshotBacking {}

impl std::fmt::Debug for MappedSnapshotBacking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MappedSnapshotBacking")
            .field("ptr", &self.view.Value)
            .field("len", &self.len)
            .finish()
    }
}

impl MappedSnapshotBacking {
    /// 接管已映射的 Win32 只读视图及其底层句柄所有权。
    pub fn from_parts(
        file: OwnedHandle,
        mapping: OwnedHandle,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        len: usize,
    ) -> Self {
        Self {
            view,
            len,
            _mapping: mapping,
            _file: file,
        }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        if self.len == 0 || self.view.Value.is_null() {
            return &[];
        }
        // SAFETY: view 由 MapViewOfFile(FILE_MAP_READ, len) 返回并在 self 存活期间保持有效且只读。
        unsafe { std::slice::from_raw_parts(self.view.Value.cast::<u8>(), self.len) }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Drop for MappedSnapshotBacking {
    fn drop(&mut self) {
        if !self.view.Value.is_null() {
            // SAFETY: view 仅在此析构函数唯一一次解除映射，且早于 `_mapping` 与 `_file` 关闭。
            unsafe {
                let _ = UnmapViewOfFile(self.view);
            }
            self.view = MEMORY_MAPPED_VIEW_ADDRESS::default();
        }
    }
}

/// 8 字节对齐的纯内存字节载体（仅供 `parse_snapshot_v3_bytes` 内存解析/单测使用）。
pub struct AlignedOwnedBytes {
    words: Vec<u64>,
    len: usize,
}

impl std::fmt::Debug for AlignedOwnedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlignedOwnedBytes")
            .field("len", &self.len)
            .finish()
    }
}

impl AlignedOwnedBytes {
    pub fn from_slice(src: &[u8]) -> Self {
        let len = src.len();
        if len == 0 {
            return Self {
                words: Vec::new(),
                len: 0,
            };
        }
        let mut words = vec![0u64; len.div_ceil(8)];
        // SAFETY: words 字节容量为 `words.len() * 8 >= len`，且与 src 内存不重叠。
        unsafe {
            core::ptr::copy_nonoverlapping(src.as_ptr(), words.as_mut_ptr().cast::<u8>(), len);
        }
        Self { words, len }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: `self.len <= self.words.len() * 8` 且所有字节均已初始化。
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.len) }
    }
}

/// 快照底层只读字节载体：磁盘文件走真 Win32 mmap，纯内存切片走 8B 对齐缓冲区。
#[derive(Debug, Clone)]
pub enum SnapshotBytesBacking {
    Mapped(Arc<MappedSnapshotBacking>),
    Owned(Arc<AlignedOwnedBytes>),
}

impl SnapshotBytesBacking {
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Mapped(m) => m.as_bytes(),
            Self::Owned(o) => o.as_bytes(),
        }
    }

    #[inline]
    pub fn is_file_mapped(&self) -> bool {
        matches!(self, Self::Mapped(_))
    }
}

#[inline]
fn validate_pod_section<T>(bytes: &[u8], offset: usize, count: usize) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    let byte_len = count
        .checked_mul(std::mem::size_of::<T>())
        .ok_or_else(|| "snapshot section byte length overflow".to_string())?;
    let end = offset
        .checked_add(byte_len)
        .ok_or_else(|| "snapshot section offset overflow".to_string())?;
    if end > bytes.len() {
        return Err("snapshot section out of backing bounds".to_string());
    }
    let ptr = bytes.as_ptr().wrapping_add(offset);
    if !(ptr as usize).is_multiple_of(std::mem::align_of::<T>()) {
        return Err("snapshot section pointer unaligned".to_string());
    }
    Ok(())
}

#[inline]
fn pod_slice_from_backing<T>(bytes: &[u8], offset: usize, count: usize) -> &[T] {
    if count == 0 {
        return &[];
    }
    let Some(byte_len) = count.checked_mul(std::mem::size_of::<T>()) else {
        return &[];
    };
    let Some(end) = offset.checked_add(byte_len) else {
        return &[];
    };
    if end > bytes.len() {
        return &[];
    }
    let ptr = bytes.as_ptr().wrapping_add(offset);
    if !(ptr as usize).is_multiple_of(std::mem::align_of::<T>()) {
        return &[];
    }
    // SAFETY: 偏移、长度、8B 对齐及小端字节序均已在构造期和此处严格校验，且 T 为无填充依赖 POD 类型。
    unsafe { std::slice::from_raw_parts(ptr.cast::<T>(), count) }
}

/// 只读 EASYDB03 卷基线快照零拷贝视图（直接引用只读 mmap 内存页，0 私有堆反序列化拷贝）。
#[derive(Debug, Clone)]
pub struct ReadOnlyVolumeBaseline {
    pub drive_letter: Option<char>,
    pub volume_serial: u32,
    pub last_usn: u64,
    pub usn_journal_id: u64,
    pub guid_bytes: [u8; 16],
    pub has_guid: bool,
    pub baseline_timestamp: u64,
    pub baseline_file_size_bytes: u64,
    backing: SnapshotBytesBacking,
    records_offset: usize,
    record_count: usize,
    slots_offset: usize,
    hash_slot_count: usize,
    pinyin_offset: usize,
    pinyin_count: usize,
    large_sizes_offset: usize,
    large_size_count: usize,
    ascii_pool_offset: usize,
    ascii_pool_bytes: usize,
    wide_pool_offset: usize,
    wide_pool_chars: usize,
    pub mapped_bytes: u64,
}

/// 构造 `ReadOnlyVolumeBaseline` 的零拷贝分节参数。
#[derive(Debug, Clone, Copy)]
pub struct BaselineSectionLayout {
    pub drive_letter: Option<char>,
    pub volume_serial: u32,
    pub last_usn: u64,
    pub usn_journal_id: u64,
    pub guid_bytes: [u8; 16],
    pub has_guid: bool,
    pub baseline_timestamp: u64,
    pub baseline_file_size_bytes: u64,
    pub records_offset: usize,
    pub record_count: usize,
    pub slots_offset: usize,
    pub hash_slot_count: usize,
    pub pinyin_offset: usize,
    pub pinyin_count: usize,
    pub large_sizes_offset: usize,
    pub large_size_count: usize,
    pub ascii_pool_offset: usize,
    pub ascii_pool_bytes: usize,
    pub wide_pool_offset: usize,
    pub wide_pool_chars: usize,
    pub mapped_bytes: u64,
}

impl ReadOnlyVolumeBaseline {
    /// 校验全部零拷贝区段边界与对齐后构造只读基线视图。
    pub fn from_backing(
        backing: SnapshotBytesBacking,
        layout: BaselineSectionLayout,
    ) -> Result<Self, String> {
        let bytes = backing.as_bytes();
        validate_pod_section::<StoredFileRecord>(bytes, layout.records_offset, layout.record_count)?;
        validate_pod_section::<u32>(bytes, layout.slots_offset, layout.hash_slot_count)?;
        validate_pod_section::<MappedPinyinEntry>(bytes, layout.pinyin_offset, layout.pinyin_count)?;
        validate_pod_section::<MappedLargeSizeEntry>(
            bytes,
            layout.large_sizes_offset,
            layout.large_size_count,
        )?;
        validate_pod_section::<u8>(bytes, layout.ascii_pool_offset, layout.ascii_pool_bytes)?;
        validate_pod_section::<u16>(bytes, layout.wide_pool_offset, layout.wide_pool_chars)?;

        Ok(Self {
            drive_letter: layout.drive_letter,
            volume_serial: layout.volume_serial,
            last_usn: layout.last_usn,
            usn_journal_id: layout.usn_journal_id,
            guid_bytes: layout.guid_bytes,
            has_guid: layout.has_guid,
            baseline_timestamp: layout.baseline_timestamp,
            baseline_file_size_bytes: layout.baseline_file_size_bytes,
            backing,
            records_offset: layout.records_offset,
            record_count: layout.record_count,
            slots_offset: layout.slots_offset,
            hash_slot_count: layout.hash_slot_count,
            pinyin_offset: layout.pinyin_offset,
            pinyin_count: layout.pinyin_count,
            large_sizes_offset: layout.large_sizes_offset,
            large_size_count: layout.large_size_count,
            ascii_pool_offset: layout.ascii_pool_offset,
            ascii_pool_bytes: layout.ascii_pool_bytes,
            wide_pool_offset: layout.wide_pool_offset,
            wide_pool_chars: layout.wide_pool_chars,
            mapped_bytes: layout.mapped_bytes,
        })
    }

    #[inline]
    pub fn is_file_mapped(&self) -> bool {
        self.backing.is_file_mapped()
    }

    #[inline]
    pub fn records(&self) -> &[StoredFileRecord] {
        pod_slice_from_backing(self.backing.as_bytes(), self.records_offset, self.record_count)
    }

    #[inline]
    pub fn record_count(&self) -> usize {
        self.record_count
    }

    #[inline]
    pub fn live_record_count(&self) -> usize {
        self.records().iter().filter(|r| !r.is_deleted()).count()
    }

    #[inline]
    pub fn hash_slots(&self) -> &[u32] {
        pod_slice_from_backing(
            self.backing.as_bytes(),
            self.slots_offset,
            self.hash_slot_count,
        )
    }

    #[inline]
    pub fn pinyin_entries(&self) -> &[MappedPinyinEntry] {
        pod_slice_from_backing(
            self.backing.as_bytes(),
            self.pinyin_offset,
            self.pinyin_count,
        )
    }

    #[inline]
    pub fn pinyin_count(&self) -> usize {
        self.pinyin_count
    }

    #[inline]
    pub fn large_size_entries(&self) -> &[MappedLargeSizeEntry] {
        pod_slice_from_backing(
            self.backing.as_bytes(),
            self.large_sizes_offset,
            self.large_size_count,
        )
    }

    #[inline]
    pub fn ascii_pool(&self) -> &[u8] {
        pod_slice_from_backing(
            self.backing.as_bytes(),
            self.ascii_pool_offset,
            self.ascii_pool_bytes,
        )
    }

    #[inline]
    pub fn wide_pool(&self) -> &[u16] {
        pod_slice_from_backing(
            self.backing.as_bytes(),
            self.wide_pool_offset,
            self.wide_pool_chars,
        )
    }

    pub fn lookup_large_size(&self, frn: u64) -> Option<u64> {
        self.large_size_entries()
            .iter()
            .find(|e| e.frn == frn)
            .map(|e| e.file_size)
    }

    pub fn find_base_index(&self, frn: u64) -> Option<u32> {
        let slots = self.hash_slots();
        let cap = slots.len();
        if cap == 0 || frn == 0 {
            return None;
        }
        let recs = self.records();
        let mask = cap - 1;
        let mut idx = (mix_frn_key(frn) as usize) & mask;
        for _ in 0..cap {
            let slot = slots[idx];
            if slot == EMPTY_HASH_SLOT {
                return None;
            }
            if slot != TOMBSTONE_HASH_SLOT
                && let Some(rec) = recs.get(slot as usize)
                && rec.frn == frn
            {
                return Some(slot);
            }
            idx = (idx + 1) & mask;
        }
        None
    }

    pub fn raw_ascii_name(&self, rec: &StoredFileRecord) -> Option<&str> {
        if !rec.is_ascii_name() {
            return None;
        }
        let start = rec.name_offset as usize;
        let count = rec.name_length() as usize;
        let slice = self.ascii_pool().get(start..start.saturating_add(count))?;
        std::str::from_utf8(slice).ok()
    }

    pub fn raw_pinyin_ascii(&self, rec: &StoredFileRecord) -> Option<&str> {
        if rec.pinyin_slot == 0 {
            return None;
        }
        let entry = self.pinyin_entries().get(rec.pinyin_slot as usize)?;
        if entry.initials_length == 0 || entry.is_ascii == 0 {
            return None;
        }
        let start = entry.initials_offset as usize;
        let count = entry.initials_length as usize;
        let slice = self.ascii_pool().get(start..start.saturating_add(count))?;
        std::str::from_utf8(slice).ok()
    }

    pub fn get_name_cow(&self, rec: &StoredFileRecord) -> Cow<'_, str> {
        let start = rec.name_offset as usize;
        let count = rec.name_length() as usize;
        if rec.is_ascii_name() {
            if let Some(slice) = self.ascii_pool().get(start..start.saturating_add(count)) {
                return match std::str::from_utf8(slice) {
                    Ok(s) => Cow::Borrowed(s),
                    Err(_) => Cow::Owned(String::from_utf8_lossy(slice).into_owned()),
                };
            }
        } else if let Some(slice) = self.wide_pool().get(start..start.saturating_add(count)) {
            return Cow::Owned(String::from_utf16_lossy(slice));
        }
        Cow::Borrowed("")
    }

    #[inline]
    pub fn get_raw_name(&self, rec: &StoredFileRecord) -> RawNameRef<'_> {
        let start = rec.name_offset as usize;
        let count = rec.name_length() as usize;
        if rec.is_ascii_name() {
            RawNameRef::Ascii(
                self.ascii_pool()
                    .get(start..start.saturating_add(count))
                    .unwrap_or(&[]),
            )
        } else {
            RawNameRef::Wide(
                self.wide_pool()
                    .get(start..start.saturating_add(count))
                    .unwrap_or(&[]),
            )
        }
    }

    pub fn get_name(&self, rec: &StoredFileRecord) -> String {
        self.get_name_cow(rec).into_owned()
    }
}

/// SplitMix64 混合哈希（与 C++ `FileIndexStore::mixKey` 完全等价）。
#[inline]
pub const fn mix_frn_key(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
pub const fn min_hash_slots_for_live(live_count: usize) -> usize {
    let min_req = ((live_count + 1) * 10).div_ceil(7);
    let mut cap = 16usize;
    while cap < min_req {
        cap <<= 1;
    }
    cap
}

/// 单卷双层索引存储（只读基线 + 1-bit 掩蔽位图 + CoW 轻量 Delta 层）。
#[derive(Debug, Default)]
pub struct FileIndexStore {
    drive_letter: Option<char>,
    mount_root: String,

    // 只读基线层
    baseline: Option<Arc<ReadOnlyVolumeBaseline>>,
    base_masked_bits: Vec<u64>,
    base_live_count: usize,

    // 可写轻量 Delta 层
    pool: DualTrackStringPool,
    records: Vec<StoredFileRecord>,
    pinyin: Vec<MappedPinyinEntry>,
    slots: Vec<u32>,
    large_sizes: HashMap<u64, u64>,
    creation_times: HashMap<u64, u32>,
    live_count: usize,
    tombstones: usize,
}

impl FileIndexStore {
    pub fn new(drive_letter: Option<char>, mount_root: String) -> Self {
        Self {
            drive_letter,
            mount_root,
            ..Self::default()
        }
    }

    pub fn drive_letter(&self) -> Option<char> {
        self.drive_letter
    }

    pub fn set_drive_letter(&mut self, drive: Option<char>) {
        self.drive_letter = drive;
    }

    pub fn mount_root(&self) -> &str {
        &self.mount_root
    }

    pub fn set_mount_root(&mut self, root: String) {
        self.mount_root = root;
    }

    pub fn clear(&mut self) {
        self.baseline = None;
        self.base_masked_bits.clear();
        self.base_live_count = 0;
        self.pool.clear();
        self.records.clear();
        self.pinyin.clear();
        self.slots.clear();
        self.large_sizes.clear();
        self.creation_times.clear();
        self.live_count = 0;
        self.tombstones = 0;
    }

    /// 挂载只读 EASYDB03 基线并清空可写 Delta 层，瞬间收敛私有堆内存。
    pub fn attach_baseline(&mut self, baseline: Arc<ReadOnlyVolumeBaseline>) {
        self.pool.clear();
        self.records.clear();
        self.records.shrink_to_fit();
        self.pinyin.clear();
        self.pinyin.shrink_to_fit();
        self.slots.clear();
        self.slots.shrink_to_fit();
        self.large_sizes.clear();
        self.creation_times.clear();
        self.live_count = 0;
        self.tombstones = 0;

        let base_live = baseline.live_record_count();
        self.base_masked_bits.clear();
        self.base_masked_bits.shrink_to_fit();
        self.base_live_count = base_live;
        self.baseline = Some(baseline);
    }

    pub fn detach_baseline(&mut self) {
        self.baseline = None;
        self.base_masked_bits.clear();
        self.base_live_count = 0;
    }

    pub fn is_baseline_active(&self) -> bool {
        self.baseline.is_some()
    }

    pub fn is_baseline_file_mapped(&self) -> bool {
        self.baseline.as_ref().is_some_and(|b| b.is_file_mapped())
    }

    pub fn baseline_identity(&self) -> Option<(u64, u64)> {
        let base = self.baseline.as_ref()?;
        if base.baseline_timestamp != 0 && base.baseline_file_size_bytes != 0 {
            Some((base.baseline_timestamp, base.baseline_file_size_bytes))
        } else {
            None
        }
    }

    pub fn baseline_record_count(&self) -> usize {
        self.baseline.as_ref().map_or(0, |b| b.record_count())
    }

    pub fn baseline_pinyin_count(&self) -> usize {
        self.baseline.as_ref().map_or(0, |b| b.pinyin_count())
    }

    /// Delta 层总分配槽位数（包含已删除死槽，确保高频增删后按真实膨胀量触发紧凑回收）。
    pub fn delta_record_count(&self) -> usize {
        self.records.len()
    }

    pub fn delta_live_count(&self) -> usize {
        self.live_count
    }

    pub fn delta_dead_slot_count(&self) -> usize {
        self.records.len().saturating_sub(self.live_count)
    }

    pub fn live_count(&self) -> usize {
        self.base_live_count + self.live_count
    }

    pub fn slot_count(&self) -> usize {
        self.baseline_record_count() + self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live_count() == 0
    }

    pub fn mapped_baseline_bytes(&self) -> u64 {
        self.baseline.as_ref().map_or(0, |b| b.mapped_bytes)
    }

    pub fn private_heap_bytes(&self) -> u64 {
        let rec_bytes = (self.records.capacity() * std::mem::size_of::<StoredFileRecord>()) as u64;
        let py_bytes = (self.pinyin.capacity() * std::mem::size_of::<MappedPinyinEntry>()) as u64;
        let slot_bytes = (self.slots.capacity() * std::mem::size_of::<u32>()) as u64;
        let mask_bytes = (self.base_masked_bits.capacity() * std::mem::size_of::<u64>()) as u64;
        rec_bytes + py_bytes + slot_bytes + mask_bytes + self.pool.approx_bytes()
    }

    #[inline]
    fn is_base_masked(&self, base_idx: usize) -> bool {
        let word = base_idx >> 6;
        self.base_masked_bits
            .get(word)
            .is_some_and(|w| (w & (1u64 << (base_idx & 63))) != 0)
    }

    fn mask_base_index(&mut self, base_idx: usize) {
        let base_len = self.baseline_record_count();
        if base_idx >= base_len {
            return;
        }
        if self.base_masked_bits.is_empty() {
            self.base_masked_bits.resize(base_len.div_ceil(64), 0);
        }
        let word = base_idx >> 6;
        let bit = 1u64 << (base_idx & 63);
        if (self.base_masked_bits[word] & bit) == 0 {
            self.base_masked_bits[word] |= bit;
            if let Some(ref base) = self.baseline
                && !base.records()[base_idx].is_deleted()
            {
                self.base_live_count = self.base_live_count.saturating_sub(1);
            }
        }
    }

    /// 按逻辑槽位读取只读记录引用（`[0, base_count)` 基线，`[base_count, ..)` Delta）。
    pub fn at(&self, slot: usize) -> Option<(&StoredFileRecord, bool)> {
        let base_count = self.baseline_record_count();
        if slot < base_count {
            if self.is_base_masked(slot) {
                return None;
            }
            let base = self.baseline.as_ref()?;
            let rec = base.records().get(slot)?;
            if rec.is_deleted() {
                None
            } else {
                Some((rec, true))
            }
        } else {
            let delta_idx = slot - base_count;
            let rec = self.records.get(delta_idx)?;
            if rec.is_deleted() {
                None
            } else {
                Some((rec, false))
            }
        }
    }

    /// 按 FRN 查找记录及其逻辑槽位与所属层（`is_baseline`）。
    pub fn find_slot(&self, frn: u64) -> Option<(u32, bool)> {
        if frn == 0 {
            return None;
        }
        // 优先查询 Delta 层（CoW 最新写入覆盖基线）
        if let Some(delta_slot) = self.find_delta_slot(frn) {
            return Some(((self.baseline_record_count() + delta_slot) as u32, false));
        }
        if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(frn)
            && !self.is_base_masked(base_idx as usize)
            && let Some(rec) = base.records().get(base_idx as usize)
            && !rec.is_deleted()
        {
            return Some((base_idx, true));
        }
        None
    }

    pub fn find(&self, frn: u64) -> Option<(&StoredFileRecord, bool)> {
        let (slot, _) = self.find_slot(frn)?;
        self.at(slot as usize)
    }

    pub fn file_size_of(&self, rec: &StoredFileRecord, is_baseline: bool) -> u64 {
        if rec.file_size32 != StoredFileRecord::LARGE_SIZE_SENTINEL {
            return rec.file_size32 as u64;
        }
        if is_baseline {
            self.baseline
                .as_ref()
                .and_then(|b| b.lookup_large_size(rec.frn))
                .unwrap_or(0)
        } else {
            self.large_sizes.get(&rec.frn).copied().unwrap_or(0)
        }
    }

    pub fn last_write_time_of(&self, rec: &StoredFileRecord) -> u64 {
        unix_sec_to_filetime(rec.last_write_sec)
    }

    pub fn creation_time_of(&self, rec: &StoredFileRecord) -> u64 {
        if !rec.has_creation_time() {
            return 0;
        }
        self.creation_times
            .get(&rec.frn)
            .copied()
            .map(unix_sec_to_filetime)
            .unwrap_or(0)
    }

    pub fn record_name_cow(&self, rec: &StoredFileRecord, is_baseline: bool) -> Cow<'_, str> {
        if is_baseline {
            self.baseline
                .as_ref()
                .map(|b| b.get_name_cow(rec))
                .unwrap_or(Cow::Borrowed(""))
        } else {
            self.pool
                .get_name_cow(rec.name_offset, rec.name_length(), rec.is_ascii_name())
        }
    }

    /// 零堆分配获取单条记录的原始名称切片（ASCII `&[u8]` 或宽字符 `&[u16]`，0 UTF-16 转码）。
    #[inline]
    pub fn record_raw_name(&self, rec: &StoredFileRecord, is_baseline: bool) -> RawNameRef<'_> {
        if is_baseline {
            self.baseline
                .as_ref()
                .map(|b| b.get_raw_name(rec))
                .unwrap_or(RawNameRef::Ascii(&[]))
        } else {
            self.pool
                .get_raw_name(rec.name_offset, rec.name_length(), rec.is_ascii_name())
        }
    }

    pub fn record_name(&self, rec: &StoredFileRecord, is_baseline: bool) -> String {
        self.record_name_cow(rec, is_baseline).into_owned()
    }

    /// 零分配读取单条记录已缓存/已映射的 ASCII 拼音首字母视图。
    pub fn raw_pinyin_ascii(&self, rec: &StoredFileRecord, is_baseline: bool) -> Option<&str> {
        if rec.pinyin_slot == 0 {
            return None;
        }
        if is_baseline {
            self.baseline.as_ref()?.raw_pinyin_ascii(rec)
        } else {
            let entry = self.pinyin.get(rec.pinyin_slot as usize)?;
            if entry.initials_length == 0 || entry.is_ascii == 0 {
                return None;
            }
            self.pool
                .raw_ascii_slice(entry.initials_offset, entry.initials_length)
        }
    }

    /// 零分配读取指定逻辑槽位的持久化拼音首字母视图。
    pub fn slot_pinyin_ascii(&self, slot: usize) -> Option<&str> {
        let (rec, is_base) = self.at(slot)?;
        self.raw_pinyin_ascii(rec, is_base)
    }

    /// 零分配（ASCII 零堆分配，非 ASCII 免拼完整路径）槽位文件名与元数据只读预筛视图：
    /// 返回 `(file_name_cow, is_directory, file_size, creation_time, last_write_time, file_attributes)`。
    pub fn slot_raw_name_and_meta(
        &self,
        slot: usize,
    ) -> Option<(Cow<'_, str>, bool, u64, u64, u64, u32)> {
        let (rec, is_base) = self.at(slot)?;
        let name = self.record_name_cow(rec, is_base);
        let is_dir = rec.is_directory();
        let file_size = if is_dir {
            0
        } else {
            self.file_size_of(rec, is_base)
        };
        let ctime = self.creation_time_of(rec);
        let mtime = self.last_write_time_of(rec);
        let attrs = rec.unpack_attributes();
        Some((name, is_dir, file_size, ctime, mtime, attrs))
    }

    /// 构建记录的完整路径（无堆 `HashSet` 分配，使用栈上固定数组检测循环，兼容盘符/挂载/UNC 根）。
    pub fn build_full_path(&self, frn: u64) -> String {
        let mut out = String::with_capacity(96);
        self.build_full_path_into(frn, &mut out);
        out
    }

    /// 复用调用方 `String` 缓冲构建完整路径（零 `HashSet` 分配，供热路径按需物化）。
    pub fn build_full_path_into(&self, frn: u64, out: &mut String) {
        out.clear();
        let mut chain_frns = [0u64; 128];
        let mut chain_recs: [(&StoredFileRecord, bool); 128] = {
            // 使用安全占位切片仅记录有效长度，避免未初始化内存
            let Some((first_rec, first_base)) = self.find(frn) else {
                return;
            };
            [(first_rec, first_base); 128]
        };
        let mut depth = 0usize;
        let mut cur = frn;
        while depth < 128 && cur != 0 {
            if chain_frns[..depth].contains(&cur) {
                break;
            }
            let Some((rec, is_base)) = (if depth == 0 {
                Some(chain_recs[0])
            } else {
                self.find(cur)
            }) else {
                break;
            };
            chain_frns[depth] = cur;
            chain_recs[depth] = (rec, is_base);
            depth += 1;
            if rec.parent_frn == 0 || rec.parent_frn == cur || rec.parent_frn == 5 {
                break;
            }
            cur = rec.parent_frn;
        }
        if depth == 0 {
            return;
        }

        // 校验至少存在一个非空非 "." 的有效段
        let mut has_seg = false;
        for &(rec, is_base) in &chain_recs[..depth] {
            let raw = self.record_raw_name(rec, is_base);
            if !raw.is_empty() && !raw.is_dot_only() {
                has_seg = true;
                break;
            }
        }
        if !has_seg {
            return;
        }

        if !self.mount_root.is_empty() {
            out.push_str(&self.mount_root);
        } else if let Some(d) = self.drive_letter {
            out.push(d);
            out.push_str(":\\");
        }

        let mut wrote_any = false;
        for i in (0..depth).rev() {
            let (rec, is_base) = chain_recs[i];
            let raw = self.record_raw_name(rec, is_base);
            if raw.is_empty() || raw.is_dot_only() {
                continue;
            }
            if wrote_any {
                out.push('\\');
            }
            match raw {
                RawNameRef::Ascii(b) => match std::str::from_utf8(b) {
                    Ok(s) => out.push_str(s),
                    Err(_) => out.push_str(&String::from_utf8_lossy(b)),
                },
                RawNameRef::Wide(w) => {
                    for decoded in char::decode_utf16(w.iter().copied()) {
                        out.push(decoded.unwrap_or(char::REPLACEMENT_CHARACTER));
                    }
                }
            }
            wrote_any = true;
        }
    }

    /// 插入或更新记录（支持 CoW 自动掩蔽旧基线记录；USN 零元数据增量事件严禁覆写清零已有大小与时间戳）。
    pub fn upsert(&mut self, init: &FileRecordInit, metadata_hydrated: bool, bulk_import: bool) {
        if init.frn == 0 || init.file_name.is_empty() {
            return;
        }
        // 在掩蔽基线/覆写 Delta 前捕获旧记录的非零大小、修改时间、创建时间与已水合标志
        let existing_delta = self.find_delta_slot(init.frn);
        let prev_meta = if let Some(delta_idx) = existing_delta {
            let old = &self.records[delta_idx];
            if !old.is_deleted() {
                let sz = if old.is_directory() {
                    0
                } else {
                    self.file_size_of(old, false)
                };
                let mt = old.last_write_sec;
                let ct = self.creation_times.get(&init.frn).copied().unwrap_or(0);
                Some((sz, mt, ct, old.is_metadata_hydrated()))
            } else {
                None
            }
        } else if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(init.frn)
            && !self.is_base_masked(base_idx as usize)
            && let Some(b_rec) = base.records().get(base_idx as usize)
            && !b_rec.is_deleted()
        {
            let sz = if b_rec.is_directory() {
                0
            } else {
                self.file_size_of(b_rec, true)
            };
            let mt = b_rec.last_write_sec;
            let ct = self.creation_times.get(&init.frn).copied().unwrap_or(0);
            Some((sz, mt, ct, b_rec.is_metadata_hydrated()))
        } else {
            None
        };

        // 若存在于基线层，先打掩蔽位
        if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(init.frn)
            && !self.is_base_masked(base_idx as usize)
        {
            self.mask_base_index(base_idx as usize);
        }

        let preserve_prev = !metadata_hydrated
            && init.file_size == 0
            && init.creation_time == 0
            && init.last_write_time == 0;
        let (eff_size, eff_last_write_sec, eff_c_sec, eff_hydrated) =
            if preserve_prev && let Some((old_sz, old_mt, old_ct, old_hyd)) = prev_meta {
                (old_sz, old_mt, old_ct, old_hyd)
            } else {
                (
                    init.file_size,
                    filetime_to_unix_sec(init.last_write_time),
                    filetime_to_unix_sec(init.creation_time),
                    metadata_hydrated,
                )
            };

        let reused_slice = existing_delta.and_then(|delta_idx| {
            let old = &self.records[delta_idx];
            if old.is_deleted() {
                return None;
            }
            let max_len = StoredFileRecord::NAME_LEN_MASK as usize;
            let same_name = if init.file_name.is_ascii() && old.is_ascii_name() {
                let bytes = init.file_name.as_bytes();
                let clamped = bytes.len().min(max_len);
                matches!(
                    self.pool.get_raw_name(old.name_offset, old.name_length(), true),
                    RawNameRef::Ascii(existing) if existing == &bytes[..clamped]
                )
            } else if !init.file_name.is_ascii() && !old.is_ascii_name() {
                matches!(
                    self.pool.get_raw_name(old.name_offset, old.name_length(), false),
                    RawNameRef::Wide(existing)
                        if existing.iter().copied().eq(init.file_name.encode_utf16().take(max_len))
                )
            } else {
                false
            };
            if same_name {
                Some((
                    old.name_offset,
                    old.name_length(),
                    old.is_ascii_name(),
                    old.pinyin_slot,
                ))
            } else {
                None
            }
        });

        let (name_offset, name_len, is_ascii, pinyin_slot) =
            if let Some((off, len, ascii, py_slot)) = reused_slice {
                (off, len, ascii, py_slot)
            } else if let Some((off, len, ascii)) = self.pool.try_intern(&init.file_name) {
                let py_slot = if !ascii {
                    let py_initials = compute_pinyin_initials_ascii(&init.file_name);
                    if !py_initials.is_empty()
                        && let Some((py_off, py_len)) =
                            self.pool.try_intern_ascii_bytes(&py_initials)
                    {
                        if self.pinyin.is_empty() {
                            self.pinyin.push(MappedPinyinEntry::default());
                        }
                        let slot = self.pinyin.len() as u32;
                        self.pinyin.push(MappedPinyinEntry {
                            initials_offset: py_off,
                            initials_length: py_len,
                            is_ascii: 1,
                            reserved: 0,
                        });
                        slot
                    } else {
                        0
                    }
                } else {
                    0
                };
                (off, len, ascii, py_slot)
            } else {
                (0, 0, init.file_name.is_ascii(), 0)
            };
        let mut rec = StoredFileRecord {
            frn: init.frn,
            parent_frn: init.parent_frn,
            name_offset,
            pinyin_slot,
            file_size32: 0,
            last_write_sec: eff_last_write_sec,
            attributes16: StoredFileRecord::pack_attributes16(init.file_attributes),
            name_len_and_flags: 0,
            prio_and_tier: ((PATH_TIER_PRIMARY_USER as u16) << StoredFileRecord::TIER_SHIFT) | 200u16,
            dir_class_flags: 0,
            dir_state_bits: 0,
        };
        rec.set_name_length(name_len);
        let mut flags = 0u8;
        if init.is_directory {
            flags |= StoredFileRecord::FLAG_DIRECTORY;
        }
        if eff_hydrated {
            flags |= StoredFileRecord::FLAG_METADATA_HYDRATED;
        }
        if is_ascii {
            flags |= StoredFileRecord::FLAG_ASCII_NAME;
        }
        rec.set_flags(flags);

        if eff_size >= StoredFileRecord::LARGE_SIZE_SENTINEL as u64 {
            rec.file_size32 = StoredFileRecord::LARGE_SIZE_SENTINEL;
            self.large_sizes.insert(init.frn, eff_size);
        } else {
            rec.file_size32 = eff_size as u32;
            self.large_sizes.remove(&init.frn);
        }

        if eff_c_sec > 0 && self.creation_times.len() < MAX_CREATION_TIME_CACHE_ENTRIES {
            self.creation_times.insert(init.frn, eff_c_sec);
            rec.add_flags(StoredFileRecord::FLAG_HAS_CREATION_TIME);
        }

        if let Some(existing_delta) = existing_delta {
            self.records[existing_delta] = rec;
        } else {
            let slot_idx = self.records.len() as u32;
            self.records.push(rec);
            self.insert_delta_slot(init.frn, slot_idx);
            self.live_count += 1;
        }

        if !bulk_import {
            self.compute_single_record_tier(init.frn, &init.file_name);
        }
    }

    /// 增量回填单条记录的磁盘元数据（大小、创建时间、修改时间）并打上 `FLAG_METADATA_HYDRATED`，
    /// 若记录仅位于只读基线层则自动 CoW 提升至 Delta 层；返回更新后的逻辑槽位索引。
    pub fn update_metadata(
        &mut self,
        frn: u64,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
    ) -> Option<u32> {
        if frn == 0 {
            return None;
        }
        let base_count = self.baseline_record_count();
        if let Some(delta_idx) = self.find_delta_slot(frn) {
            {
                let rec = self.records.get_mut(delta_idx)?;
                if rec.is_deleted() {
                    return None;
                }
                rec.add_flags(StoredFileRecord::FLAG_METADATA_HYDRATED);
                if file_size >= StoredFileRecord::LARGE_SIZE_SENTINEL as u64 {
                    rec.file_size32 = StoredFileRecord::LARGE_SIZE_SENTINEL;
                    self.large_sizes.insert(frn, file_size);
                } else {
                    rec.file_size32 = file_size as u32;
                    self.large_sizes.remove(&frn);
                }
                if last_write_time > 0 {
                    rec.last_write_sec = filetime_to_unix_sec(last_write_time);
                }
                let c_sec = filetime_to_unix_sec(creation_time);
                if c_sec > 0 && self.creation_times.len() < MAX_CREATION_TIME_CACHE_ENTRIES {
                    self.creation_times.insert(frn, c_sec);
                    rec.add_flags(StoredFileRecord::FLAG_HAS_CREATION_TIME);
                }
            }
            return Some((base_count + delta_idx) as u32);
        }

        // 若当前仅存在于只读基线层，CoW 提升为 Delta 记录后更新元数据
        let promoted = if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(frn)
            && !self.is_base_masked(base_idx as usize)
            && let Some(b_rec) = base.records().get(base_idx as usize)
        {
            if b_rec.is_deleted() {
                None
            } else {
                let name = base.get_name(b_rec);
                let orig_ctime = self.creation_times.get(&frn).copied().unwrap_or(0) as u64;
                let ctime = if creation_time > 0 {
                    creation_time
                } else if orig_ctime > 0 {
                    unix_sec_to_filetime(orig_ctime as u32)
                } else {
                    0
                };
                let mtime = if last_write_time > 0 {
                    last_write_time
                } else {
                    unix_sec_to_filetime(b_rec.last_write_sec)
                };
                Some(FileRecordInit {
                    frn: b_rec.frn,
                    parent_frn: b_rec.parent_frn,
                    file_name: name,
                    is_directory: b_rec.is_directory(),
                    file_attributes: b_rec.unpack_attributes(),
                    file_size,
                    creation_time: ctime,
                    last_write_time: mtime,
                })
            }
        } else {
            None
        };

        if let Some(init) = promoted {
            self.upsert(&init, true, true);
            return self
                .find_delta_slot(frn)
                .map(|d| (self.baseline_record_count() + d) as u32);
        }
        None
    }

    /// 逻辑删除记录（同时掩蔽基线与标记 Delta 删除位）。
    pub fn erase(&mut self, frn: u64) -> bool {
        let mut removed = false;
        if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(frn)
            && !self.is_base_masked(base_idx as usize)
        {
            self.mask_base_index(base_idx as usize);
            removed = true;
        }
        if let Some(probe_idx) = self.find_delta_probe_index(frn) {
            let rec_slot = self.slots[probe_idx] as usize;
            if let Some(rec) = self.records.get_mut(rec_slot)
                && !rec.is_deleted()
            {
                rec.add_flags(StoredFileRecord::FLAG_DELETED);
                self.live_count = self.live_count.saturating_sub(1);
                removed = true;
            }
            self.slots[probe_idx] = TOMBSTONE_HASH_SLOT;
            self.tombstones += 1;
            self.large_sizes.remove(&frn);
            self.creation_times.remove(&frn);
        }
        removed
    }

    /// 全量重算目录树 `pathTier` 与 `folderPriority`。
    pub fn recompute_hierarchy_metadata(&mut self) {
        let count = self.records.len();
        for idx in 0..count {
            if self.records[idx].is_deleted() {
                continue;
            }
            let frn = self.records[idx].frn;
            let name = self.pool.get_name(
                self.records[idx].name_offset,
                self.records[idx].name_length(),
                self.records[idx].is_ascii_name(),
            );
            self.compute_single_record_tier(frn, &name);
        }
    }

    /// 仅对单个 FRN 重算 `pathTier` 与 `folderPriority`（供 USN 批量合批更新增量调用，避免扫全量 Delta）。
    pub fn recompute_tier_for_frn(&mut self, frn: u64) {
        let Some(delta_idx) = self.find_delta_slot(frn) else {
            return;
        };
        if self.records[delta_idx].is_deleted() {
            return;
        }
        let name = self.pool.get_name(
            self.records[delta_idx].name_offset,
            self.records[delta_idx].name_length(),
            self.records[delta_idx].is_ascii_name(),
        );
        self.compute_single_record_tier(frn, &name);
    }

    fn compute_single_record_tier(&mut self, frn: u64, leaf_name: &str) {
        let lower_leaf = leaf_name.to_lowercase();
        let full_lower = self.build_full_path(frn).to_lowercase();
        let (tier, prio) = classify_path_tier_and_priority(&lower_leaf, &full_lower);
        if let Some(delta_idx) = self.find_delta_slot(frn)
            && let Some(rec) = self.records.get_mut(delta_idx)
        {
            rec.set_path_tier(tier);
            rec.set_folder_priority(prio);
            rec.add_flags(StoredFileRecord::FLAG_TIER_COMPUTED);
        }
    }

    /// 遍历全部存活记录（供快照导出与全局检索使用）。
    pub fn for_each_live<F>(&self, mut visit: F)
    where
        F: FnMut(usize, &StoredFileRecord, bool),
    {
        if let Some(ref base) = self.baseline {
            for (idx, rec) in base.records().iter().enumerate() {
                if !self.is_base_masked(idx) && !rec.is_deleted() {
                    visit(idx, rec, true);
                }
            }
        }
        let base_off = self.baseline_record_count();
        for (idx, rec) in self.records.iter().enumerate() {
            if !rec.is_deleted() {
                visit(base_off + idx, rec, false);
            }
        }
    }

    /// 仅遍历 Delta 存活记录与被删除的基线 FRN（供 EASYDL01 侧车 WAL 导出）。
    pub fn for_each_delta_change<FLive, FDel>(&self, mut on_live: FLive, mut on_deleted: FDel)
    where
        FLive: FnMut(&StoredFileRecord, String, u64, u64, u64),
        FDel: FnMut(u64),
    {
        let mut live_delta_frns = HashSet::with_capacity(self.live_count);
        for rec in &self.records {
            if !rec.is_deleted() {
                live_delta_frns.insert(rec.frn);
                let name = self.record_name(rec, false);
                let sz = self.file_size_of(rec, false);
                let ct = self.creation_time_of(rec);
                let mt = self.last_write_time_of(rec);
                on_live(rec, name, sz, ct, mt);
            }
        }
        if let Some(ref base) = self.baseline {
            let base_records = base.records();
            for (word_idx, &word) in self.base_masked_bits.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let base_idx = (word_idx << 6) | tz;
                    if let Some(rec) = base_records.get(base_idx)
                        && !rec.is_deleted()
                        && !live_delta_frns.contains(&rec.frn)
                    {
                        on_deleted(rec.frn);
                    }
                }
            }
        }
    }

    /// 物化单个逻辑槽位为完整 `SearchResultItem`。
    pub fn materialize_slot(&self, slot: usize) -> Option<SearchResultItem> {
        let (rec, is_base) = self.at(slot)?;
        let full_path = self.build_full_path(rec.frn);
        if full_path.is_empty() {
            return None;
        }
        let file_name = self.record_name(rec, is_base);
        Some(SearchResultItem {
            frn: rec.frn,
            file_name,
            full_path,
            is_directory: rec.is_directory(),
            file_size: if rec.is_directory() {
                0
            } else {
                self.file_size_of(rec, is_base)
            },
            creation_time: self.creation_time_of(rec),
            last_write_time: self.last_write_time_of(rec),
            last_access_time: 0,
            file_attributes: rec.unpack_attributes(),
            path_tier: rec.path_tier(),
            folder_priority: rec.folder_priority(),
            match_rank: 0,
        })
    }

    fn find_delta_probe_index(&self, frn: u64) -> Option<usize> {
        let cap = self.slots.len();
        if cap == 0 || frn == 0 {
            return None;
        }
        let mask = cap - 1;
        let mut idx = (mix_frn_key(frn) as usize) & mask;
        for _ in 0..cap {
            let slot = self.slots[idx];
            if slot == EMPTY_HASH_SLOT {
                return None;
            }
            if slot != TOMBSTONE_HASH_SLOT
                && let Some(rec) = self.records.get(slot as usize)
                && !rec.is_deleted()
                && rec.frn == frn
            {
                return Some(idx);
            }
            idx = (idx + 1) & mask;
        }
        None
    }

    fn find_delta_slot(&self, frn: u64) -> Option<usize> {
        let probe = self.find_delta_probe_index(frn)?;
        Some(self.slots[probe] as usize)
    }

    fn insert_delta_slot(&mut self, frn: u64, record_slot: u32) {
        let needed = min_hash_slots_for_live(self.live_count + self.tombstones + 1);
        if self.slots.len() < needed {
            self.rehash_delta(needed);
        }
        let mask = self.slots.len() - 1;
        let mut idx = (mix_frn_key(frn) as usize) & mask;
        loop {
            let cur = self.slots[idx];
            if cur == EMPTY_HASH_SLOT || cur == TOMBSTONE_HASH_SLOT {
                if cur == TOMBSTONE_HASH_SLOT {
                    self.tombstones = self.tombstones.saturating_sub(1);
                }
                self.slots[idx] = record_slot;
                return;
            }
            idx = (idx + 1) & mask;
        }
    }

    fn rehash_delta(&mut self, min_slots: usize) {
        let new_cap = min_slots.next_power_of_two().max(16);
        let mut new_slots = vec![EMPTY_HASH_SLOT; new_cap];
        let mask = new_cap - 1;
        for (slot_idx, rec) in self.records.iter().enumerate() {
            if rec.is_deleted() {
                continue;
            }
            let mut idx = (mix_frn_key(rec.frn) as usize) & mask;
            while new_slots[idx] != EMPTY_HASH_SLOT {
                idx = (idx + 1) & mask;
            }
            new_slots[idx] = slot_idx as u32;
        }
        self.slots = new_slots;
        self.tombstones = 0;
    }
}

/// 计算路径语义层级与文件夹优先级（与 C++ `computeLeafTierAndPriority` 语义对齐）。
pub fn classify_path_tier_and_priority(lower_leaf: &str, lower_full_path: &str) -> (u8, i32) {
    if lower_full_path.contains(r"\$recycle.bin\")
        || lower_full_path.contains(r"\node_modules\")
        || lower_full_path.contains(r"\.git\")
        || lower_full_path.contains(r"\temp\")
        || lower_full_path.contains(r"\cache\")
        || lower_full_path.contains(r"\recent\")
        || lower_leaf.starts_with("~$")
        || lower_leaf.ends_with(".tmp")
    {
        return (PATH_TIER_TEMP_NOISE, 10);
    }

    let is_shortcut = lower_leaf.ends_with(".lnk")
        || lower_leaf.ends_with(".url")
        || lower_leaf.ends_with(".appref-ms");

    if is_shortcut
        && (lower_full_path.contains(r"\start menu\programs\")
            || lower_full_path.contains(r"\desktop\"))
    {
        return (PATH_TIER_APP_LAUNCHER, 5000);
    }

    if lower_full_path.contains(r"\wechat files\")
        || lower_full_path.contains(r"\tencent files\")
        || lower_full_path.contains(r"\dingtalk\")
        || lower_full_path.contains(r"\feishu\")
    {
        return (PATH_TIER_CHAT_HISTORY, 150);
    }

    if lower_full_path.contains(r"\windows\")
        || lower_full_path.contains(r"\programdata\")
        || lower_full_path.contains(r"\appdata\")
        || lower_full_path.contains(r"\program files")
    {
        return (PATH_TIER_SYSTEM_APP_DATA, 80);
    }

    if is_shortcut {
        return (PATH_TIER_GENERIC_SHORTCUT, 120);
    }

    if lower_full_path.contains(r"\desktop\")
        || lower_full_path.contains(r"\documents\")
        || lower_full_path.contains(r"\downloads\")
    {
        return (PATH_TIER_PRIMARY_USER, 600);
    }

    (PATH_TIER_PRIMARY_USER, 250)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win_utils::unix_sec_to_filetime;

    #[test]
    fn usn_zero_metadata_upsert_preserves_existing_size_and_timestamps() {
        let mut store = FileIndexStore::new(Some('C'), r"C:\".to_string());
        let orig_ctime = unix_sec_to_filetime(1_700_000_000);
        let orig_mtime = unix_sec_to_filetime(1_710_000_000);
        store.upsert(
            &FileRecordInit {
                frn: 200,
                parent_frn: 5,
                file_name: "report.pdf".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 5 * 1024 * 1024 * 1024 + 123, // >4GiB 测试 large_sizes 保留
                creation_time: orig_ctime,
                last_write_time: orig_mtime,
            },
            true,
            false,
        );

        // 模拟 USN 重命名/属性变更事件（size=0, ctime=0, mtime=0, metadata_hydrated=false）
        store.upsert(
            &FileRecordInit {
                frn: 200,
                parent_frn: 5,
                file_name: "report_renamed.pdf".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 0,
                creation_time: 0,
                last_write_time: 0,
            },
            false,
            true,
        );

        let slot = store.find_delta_slot(200).unwrap();
        let rec = &store.records[slot];
        assert!(rec.is_metadata_hydrated());
        assert_eq!(store.file_size_of(rec, false), 5 * 1024 * 1024 * 1024 + 123);
        assert_eq!(store.last_write_time_of(rec), orig_mtime);
        assert_eq!(store.creation_time_of(rec), orig_ctime);
    }

    #[test]
    fn recent_shortcuts_are_demoted_to_temp_noise_tier() {
        let (tier, prio) = classify_path_tier_and_priority(
            "chrome.exe.lnk",
            r"c:\users\alice\appdata\roaming\microsoft\windows\recent\chrome.exe.lnk",
        );
        assert_eq!(tier, PATH_TIER_TEMP_NOISE);
        assert_eq!(prio, 10);

        let (start_tier, start_prio) = classify_path_tier_and_priority(
            "google chrome.lnk",
            r"c:\programdata\microsoft\windows\start menu\programs\google chrome.lnk",
        );
        assert_eq!(start_tier, PATH_TIER_APP_LAUNCHER);
        assert!(start_prio > prio);
    }

    #[test]
    fn delta_upsert_reuses_string_pool_slice_when_filename_unchanged() {
        let mut store = FileIndexStore::new(Some('C'), r"C:\".to_string());
        store.upsert(
            &FileRecordInit {
                frn: 300,
                parent_frn: 5,
                file_name: "project_notes.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 100,
                creation_time: 0,
                last_write_time: 0,
            },
            true,
            false,
        );
        store.upsert(
            &FileRecordInit {
                frn: 301,
                parent_frn: 5,
                file_name: "会议纪要.docx".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 200,
                creation_time: 0,
                last_write_time: 0,
            },
            true,
            false,
        );

        let ascii_len_before = store.pool.ascii_pool.len();
        let wide_len_before = store.pool.wide_pool.len();
        let pinyin_len_before = store.pinyin.len();

        // 同一 FRN 文件名未变化但元数据/属性变更，必须零重复 intern
        store.upsert(
            &FileRecordInit {
                frn: 300,
                parent_frn: 5,
                file_name: "project_notes.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 4096,
                creation_time: 0,
                last_write_time: 0,
            },
            true,
            false,
        );
        store.upsert(
            &FileRecordInit {
                frn: 301,
                parent_frn: 5,
                file_name: "会议纪要.docx".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 8192,
                creation_time: 0,
                last_write_time: 0,
            },
            true,
            false,
        );

        assert_eq!(store.pool.ascii_pool.len(), ascii_len_before);
        assert_eq!(store.pool.wide_pool.len(), wide_len_before);
        assert_eq!(store.pinyin.len(), pinyin_len_before);
        let (rec_ascii, _) = store.find(300).unwrap();
        assert_eq!(store.file_size_of(rec_ascii, false), 4096);
        assert_eq!(store.record_name(rec_ascii, false), "project_notes.txt");
        let (rec_wide, _) = store.find(301).unwrap();
        assert_eq!(store.file_size_of(rec_wide, false), 8192);
        assert_eq!(store.record_name(rec_wide, false), "会议纪要.docx");

        // 文件名真正变化时才新分配字符串池切片
        store.upsert(
            &FileRecordInit {
                frn: 300,
                parent_frn: 5,
                file_name: "project_notes_v2.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 4096,
                creation_time: 0,
                last_write_time: 0,
            },
            true,
            false,
        );
        assert!(store.pool.ascii_pool.len() > ascii_len_before);
        assert_eq!(store.record_name(store.find(300).unwrap().0, false), "project_notes_v2.txt");
    }

    #[test]
    fn dead_delta_slots_count_toward_compaction_threshold() {
        let mut store = FileIndexStore::new(Some('D'), r"D:\".to_string());
        for frn in 10..15u64 {
            store.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn: 5,
                    file_name: format!("temp_{frn}.log"),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 128,
                    creation_time: 0,
                    last_write_time: 0,
                },
                true,
                true,
            );
        }
        assert_eq!(store.delta_live_count(), 5);
        assert_eq!(store.delta_dead_slot_count(), 0);
        assert_eq!(store.delta_record_count(), 5);

        for frn in 10..14u64 {
            assert!(store.erase(frn));
        }
        assert_eq!(store.delta_live_count(), 1);
        assert_eq!(store.delta_dead_slot_count(), 4);
        assert_eq!(store.delta_record_count(), 5);
    }

    #[test]
    fn string_pool_intern_guards_against_u32_overflow() {
        let mut pool = DualTrackStringPool::default();
        assert_eq!(pool.try_intern_with_limit("abcde", 8), Some((0, 5, true)));
        // 超出上限时拒绝追加与回绕
        assert_eq!(pool.try_intern_with_limit("1234", 8), None);
        assert_eq!(pool.ascii_pool.len(), 5);
        // 刚好贴边仍允许
        assert_eq!(pool.try_intern_with_limit("123", 8), Some((5, 3, true)));
        assert_eq!(pool.ascii_pool.len(), 8);

        assert_eq!(pool.try_intern_with_limit("中文测试", 5), Some((0, 4, false)));
        assert_eq!(pool.try_intern_with_limit("溢出", 5), None);
        assert_eq!(pool.wide_pool.len(), 4);

        assert_eq!(pool.try_intern_ascii_bytes_with_limit("py", 9), None);
        assert_eq!(pool.try_intern_ascii_bytes_with_limit("p", 9), Some((8, 1)));
    }
}
