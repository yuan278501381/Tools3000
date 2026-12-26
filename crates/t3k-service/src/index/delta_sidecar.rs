//! `EASYDL01` 轻量增量侧车 WAL 引擎（100% 字节兼容 C++ `DeltaSidecar.h`）。
//!
//! 特性：
//! - 64B `DeltaHeaderV1` + 48B `DeltaVolumeEntryV1` + 48B `DeltaRecordPodV1`；
//! - 内置 FNV-1a 64-bit + IEEE CRC32 双重载荷校验和；
//! - 强绑定主库 `(baseline_timestamp, baseline_file_size_bytes)`，任意损坏/截断/错配静默拒载。

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows::core::PCWSTR;

use crate::index::store::{FileIndexStore, FileRecordInit};
use crate::win_utils::{current_epoch_ms, path_to_wide_null};

pub const DELTA_MAGIC_V1: u64 = 0x3130_4C44_5953_4145; // "EASYDL01"
pub const DELTA_VERSION_V1: u32 = 1;
pub const MAX_DELTA_VOLUMES_V1: u32 = 64;
pub const MAX_DELTA_NAME_CHARS_V1: u32 = 1024;
pub const MAX_DELTA_SIDECAR_FILE_BYTES_V1: u64 = 256 * 1024 * 1024;

pub const DELTA_FLAG_DIRECTORY: u8 = 1 << 0;
pub const DELTA_FLAG_ASCII_NAME: u8 = 1 << 1;
pub const DELTA_FLAG_METADATA_HYDRATED: u8 = 1 << 2;

/// 64 字节 EASYDL01 侧车头。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct DeltaHeaderV1 {
    pub magic: u64,
    pub version: u32,
    pub volume_count: u32,
    pub baseline_timestamp: u64,
    pub baseline_file_size_bytes: u64,
    pub saved_timestamp: u64,
    pub payload_bytes: u64,
    pub payload_fnv64: u64,
    pub payload_crc32: u32,
    pub flags: u32,
}

const _: () = assert!(std::mem::size_of::<DeltaHeaderV1>() == 64);

impl DeltaHeaderV1 {
    pub fn to_le_bytes(&self) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[0..8].copy_from_slice(&self.magic.to_le_bytes());
        b[8..12].copy_from_slice(&self.version.to_le_bytes());
        b[12..16].copy_from_slice(&self.volume_count.to_le_bytes());
        b[16..24].copy_from_slice(&self.baseline_timestamp.to_le_bytes());
        b[24..32].copy_from_slice(&self.baseline_file_size_bytes.to_le_bytes());
        b[32..40].copy_from_slice(&self.saved_timestamp.to_le_bytes());
        b[40..48].copy_from_slice(&self.payload_bytes.to_le_bytes());
        b[48..56].copy_from_slice(&self.payload_fnv64.to_le_bytes());
        b[56..60].copy_from_slice(&self.payload_crc32.to_le_bytes());
        b[60..64].copy_from_slice(&self.flags.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: &[u8; 64]) -> Self {
        Self {
            magic: u64::from_le_bytes(b[0..8].try_into().unwrap()),
            version: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            volume_count: u32::from_le_bytes(b[12..16].try_into().unwrap()),
            baseline_timestamp: u64::from_le_bytes(b[16..24].try_into().unwrap()),
            baseline_file_size_bytes: u64::from_le_bytes(b[24..32].try_into().unwrap()),
            saved_timestamp: u64::from_le_bytes(b[32..40].try_into().unwrap()),
            payload_bytes: u64::from_le_bytes(b[40..48].try_into().unwrap()),
            payload_fnv64: u64::from_le_bytes(b[48..56].try_into().unwrap()),
            payload_crc32: u32::from_le_bytes(b[56..60].try_into().unwrap()),
            flags: u32::from_le_bytes(b[60..64].try_into().unwrap()),
        }
    }
}

/// 48 字节 EASYDL01 卷目录项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct DeltaVolumeEntryV1 {
    pub drive_letter: u16,
    pub reserved1: u16,
    pub volume_serial: u32,
    pub usn_journal_id: u64,
    pub last_usn: u64,
    pub live_record_count: u32,
    pub deleted_frn_count: u32,
    pub data_offset: u64,
    pub data_bytes: u64,
}

const _: () = assert!(std::mem::size_of::<DeltaVolumeEntryV1>() == 48);

impl DeltaVolumeEntryV1 {
    pub fn to_le_bytes(&self) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0..2].copy_from_slice(&self.drive_letter.to_le_bytes());
        b[2..4].copy_from_slice(&self.reserved1.to_le_bytes());
        b[4..8].copy_from_slice(&self.volume_serial.to_le_bytes());
        b[8..16].copy_from_slice(&self.usn_journal_id.to_le_bytes());
        b[16..24].copy_from_slice(&self.last_usn.to_le_bytes());
        b[24..28].copy_from_slice(&self.live_record_count.to_le_bytes());
        b[28..32].copy_from_slice(&self.deleted_frn_count.to_le_bytes());
        b[32..40].copy_from_slice(&self.data_offset.to_le_bytes());
        b[40..48].copy_from_slice(&self.data_bytes.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: &[u8; 48]) -> Self {
        Self {
            drive_letter: u16::from_le_bytes(b[0..2].try_into().unwrap()),
            reserved1: u16::from_le_bytes(b[2..4].try_into().unwrap()),
            volume_serial: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            usn_journal_id: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            last_usn: u64::from_le_bytes(b[16..24].try_into().unwrap()),
            live_record_count: u32::from_le_bytes(b[24..28].try_into().unwrap()),
            deleted_frn_count: u32::from_le_bytes(b[28..32].try_into().unwrap()),
            data_offset: u64::from_le_bytes(b[32..40].try_into().unwrap()),
            data_bytes: u64::from_le_bytes(b[40..48].try_into().unwrap()),
        }
    }
}

/// 48 字节 EASYDL01 单条增量记录头。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct DeltaRecordPodV1 {
    pub frn: u64,
    pub parent_frn: u64,
    pub file_size: u64,
    pub creation_time: u64,
    pub last_write_time: u64,
    pub attributes: u32,
    pub name_char_count: u16,
    pub flags: u8,
    pub reserved: u8,
}

const _: () = assert!(std::mem::size_of::<DeltaRecordPodV1>() == 48);

impl DeltaRecordPodV1 {
    pub fn to_le_bytes(&self) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0..8].copy_from_slice(&self.frn.to_le_bytes());
        b[8..16].copy_from_slice(&self.parent_frn.to_le_bytes());
        b[16..24].copy_from_slice(&self.file_size.to_le_bytes());
        b[24..32].copy_from_slice(&self.creation_time.to_le_bytes());
        b[32..40].copy_from_slice(&self.last_write_time.to_le_bytes());
        b[40..44].copy_from_slice(&self.attributes.to_le_bytes());
        b[44..46].copy_from_slice(&self.name_char_count.to_le_bytes());
        b[46] = self.flags;
        b[47] = self.reserved;
        b
    }

    pub fn from_le_bytes(b: &[u8; 48]) -> Self {
        Self {
            frn: u64::from_le_bytes(b[0..8].try_into().unwrap()),
            parent_frn: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            file_size: u64::from_le_bytes(b[16..24].try_into().unwrap()),
            creation_time: u64::from_le_bytes(b[24..32].try_into().unwrap()),
            last_write_time: u64::from_le_bytes(b[32..40].try_into().unwrap()),
            attributes: u32::from_le_bytes(b[40..44].try_into().unwrap()),
            name_char_count: u16::from_le_bytes(b[44..46].try_into().unwrap()),
            flags: b[46],
            reserved: b[47],
        }
    }
}

/// FNV-1a 64-bit + IEEE CRC32 双重校验累加器（与 C++ `DeltaPayloadHasher` 位级一致）。
#[derive(Debug, Clone, Copy)]
pub struct DeltaPayloadHasher {
    fnv64: u64,
    crc32: u32,
}

impl Default for DeltaPayloadHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl DeltaPayloadHasher {
    pub const fn new() -> Self {
        Self {
            fnv64: 14_695_981_039_346_656_037,
            crc32: 0xFFFF_FFFF,
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.fnv64 ^= b as u64;
            self.fnv64 = self.fnv64.wrapping_mul(1_099_511_628_211);

            let mut c = (self.crc32 ^ (b as u32)) & 0xFF;
            for _ in 0..8 {
                c = if (c & 1) != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            self.crc32 = (self.crc32 >> 8) ^ c;
        }
    }

    pub const fn finish_fnv64(self) -> u64 {
        self.fnv64
    }

    pub const fn finish_crc32(self) -> u32 {
        self.crc32 ^ 0xFFFF_FFFF
    }
}

pub fn resolve_delta_sidecar_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".delta");
    PathBuf::from(os)
}

pub const fn validate_delta_header_against_baseline(
    header: &DeltaHeaderV1,
    expected_baseline_timestamp: u64,
    expected_baseline_file_size_bytes: u64,
    actual_file_size_bytes: u64,
) -> bool {
    if header.magic != DELTA_MAGIC_V1 || header.version != DELTA_VERSION_V1 {
        return false;
    }
    if header.volume_count == 0 || header.volume_count > MAX_DELTA_VOLUMES_V1 {
        return false;
    }
    if expected_baseline_timestamp == 0 || expected_baseline_file_size_bytes == 0 {
        return false;
    }
    if header.baseline_timestamp != expected_baseline_timestamp
        || header.baseline_file_size_bytes != expected_baseline_file_size_bytes
    {
        return false;
    }
    if actual_file_size_bytes < 64 || actual_file_size_bytes > MAX_DELTA_SIDECAR_FILE_BYTES_V1 {
        return false;
    }
    if header.payload_bytes != actual_file_size_bytes - 64 {
        return false;
    }
    let dir_bytes = (header.volume_count as u64) * 48;
    header.payload_bytes >= dir_bytes
}

/// 导出侧车单卷输入。
pub struct DeltaVolumeInput<'a> {
    pub drive_letter: Option<char>,
    pub volume_serial: u32,
    pub usn_journal_id: u64,
    pub last_usn: u64,
    pub store: &'a FileIndexStore,
}

/// 加载回放后的单卷增量数据。
#[derive(Debug, Clone)]
pub struct LoadedDeltaVolume {
    pub drive_letter: Option<char>,
    pub volume_serial: u32,
    pub usn_journal_id: u64,
    pub last_usn: u64,
    pub live_records: Vec<(FileRecordInit, bool)>,
    pub deleted_frns: Vec<u64>,
}

/// 加载后的完整 EASYDL01 侧车内容。
#[derive(Debug, Clone)]
pub struct LoadedDeltaSidecar {
    pub header: DeltaHeaderV1,
    pub volumes: Vec<LoadedDeltaVolume>,
}

/// 序列化为 `EASYDL01` 二进制载荷。
pub fn encode_delta_sidecar_bytes(
    baseline_timestamp: u64,
    baseline_file_size_bytes: u64,
    volumes: &[DeltaVolumeInput<'_>],
) -> Result<Vec<u8>, String> {
    if volumes.is_empty() || volumes.len() > MAX_DELTA_VOLUMES_V1 as usize {
        return Err("invalid delta volume count".to_string());
    }
    if baseline_timestamp == 0 || baseline_file_size_bytes == 0 {
        return Err("missing baseline identity for delta sidecar".to_string());
    }

    let mut dir_entries = Vec::with_capacity(volumes.len());
    let mut vol_payloads: Vec<Vec<u8>> = Vec::with_capacity(volumes.len());
    let mut data_cursor = (volumes.len() as u64) * 48;

    for v in volumes {
        let mut live_buf: Vec<u8> = Vec::new();
        let mut del_frns: Vec<u64> = Vec::new();
        let mut live_count: u32 = 0;

        v.store.for_each_delta_change(
            |rec, name, file_size, creation_time, last_write_time| {
                let is_ascii = name.is_ascii();
                let mut flags = 0u8;
                if rec.is_directory() {
                    flags |= DELTA_FLAG_DIRECTORY;
                }
                if is_ascii {
                    flags |= DELTA_FLAG_ASCII_NAME;
                }
                if rec.is_metadata_hydrated() {
                    flags |= DELTA_FLAG_METADATA_HYDRATED;
                }

                if is_ascii {
                    let bytes = name.as_bytes();
                    let clamped = bytes.len().min(MAX_DELTA_NAME_CHARS_V1 as usize);
                    let pod = DeltaRecordPodV1 {
                        frn: rec.frn,
                        parent_frn: rec.parent_frn,
                        file_size,
                        creation_time,
                        last_write_time,
                        attributes: rec.unpack_attributes(),
                        name_char_count: clamped as u16,
                        flags,
                        reserved: 0,
                    };
                    live_buf.extend_from_slice(&pod.to_le_bytes());
                    live_buf.extend_from_slice(&bytes[..clamped]);
                } else {
                    let units: Vec<u16> = name.encode_utf16().collect();
                    let clamped = units.len().min(MAX_DELTA_NAME_CHARS_V1 as usize);
                    let pod = DeltaRecordPodV1 {
                        frn: rec.frn,
                        parent_frn: rec.parent_frn,
                        file_size,
                        creation_time,
                        last_write_time,
                        attributes: rec.unpack_attributes(),
                        name_char_count: clamped as u16,
                        flags,
                        reserved: 0,
                    };
                    live_buf.extend_from_slice(&pod.to_le_bytes());
                    for &u in &units[..clamped] {
                        live_buf.extend_from_slice(&u.to_le_bytes());
                    }
                }
                live_count = live_count.saturating_add(1);
            },
            |frn| {
                del_frns.push(frn);
            },
        );

        for frn in &del_frns {
            live_buf.extend_from_slice(&frn.to_le_bytes());
        }

        let entry = DeltaVolumeEntryV1 {
            drive_letter: v.drive_letter.map(|c| c.to_ascii_uppercase() as u16).unwrap_or(0),
            reserved1: 0,
            volume_serial: v.volume_serial,
            usn_journal_id: v.usn_journal_id,
            last_usn: v.last_usn,
            live_record_count: live_count,
            deleted_frn_count: del_frns.len() as u32,
            data_offset: data_cursor,
            data_bytes: live_buf.len() as u64,
        };
        data_cursor += live_buf.len() as u64;
        dir_entries.push(entry);
        vol_payloads.push(live_buf);
    }

    let mut payload = Vec::with_capacity(data_cursor as usize);
    for d in &dir_entries {
        payload.extend_from_slice(&d.to_le_bytes());
    }
    for vp in &vol_payloads {
        payload.extend_from_slice(vp);
    }

    let mut hasher = DeltaPayloadHasher::new();
    hasher.update(&payload);

    let header = DeltaHeaderV1 {
        magic: DELTA_MAGIC_V1,
        version: DELTA_VERSION_V1,
        volume_count: volumes.len() as u32,
        baseline_timestamp,
        baseline_file_size_bytes,
        saved_timestamp: current_epoch_ms().max(1),
        payload_bytes: payload.len() as u64,
        payload_fnv64: hasher.finish_fnv64(),
        payload_crc32: hasher.finish_crc32(),
        flags: 0,
    };

    let mut full = Vec::with_capacity(64 + payload.len());
    full.extend_from_slice(&header.to_le_bytes());
    full.extend_from_slice(&payload);
    Ok(full)
}

/// 原子落盘 `EASYDL01` 侧车文件。
pub fn save_delta_sidecar(
    db_path: &Path,
    baseline_timestamp: u64,
    baseline_file_size_bytes: u64,
    volumes: &[DeltaVolumeInput<'_>],
) -> Result<PathBuf, String> {
    let sidecar_path = resolve_delta_sidecar_path(db_path);
    let raw = encode_delta_sidecar_bytes(baseline_timestamp, baseline_file_size_bytes, volumes)?;
    let pid = std::process::id();
    let tmp_path = sidecar_path.with_file_name(format!(
        "{}.tmp.{pid}",
        sidecar_path.file_name().and_then(|s| s.to_str()).unwrap_or("Tools3000.db.delta")
    ));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(&raw)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write delta sidecar tmp failed: {e}"));
    }
    let wide_tmp = path_to_wide_null(&tmp_path);
    let wide_dst = path_to_wide_null(&sidecar_path);
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if let Err(e) = moved {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("atomic replace delta sidecar failed: {e}"));
    }
    Ok(sidecar_path)
}

/// 严格校验并解码 `EASYDL01` 二进制侧车（校验基线指纹 + FNV-1a 64 + IEEE CRC32）。
pub fn parse_delta_sidecar_bytes(
    raw: &[u8],
    expected_baseline_timestamp: u64,
    expected_baseline_file_size_bytes: u64,
) -> Result<LoadedDeltaSidecar, String> {
    if raw.len() < 64 {
        return Err("delta sidecar shorter than 64B header".to_string());
    }
    let hdr_bytes: [u8; 64] = raw[0..64].try_into().unwrap();
    let header = DeltaHeaderV1::from_le_bytes(&hdr_bytes);
    if !validate_delta_header_against_baseline(
        &header,
        expected_baseline_timestamp,
        expected_baseline_file_size_bytes,
        raw.len() as u64,
    ) {
        return Err("delta header failed baseline validation".to_string());
    }

    let payload = &raw[64..];
    let mut hasher = DeltaPayloadHasher::new();
    hasher.update(payload);
    if hasher.finish_fnv64() != header.payload_fnv64 || hasher.finish_crc32() != header.payload_crc32 {
        return Err("delta sidecar checksum mismatch (FNV64 / CRC32)".to_string());
    }

    let dir_bytes = (header.volume_count as usize) * 48;
    let mut volumes = Vec::with_capacity(header.volume_count as usize);

    for i in 0..header.volume_count as usize {
        let entry_slice: [u8; 48] = payload[i * 48..(i + 1) * 48].try_into().unwrap();
        let entry = DeltaVolumeEntryV1::from_le_bytes(&entry_slice);

        let d_off = entry.data_offset as usize;
        let d_len = entry.data_bytes as usize;
        if d_off < dir_bytes || d_off.saturating_add(d_len) > payload.len() {
            return Err("delta volume payload range out of bounds".to_string());
        }
        let vdata = &payload[d_off..d_off + d_len];
        let mut cursor = 0usize;
        let mut live_records = Vec::with_capacity(entry.live_record_count as usize);

        for _ in 0..entry.live_record_count {
            if cursor + 48 > vdata.len() {
                return Err("truncated delta live record header".to_string());
            }
            let pod_bytes: [u8; 48] = vdata[cursor..cursor + 48].try_into().unwrap();
            let pod = DeltaRecordPodV1::from_le_bytes(&pod_bytes);
            cursor += 48;

            if (pod.name_char_count as u32) > MAX_DELTA_NAME_CHARS_V1 {
                return Err("delta record name exceeds limit".to_string());
            }
            let is_ascii = (pod.flags & DELTA_FLAG_ASCII_NAME) != 0;
            let name_bytes = if is_ascii {
                pod.name_char_count as usize
            } else {
                (pod.name_char_count as usize) * 2
            };
            if cursor + name_bytes > vdata.len() {
                return Err("truncated delta record name".to_string());
            }
            let file_name = if is_ascii {
                String::from_utf8_lossy(&vdata[cursor..cursor + name_bytes]).into_owned()
            } else {
                let mut units = Vec::with_capacity(pod.name_char_count as usize);
                for k in 0..pod.name_char_count as usize {
                    let off = cursor + k * 2;
                    units.push(u16::from_le_bytes([vdata[off], vdata[off + 1]]));
                }
                String::from_utf16_lossy(&units)
            };
            cursor += name_bytes;

            live_records.push((
                FileRecordInit {
                    frn: pod.frn,
                    parent_frn: pod.parent_frn,
                    file_name,
                    is_directory: (pod.flags & DELTA_FLAG_DIRECTORY) != 0,
                    file_attributes: pod.attributes,
                    file_size: pod.file_size,
                    creation_time: pod.creation_time,
                    last_write_time: pod.last_write_time,
                },
                (pod.flags & DELTA_FLAG_METADATA_HYDRATED) != 0,
            ));
        }

        let del_bytes = (entry.deleted_frn_count as usize) * 8;
        if cursor + del_bytes != vdata.len() {
            return Err("delta deleted FRN section length mismatch".to_string());
        }
        let mut deleted_frns = Vec::with_capacity(entry.deleted_frn_count as usize);
        for _ in 0..entry.deleted_frn_count {
            let frn = u64::from_le_bytes(vdata[cursor..cursor + 8].try_into().unwrap());
            cursor += 8;
            deleted_frns.push(frn);
        }

        let drive_letter = if entry.drive_letter == 0 {
            None
        } else {
            Some((entry.drive_letter as u8 as char).to_ascii_uppercase())
        };
        volumes.push(LoadedDeltaVolume {
            drive_letter,
            volume_serial: entry.volume_serial,
            usn_journal_id: entry.usn_journal_id,
            last_usn: entry.last_usn,
            live_records,
            deleted_frns,
        });
    }

    Ok(LoadedDeltaSidecar { header, volumes })
}

/// 从磁盘加载并校验 `EASYDL01` 侧车文件。
pub fn load_delta_sidecar(
    db_path: &Path,
    expected_baseline_timestamp: u64,
    expected_baseline_file_size_bytes: u64,
) -> Result<LoadedDeltaSidecar, String> {
    let sidecar_path = resolve_delta_sidecar_path(db_path);
    let raw = fs::read(&sidecar_path).map_err(|e| format!("read delta sidecar failed: {e}"))?;
    parse_delta_sidecar_bytes(&raw, expected_baseline_timestamp, expected_baseline_file_size_bytes)
}
