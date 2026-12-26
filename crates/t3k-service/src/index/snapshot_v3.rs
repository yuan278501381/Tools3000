//! `EASYDB03` 零拷贝只读快照二进制引擎（100% 字节兼容 C++ `MappedSnapshot.h`）。
//!
//! 二进制契约：
//! - `DbHeaderV3`：固定 64 字节，`magic = 0x3330424459534145` (`"EASYDB03"`)，`version = 3`；
//! - `DbVolumeDirectoryV3`：固定 128 字节，`usn_journal_id` 偏移 104，`reserved3` 偏移 112 (16B Volume GUID)；
//! - `StoredFileRecord`：固定 40 字节；
//! - 原子写盘 + 防 0 记录空壳覆写健康库保护。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows::core::PCWSTR;

use crate::index::store::{
    EMPTY_HASH_SLOT, FileIndexStore, MappedLargeSizeEntry, MappedPinyinEntry,
    ReadOnlyVolumeBaseline, StoredFileRecord, min_hash_slots_for_live, mix_frn_key,
};
use crate::win_utils::{current_epoch_ms, path_contains_reparse_point, path_to_wide_null};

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

/// 原子写出 `EASYDB03` 快照文件（含防 0 记录空壳覆写健康库铁律）。
pub fn save_snapshot_v3(db_path: &Path, volumes: &[VolumeSnapshotInput<'_>]) -> Result<DbHeaderV3, String> {
    if db_path.as_os_str().is_empty() {
        return Err("snapshot path is empty".to_string());
    }
    if path_contains_reparse_point(db_path) {
        return Err("refusing to write snapshot through reparse point".to_string());
    }

    let total_live: u64 = volumes.iter().map(|v| v.store.live_count() as u64).sum();
    if total_live == 0 {
        let existing = inspect_snapshot_stats(db_path);
        if existing.exists && existing.total_records > 0 {
            return Err("refusing to overwrite healthy snapshot with 0 records".to_string());
        }
    }
    if volumes.len() > MAX_VOLUMES_V3 as usize {
        return Err("volume count exceeds EASYDB03 limit".to_string());
    }

    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create snapshot dir failed: {e}"))?;
    }

    // 预构建各卷紧凑二进制分节
    struct EncodedVolume {
        dir: DbVolumeDirectoryV3,
        records_bytes: Vec<u8>,
        slots_bytes: Vec<u8>,
        pinyin_bytes: Vec<u8>,
        large_bytes: Vec<u8>,
        ascii_pool: Vec<u8>,
        wide_bytes: Vec<u8>,
    }

    let mut encoded_vols = Vec::with_capacity(volumes.len());
    let mut grand_total_records: u64 = 0;

    for v in volumes {
        let mut compacted_records: Vec<StoredFileRecord> = Vec::with_capacity(v.store.live_count());
        let mut ascii_pool: Vec<u8> = Vec::new();
        let mut wide_pool: Vec<u16> = Vec::new();
        let mut large_entries: Vec<MappedLargeSizeEntry> = Vec::new();

        v.store.for_each_live(|_, rec, is_base| {
            let name = v.store.record_name(rec, is_base);
            let mut cloned = *rec;
            cloned.clear_flags(StoredFileRecord::FLAG_DELETED);
            cloned.pinyin_slot = 0;
            if name.is_ascii() {
                let bytes = name.as_bytes();
                let clamped = bytes.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
                cloned.name_offset = ascii_pool.len() as u32;
                cloned.set_name_length(clamped as u16);
                cloned.add_flags(StoredFileRecord::FLAG_ASCII_NAME);
                ascii_pool.extend_from_slice(&bytes[..clamped]);
            } else {
                let units: Vec<u16> = name.encode_utf16().collect();
                let clamped = units.len().min(StoredFileRecord::NAME_LEN_MASK as usize);
                cloned.name_offset = wide_pool.len() as u32;
                cloned.set_name_length(clamped as u16);
                cloned.clear_flags(StoredFileRecord::FLAG_ASCII_NAME);
                wide_pool.extend_from_slice(&units[..clamped]);
            }

            let full_sz = v.store.file_size_of(rec, is_base);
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
        grand_total_records += rec_count as u64;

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

        let mut records_bytes = Vec::with_capacity(rec_count * 40);
        for rec in &compacted_records {
            records_bytes.extend_from_slice(&rec.to_le_bytes());
        }
        let mut slots_bytes = Vec::with_capacity(hash_cap * 4);
        for s in &hash_slots {
            slots_bytes.extend_from_slice(&s.to_le_bytes());
        }
        let mut large_bytes = Vec::with_capacity(large_entries.len() * 16);
        for entry in &large_entries {
            large_bytes.extend_from_slice(&entry.frn.to_le_bytes());
            large_bytes.extend_from_slice(&entry.file_size.to_le_bytes());
        }
        let mut wide_bytes = Vec::with_capacity(wide_pool.len() * 2);
        for u in &wide_pool {
            wide_bytes.extend_from_slice(&u.to_le_bytes());
        }

        let mut dir = DbVolumeDirectoryV3 {
            drive_letter: v.drive_letter.map(|c| c.to_ascii_uppercase() as u16).unwrap_or(0),
            reserved1: 0,
            volume_serial: v.volume_serial,
            last_usn: v.last_usn,
            record_count: rec_count as u32,
            hash_slot_count: hash_cap as u32,
            pinyin_count: 0,
            large_size_count: large_entries.len() as u32,
            ascii_pool_bytes: ascii_pool.len() as u64,
            wide_pool_chars: wide_pool.len() as u64,
            records_offset: 0,
            slots_offset: 0,
            pinyin_offset: 0,
            large_sizes_offset: 0,
            ascii_pool_offset: 0,
            wide_pool_offset: 0,
            volume_flags: 0,
            usn_journal_id: v.usn_journal_id,
            reserved3: [0u8; 16],
        };
        if let Some(guid) = v.guid_bytes {
            dir.set_volume_guid(guid);
        }

        encoded_vols.push(EncodedVolume {
            dir,
            records_bytes,
            slots_bytes,
            pinyin_bytes: Vec::new(),
            large_bytes,
            ascii_pool,
            wide_bytes,
        });
    }

    // 计算 8 字节对齐节偏移
    let mut cursor = align_up_8(64 + (encoded_vols.len() as u64) * 128);
    for ev in &mut encoded_vols {
        cursor = align_up_8(cursor);
        ev.dir.records_offset = cursor;
        cursor += ev.records_bytes.len() as u64;

        cursor = align_up_8(cursor);
        ev.dir.slots_offset = cursor;
        cursor += ev.slots_bytes.len() as u64;

        cursor = align_up_8(cursor);
        ev.dir.pinyin_offset = cursor;
        cursor += ev.pinyin_bytes.len() as u64;

        cursor = align_up_8(cursor);
        ev.dir.large_sizes_offset = cursor;
        cursor += ev.large_bytes.len() as u64;

        cursor = align_up_8(cursor);
        ev.dir.ascii_pool_offset = cursor;
        cursor += ev.ascii_pool.len() as u64;

        cursor = align_up_8(cursor);
        ev.dir.wide_pool_offset = cursor;
        cursor += ev.wide_bytes.len() as u64;
    }
    let total_file_bytes = align_up_8(cursor);

    let header = DbHeaderV3 {
        magic: DB_MAGIC_V3,
        version: DB_VERSION_V3,
        volume_count: encoded_vols.len() as u32,
        timestamp: current_epoch_ms().max(1),
        total_records: grand_total_records,
        file_size_bytes: total_file_bytes,
        header_size: 64,
        volume_entry_size: 128,
        flags: 0,
        record_struct_size: STORED_FILE_RECORD_BYTES_V3,
        reserved: 0,
    };

    let pid = std::process::id();
    let tmp_path = db_path.with_file_name(format!(
        "{}.tmp.{pid}",
        db_path.file_name().and_then(|s| s.to_str()).unwrap_or("Tools3000.db")
    ));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        let mut written: u64 = 0;

        let write_aligned = |file: &mut File, cur: &mut u64, target: u64| -> std::io::Result<()> {
            if target > *cur {
                let pad = (target - *cur) as usize;
                file.write_all(&vec![0u8; pad])?;
                *cur = target;
            }
            Ok(())
        };

        f.write_all(&header.to_le_bytes())?;
        written += 64;
        for ev in &encoded_vols {
            f.write_all(&ev.dir.to_le_bytes())?;
            written += 128;
        }
        for ev in &encoded_vols {
            write_aligned(&mut f, &mut written, ev.dir.records_offset)?;
            f.write_all(&ev.records_bytes)?;
            written += ev.records_bytes.len() as u64;

            write_aligned(&mut f, &mut written, ev.dir.slots_offset)?;
            f.write_all(&ev.slots_bytes)?;
            written += ev.slots_bytes.len() as u64;

            write_aligned(&mut f, &mut written, ev.dir.pinyin_offset)?;
            f.write_all(&ev.pinyin_bytes)?;
            written += ev.pinyin_bytes.len() as u64;

            write_aligned(&mut f, &mut written, ev.dir.large_sizes_offset)?;
            f.write_all(&ev.large_bytes)?;
            written += ev.large_bytes.len() as u64;

            write_aligned(&mut f, &mut written, ev.dir.ascii_pool_offset)?;
            f.write_all(&ev.ascii_pool)?;
            written += ev.ascii_pool.len() as u64;

            write_aligned(&mut f, &mut written, ev.dir.wide_pool_offset)?;
            f.write_all(&ev.wide_bytes)?;
            written += ev.wide_bytes.len() as u64;
        }
        write_aligned(&mut f, &mut written, total_file_bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write snapshot tmp failed: {e}"));
    }

    let wide_tmp = path_to_wide_null(&tmp_path);
    let wide_dst = path_to_wide_null(db_path);
    // SAFETY: wide_tmp / wide_dst 以 NUL 结尾。
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if let Err(e) = moved {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("atomic replace snapshot failed: {e}"));
    }

    Ok(header)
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

/// 严格校验并加载 `EASYDB03` 快照文件（任意截断/魔数错误/越界偏移均安全拒载）。
pub fn load_snapshot_v3(db_path: &Path) -> Result<LoadedSnapshotV3, String> {
    if db_path.as_os_str().is_empty() || path_contains_reparse_point(db_path) {
        return Err("invalid or reparse-point snapshot path".to_string());
    }
    let data = fs::read(db_path).map_err(|e| format!("read snapshot failed: {e}"))?;
    parse_snapshot_v3_bytes(&data)
}

/// 从内存字节切片严格解析并校验 `EASYDB03` 快照（便于纯内存单测和损坏注入测试）。
pub fn parse_snapshot_v3_bytes(data: &[u8]) -> Result<LoadedSnapshotV3, String> {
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
            || !checked_range(dir.ascii_pool_offset, dir.ascii_pool_bytes, min_payload, total_bytes)
            || !checked_range(dir.wide_pool_offset, wide_bytes, min_payload, total_bytes)
        {
            return Err("EASYDB03 section out of bounds or unaligned".to_string());
        }

        let mut records = Vec::with_capacity(dir.record_count as usize);
        let r_start = dir.records_offset as usize;
        for k in 0..dir.record_count as usize {
            let chunk: [u8; 40] = data[r_start + k * 40..r_start + (k + 1) * 40]
                .try_into()
                .unwrap();
            records.push(StoredFileRecord::from_le_bytes(&chunk));
        }

        let mut hash_slots = Vec::with_capacity(dir.hash_slot_count as usize);
        let s_start = dir.slots_offset as usize;
        for k in 0..dir.hash_slot_count as usize {
            let chunk: [u8; 4] = data[s_start + k * 4..s_start + (k + 1) * 4]
                .try_into()
                .unwrap();
            hash_slots.push(u32::from_le_bytes(chunk));
        }

        let mut pinyin = Vec::with_capacity(dir.pinyin_count as usize);
        let p_start = dir.pinyin_offset as usize;
        for k in 0..dir.pinyin_count as usize {
            let base = p_start + k * 8;
            pinyin.push(MappedPinyinEntry {
                initials_offset: u32::from_le_bytes(data[base..base + 4].try_into().unwrap()),
                initials_length: u16::from_le_bytes(data[base + 4..base + 6].try_into().unwrap()),
                is_ascii: data[base + 6],
                reserved: data[base + 7],
            });
        }

        let mut large_sizes = HashMap::with_capacity(dir.large_size_count as usize);
        let l_start = dir.large_sizes_offset as usize;
        for k in 0..dir.large_size_count as usize {
            let base = l_start + k * 16;
            let frn = u64::from_le_bytes(data[base..base + 8].try_into().unwrap());
            let sz = u64::from_le_bytes(data[base + 8..base + 16].try_into().unwrap());
            large_sizes.insert(frn, sz);
        }

        let a_start = dir.ascii_pool_offset as usize;
        let ascii_pool = data[a_start..a_start + dir.ascii_pool_bytes as usize].to_vec();

        let w_start = dir.wide_pool_offset as usize;
        let mut wide_pool = Vec::with_capacity(dir.wide_pool_chars as usize);
        for k in 0..dir.wide_pool_chars as usize {
            let base = w_start + k * 2;
            wide_pool.push(u16::from_le_bytes(data[base..base + 2].try_into().unwrap()));
        }

        let guid = dir.read_volume_guid();
        let mapped_bytes = rec_bytes + slot_bytes + py_bytes + large_bytes + dir.ascii_pool_bytes + wide_bytes;
        volumes.push(Arc::new(ReadOnlyVolumeBaseline {
            drive_letter,
            volume_serial: dir.volume_serial,
            last_usn: dir.last_usn,
            usn_journal_id: dir.usn_journal_id,
            guid_bytes: guid.unwrap_or([0u8; 16]),
            has_guid: guid.is_some(),
            baseline_timestamp: header.timestamp,
            baseline_file_size_bytes: header.file_size_bytes,
            records,
            hash_slots,
            pinyin,
            large_sizes,
            ascii_pool,
            wide_pool,
            mapped_bytes,
        }));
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
