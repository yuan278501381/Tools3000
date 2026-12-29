//! `EASYDB03` 零拷贝只读快照二进制引擎（100% 字节兼容 C++ `MappedSnapshot.h`）。
//!
//! 二进制契约：
//! - `DbHeaderV3`：固定 64 字节，`magic = 0x3330424459534145` (`"EASYDB03"`)，`version = 3`；
//! - `DbVolumeDirectoryV3`：固定 128 字节，`usn_journal_id` 偏移 104，`reserved3` 偏移 112 (16B Volume GUID)；
//! - `StoredFileRecord`：固定 40 字节；
//! - 原子写盘 + 防 0 记录空壳覆写健康库保护。

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, GetLastError};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_TYPE_DISK, GetFileInformationByHandle, GetFileSizeEx,
    GetFileType, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
};
use windows::core::PCWSTR;

use crate::index::mft_usn::VolumeIndex;
use crate::index::store::{
    AlignedOwnedBytes, BaselineSectionLayout, EMPTY_HASH_SLOT, FileIndexStore,
    MappedLargeSizeEntry, MappedPinyinEntry, MappedSnapshotBacking, ReadOnlyVolumeBaseline,
    SnapshotBytesBacking, StoredFileRecord, min_hash_slots_for_live, mix_frn_key,
};
use crate::query::expression_parsers::compute_pinyin_initials_ascii;
use crate::win_utils::{
    OwnedHandle, current_epoch_ms, ensure_directory_safe_no_reparse, path_contains_reparse_point,
    path_to_wide_null,
};

static SNAPSHOT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub const DB_MAGIC_V3: u64 = 0x3330_4244_5953_4145; // "EASYDB03"
pub const DB_VERSION_V3: u32 = 3;
pub const SECTION_ALIGNMENT: u64 = 8;
pub const MAX_VOLUMES_V3: u32 = 64;
pub const STORED_FILE_RECORD_BYTES_V3: u32 = 40;
pub const VOLUME_FLAG_HAS_GUID: u64 = 1 << 0;

#[inline]
pub const fn align_up_8(v: u64) -> u64 {
    (v + (SECTION_ALIGNMENT - 1)) & !(SECTION_ALIGNMENT - 1)
}

/// 64 字节 EASYDB03 文件头（与 C++ `DbHeaderV3` 逐字节对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct DbHeaderV3 {
    pub magic: u64,
    pub version: u32,
    pub volume_count: u32,
    pub timestamp: u64,
    pub total_records: u64,
    pub file_size_bytes: u64,
    pub header_size: u32,
    pub volume_entry_size: u32,
    pub flags: u32,
    pub record_struct_size: u32,
    pub reserved: u64,
}

const _: () = assert!(std::mem::size_of::<DbHeaderV3>() == 64);

impl Default for DbHeaderV3 {
    fn default() -> Self {
        Self {
            magic: DB_MAGIC_V3,
            version: DB_VERSION_V3,
            volume_count: 0,
            timestamp: 0,
            total_records: 0,
            file_size_bytes: 0,
            header_size: 64,
            volume_entry_size: 128,
            flags: 0,
            record_struct_size: STORED_FILE_RECORD_BYTES_V3,
            reserved: 0,
        }
    }
}

impl DbHeaderV3 {
    pub fn to_le_bytes(&self) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[0..8].copy_from_slice(&self.magic.to_le_bytes());
        b[8..12].copy_from_slice(&self.version.to_le_bytes());
        b[12..16].copy_from_slice(&self.volume_count.to_le_bytes());
        b[16..24].copy_from_slice(&self.timestamp.to_le_bytes());
        b[24..32].copy_from_slice(&self.total_records.to_le_bytes());
        b[32..40].copy_from_slice(&self.file_size_bytes.to_le_bytes());
        b[40..44].copy_from_slice(&self.header_size.to_le_bytes());
        b[44..48].copy_from_slice(&self.volume_entry_size.to_le_bytes());
        b[48..52].copy_from_slice(&self.flags.to_le_bytes());
        b[52..56].copy_from_slice(&self.record_struct_size.to_le_bytes());
        b[56..64].copy_from_slice(&self.reserved.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: &[u8; 64]) -> Self {
        Self {
            magic: u64::from_le_bytes(b[0..8].try_into().unwrap()),
            version: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            volume_count: u32::from_le_bytes(b[12..16].try_into().unwrap()),
            timestamp: u64::from_le_bytes(b[16..24].try_into().unwrap()),
            total_records: u64::from_le_bytes(b[24..32].try_into().unwrap()),
            file_size_bytes: u64::from_le_bytes(b[32..40].try_into().unwrap()),
            header_size: u32::from_le_bytes(b[40..44].try_into().unwrap()),
            volume_entry_size: u32::from_le_bytes(b[44..48].try_into().unwrap()),
            flags: u32::from_le_bytes(b[48..52].try_into().unwrap()),
            record_struct_size: u32::from_le_bytes(b[52..56].try_into().unwrap()),
            reserved: u64::from_le_bytes(b[56..64].try_into().unwrap()),
        }
    }
}

/// 128 字节 EASYDB03 卷目录项（与 C++ `DbVolumeDirectoryV3` 逐字节对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct DbVolumeDirectoryV3 {
    pub drive_letter: u16,
    pub reserved1: u16,
    pub volume_serial: u32,
    pub last_usn: u64,
    pub record_count: u32,
    pub hash_slot_count: u32,
    pub pinyin_count: u32,
    pub large_size_count: u32,
    pub ascii_pool_bytes: u64,
    pub wide_pool_chars: u64,
    pub records_offset: u64,
    pub slots_offset: u64,
    pub pinyin_offset: u64,
    pub large_sizes_offset: u64,
    pub ascii_pool_offset: u64,
    pub wide_pool_offset: u64,
    pub volume_flags: u64,
    pub usn_journal_id: u64,
    pub reserved3: [u8; 16],
}

const _: () = assert!(std::mem::size_of::<DbVolumeDirectoryV3>() == 128);
const _: () = assert!(std::mem::offset_of!(DbVolumeDirectoryV3, usn_journal_id) == 104);
const _: () = assert!(std::mem::offset_of!(DbVolumeDirectoryV3, reserved3) == 112);

impl DbVolumeDirectoryV3 {
    pub fn set_volume_guid(&mut self, guid: [u8; 16]) {
        self.reserved3 = guid;
        self.volume_flags |= VOLUME_FLAG_HAS_GUID;
    }

    pub fn read_volume_guid(&self) -> Option<[u8; 16]> {
        if (self.volume_flags & VOLUME_FLAG_HAS_GUID) == 0 {
            None
        } else {
            Some(self.reserved3)
        }
    }

    pub fn to_le_bytes(&self) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0..2].copy_from_slice(&self.drive_letter.to_le_bytes());
        b[2..4].copy_from_slice(&self.reserved1.to_le_bytes());
        b[4..8].copy_from_slice(&self.volume_serial.to_le_bytes());
        b[8..16].copy_from_slice(&self.last_usn.to_le_bytes());
        b[16..20].copy_from_slice(&self.record_count.to_le_bytes());
        b[20..24].copy_from_slice(&self.hash_slot_count.to_le_bytes());
        b[24..28].copy_from_slice(&self.pinyin_count.to_le_bytes());
        b[28..32].copy_from_slice(&self.large_size_count.to_le_bytes());
        b[32..40].copy_from_slice(&self.ascii_pool_bytes.to_le_bytes());
        b[40..48].copy_from_slice(&self.wide_pool_chars.to_le_bytes());
        b[48..56].copy_from_slice(&self.records_offset.to_le_bytes());
        b[56..64].copy_from_slice(&self.slots_offset.to_le_bytes());
        b[64..72].copy_from_slice(&self.pinyin_offset.to_le_bytes());
        b[72..80].copy_from_slice(&self.large_sizes_offset.to_le_bytes());
        b[80..88].copy_from_slice(&self.ascii_pool_offset.to_le_bytes());
        b[88..96].copy_from_slice(&self.wide_pool_offset.to_le_bytes());
        b[96..104].copy_from_slice(&self.volume_flags.to_le_bytes());
        b[104..112].copy_from_slice(&self.usn_journal_id.to_le_bytes());
        b[112..128].copy_from_slice(&self.reserved3);
        b
    }

    pub fn from_le_bytes(b: &[u8; 128]) -> Self {
        let mut reserved3 = [0u8; 16];
        reserved3.copy_from_slice(&b[112..128]);
        Self {
            drive_letter: u16::from_le_bytes(b[0..2].try_into().unwrap()),
            reserved1: u16::from_le_bytes(b[2..4].try_into().unwrap()),
            volume_serial: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            last_usn: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            record_count: u32::from_le_bytes(b[16..20].try_into().unwrap()),
            hash_slot_count: u32::from_le_bytes(b[20..24].try_into().unwrap()),
            pinyin_count: u32::from_le_bytes(b[24..28].try_into().unwrap()),
            large_size_count: u32::from_le_bytes(b[28..32].try_into().unwrap()),
            ascii_pool_bytes: u64::from_le_bytes(b[32..40].try_into().unwrap()),
            wide_pool_chars: u64::from_le_bytes(b[40..48].try_into().unwrap()),
            records_offset: u64::from_le_bytes(b[48..56].try_into().unwrap()),
            slots_offset: u64::from_le_bytes(b[56..64].try_into().unwrap()),
            pinyin_offset: u64::from_le_bytes(b[64..72].try_into().unwrap()),
            large_sizes_offset: u64::from_le_bytes(b[72..80].try_into().unwrap()),
            ascii_pool_offset: u64::from_le_bytes(b[80..88].try_into().unwrap()),
            wide_pool_offset: u64::from_le_bytes(b[88..96].try_into().unwrap()),
            volume_flags: u64::from_le_bytes(b[96..104].try_into().unwrap()),
            usn_journal_id: u64::from_le_bytes(b[104..112].try_into().unwrap()),
            reserved3,
        }
    }
}

/// 导出单卷快照的输入描述。
pub struct VolumeSnapshotInput<'a> {
    pub drive_letter: Option<char>,
    pub volume_serial: u32,
    pub last_usn: u64,
    pub usn_journal_id: u64,
    pub guid_bytes: Option<[u8; 16]>,
    pub store: &'a FileIndexStore,
}

/// 磁盘快照统计信息（用于 `getDbStats`）。
#[derive(Debug, Clone, Default)]
pub struct SnapshotFileStats {
    pub exists: bool,
    pub file_size: u64,
    pub timestamp: u64,
    pub total_records: u64,
    pub volume_count: u32,
}

/// 已校验加载的 EASYDB03 快照镜像。
#[derive(Debug, Clone)]
pub struct LoadedSnapshotV3 {
    pub header: DbHeaderV3,
    pub volumes: Vec<Arc<ReadOnlyVolumeBaseline>>,
}

/// 探测既有 EASYDB03 快照头统计（轻量仅读前 64 字节）。
pub fn inspect_snapshot_stats(db_path: &Path) -> SnapshotFileStats {
    let Ok(meta) = fs::metadata(db_path) else {
        return SnapshotFileStats::default();
    };
    if !meta.is_file() || meta.len() < 64 {
        return SnapshotFileStats::default();
    }
    let Ok(mut f) = File::open(db_path) else {
        return SnapshotFileStats::default();
    };
    let mut head_buf = [0u8; 64];
    if f.read_exact(&mut head_buf).is_err() {
        return SnapshotFileStats::default();
    }
    let hdr = DbHeaderV3::from_le_bytes(&head_buf);
    if hdr.magic != DB_MAGIC_V3 || hdr.version != DB_VERSION_V3 {
        return SnapshotFileStats::default();
    }
    SnapshotFileStats {
        exists: true,
        file_size: meta.len(),
        timestamp: hdr.timestamp,
        total_records: hdr.total_records,
        volume_count: hdr.volume_count,
    }
}

struct VolumeMetaHeader {
    drive_letter: Option<char>,
    volume_serial: u32,
    last_usn: u64,
    usn_journal_id: u64,
    guid_bytes: Option<[u8; 16]>,
}

fn align_writer_to_8(writer: &mut BufWriter<File>, cursor: &mut u64) -> Result<(), String> {
    let target = align_up_8(*cursor);
    if target > *cursor {
        let pad = (target - *cursor) as usize;
        let zeros = [0u8; 8];
        writer
            .write_all(&zeros[..pad])
            .map_err(|e| format!("write snapshot alignment pad failed: {e}"))?;
        *cursor = target;
    }
    Ok(())
}

/// 流式编码单个卷并直接顺序落盘（含拼音区段），写完即释放单卷暂态缓冲，绝不同时缓存多卷字节。
fn write_single_volume_sections(
    writer: &mut BufWriter<File>,
    cursor: &mut u64,
    meta: &VolumeMetaHeader,
    store: &FileIndexStore,
) -> Result<(DbVolumeDirectoryV3, u64), String> {
    let live_hint = store.live_count();
    let mut compacted_records: Vec<StoredFileRecord> = Vec::with_capacity(live_hint);
    let mut name_ascii_pool: Vec<u8> = Vec::new();
    let mut wide_pool: Vec<u16> = Vec::new();
    let mut pinyin_entries: Vec<MappedPinyinEntry> = Vec::new();
    let mut pinyin_ascii_pool: Vec<u8> = Vec::new();
    let mut large_entries: Vec<MappedLargeSizeEntry> = Vec::new();

    // offset 0 保留为空哨兵（100% 对齐 C++ DatabaseManager.cpp）
    name_ascii_pool.push(0u8);
    wide_pool.push(0u16);

    store.for_each_live(|_, rec, is_base| {
        let name = store.record_name_cow(rec, is_base);
        let mut cloned = *rec;
        cloned.clear_flags(
            StoredFileRecord::FLAG_DELETED | StoredFileRecord::FLAG_HAS_CREATION_TIME,
        );
        cloned.pinyin_slot = 0;

        if name.is_ascii() {
            let bytes = name.as_bytes();
            let clamped = bytes.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
            if clamped > 0 {
                cloned.name_offset = name_ascii_pool.len() as u32;
                name_ascii_pool.extend_from_slice(&bytes[..clamped]);
            } else {
                cloned.name_offset = 0;
            }
            cloned.set_name_length(clamped as u16);
            cloned.add_flags(StoredFileRecord::FLAG_ASCII_NAME);
        } else {
            let units: Vec<u16> = name.encode_utf16().collect();
            let clamped = units.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
            if clamped > 0 {
                cloned.name_offset = wide_pool.len() as u32;
                wide_pool.extend_from_slice(&units[..clamped]);
            } else {
                cloned.name_offset = 0;
            }
            cloned.set_name_length(clamped as u16);
            cloned.clear_flags(StoredFileRecord::FLAG_ASCII_NAME);
        }

        // 持久化拼音首字母区段：优先复用已存拼音，缺失且为非 ASCII 文件名时即时计算补全
        let py_cow: Option<Cow<'_, str>> =
            if let Some(existing_py) = store.raw_pinyin_ascii(rec, is_base) {
                Some(Cow::Borrowed(existing_py))
            } else if !name.is_ascii() {
                let computed = compute_pinyin_initials_ascii(&name);
                if computed.is_empty() {
                    None
                } else {
                    Some(Cow::Owned(computed))
                }
            } else {
                None
            };

        if let Some(py_str) = py_cow.as_deref()
            && !py_str.is_empty()
        {
            if pinyin_entries.is_empty() {
                // index 0 固定保留为 "无拼音" 哨兵（对齐 MappedSnapshot.h）
                pinyin_entries.push(MappedPinyinEntry::default());
            }
            let py_bytes = py_str.as_bytes();
            let py_clamped = py_bytes.len().min(u16::MAX as usize);
            let rel_off = pinyin_ascii_pool.len() as u32;
            pinyin_ascii_pool.extend_from_slice(&py_bytes[..py_clamped]);
            let py_slot = pinyin_entries.len() as u32;
            pinyin_entries.push(MappedPinyinEntry {
                initials_offset: rel_off,
                initials_length: py_clamped as u16,
                is_ascii: 1,
                reserved: 0,
            });
            cloned.pinyin_slot = py_slot;
        }

        let full_sz = store.file_size_of(rec, is_base);
        if full_sz >= StoredFileRecord::LARGE_SIZE_SENTINEL as u64 {
            cloned.file_size32 = StoredFileRecord::LARGE_SIZE_SENTINEL;
            large_entries.push(MappedLargeSizeEntry {
                frn: cloned.frn,
                file_size: full_sz,
            });
        } else {
            cloned.file_size32 = full_sz as u32;
        }
        compacted_records.push(cloned);
    });

    let rec_count = compacted_records.len();
    let name_ascii_base = name_ascii_pool.len() as u32;
    let total_ascii_bytes = (name_ascii_pool.len() as u64) + (pinyin_ascii_pool.len() as u64);
    let total_wide_chars = wide_pool.len() as u64;
    if total_ascii_bytes > u32::MAX as u64 || total_wide_chars > u32::MAX as u64 {
        return Err("EASYDB03 string pool exceeds u32 offset limit".to_string());
    }

    // 修正拼音区段中指向拼接后 ascii_pool 尾部的绝对偏移量
    for entry in pinyin_entries.iter_mut().skip(1) {
        entry.initials_offset = entry.initials_offset.saturating_add(name_ascii_base);
    }

    let hash_cap = if rec_count == 0 {
        0usize
    } else {
        min_hash_slots_for_live(rec_count)
    };
    let mut hash_slots = vec![EMPTY_HASH_SLOT; hash_cap];
    if hash_cap > 0 {
        let mask = hash_cap - 1;
        for (slot_idx, rec) in compacted_records.iter().enumerate() {
            let mut idx = (mix_frn_key(rec.frn) as usize) & mask;
            while hash_slots[idx] != EMPTY_HASH_SLOT {
                idx = (idx + 1) & mask;
            }
            hash_slots[idx] = slot_idx as u32;
        }
    }

    // 区段 1: StoredFileRecord[rec_count]
    align_writer_to_8(writer, cursor)?;
    let records_offset = if rec_count > 0 { *cursor } else { 0 };
    for rec in &compacted_records {
        writer
            .write_all(&rec.to_le_bytes())
            .map_err(|e| format!("write snapshot records failed: {e}"))?;
        *cursor += 40;
    }
    drop(compacted_records);

    // 区段 2: hash_slots[hash_cap]
    align_writer_to_8(writer, cursor)?;
    let slots_offset = if hash_cap > 0 { *cursor } else { 0 };
    for s in &hash_slots {
        writer
            .write_all(&s.to_le_bytes())
            .map_err(|e| format!("write snapshot slots failed: {e}"))?;
        *cursor += 4;
    }
    drop(hash_slots);

    // 区段 3: MappedPinyinEntry[pinyin_count]
    align_writer_to_8(writer, cursor)?;
    let pinyin_count = pinyin_entries.len();
    let pinyin_offset = if pinyin_count > 0 { *cursor } else { 0 };
    for entry in &pinyin_entries {
        let mut buf = [0u8; 8];
        buf[0..4].copy_from_slice(&entry.initials_offset.to_le_bytes());
        buf[4..6].copy_from_slice(&entry.initials_length.to_le_bytes());
        buf[6] = entry.is_ascii;
        buf[7] = entry.reserved;
        writer
            .write_all(&buf)
            .map_err(|e| format!("write snapshot pinyin failed: {e}"))?;
        *cursor += 8;
    }
    drop(pinyin_entries);

    // 区段 4: MappedLargeSizeEntry[large_size_count]
    align_writer_to_8(writer, cursor)?;
    let large_count = large_entries.len();
    let large_sizes_offset = if large_count > 0 { *cursor } else { 0 };
    for entry in &large_entries {
        let mut buf = [0u8; 16];
        buf[0..8].copy_from_slice(&entry.frn.to_le_bytes());
        buf[8..16].copy_from_slice(&entry.file_size.to_le_bytes());
        writer
            .write_all(&buf)
            .map_err(|e| format!("write snapshot large sizes failed: {e}"))?;
        *cursor += 16;
    }
    drop(large_entries);

    // 区段 5: ascii_pool (文件名 ASCII + 拼音首字母 ASCII)
    align_writer_to_8(writer, cursor)?;
    let ascii_pool_offset = if total_ascii_bytes > 0 { *cursor } else { 0 };
    writer
        .write_all(&name_ascii_pool)
        .map_err(|e| format!("write snapshot ascii names failed: {e}"))?;
    *cursor += name_ascii_pool.len() as u64;
    drop(name_ascii_pool);
    if !pinyin_ascii_pool.is_empty() {
        writer
            .write_all(&pinyin_ascii_pool)
            .map_err(|e| format!("write snapshot ascii pinyin failed: {e}"))?;
        *cursor += pinyin_ascii_pool.len() as u64;
    }
    drop(pinyin_ascii_pool);

    // 区段 6: wide_pool (UTF-16LE)
    align_writer_to_8(writer, cursor)?;
    let wide_pool_offset = if total_wide_chars > 0 { *cursor } else { 0 };
    for u in &wide_pool {
        writer
            .write_all(&u.to_le_bytes())
            .map_err(|e| format!("write snapshot wide pool failed: {e}"))?;
        *cursor += 2;
    }
    drop(wide_pool);

    let mut dir = DbVolumeDirectoryV3 {
        drive_letter: meta
            .drive_letter
            .map(|c| c.to_ascii_uppercase() as u16)
            .unwrap_or(0),
        reserved1: 0,
        volume_serial: meta.volume_serial,
        last_usn: meta.last_usn,
        record_count: rec_count as u32,
        hash_slot_count: hash_cap as u32,
        pinyin_count: pinyin_count as u32,
        large_size_count: large_count as u32,
        ascii_pool_bytes: total_ascii_bytes,
        wide_pool_chars: total_wide_chars,
        records_offset,
        slots_offset,
        pinyin_offset,
        large_sizes_offset,
        ascii_pool_offset,
        wide_pool_offset,
        volume_flags: 0,
        usn_journal_id: meta.usn_journal_id,
        reserved3: [0u8; 16],
    };
    if let Some(guid) = meta.guid_bytes {
        dir.set_volume_guid(guid);
    }

    Ok((dir, rec_count as u64))
}

/// Windows 活跃只读 mmap 无中断 A/B 原子替换协议（对齐 `DatabaseManager.cpp`）。
fn atomic_replace_snapshot_file(tmp_path: &Path, db_path: &Path) -> Result<(), String> {
    let wide_tmp = path_to_wide_null(tmp_path);
    let wide_dst = path_to_wide_null(db_path);
    // SAFETY: wide_tmp / wide_dst 以 NUL 结尾。
    let first_move = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if first_move.is_ok() {
        return Ok(());
    }
    let err = unsafe { GetLastError() };
    if err != ERROR_SHARING_VIOLATION && err != ERROR_ACCESS_DENIED {
        let _ = fs::remove_file(tmp_path);
        return Err(format!("atomic replace snapshot failed (win32={})", err.0));
    }

    // 旧 db_path 当前正被本进程只读 mmap 持有（FILE_SHARE_READ | FILE_SHARE_DELETE），
    // 允许同卷原子重命名为 .old.<pid>.<seq>，旧视图 100% 稳定可读，随后把 tmp_path 晋升到位。
    let pid = std::process::id();
    let seq = SNAPSHOT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = db_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Tools3000.db");
    let stale_path = db_path.with_file_name(format!("{base_name}.old.{pid}.{seq}"));
    let wide_stale = path_to_wide_null(&stale_path);
    // SAFETY: wide_dst / wide_stale 以 NUL 结尾。
    let move_aside = unsafe {
        MoveFileExW(
            PCWSTR(wide_dst.as_ptr()),
            PCWSTR(wide_stale.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        )
    };
    if let Err(e) = move_aside {
        let _ = fs::remove_file(tmp_path);
        return Err(format!("move active mapped snapshot aside failed: {e}"));
    }

    // SAFETY: wide_tmp / wide_dst 以 NUL 结尾。
    let promote = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if let Err(e) = promote {
        // 回滚旧文件至原路径，确保磁盘上始终保留完整快照
        unsafe {
            let _ = MoveFileExW(
                PCWSTR(wide_stale.as_ptr()),
                PCWSTR(wide_dst.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            );
        }
        let _ = fs::remove_file(tmp_path);
        return Err(format!("promote temp snapshot after moving stale backup failed: {e}"));
    }
    Ok(())
}

/// 清理历史 A/B 热替换遗留的 `Tools3000.db.old.*` 过时映射文件。
pub fn cleanup_stale_snapshot_files(db_path: &Path) {
    let Some(parent) = db_path.parent() else {
        return;
    };
    let Some(file_name) = db_path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let old_prefix = format!("{file_name}.old.");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for ent in entries.flatten() {
        let name = ent.file_name();
        if let Some(s) = name.to_str()
            && s.starts_with(&old_prefix)
        {
            let p = ent.path();
            if !path_contains_reparse_point(&p) {
                let _ = fs::remove_file(p);
            }
        }
    }
}

fn save_snapshot_v3_streaming_impl<F>(
    db_path: &Path,
    volume_count: usize,
    mut write_each: F,
) -> Result<DbHeaderV3, String>
where
    F: FnMut(usize, &mut BufWriter<File>, &mut u64) -> Result<(DbVolumeDirectoryV3, u64), String>,
{
    if db_path.as_os_str().is_empty() {
        return Err("snapshot path is empty".to_string());
    }
    if path_contains_reparse_point(db_path) {
        return Err("refusing to write snapshot through reparse point".to_string());
    }
    if volume_count > MAX_VOLUMES_V3 as usize {
        return Err("volume count exceeds EASYDB03 limit".to_string());
    }
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
        && !ensure_directory_safe_no_reparse(parent)
    {
        return Err("create safe snapshot dir failed".to_string());
    }

    let pid = std::process::id();
    let seq = SNAPSHOT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = db_path.with_file_name(format!(
        "{}.tmp.{pid}.{seq}",
        db_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Tools3000.db")
    ));

    let write_res = (|| -> Result<DbHeaderV3, String> {
        let file = File::create(&tmp_path).map_err(|e| format!("create snapshot tmp failed: {e}"))?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        let header_and_dir_bytes = align_up_8(64 + (volume_count as u64) * 128);
        let placeholder = vec![0u8; header_and_dir_bytes as usize];
        writer
            .write_all(&placeholder)
            .map_err(|e| format!("write snapshot header placeholder failed: {e}"))?;
        let mut cursor = header_and_dir_bytes;

        let mut dirs = Vec::with_capacity(volume_count);
        let mut grand_total_records: u64 = 0;

        for idx in 0..volume_count {
            let (dir, rec_cnt) = write_each(idx, &mut writer, &mut cursor)?;
            grand_total_records = grand_total_records.saturating_add(rec_cnt);
            dirs.push(dir);
        }

        if grand_total_records == 0 {
            let existing = inspect_snapshot_stats(db_path);
            if existing.exists && existing.total_records > 0 {
                return Err("refusing to overwrite healthy snapshot with 0 records".to_string());
            }
        }

        align_writer_to_8(&mut writer, &mut cursor)?;
        let total_file_bytes = cursor;

        let header = DbHeaderV3 {
            magic: DB_MAGIC_V3,
            version: DB_VERSION_V3,
            volume_count: dirs.len() as u32,
            timestamp: current_epoch_ms().max(1),
            total_records: grand_total_records,
            file_size_bytes: total_file_bytes,
            header_size: 64,
            volume_entry_size: 128,
            flags: 0,
            record_struct_size: STORED_FILE_RECORD_BYTES_V3,
            reserved: 0,
        };

        writer
            .flush()
            .map_err(|e| format!("flush snapshot payload failed: {e}"))?;
        let mut inner_file = writer
            .into_inner()
            .map_err(|e| format!("unwrap snapshot BufWriter failed: {e}"))?;
        inner_file
            .seek(SeekFrom::Start(0))
            .map_err(|e| format!("seek snapshot header failed: {e}"))?;
        inner_file
            .write_all(&header.to_le_bytes())
            .map_err(|e| format!("write snapshot header failed: {e}"))?;
        for dir in &dirs {
            inner_file
                .write_all(&dir.to_le_bytes())
                .map_err(|e| format!("write snapshot directory failed: {e}"))?;
        }
        inner_file
            .flush()
            .map_err(|e| format!("flush snapshot header failed: {e}"))?;
        inner_file
            .sync_all()
            .map_err(|e| format!("sync snapshot tmp failed: {e}"))?;
        Ok(header)
    })();

    let header = match write_res {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
    };

    atomic_replace_snapshot_file(&tmp_path, db_path)?;
    Ok(header)
}

/// 原子写出 `EASYDB03` 快照文件（含拼音区段、流式分卷写盘、活跃 mmap 热替换与防 0 记录空壳覆写健康库铁律）。
pub fn save_snapshot_v3(
    db_path: &Path,
    volumes: &[VolumeSnapshotInput<'_>],
) -> Result<DbHeaderV3, String> {
    save_snapshot_v3_streaming_impl(db_path, volumes.len(), |idx, writer, cursor| {
        let v = &volumes[idx];
        let meta = VolumeMetaHeader {
            drive_letter: v.drive_letter,
            volume_serial: v.volume_serial,
            last_usn: v.last_usn,
            usn_journal_id: v.usn_journal_id,
            guid_bytes: v.guid_bytes,
        };
        write_single_volume_sections(writer, cursor, &meta, v.store)
    })
}

pub type ExportedVolumeMeta = (usize, u64, u64);

/// 零克隆逐卷顺序写出 `EASYDB03` 快照（单次仅持有一卷短暂读锁，彻底消除多卷克隆翻倍爆内存！）。
///
/// 返回 `(DbHeaderV3, Vec<(dir_index, exported_generation, exported_usn)>)`，便于调用方立即热切新只读 mmap 基线。
pub fn save_snapshot_v3_from_volumes(
    db_path: &Path,
    volumes: &[Arc<VolumeIndex>],
) -> Result<(DbHeaderV3, Vec<ExportedVolumeMeta>), String> {
    let mut exported_meta: Vec<(usize, u64, u64)> = Vec::with_capacity(volumes.len());
    let header = save_snapshot_v3_streaming_impl(db_path, volumes.len(), |idx, writer, cursor| {
        let vol = &volumes[idx];
        let exported_gen = vol.index_generation();
        let exported_usn = vol.current_usn();
        let meta = VolumeMetaHeader {
            drive_letter: vol.desc.drive_letter,
            volume_serial: vol.desc.volume_serial,
            last_usn: exported_usn,
            usn_journal_id: vol.usn_journal_id(),
            guid_bytes: if vol.desc.has_guid_bytes {
                Some(vol.desc.guid_bytes)
            } else {
                None
            },
        };
        let res = vol.with_store_read(|store| write_single_volume_sections(writer, cursor, &meta, store))?;
        exported_meta.push((idx, exported_gen, exported_usn));
        Ok(res)
    })?;
    Ok((header, exported_meta))
}

fn checked_range(offset: u64, byte_len: u64, min_start: u64, total_bytes: u64) -> bool {
    if byte_len == 0 {
        return offset <= total_bytes;
    }
    if (offset & (SECTION_ALIGNMENT - 1)) != 0 {
        return false;
    }
    if offset < min_start || offset > total_bytes {
        return false;
    }
    byte_len <= total_bytes - offset
}

/// 使用 Win32 `CreateFileMappingW` + `MapViewOfFile(FILE_MAP_READ)` 真零拷贝只读加载 `EASYDB03` 快照。
///
/// 不再使用 `std::fs::read` 拷贝整库进私有堆：映射页直接由 Windows 内核页缓存托管，
/// 且以 `FILE_SHARE_READ | FILE_SHARE_DELETE` 打开阻断外部修改同时允许同进程 A/B 热替换。
pub fn load_snapshot_v3(db_path: &Path) -> Result<LoadedSnapshotV3, String> {
    if db_path.as_os_str().is_empty() || path_contains_reparse_point(db_path) {
        return Err("invalid or reparse-point snapshot path".to_string());
    }

    let wide = path_to_wide_null(db_path);
    // SAFETY: wide 为 NUL 终止 UTF-16 路径；仅共享读与删（排除 FILE_SHARE_WRITE）保证映射视图不可变。
    let raw_file = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|e| format!("open snapshot for mmap failed: {e}"))?;
    let owned_file = OwnedHandle::new(raw_file)
        .ok_or_else(|| "CreateFileW returned invalid snapshot handle".to_string())?;

    // SAFETY: owned_file 为已打开的有效文件句柄。
    if unsafe { GetFileType(owned_file.raw()) } != FILE_TYPE_DISK {
        return Err("snapshot handle is not a regular disk file".to_string());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: info 有效可写。
    if unsafe { GetFileInformationByHandle(owned_file.raw(), &mut info).is_err() }
        || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
    {
        return Err("snapshot target is directory or reparse point".to_string());
    }

    let mut file_size: i64 = 0;
    // SAFETY: file_size 指向有效栈变量。
    unsafe { GetFileSizeEx(owned_file.raw(), &mut file_size) }
        .map_err(|e| format!("GetFileSizeEx snapshot failed: {e}"))?;
    if file_size < 64 {
        return Err("snapshot shorter than 64B header".to_string());
    }
    let total_bytes = usize::try_from(file_size)
        .map_err(|_| "snapshot file size exceeds address space".to_string())?;

    // SAFETY: owned_file 以只读打开，PAGE_READONLY 创建匿名只读映射区段。
    let raw_mapping = unsafe {
        CreateFileMappingW(
            owned_file.raw(),
            None,
            PAGE_READONLY,
            0,
            0,
            PCWSTR::null(),
        )
    }
    .map_err(|e| format!("CreateFileMappingW snapshot failed: {e}"))?;
    let owned_mapping = OwnedHandle::new(raw_mapping)
        .ok_or_else(|| "CreateFileMappingW returned invalid handle".to_string())?;

    // SAFETY: owned_mapping 为只读映射对象，FILE_MAP_READ 映射完整文件视图。
    let view = unsafe { MapViewOfFile(owned_mapping.raw(), FILE_MAP_READ, 0, 0, total_bytes) };
    if view.Value.is_null() {
        return Err("MapViewOfFile(FILE_MAP_READ) snapshot failed".to_string());
    }

    let backing = SnapshotBytesBacking::Mapped(Arc::new(MappedSnapshotBacking::from_parts(
        owned_file,
        owned_mapping,
        view,
        total_bytes,
    )));
    parse_snapshot_v3_from_backing(backing)
}

/// 从内存字节切片严格解析并校验 `EASYDB03` 快照（便于纯内存单测和损坏注入测试）。
pub fn parse_snapshot_v3_bytes(data: &[u8]) -> Result<LoadedSnapshotV3, String> {
    let backing = SnapshotBytesBacking::Owned(Arc::new(AlignedOwnedBytes::from_slice(data)));
    parse_snapshot_v3_from_backing(backing)
}

fn parse_snapshot_v3_from_backing(backing: SnapshotBytesBacking) -> Result<LoadedSnapshotV3, String> {
    let data = backing.as_bytes();
    let total_bytes = data.len() as u64;
    if total_bytes < 64 {
        return Err("snapshot shorter than 64B header".to_string());
    }
    let hdr_bytes: [u8; 64] = data[0..64].try_into().unwrap();
    let header = DbHeaderV3::from_le_bytes(&hdr_bytes);
    if header.magic != DB_MAGIC_V3
        || header.version != DB_VERSION_V3
        || header.header_size != 64
        || header.volume_entry_size != 128
        || header.record_struct_size != STORED_FILE_RECORD_BYTES_V3
        || header.file_size_bytes != total_bytes
        || header.volume_count > MAX_VOLUMES_V3
    {
        return Err("corrupted or mismatched EASYDB03 header".to_string());
    }

    let min_payload = 64u64
        .checked_add((header.volume_count as u64) * 128)
        .ok_or_else(|| "volume directory overflow".to_string())?;
    if min_payload > total_bytes {
        return Err("truncated EASYDB03 volume directory".to_string());
    }

    let mut volumes = Vec::with_capacity(header.volume_count as usize);
    for i in 0..header.volume_count as usize {
        let off = 64 + i * 128;
        let dir_bytes: [u8; 128] = data[off..off + 128].try_into().unwrap();
        let dir = DbVolumeDirectoryV3::from_le_bytes(&dir_bytes);

        let drive_letter = if dir.drive_letter == 0 {
            None
        } else if dir.drive_letter <= 0x7F {
            let c = (dir.drive_letter as u8 as char).to_ascii_uppercase();
            if c.is_ascii_alphabetic() {
                Some(c)
            } else {
                return Err("invalid drive letter in EASYDB03 directory".to_string());
            }
        } else {
            return Err("non-ascii drive letter in EASYDB03 directory".to_string());
        };

        if dir.ascii_pool_bytes > u32::MAX as u64 || dir.wide_pool_chars > u32::MAX as u64 {
            return Err("EASYDB03 pool size exceeds u32 offset limit".to_string());
        }

        if dir.record_count > 0
            && (!dir.hash_slot_count.is_power_of_two() || dir.hash_slot_count < dir.record_count)
        {
            return Err("invalid hash_slot_count in EASYDB03 directory".to_string());
        }

        let rec_bytes = (dir.record_count as u64) * 40;
        let slot_bytes = (dir.hash_slot_count as u64) * 4;
        let py_bytes = (dir.pinyin_count as u64) * 8;
        let large_bytes = (dir.large_size_count as u64) * 16;
        let wide_bytes = dir
            .wide_pool_chars
            .checked_mul(2)
            .ok_or_else(|| "wide_pool_chars overflow".to_string())?;

        if !checked_range(dir.records_offset, rec_bytes, min_payload, total_bytes)
            || !checked_range(dir.slots_offset, slot_bytes, min_payload, total_bytes)
            || !checked_range(dir.pinyin_offset, py_bytes, min_payload, total_bytes)
            || !checked_range(dir.large_sizes_offset, large_bytes, min_payload, total_bytes)
            || !checked_range(
                dir.ascii_pool_offset,
                dir.ascii_pool_bytes,
                min_payload,
                total_bytes,
            )
            || !checked_range(dir.wide_pool_offset, wide_bytes, min_payload, total_bytes)
        {
            return Err("EASYDB03 section out of bounds or unaligned".to_string());
        }

        let guid = dir.read_volume_guid();
        let mapped_bytes =
            rec_bytes + slot_bytes + py_bytes + large_bytes + dir.ascii_pool_bytes + wide_bytes;
        let baseline = ReadOnlyVolumeBaseline::from_backing(
            backing.clone(),
            BaselineSectionLayout {
                drive_letter,
                volume_serial: dir.volume_serial,
                last_usn: dir.last_usn,
                usn_journal_id: dir.usn_journal_id,
                guid_bytes: guid.unwrap_or([0u8; 16]),
                has_guid: guid.is_some(),
                baseline_timestamp: header.timestamp,
                baseline_file_size_bytes: header.file_size_bytes,
                records_offset: dir.records_offset as usize,
                record_count: dir.record_count as usize,
                slots_offset: dir.slots_offset as usize,
                hash_slot_count: dir.hash_slot_count as usize,
                pinyin_offset: dir.pinyin_offset as usize,
                pinyin_count: dir.pinyin_count as usize,
                large_sizes_offset: dir.large_sizes_offset as usize,
                large_size_count: dir.large_size_count as usize,
                ascii_pool_offset: dir.ascii_pool_offset as usize,
                ascii_pool_bytes: dir.ascii_pool_bytes as usize,
                wide_pool_offset: dir.wide_pool_offset as usize,
                wide_pool_chars: dir.wide_pool_chars as usize,
                mapped_bytes,
            },
        )?;
        volumes.push(Arc::new(baseline));
    }

    Ok(LoadedSnapshotV3 { header, volumes })
}

/// 判定快照保存的 `UsnJournalID` 与实时卷是否失配（旧快照为 0 保持向下兼容）。
pub const fn should_rebuild_for_usn_journal_id_mismatch(
    saved_journal_id: u64,
    current_journal_id: u64,
) -> bool {
    saved_journal_id != 0 && saved_journal_id != current_journal_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::store::FileRecordInit;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn mmap_readonly_roundtrip_persists_pinyin_and_supports_ab_hot_replace() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "t3k_snap_mmap_test_{}_{ts}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("Tools3000.db");

        let mut store = FileIndexStore::new(Some('C'), r"C:\".to_string());
        store.upsert(
            &FileRecordInit {
                frn: 10,
                parent_frn: 5,
                file_name: "核心架构文档.pdf".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 4096,
                ..Default::default()
            },
            true,
            false,
        );
        store.upsert(
            &FileRecordInit {
                frn: 11,
                parent_frn: 5,
                file_name: "readme.md".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 128,
                ..Default::default()
            },
            true,
            false,
        );

        let inputs = [VolumeSnapshotInput {
            drive_letter: Some('C'),
            volume_serial: 0x1122_3344,
            last_usn: 512,
            usn_journal_id: 77_889_900,
            guid_bytes: None,
            store: &store,
        }];
        let hdr = save_snapshot_v3(&db_path, &inputs).expect("save EASYDB03 with pinyin");
        assert_eq!(hdr.total_records, 2);

        // 真 Win32 MapViewOfFile 只读映射加载 + 持久化拼音区还原
        let loaded = load_snapshot_v3(&db_path).expect("load via Win32 mmap");
        assert_eq!(loaded.volumes.len(), 1);
        assert!(loaded.volumes[0].is_file_mapped());
        assert!(loaded.volumes[0].pinyin_count() >= 2);

        let mut restored = FileIndexStore::new(Some('C'), r"C:\".to_string());
        restored.attach_baseline(Arc::clone(&loaded.volumes[0]));
        assert!(restored.is_baseline_file_mapped());

        let (rec, is_base) = restored.find(10).expect("find Chinese record");
        assert!(is_base);
        let py = restored
            .raw_pinyin_ascii(rec, is_base)
            .expect("restored pinyin ascii initials");
        assert!(py.starts_with("hxjgwd"));

        // 活跃 mmap 期间 A/B 无中断热替换再次写盘必须成功
        let _hdr2 = save_snapshot_v3(&db_path, &inputs).expect("A/B hot replace while mapped");
        drop(restored);
        drop(loaded);
        cleanup_stale_snapshot_files(&db_path);
        let _ = fs::remove_dir_all(&dir);
    }
}
