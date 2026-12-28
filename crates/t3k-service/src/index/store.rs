//! 40B 紧凑 `StoredFileRecord`、双轨字符串池、只读基线 + CoW Delta 与目录树语义分层。
//!
//! 二进制布局与 C++ `src/service/FileIndexStore.h` 100% 字节同构（x64 与 ARM64 严格对齐）。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::win_utils::{filetime_to_unix_sec, unix_sec_to_filetime};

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

/// 双轨字符串池（纯 ASCII 走 1B 轨道，非 ASCII 走 UTF-16 2B 轨道）。
#[derive(Debug, Clone, Default)]
pub struct DualTrackStringPool {
    pub ascii_pool: Vec<u8>,
    pub wide_pool: Vec<u16>,
}

impl DualTrackStringPool {
    pub fn intern(&mut self, name: &str) -> (u32, u16, bool) {
        if name.is_ascii() {
            let bytes = name.as_bytes();
            let clamped = bytes.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
            let offset = self.ascii_pool.len() as u32;
            self.ascii_pool.extend_from_slice(&bytes[..clamped]);
            (offset, clamped as u16, true)
        } else {
            let units: Vec<u16> = name.encode_utf16().collect();
            let clamped = units.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
            let offset = self.wide_pool.len() as u32;
            self.wide_pool.extend_from_slice(&units[..clamped]);
            (offset, clamped as u16, false)
        }
    }

    pub fn get_name(&self, offset: u32, len: u16, is_ascii: bool) -> String {
        let start = offset as usize;
        let count = len as usize;
        if is_ascii {
            if start.saturating_add(count) <= self.ascii_pool.len() {
                return String::from_utf8_lossy(&self.ascii_pool[start..start + count]).into_owned();
            }
        } else if start.saturating_add(count) <= self.wide_pool.len() {
            return String::from_utf16_lossy(&self.wide_pool[start..start + count]);
        }
        String::new()
    }

    pub fn clear(&mut self) {
        self.ascii_pool.clear();
        self.wide_pool.clear();
    }

    pub fn approx_bytes(&self) -> u64 {
        (self.ascii_pool.capacity() + self.wide_pool.capacity() * 2) as u64
    }
}

/// 只读 EASYDB03 卷基线快照数据（通过 `Arc` 零拷贝共享，避免重复反序列化）。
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
    pub records: Vec<StoredFileRecord>,
    pub hash_slots: Vec<u32>,
    pub pinyin: Vec<MappedPinyinEntry>,
    pub large_sizes: HashMap<u64, u64>,
    pub ascii_pool: Vec<u8>,
    pub wide_pool: Vec<u16>,
    pub mapped_bytes: u64,
}

impl ReadOnlyVolumeBaseline {
    pub fn find_base_index(&self, frn: u64) -> Option<u32> {
        let cap = self.hash_slots.len();
        if cap == 0 || frn == 0 {
            return None;
        }
        let mask = cap - 1;
        let mut idx = (mix_frn_key(frn) as usize) & mask;
        for _ in 0..cap {
            let slot = self.hash_slots[idx];
            if slot == EMPTY_HASH_SLOT {
                return None;
            }
            if slot != TOMBSTONE_HASH_SLOT
                && let Some(rec) = self.records.get(slot as usize)
                && rec.frn == frn
            {
                return Some(slot);
            }
            idx = (idx + 1) & mask;
        }
        None
    }

    pub fn get_name(&self, rec: &StoredFileRecord) -> String {
        let start = rec.name_offset as usize;
        let count = rec.name_length() as usize;
        if rec.is_ascii_name() {
            if start.saturating_add(count) <= self.ascii_pool.len() {
                return String::from_utf8_lossy(&self.ascii_pool[start..start + count]).into_owned();
            }
        } else if start.saturating_add(count) <= self.wide_pool.len() {
            return String::from_utf16_lossy(&self.wide_pool[start..start + count]);
        }
        String::new()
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
        self.slots.clear();
        self.large_sizes.clear();
        self.creation_times.clear();
        self.live_count = 0;
        self.tombstones = 0;

        let base_live = baseline
            .records
            .iter()
            .filter(|r| !r.is_deleted())
            .count();
        self.base_masked_bits.clear();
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

    pub fn baseline_identity(&self) -> Option<(u64, u64)> {
        let base = self.baseline.as_ref()?;
        if base.baseline_timestamp != 0 && base.baseline_file_size_bytes != 0 {
            Some((base.baseline_timestamp, base.baseline_file_size_bytes))
        } else {
            None
        }
    }

    pub fn baseline_record_count(&self) -> usize {
        self.baseline.as_ref().map_or(0, |b| b.records.len())
    }

    pub fn delta_record_count(&self) -> usize {
        self.live_count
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
        let slot_bytes = (self.slots.capacity() * std::mem::size_of::<u32>()) as u64;
        let mask_bytes = (self.base_masked_bits.capacity() * std::mem::size_of::<u64>()) as u64;
        rec_bytes + slot_bytes + mask_bytes + self.pool.approx_bytes()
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
                && !base.records[base_idx].is_deleted()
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
            let rec = &base.records[slot];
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
            && !base.records[base_idx as usize].is_deleted()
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
                .and_then(|b| b.large_sizes.get(&rec.frn).copied())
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

    pub fn record_name(&self, rec: &StoredFileRecord, is_baseline: bool) -> String {
        if is_baseline {
            self.baseline
                .as_ref()
                .map(|b| b.get_name(rec))
                .unwrap_or_default()
        } else {
            self.pool
                .get_name(rec.name_offset, rec.name_length(), rec.is_ascii_name())
        }
    }

    /// 构建记录的完整路径（含防环深度上限保护，兼容盘符根、目录挂载根与 UNC 根）。
    pub fn build_full_path(&self, frn: u64) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(8);
        let mut seen: HashSet<u64> = HashSet::new();
        let mut cur = frn;
        for _ in 0..128 {
            if cur == 0 || !seen.insert(cur) {
                break;
            }
            let Some((rec, is_base)) = self.find(cur) else {
                break;
            };
            let name = self.record_name(rec, is_base);
            if !name.is_empty() && name != "." {
                parts.push(name);
            }
            if rec.parent_frn == 0 || rec.parent_frn == cur || rec.parent_frn == 5 {
                break;
            }
            cur = rec.parent_frn;
        }
        if parts.is_empty() {
            return String::new();
        }
        parts.reverse();
        let prefix = if !self.mount_root.is_empty() {
            self.mount_root.clone()
        } else if let Some(d) = self.drive_letter {
            format!("{d}:\\")
        } else {
            String::new()
        };
        let mut full = String::with_capacity(prefix.len() + parts.len() * 16);
        full.push_str(&prefix);
        for (idx, seg) in parts.iter().enumerate() {
            if idx > 0 {
                full.push('\\');
            }
            full.push_str(seg);
        }
        full
    }

    /// 插入或更新记录（支持 CoW 自动掩蔽旧基线记录）。
    pub fn upsert(&mut self, init: &FileRecordInit, metadata_hydrated: bool, bulk_import: bool) {
        if init.frn == 0 || init.file_name.is_empty() {
            return;
        }
        // 若存在于基线层，先打掩蔽位
        if let Some(ref base) = self.baseline
            && let Some(base_idx) = base.find_base_index(init.frn)
            && !self.is_base_masked(base_idx as usize)
        {
            self.mask_base_index(base_idx as usize);
        }

        let (name_offset, name_len, is_ascii) = self.pool.intern(&init.file_name);
        let mut rec = StoredFileRecord {
            frn: init.frn,
            parent_frn: init.parent_frn,
            name_offset,
            pinyin_slot: 0,
            file_size32: 0,
            last_write_sec: filetime_to_unix_sec(init.last_write_time),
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
        if metadata_hydrated {
            flags |= StoredFileRecord::FLAG_METADATA_HYDRATED;
        }
        if is_ascii {
            flags |= StoredFileRecord::FLAG_ASCII_NAME;
        }
        rec.set_flags(flags);

        if init.file_size >= StoredFileRecord::LARGE_SIZE_SENTINEL as u64 {
            rec.file_size32 = StoredFileRecord::LARGE_SIZE_SENTINEL;
            self.large_sizes.insert(init.frn, init.file_size);
        } else {
            rec.file_size32 = init.file_size as u32;
            self.large_sizes.remove(&init.frn);
        }

        let c_sec = filetime_to_unix_sec(init.creation_time);
        if c_sec > 0 && self.creation_times.len() < MAX_CREATION_TIME_CACHE_ENTRIES {
            self.creation_times.insert(init.frn, c_sec);
            rec.add_flags(StoredFileRecord::FLAG_HAS_CREATION_TIME);
        }

        if let Some(existing_delta) = self.find_delta_slot(init.frn) {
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
        {
            let b_rec = &base.records[base_idx as usize];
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
            for (idx, rec) in base.records.iter().enumerate() {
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
            for (word_idx, &word) in self.base_masked_bits.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let base_idx = (word_idx << 6) | tz;
                    if let Some(rec) = base.records.get(base_idx)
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
