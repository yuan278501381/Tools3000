//! 外部自定义文件夹 / 网络盘扫描分块（`<= 384 KiB` / `<= 2500` 条/块）、
//! `T3KFIDX1` 离线缓存（FNV-1a 64 + IEEE CRC32 双校验）读写与 `folderIndex*` 管道同步引擎。
//!
//! 严格对齐原 C++ `FolderIndexStore.{h,cpp}`、`UserFolderIndexWorker.{h,cpp}`、
//! `SearchFolderIndexBridge` 及纯 Rust 搜索服务 `crates/t3k-service/src/ipc/folder_handlers.rs`：
//! 1. 64B `FolderSnapshotHeaderV1` + 48B `PackedFolderRecordV1` 小端二进制布局 1:1 兼容；
//! 2. 经 `t3k_system::fs_atomic::atomic_write_bytes` 抗重解析点原子写盘，加载时双校验防损坏；
//! 3. 扫描阶段 100% 强制经 `t3k_system::safe_path::probe_path_safe` 跳过云占位与离线 SMB；
//! 4. 严守 `DEMAND_START`：未显式 `activate()` 前 0 扫描、0 管道发送、0 服务唤醒。

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::fs_atomic::{atomic_write_bytes, path_contains_reparse_point};
use t3k_system::safe_path::ProbeStatus;

use crate::catalog::{DefaultSearchSafePathProber, SearchSafePathProber};
use crate::constants::{
    DEFAULT_FOLDER_RESCAN_MINUTES, MAX_FOLDER_CHUNK_PAYLOAD_BYTES, MAX_FOLDER_RECORDS_PER_CHUNK,
    MAX_FOLDER_SNAPSHOT_BYTES, MAX_FOLDER_SNAPSHOT_RECORDS, T3KFIDX_HEADER_FLAG_NETWORK_DRIVE,
    T3KFIDX_HEADER_SIZE, T3KFIDX_MAGIC_V1, T3KFIDX_RECORD_FLAG_DIRECTORY, T3KFIDX_RECORD_SIZE,
    T3KFIDX_VERSION_V1,
};

/// 单条外部文件夹索引记录（与 `FolderIndexStore.h` 与 `folder_handlers.rs` 1:1 对齐）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalFolderRecord {
    pub id: u64,
    pub parent_id: u64,
    pub file_name: String,
    pub is_directory: bool,
    pub attributes: u32,
    pub file_size: u64,
    pub creation_time: u64,
    pub last_write_time: u64,
}

/// 外部文件夹完整离线快照载体。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalFolderSnapshot {
    pub folder_id: String,
    pub root_path: String,
    pub display_label: String,
    pub remote_unc: String,
    pub is_network_drive: bool,
    pub last_sync_epoch_sec: u64,
    pub records: Vec<ExternalFolderRecord>,
}

/// 单条受控索引目录配置（对应 `/search/indexedFolders`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedFolderConfig {
    pub id: String,
    pub path: String,
    pub display_label: String,
    pub remote_unc: String,
    pub is_network_drive: bool,
    pub enabled: bool,
    pub monitor_changes: bool,
    pub rescan_interval_minutes: u32,
}

impl Default for IndexedFolderConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            path: String::new(),
            display_label: String::new(),
            remote_unc: String::new(),
            is_network_drive: false,
            enabled: true,
            monitor_changes: true,
            rescan_interval_minutes: DEFAULT_FOLDER_RESCAN_MINUTES,
        }
    }
}

/// 单条受控索引目录运行遥测快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedFolderStatus {
    pub id: String,
    pub volume_key: String,
    pub path: String,
    pub display_label: String,
    pub remote_unc: String,
    pub is_network_drive: bool,
    pub enabled: bool,
    pub monitor_changes: bool,
    pub rescan_interval_minutes: u32,
    pub online: bool,
    pub has_cached_index: bool,
    pub phase: String,
    pub scanned_count: u64,
    pub file_count: u64,
    pub last_sync_epoch_sec: u64,
    pub last_error: String,
}

impl Default for IndexedFolderStatus {
    fn default() -> Self {
        Self {
            id: String::new(),
            volume_key: String::new(),
            path: String::new(),
            display_label: String::new(),
            remote_unc: String::new(),
            is_network_drive: false,
            enabled: true,
            monitor_changes: true,
            rescan_interval_minutes: DEFAULT_FOLDER_RESCAN_MINUTES,
            online: false,
            has_cached_index: false,
            phase: "idle".to_string(),
            scanned_count: 0,
            file_count: 0,
            last_sync_epoch_sec: 0,
            last_error: String::new(),
        }
    }
}

/// `T3KFIDX1` 快照编解码错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderSnapshotError {
    InvalidPath,
    ReparsePointBlocked,
    TooLarge,
    Truncated,
    InvalidMagic,
    UnsupportedVersion(u32),
    RecordLimitExceeded,
    PayloadSizeMismatch,
    Fnv64Mismatch,
    Crc32Mismatch,
    MalformedMetadata,
    MalformedRecord,
    IoError(String),
}

impl std::fmt::Display for FolderSnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for FolderSnapshotError {}

// ── FNV-1a 64-bit 与 IEEE CRC32 双校验算法 ───────────────────────────────────

/// 64-bit FNV-1a 校验和（与 `FolderIndexStore.cpp` 1:1 对齐）。
pub fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 14_695_981_039_346_656_037;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

/// IEEE 802.3 CRC32（多项式 `0xEDB88320`，与 `FolderIndexStore.cpp` 1:1 对齐）。
pub fn ieee_crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        let mut c = (crc ^ (b as u32)) & 0xFF;
        for _ in 0..8 {
            c = if (c & 1) != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        crc = c ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// 规范化外部文件夹根路径（始终以单个 `\` 结尾，兼容盘符根、子目录与 UNC 共享）。
pub fn normalize_external_folder_root(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_matches('"').replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    if s.is_empty() {
        return None;
    }
    let is_unc = s.starts_with(r"\\");
    if is_unc {
        let rest = &s[2..];
        let mut parts = rest.split('\\').filter(|p| !p.is_empty());
        let host = parts.next()?;
        let share = parts.next()?;
        let mut out = format!(r"\\{host}\{share}");
        for seg in parts {
            out.push('\\');
            out.push_str(seg);
        }
        out.push('\\');
        return Some(out);
    }
    let bytes = s.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let tail = &s[2..];
    if !tail.is_empty() && !tail.starts_with('\\') {
        return None;
    }
    let mut out = format!("{drive}:\\");
    let mut first = true;
    for seg in tail.split('\\').filter(|p| !p.is_empty()) {
        if !first {
            out.push('\\');
        }
        out.push_str(seg);
        first = false;
    }
    if !out.ends_with('\\') {
        out.push('\\');
    }
    Some(out)
}

/// 为外部文件夹生成稳定 `volumeKey`（与 `t3k-service::volume_mount` 1:1 对齐：`ext:<lower_no_trailing_slash>`）。
pub fn make_external_folder_volume_key(raw_root: &str) -> Option<String> {
    let norm = normalize_external_folder_root(raw_root)?;
    let mut key = norm.to_ascii_lowercase();
    while key.len() > 3 && key.ends_with('\\') {
        key.pop();
    }
    Some(format!("ext:{key}"))
}

/// 生成确定性快照文件路径：`<snapshot_dir>/<16位小写hex>.t3kfidx`。
pub fn snapshot_path_for_folder(snapshot_dir: &Path, folder_key_or_id: &str) -> PathBuf {
    let lowered = folder_key_or_id.to_ascii_lowercase();
    let hash = fnv1a_64(lowered.as_bytes());
    snapshot_dir.join(format!("{hash:016x}.t3kfidx"))
}

fn append_length_prefixed_utf8(buf: &mut Vec<u8>, s: &str) -> Result<(), FolderSnapshotError> {
    if s.len() > u16::MAX as usize {
        return Err(FolderSnapshotError::MalformedMetadata);
    }
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
    Ok(())
}

fn read_length_prefixed_utf8(
    payload: &[u8],
    limit: usize,
    cursor: &mut usize,
) -> Result<String, FolderSnapshotError> {
    if *cursor + 4 > limit {
        return Err(FolderSnapshotError::MalformedMetadata);
    }
    let len = u32::from_le_bytes([
        payload[*cursor],
        payload[*cursor + 1],
        payload[*cursor + 2],
        payload[*cursor + 3],
    ]) as usize;
    *cursor += 4;
    if len > u16::MAX as usize || *cursor + len > limit {
        return Err(FolderSnapshotError::MalformedMetadata);
    }
    let s = std::str::from_utf8(&payload[*cursor..*cursor + len])
        .map_err(|_| FolderSnapshotError::MalformedMetadata)?
        .to_string();
    *cursor += len;
    Ok(s)
}

/// 将 `ExternalFolderSnapshot` 编码为 `T3KFIDX1` 紧凑二进制字节流（64B 头 + FNV-1a 64 + CRC32 双校验）。
pub fn encode_folder_snapshot(
    snapshot: &ExternalFolderSnapshot,
) -> Result<Vec<u8>, FolderSnapshotError> {
    if snapshot.records.len() as u64 > MAX_FOLDER_SNAPSHOT_RECORDS {
        return Err(FolderSnapshotError::RecordLimitExceeded);
    }
    let norm_root = normalize_external_folder_root(&snapshot.root_path)
        .ok_or(FolderSnapshotError::MalformedMetadata)?;

    let mut meta = Vec::with_capacity(256);
    append_length_prefixed_utf8(&mut meta, &snapshot.folder_id)?;
    append_length_prefixed_utf8(&mut meta, &norm_root)?;
    append_length_prefixed_utf8(&mut meta, &snapshot.display_label)?;
    append_length_prefixed_utf8(&mut meta, &snapshot.remote_unc)?;

    let mut file_buf = Vec::with_capacity(
        T3KFIDX_HEADER_SIZE + meta.len() + snapshot.records.len() * (T3KFIDX_RECORD_SIZE + 24),
    );
    file_buf.resize(T3KFIDX_HEADER_SIZE, 0);
    file_buf.extend_from_slice(&meta);

    let mut written_count: u64 = 0;
    for rec in &snapshot.records {
        if rec.id == 0 || rec.file_name.is_empty() || rec.file_name.len() > u16::MAX as usize {
            continue;
        }
        let file_size = if rec.is_directory { 0 } else { rec.file_size };
        let flags: u16 = if rec.is_directory {
            T3KFIDX_RECORD_FLAG_DIRECTORY
        } else {
            0
        };
        file_buf.extend_from_slice(&rec.id.to_le_bytes());
        file_buf.extend_from_slice(&rec.parent_id.to_le_bytes());
        file_buf.extend_from_slice(&file_size.to_le_bytes());
        file_buf.extend_from_slice(&rec.creation_time.to_le_bytes());
        file_buf.extend_from_slice(&rec.last_write_time.to_le_bytes());
        file_buf.extend_from_slice(&rec.attributes.to_le_bytes());
        file_buf.extend_from_slice(&(rec.file_name.len() as u16).to_le_bytes());
        file_buf.extend_from_slice(&flags.to_le_bytes());
        file_buf.extend_from_slice(rec.file_name.as_bytes());
        written_count += 1;
        if file_buf.len() as u64 > MAX_FOLDER_SNAPSHOT_BYTES {
            return Err(FolderSnapshotError::TooLarge);
        }
    }

    let payload = &file_buf[T3KFIDX_HEADER_SIZE..];
    let payload_len = payload.len() as u64;
    let fnv64 = fnv1a_64(payload);
    let crc32 = ieee_crc32(payload);
    let header_flags = if snapshot.is_network_drive {
        T3KFIDX_HEADER_FLAG_NETWORK_DRIVE
    } else {
        0
    };

    // 写入 64B Header
    let mut hdr = [0u8; T3KFIDX_HEADER_SIZE];
    hdr[0..8].copy_from_slice(&T3KFIDX_MAGIC_V1.to_le_bytes());
    hdr[8..12].copy_from_slice(&T3KFIDX_VERSION_V1.to_le_bytes());
    hdr[12..16].copy_from_slice(&header_flags.to_le_bytes());
    hdr[16..24].copy_from_slice(&snapshot.last_sync_epoch_sec.to_le_bytes());
    hdr[24..32].copy_from_slice(&written_count.to_le_bytes());
    hdr[32..40].copy_from_slice(&payload_len.to_le_bytes());
    hdr[40..48].copy_from_slice(&fnv64.to_le_bytes());
    hdr[48..52].copy_from_slice(&crc32.to_le_bytes());
    hdr[52..56].copy_from_slice(&(meta.len() as u32).to_le_bytes());
    hdr[56..64].copy_from_slice(&0u64.to_le_bytes());

    file_buf[..T3KFIDX_HEADER_SIZE].copy_from_slice(&hdr);
    Ok(file_buf)
}

/// 校验并解码 `T3KFIDX1` 字节流（任何魔数/版本/边界/FNV64/CRC32 异常均严格拒载）。
pub fn decode_folder_snapshot(raw: &[u8]) -> Result<ExternalFolderSnapshot, FolderSnapshotError> {
    if raw.len() < T3KFIDX_HEADER_SIZE {
        return Err(FolderSnapshotError::Truncated);
    }
    if raw.len() as u64 > MAX_FOLDER_SNAPSHOT_BYTES {
        return Err(FolderSnapshotError::TooLarge);
    }

    let magic = u64::from_le_bytes(raw[0..8].try_into().unwrap());
    if magic != T3KFIDX_MAGIC_V1 {
        return Err(FolderSnapshotError::InvalidMagic);
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().unwrap());
    if version != T3KFIDX_VERSION_V1 {
        return Err(FolderSnapshotError::UnsupportedVersion(version));
    }
    let flags = u32::from_le_bytes(raw[12..16].try_into().unwrap());
    let last_sync_epoch_sec = u64::from_le_bytes(raw[16..24].try_into().unwrap());
    let record_count = u64::from_le_bytes(raw[24..32].try_into().unwrap());
    let payload_bytes = u64::from_le_bytes(raw[32..40].try_into().unwrap());
    let expected_fnv64 = u64::from_le_bytes(raw[40..48].try_into().unwrap());
    let expected_crc32 = u32::from_le_bytes(raw[48..52].try_into().unwrap());
    let meta_bytes = u32::from_le_bytes(raw[52..56].try_into().unwrap()) as usize;

    if record_count > MAX_FOLDER_SNAPSHOT_RECORDS {
        return Err(FolderSnapshotError::RecordLimitExceeded);
    }
    let actual_payload_len = (raw.len() - T3KFIDX_HEADER_SIZE) as u64;
    if payload_bytes != actual_payload_len || (meta_bytes as u64) > payload_bytes {
        return Err(FolderSnapshotError::PayloadSizeMismatch);
    }

    let payload = &raw[T3KFIDX_HEADER_SIZE..];
    if fnv1a_64(payload) != expected_fnv64 {
        return Err(FolderSnapshotError::Fnv64Mismatch);
    }
    if ieee_crc32(payload) != expected_crc32 {
        return Err(FolderSnapshotError::Crc32Mismatch);
    }

    let mut meta_cursor = 0usize;
    let folder_id = read_length_prefixed_utf8(payload, meta_bytes, &mut meta_cursor)?;
    let root_raw = read_length_prefixed_utf8(payload, meta_bytes, &mut meta_cursor)?;
    let display_label = read_length_prefixed_utf8(payload, meta_bytes, &mut meta_cursor)?;
    let remote_unc = read_length_prefixed_utf8(payload, meta_bytes, &mut meta_cursor)?;
    if meta_cursor != meta_bytes {
        return Err(FolderSnapshotError::MalformedMetadata);
    }
    let root_path =
        normalize_external_folder_root(&root_raw).ok_or(FolderSnapshotError::MalformedMetadata)?;

    let mut cursor = meta_bytes;
    let mut records = Vec::with_capacity((record_count as usize).min(65_536));
    for _ in 0..record_count {
        if cursor + T3KFIDX_RECORD_SIZE > payload.len() {
            return Err(FolderSnapshotError::MalformedRecord);
        }
        let id = u64::from_le_bytes(payload[cursor..cursor + 8].try_into().unwrap());
        let parent_id = u64::from_le_bytes(payload[cursor + 8..cursor + 16].try_into().unwrap());
        let file_size = u64::from_le_bytes(payload[cursor + 16..cursor + 24].try_into().unwrap());
        let creation_time =
            u64::from_le_bytes(payload[cursor + 24..cursor + 32].try_into().unwrap());
        let last_write_time =
            u64::from_le_bytes(payload[cursor + 32..cursor + 40].try_into().unwrap());
        let attributes = u32::from_le_bytes(payload[cursor + 40..cursor + 44].try_into().unwrap());
        let name_len =
            u16::from_le_bytes(payload[cursor + 44..cursor + 46].try_into().unwrap()) as usize;
        let rec_flags = u16::from_le_bytes(payload[cursor + 46..cursor + 48].try_into().unwrap());
        cursor += T3KFIDX_RECORD_SIZE;

        if name_len == 0 || cursor + name_len > payload.len() {
            return Err(FolderSnapshotError::MalformedRecord);
        }
        let file_name = std::str::from_utf8(&payload[cursor..cursor + name_len])
            .map_err(|_| FolderSnapshotError::MalformedRecord)?
            .to_string();
        cursor += name_len;
        if id == 0 || file_name.is_empty() {
            return Err(FolderSnapshotError::MalformedRecord);
        }
        let is_directory = (rec_flags & T3KFIDX_RECORD_FLAG_DIRECTORY) != 0;
        records.push(ExternalFolderRecord {
            id,
            parent_id,
            file_name,
            is_directory,
            attributes,
            file_size: if is_directory { 0 } else { file_size },
            creation_time,
            last_write_time,
        });
    }
    if cursor != payload.len() {
        return Err(FolderSnapshotError::MalformedRecord);
    }

    Ok(ExternalFolderSnapshot {
        folder_id,
        root_path,
        display_label,
        remote_unc,
        is_network_drive: (flags & T3KFIDX_HEADER_FLAG_NETWORK_DRIVE) != 0,
        last_sync_epoch_sec,
        records,
    })
}

/// 抗重解析点原子落盘 `T3KFIDX1` 快照文件。
pub fn save_folder_snapshot(
    snapshot_file_path: &Path,
    snapshot: &ExternalFolderSnapshot,
) -> Result<(), FolderSnapshotError> {
    if snapshot_file_path.as_os_str().is_empty() {
        return Err(FolderSnapshotError::InvalidPath);
    }
    let bytes = encode_folder_snapshot(snapshot)?;
    atomic_write_bytes(snapshot_file_path, &bytes, true)
        .map_err(|e| FolderSnapshotError::IoError(e.to_string()))
}

/// 获取 Windows 毫秒级单调时钟（用于外部文件夹同步耗时与刷新节流计算）。
#[inline]
pub fn monotonic_tick_ms() -> u64 {
    #[cfg(windows)]
    {
        // SAFETY: `GetTickCount64` 无指针入参，线程安全且单调递增。
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 校验并加载 `T3KFIDX1` 快照文件（重解析点与任何校验错误均安全拒载）。
pub fn load_folder_snapshot(
    snapshot_file_path: &Path,
) -> Result<ExternalFolderSnapshot, FolderSnapshotError> {
    if snapshot_file_path.as_os_str().is_empty() {
        return Err(FolderSnapshotError::InvalidPath);
    }
    if path_contains_reparse_point(snapshot_file_path) {
        return Err(FolderSnapshotError::ReparsePointBlocked);
    }
    let meta = std::fs::metadata(snapshot_file_path)
        .map_err(|e| FolderSnapshotError::IoError(e.to_string()))?;
    if meta.is_dir() || meta.len() > MAX_FOLDER_SNAPSHOT_BYTES {
        return Err(FolderSnapshotError::TooLarge);
    }
    let raw = std::fs::read(snapshot_file_path)
        .map_err(|e| FolderSnapshotError::IoError(e.to_string()))?;
    decode_folder_snapshot(&raw)
}

/// 安全删除快照文件（文件不存在时亦返回 `Ok(())`）。
pub fn delete_folder_snapshot(snapshot_file_path: &Path) -> io::Result<()> {
    if snapshot_file_path.as_os_str().is_empty() || !snapshot_file_path.exists() {
        return Ok(());
    }
    std::fs::remove_file(snapshot_file_path)
}

// ── 分块构造与 `folderIndex*` 管道同步协议载荷 ──────────────────────────────

/// 将外部记录编码为与 `t3k-service::ipc::folder_handlers` 1:1 兼容的紧凑 8 元数组。
pub fn encode_compact_external_record_json(rec: &ExternalFolderRecord) -> Value {
    json!([
        rec.id,
        rec.parent_id,
        rec.file_name,
        rec.is_directory,
        rec.attributes,
        if rec.is_directory { 0 } else { rec.file_size },
        rec.creation_time,
        rec.last_write_time,
    ])
}

/// 按双硬上限（单帧 JSON 字节数 `<= 384 KiB` 且单块记录数 `<= 2500` 条）将记录切分为 `folderIndexChunk` 载荷列表。
pub fn build_folder_index_chunk_payloads(
    volume_key: &str,
    sync_token: u64,
    records: &[ExternalFolderRecord],
) -> Vec<Value> {
    let mut chunks = Vec::new();
    let mut current_rows: Vec<Value> = Vec::new();
    // 估算包裹外框字节开销（action/volumeKey/syncToken/records[]）
    let envelope_overhead = 128 + volume_key.len();
    let mut current_bytes = envelope_overhead;

    for rec in records {
        if rec.id == 0 || rec.file_name.is_empty() {
            continue;
        }
        let row = encode_compact_external_record_json(rec);
        let row_bytes = serde_json::to_vec(&row).map(|v| v.len() + 1).unwrap_or(128);

        let exceeds_count = current_rows.len() >= MAX_FOLDER_RECORDS_PER_CHUNK;
        let exceeds_bytes =
            !current_rows.is_empty() && (current_bytes + row_bytes > MAX_FOLDER_CHUNK_PAYLOAD_BYTES);

        if exceeds_count || exceeds_bytes {
            chunks.push(json!({
                "action": "folderIndexChunk",
                "volumeKey": volume_key,
                "syncToken": sync_token,
                "records": std::mem::take(&mut current_rows),
            }));
            current_bytes = envelope_overhead;
        }

        current_bytes += row_bytes;
        current_rows.push(row);
    }

    if !current_rows.is_empty() {
        chunks.push(json!({
            "action": "folderIndexChunk",
            "volumeKey": volume_key,
            "syncToken": sync_token,
            "records": current_rows,
        }));
    }
    chunks
}

pub fn build_folder_index_begin_payload(
    cfg: &IndexedFolderConfig,
    volume_key: &str,
    sync_token: u64,
    total_expected_records: usize,
) -> Value {
    json!({
        "action": "folderIndexBegin",
        "folderId": cfg.id,
        "volumeKey": volume_key,
        "rootPath": cfg.path,
        "displayLabel": cfg.display_label,
        "remoteUnc": cfg.remote_unc,
        "isNetworkDrive": cfg.is_network_drive,
        "syncToken": sync_token,
        "totalExpectedRecords": total_expected_records,
    })
}

pub fn build_folder_index_commit_payload(
    volume_key: &str,
    sync_token: u64,
    online: bool,
    last_sync_epoch_sec: u64,
) -> Value {
    json!({
        "action": "folderIndexCommit",
        "volumeKey": volume_key,
        "syncToken": sync_token,
        "online": online,
        "lastSyncEpochSec": last_sync_epoch_sec,
    })
}

pub fn build_folder_index_delta_payload(
    volume_key: &str,
    deletes: &[u64],
    upserts: &[ExternalFolderRecord],
    online: bool,
    last_sync_epoch_sec: u64,
) -> Value {
    let encoded_upserts: Vec<Value> = upserts
        .iter()
        .map(encode_compact_external_record_json)
        .collect();
    json!({
        "action": "folderIndexDelta",
        "volumeKey": volume_key,
        "deletes": deletes,
        "upserts": encoded_upserts,
        "online": online,
        "lastSyncEpochSec": last_sync_epoch_sec,
    })
}

pub fn build_folder_index_remove_payload(volume_key: &str, folder_id: &str) -> Value {
    json!({
        "action": "folderIndexRemove",
        "volumeKey": volume_key,
        "folderId": folder_id,
    })
}

/// 清洗 `/search/indexedFolders` 配置 JSON 数组。
pub fn parse_and_sanitize_indexed_folders_json(raw: &Value) -> Vec<IndexedFolderConfig> {
    let Some(arr) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let raw_path = obj.get("path").and_then(Value::as_str).unwrap_or_default();
        let Some(norm_path) = normalize_external_folder_root(raw_path) else {
            continue;
        };
        let Some(vol_key) = make_external_folder_volume_key(&norm_path) else {
            continue;
        };
        if !seen_keys.insert(vol_key) {
            continue;
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("folder_{}", idx + 1));
        let display_label = obj
            .get("displayLabel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| norm_path.trim_end_matches('\\').to_string());
        let remote_unc = obj
            .get("remoteUnc")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let is_network_drive = obj
            .get("isNetworkDrive")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| norm_path.starts_with(r"\\") || !remote_unc.is_empty());
        let rescan = obj
            .get("rescanIntervalMinutes")
            .and_then(Value::as_u64)
            .map(|v| match v {
                0 => 0,
                1..=60 => 60,
                61..=360 => 360,
                _ => 1440,
            })
            .unwrap_or(DEFAULT_FOLDER_RESCAN_MINUTES);
        out.push(IndexedFolderConfig {
            id,
            path: norm_path,
            display_label,
            remote_unc,
            is_network_drive,
            enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            monitor_changes: obj
                .get("monitorChanges")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            rescan_interval_minutes: rescan,
        });
    }
    out
}

/// 依赖倒置管道推送接口（用于 `UserFolderIndexWorker` 推送 `folderIndex*` 请求至搜索服务）。
pub trait FolderIndexPipeSender: Send + Sync {
    fn send_request(&self, request: &Value) -> Result<Value, String>;
}

pub use crate::folder_monitor::{
    DEFAULT_DELTA_DEBOUNCE_MS, FolderTreeState, push_chunked_delta_to_service,
    scan_directory_records_safe,
};
use crate::folder_monitor::{DeviceChangeWatcher, FolderRuntime};

/// 外部文件夹索引协调器（严格遵守 `DEMAND_START` 与 `SafePathProbe`）。
pub struct UserFolderIndexWorker {
    active: Mutex<bool>,
    configs: Mutex<Vec<IndexedFolderConfig>>,
    statuses: Arc<Mutex<HashMap<String, IndexedFolderStatus>>>,
    snapshot_dir: Mutex<Option<PathBuf>>,
    prober: Arc<dyn SearchSafePathProber>,
    pipe_sender: Mutex<Option<Arc<dyn FolderIndexPipeSender>>>,
    runtimes: Arc<Mutex<HashMap<String, Arc<FolderRuntime>>>>,
    device_watcher: Mutex<Option<DeviceChangeWatcher>>,
    debounce_ms: u64,
}

impl Default for UserFolderIndexWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl UserFolderIndexWorker {
    pub fn new() -> Self {
        Self::with_prober(Arc::new(DefaultSearchSafePathProber))
    }

    pub fn with_prober(prober: Arc<dyn SearchSafePathProber>) -> Self {
        Self {
            active: Mutex::new(false),
            configs: Mutex::new(Vec::new()),
            statuses: Arc::new(Mutex::new(HashMap::new())),
            snapshot_dir: Mutex::new(None),
            prober,
            pipe_sender: Mutex::new(None),
            runtimes: Arc::new(Mutex::new(HashMap::new())),
            device_watcher: Mutex::new(None),
            debounce_ms: DEFAULT_DELTA_DEBOUNCE_MS,
        }
    }

    pub fn set_snapshot_dir(&self, dir: PathBuf) {
        let mut slot = self.snapshot_dir.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(dir);
    }

    pub fn snapshot_dir(&self) -> Option<PathBuf> {
        self.snapshot_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 更新受控目录配置（未激活时仅保存配置并更新只读状态，绝不触碰网络或拉起服务；
    /// 已激活时原地热更新/启停后台 `ReadDirectoryChangesW` 监听线程）。
    pub fn set_configs(&self, configs: Vec<IndexedFolderConfig>) {
        let mut next_by_key: HashMap<String, IndexedFolderConfig> = HashMap::new();
        {
            let mut cfg_guard = self.configs.lock().unwrap_or_else(|e| e.into_inner());
            let mut st_guard = self.statuses.lock().unwrap_or_else(|e| e.into_inner());
            let mut valid_keys = HashSet::new();
            for cfg in &configs {
                if let Some(vk) = make_external_folder_volume_key(&cfg.path) {
                    valid_keys.insert(vk.clone());
                    next_by_key.insert(vk.clone(), cfg.clone());
                    let entry = st_guard.entry(vk.clone()).or_default();
                    entry.id = cfg.id.clone();
                    entry.volume_key = vk;
                    entry.path = cfg.path.clone();
                    entry.display_label = cfg.display_label.clone();
                    entry.remote_unc = cfg.remote_unc.clone();
                    entry.is_network_drive = cfg.is_network_drive;
                    entry.enabled = cfg.enabled;
                    entry.monitor_changes = cfg.monitor_changes;
                    entry.rescan_interval_minutes = cfg.rescan_interval_minutes;
                    if !cfg.enabled {
                        entry.phase = "paused".to_string();
                        entry.online = false;
                    }
                }
            }
            st_guard.retain(|k, _| valid_keys.contains(k));
            *cfg_guard = configs;
        }

        if !self.is_active() {
            return;
        }
        let sender_opt = self
            .pipe_sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let snap_dir = self.snapshot_dir();
        let mut to_stop: Vec<(String, String, Arc<FolderRuntime>)> = Vec::new();
        {
            let mut rts = self.runtimes.lock().unwrap_or_else(|e| e.into_inner());
            let existing_keys: Vec<String> = rts.keys().cloned().collect();
            for vk in existing_keys {
                match next_by_key.get(&vk) {
                    Some(next_cfg) if next_cfg.enabled => {
                        if let Some(rt) = rts.get(&vk) {
                            rt.update_config(next_cfg.clone());
                        }
                    }
                    _ => {
                        if let Some(rt) = rts.remove(&vk) {
                            let fid = rt
                                .config
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .id
                                .clone();
                            to_stop.push((vk, fid, rt));
                        }
                    }
                }
            }
            if let Some(ref sender) = sender_opt {
                for (vk, cfg) in next_by_key {
                    if !cfg.enabled || rts.contains_key(&vk) {
                        continue;
                    }
                    let rt = FolderRuntime::spawn(
                        vk.clone(),
                        cfg,
                        Arc::clone(&self.statuses),
                        snap_dir.clone(),
                        Arc::clone(&self.prober),
                        Arc::clone(sender),
                        self.debounce_ms,
                    );
                    rts.insert(vk, rt);
                }
            }
        }
        for (vk, fid, rt) in to_stop {
            rt.stop_and_join();
            if let Some(ref sender) = sender_opt {
                let _ = sender.send_request(&build_folder_index_remove_payload(&vk, &fid));
            }
        }
    }

    pub fn get_configs(&self) -> Vec<IndexedFolderConfig> {
        self.configs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn is_active(&self) -> bool {
        *self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 显式激活后台实时监控与定时重扫（仅允许在搜索服务已在线或用户显式触发同步时调用）。
    pub fn activate(&self, sender: Arc<dyn FolderIndexPipeSender>) {
        {
            let mut slot = self.pipe_sender.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(Arc::clone(&sender));
        }
        let already_active = {
            let mut act = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let prev = *act;
            *act = true;
            prev
        };

        // 启动隐藏 WM_DEVICECHANGE 设备插拔监听窗
        {
            let mut dw = self
                .device_watcher
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if dw.is_none() {
                let rts_weak = Arc::downgrade(&self.runtimes);
                *dw = Some(DeviceChangeWatcher::start(Arc::new(move || {
                    if let Some(rts) = rts_weak.upgrade() {
                        let guard = rts.lock().unwrap_or_else(|e| e.into_inner());
                        for rt in guard.values() {
                            rt.device_changed_requested.store(true, std::sync::atomic::Ordering::Release);
                            rt.signal_wake();
                        }
                    }
                })));
            }
        }

        let configs = self.get_configs();
        let snap_dir = self.snapshot_dir();
        let mut rts = self.runtimes.lock().unwrap_or_else(|e| e.into_inner());
        for cfg in configs {
            if !cfg.enabled {
                continue;
            }
            let Some(vk) = make_external_folder_volume_key(&cfg.path) else {
                continue;
            };
            if let Some(existing) = rts.get(&vk) {
                if already_active {
                    existing.signal_wake();
                }
            } else {
                let rt = FolderRuntime::spawn(
                    vk.clone(),
                    cfg,
                    Arc::clone(&self.statuses),
                    snap_dir.clone(),
                    Arc::clone(&self.prober),
                    Arc::clone(&sender),
                    self.debounce_ms,
                );
                rts.insert(vk, rt);
            }
        }
    }

    /// 触发指定目录（或全部目录）立即校准重扫。
    pub fn trigger_sync_now(&self, folder_id_or_key: &str) -> bool {
        if !self.is_active() {
            return false;
        }
        let target = folder_id_or_key.trim();
        let guard = self.runtimes.lock().unwrap_or_else(|e| e.into_inner());
        let mut triggered = false;
        for (vk, rt) in guard.iter() {
            let cfg = rt.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if target.is_empty()
                || vk.eq_ignore_ascii_case(target)
                || cfg.id == target
                || cfg.path.eq_ignore_ascii_case(target)
            {
                rt.manual_sync_requested
                    .store(true, std::sync::atomic::Ordering::Release);
                rt.signal_wake();
                triggered = true;
            }
        }
        triggered
    }

    /// 通知全部后台监听线程检测到卷/设备变更（立即清零离线退避）。
    pub fn notify_device_change(&self) {
        let guard = self.runtimes.lock().unwrap_or_else(|e| e.into_inner());
        for rt in guard.values() {
            rt.device_changed_requested
                .store(true, std::sync::atomic::Ordering::Release);
            rt.signal_wake();
        }
    }

    pub fn shutdown(&self) {
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = false;
        if let Some(dw) = self
            .device_watcher
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            dw.stop();
        }
        let drained: Vec<Arc<FolderRuntime>> = {
            let mut rts = self.runtimes.lock().unwrap_or_else(|e| e.into_inner());
            rts.drain().map(|(_, rt)| rt).collect()
        };
        for rt in drained {
            rt.stop_and_join();
        }
        let mut slot = self.pipe_sender.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }

    /// 对单个受控目录执行安全扫描（100% 经 `SafePathProber` 跳过云占位与离线网络盘）、
    /// 持久化 `T3KFIDX1` 快照并按 `<= 384 KiB` / `<= 2500` 条分块同步至搜索服务。
    pub fn sync_folder_records(
        &self,
        cfg: &IndexedFolderConfig,
        records: Vec<ExternalFolderRecord>,
        sync_token: u64,
        epoch_sec: u64,
    ) -> Result<usize, String> {
        if !self.is_active() {
            return Err("folder worker is inactive (DEMAND_START guard)".to_string());
        }
        let sender = self
            .pipe_sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "no pipe sender bound".to_string())?;
        let volume_key = make_external_folder_volume_key(&cfg.path)
            .ok_or_else(|| "invalid folder root path".to_string())?;

        // 探测根目录连通性与安全状态（严防云占位或离线 SMB 假死）
        let probe = self.prober.probe(&cfg.path, true);
        let online = probe.status == ProbeStatus::Ok && probe.is_directory;

        // 离线时保留并尝试推送历史 T3KFIDX1 缓存，绝不清空索引
        let effective_records = if online {
            if let Some(dir) = self
                .snapshot_dir
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                let snap_path = snapshot_path_for_folder(&dir, &volume_key);
                let snap = ExternalFolderSnapshot {
                    folder_id: cfg.id.clone(),
                    root_path: cfg.path.clone(),
                    display_label: cfg.display_label.clone(),
                    remote_unc: cfg.remote_unc.clone(),
                    is_network_drive: cfg.is_network_drive,
                    last_sync_epoch_sec: epoch_sec,
                    records: records.clone(),
                };
                let _ = save_folder_snapshot(&snap_path, &snap);
            }
            records
        } else {
            let cached = self
                .snapshot_dir
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .and_then(|dir| load_folder_snapshot(&snapshot_path_for_folder(&dir, &volume_key)).ok());
            match cached {
                Some(snap) => snap.records,
                None => return Err(format!("folder unreachable ({:?}) and no offline cache", probe.status)),
            }
        };

        let begin = build_folder_index_begin_payload(cfg, &volume_key, sync_token, effective_records.len());
        sender.send_request(&begin)?;
        let chunks = build_folder_index_chunk_payloads(&volume_key, sync_token, &effective_records);
        let chunk_count = chunks.len();
        for chunk in chunks {
            sender.send_request(&chunk)?;
        }
        let commit = build_folder_index_commit_payload(&volume_key, sync_token, online, epoch_sec);
        sender.send_request(&commit)?;

        let mut st_guard = self.statuses.lock().unwrap_or_else(|e| e.into_inner());
        let st = st_guard.entry(volume_key.clone()).or_default();
        st.volume_key = volume_key;
        st.online = online;
        st.has_cached_index = true;
        st.phase = if online { "watching" } else { "offline_cached" }.to_string();
        st.file_count = effective_records.len() as u64;
        st.scanned_count = effective_records.len() as u64;
        st.last_sync_epoch_sec = epoch_sec;
        st.last_error.clear();

        Ok(chunk_count)
    }

    /// 只读查询全部受控目录状态（0 网络探测、0 服务唤醒）。
    pub fn get_statuses(&self) -> Vec<IndexedFolderStatus> {
        let guard = self.statuses.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<IndexedFolderStatus> = guard.values().cloned().collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list
    }
}

impl Drop for UserFolderIndexWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}
