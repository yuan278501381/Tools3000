//! NTFS MFT (`FSCTL_ENUM_USN_DATA`) + USN 实时变更监听 (`FSCTL_READ_USN_JOURNAL`) +
//! 非 NTFS/无权自动降级目录树遍历 (`FindFirstFileExW`) + 安全弹出 `<50ms` 句柄释放 + 外部文件夹卷。

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use windows::Win32::Foundation::{
    ERROR_HANDLE_EOF, ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_ENTRY_DELETED,
    ERROR_JOURNAL_NOT_ACTIVE, GetLastError, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, GetFileAttributesExW, GetFileExInfoStandard, OPEN_EXISTING,
    WIN32_FILE_ATTRIBUTE_DATA, WIN32_FIND_DATAW,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
    READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0, USN_REASON_BASIC_INFO_CHANGE, USN_REASON_CLOSE,
    USN_REASON_DATA_EXTEND, USN_REASON_DATA_OVERWRITE, USN_REASON_DATA_TRUNCATION,
    USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE, USN_REASON_RENAME_NEW_NAME,
    USN_REASON_RENAME_OLD_NAME, USN_RECORD_V2,
};
use windows::core::PCWSTR;

use crate::index::delta_sidecar::LoadedDeltaVolume;
use crate::index::sensitive_guard::should_skip_metadata_handle_touch;
use crate::index::snapshot_v3::should_rebuild_for_usn_journal_id_mismatch;
use crate::index::store::{FileIndexStore, FileRecordInit, ReadOnlyVolumeBaseline};
use crate::index::volume_mount::{
    VolumeDescriptor, is_drive_letter_root, make_external_folder_volume_key, normalize_folder_root,
    to_upper_ascii_drive,
};
use crate::lifecycle::memory_policy::{
    HDD_MAX_INCREMENTAL_USN_SPAN_BYTES, SSD_MAX_INCREMENTAL_USN_SPAN_BYTES,
};
use crate::win_utils::{
    OwnedHandle, detect_drive_rotational_disk, detect_volume_rotational_disk, filetime_to_u64,
    monotonic_tick_ms, to_wide_null, utf16_to_string,
};

/// 句柄自愈最大连续重试次数。
pub const MAX_HANDLE_SELF_HEAL_ATTEMPTS: usize = 3;
/// 冷态 USN 攒批队列上限（防内存无限增长）。
pub const MAX_COLD_USN_BATCH_QUEUE: usize = 65_536;
/// `FSCTL_ENUM_USN_DATA` / `FSCTL_READ_USN_JOURNAL` 每次系统调用缓冲大小（64 KiB）。
pub const USN_IO_BUFFER_BYTES: usize = 64 * 1024;
/// 单次 USN 追平最大批次安全上限（取消 64 批硬截断，持续追平至最新或达到安全上限防死循环）。
pub const MAX_USN_CATCH_UP_BATCHES: usize = 65_536;

/// 结构化 USN Journal 追平结果（显式区分正常变更、无变更、需要全量重建的断层以及暂时性 IO 错误）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsnCatchUpOutcome {
    /// 成功消费了若干条 USN 增量变更事件。
    Updated(usize),
    /// 索引已是最新，或外置卷/降级遍历无需 USN 追平。
    UpToDate,
    /// USN Journal 出现不可恢复断层（1181/1179/1178 或 JournalId 变更），必须立即全量重建。
    JournalGap(String),
    /// 非断层的暂时性 I/O 错误（如设备忙或句柄暂不可用）。
    TransientError(String),
}

impl UsnCatchUpOutcome {
    pub fn is_journal_gap(&self) -> bool {
        matches!(self, Self::JournalGap(_))
    }

    pub fn is_updated(&self) -> bool {
        matches!(self, Self::Updated(n) if *n > 0)
    }
}

/// 判定 Win32 错误码是否属于必须回退全量重建的 USN Journal 断层错误。
#[inline]
pub const fn is_usn_journal_gap_win32_error(code: u32) -> bool {
    code == ERROR_JOURNAL_ENTRY_DELETED.0
        || code == ERROR_JOURNAL_NOT_ACTIVE.0
        || code == ERROR_JOURNAL_DELETE_IN_PROGRESS.0
}

/// 判定错误文本是否标识 USN Journal 断层（供上层统一日志与自愈判定）。
pub fn is_usn_journal_gap_error(err: &str) -> bool {
    err.contains("usn_journal_gap")
        || err.contains("ERROR_JOURNAL_ENTRY_DELETED")
        || err.contains("ERROR_JOURNAL_NOT_ACTIVE")
        || err.contains("ERROR_JOURNAL_DELETE_IN_PROGRESS")
        || err.contains("journal_id_mismatch")
        || err.contains("win32=1181")
        || err.contains("win32=1179")
        || err.contains("win32=1178")
}

/// 卷扫描阶段枚举（与 C++ `MftParser::ScanPhase` 兼容）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum VolumeScanPhase {
    Idle = 0,
    LoadingSnapshot = 1,
    EnumeratingMft = 2,
    FallbackWalking = 3,
    CatchingUpUsn = 4,
    Ready = 5,
    Error = 6,
}

impl VolumeScanPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::LoadingSnapshot => "loading_snapshot",
            Self::EnumeratingMft => "enumerating_mft",
            Self::FallbackWalking => "fallback_walking",
            Self::CatchingUpUsn => "catching_up_usn",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::LoadingSnapshot,
            2 => Self::EnumeratingMft,
            3 => Self::FallbackWalking,
            4 => Self::CatchingUpUsn,
            5 => Self::Ready,
            6 => Self::Error,
            _ => Self::Idle,
        }
    }
}

/// 外部文件夹 / 映射网络盘 / UNC 卷描述符。
#[derive(Debug, Clone, Default)]
pub struct ExternalFolderDescriptor {
    pub owner_sid: String,
    pub folder_id: String,
    pub root_path: String,
    pub display_label: String,
    pub remote_unc: String,
    pub is_network_drive: bool,
    pub online: bool,
    pub last_sync_epoch_sec: u64,
}

/// 热态 USN 单次写锁合批上限（杜绝逐条抢 `RwLock` 写锁与高频推高 `index_generation`）。
pub const USN_HOT_APPLY_BATCH_SIZE: usize = 2_048;
/// 单次 USN 增量事件合批后同步刷新磁盘大小/时间戳的最大文件条数限额（对齐 `v1.7.25` MED-15）。
pub const MAX_USN_SYNC_METADATA_REFRESH: usize = 64;
/// 单卷增量前缀候选缓存最大槽位上限（超过则不缓存防大内存占用）。
pub const MAX_PREFIX_CACHE_SLOTS: usize = 250_000;

/// 统一解析后的 USN 记录（兼容 `USN_RECORD_V2` 与 `USN_RECORD_V3` 128-bit FileId）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUsnRecord {
    pub major_version: u16,
    pub frn: u64,
    pub parent_frn: u64,
    pub reason: u32,
    pub file_attributes: u32,
    pub file_name: String,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ReadUsnJournalDataV1Raw {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    usn_journal_id: u64,
    min_major_version: u16,
    max_major_version: u16,
}

const USN_RECORD_V3_HEADER_SIZE: usize = 76;

#[inline]
pub fn fold_file_id_128_to_frn(id_bytes: &[u8; 16]) -> u64 {
    let lo = u64::from_le_bytes(id_bytes[0..8].try_into().unwrap());
    let hi = u64::from_le_bytes(id_bytes[8..16].try_into().unwrap());
    if hi == 0 {
        return lo;
    }
    let mixed = lo ^ hi.rotate_left(17);
    if mixed == 0 || mixed == 5 {
        mixed.wrapping_add(1)
    } else {
        mixed
    }
}

/// 解析 `FSCTL_ENUM_USN_DATA` / `FSCTL_READ_USN_JOURNAL` 输出缓冲区中的 `USN_RECORD_V2` 与 `USN_RECORD_V3` 记录。
pub fn parse_usn_records_buffer(
    buf: &[u8],
    bytes_ret: usize,
    skip_dollar_names: bool,
) -> Vec<ParsedUsnRecord> {
    let limit = bytes_ret.min(buf.len());
    let mut out = Vec::new();
    let mut offset = 8usize;
    while offset + 8 <= limit {
        let rec_len = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap()) as usize;
        let major = u16::from_le_bytes(buf[offset + 4..offset + 6].try_into().unwrap());
        if rec_len < 8 || offset + rec_len > limit {
            break;
        }
        let parsed_opt = if major == 2 && rec_len >= std::mem::size_of::<USN_RECORD_V2>() {
            let rec = unsafe {
                core::ptr::read_unaligned(buf.as_ptr().add(offset).cast::<USN_RECORD_V2>())
            };
            Some((
                2u16,
                rec.FileReferenceNumber,
                rec.ParentFileReferenceNumber,
                rec.Reason,
                rec.FileAttributes,
                rec.FileNameOffset as usize,
                rec.FileNameLength as usize,
            ))
        } else if major == 3 && rec_len >= USN_RECORD_V3_HEADER_SIZE {
            let id_bytes: [u8; 16] = buf[offset + 8..offset + 24].try_into().unwrap();
            let parent_bytes: [u8; 16] = buf[offset + 24..offset + 40].try_into().unwrap();
            let reason = u32::from_le_bytes(buf[offset + 56..offset + 60].try_into().unwrap());
            let attrs = u32::from_le_bytes(buf[offset + 68..offset + 72].try_into().unwrap());
            let name_len = u16::from_le_bytes(buf[offset + 72..offset + 74].try_into().unwrap()) as usize;
            let name_off = u16::from_le_bytes(buf[offset + 74..offset + 76].try_into().unwrap()) as usize;
            Some((
                3u16,
                fold_file_id_128_to_frn(&id_bytes),
                fold_file_id_128_to_frn(&parent_bytes),
                reason,
                attrs,
                name_off,
                name_len,
            ))
        } else {
            None
        };

        if let Some((ver, frn, parent_frn, reason, file_attributes, name_off, name_bytes)) = parsed_opt
        {
            let name_start = offset + name_off;
            if name_off >= 8
                && name_start + name_bytes <= offset + rec_len
                && name_bytes.is_multiple_of(2)
            {
                let mut units = Vec::with_capacity(name_bytes / 2);
                for k in 0..(name_bytes / 2) {
                    let p = name_start + k * 2;
                    units.push(u16::from_le_bytes([buf[p], buf[p + 1]]));
                }
                let file_name = String::from_utf16_lossy(&units);
                if !file_name.is_empty() && (!skip_dollar_names || !file_name.starts_with('$')) {
                    out.push(ParsedUsnRecord {
                        major_version: ver,
                        frn,
                        parent_frn,
                        reason,
                        file_attributes,
                        file_name,
                    });
                }
            }
        }
        offset += rec_len;
    }
    out
}

/// 单卷增量前缀候选缓存（对连续击键如 `建邦` -> `建邦 账号密码` 实现 `<1ms` 候选集缩窄）。
#[derive(Debug, Clone)]
pub struct VolumePrefixCache {
    pub index_generation: u64,
    pub query_lower: String,
    pub options_fingerprint: u64,
    pub candidate_slots: Vec<u32>,
}

/// 暂存的冷态 USN 增量变更事件。
#[derive(Debug, Clone)]
pub enum PendingUsnEvent {
    Upsert(FileRecordInit),
    Delete(u64),
}

/// 单卷索引运行时实例（支持本地 NTFS MFT/USN、降级目录树、无盘符挂载卷、外部文件夹卷）。
pub struct VolumeIndex {
    pub desc: VolumeDescriptor,
    pub is_external_folder: bool,
    external_meta: RwLock<ExternalFolderRuntime>,
    store: RwLock<FileIndexStore>,
    volume_handle: Mutex<Option<OwnedHandle>>,
    cold_usn_queue: Mutex<VecDeque<PendingUsnEvent>>,
    prefix_cache: Mutex<Option<VolumePrefixCache>>,

    usn_journal_id: AtomicU64,
    current_usn: AtomicU64,
    last_persisted_usn: AtomicU64,
    meaningful_mutations_since_persist: AtomicU64,
    index_generation: AtomicU64,
    scanned_records: AtomicU64,
    estimated_records: AtomicU64,
    scan_start_tick_ms: AtomicU64,
    scan_phase: AtomicU8,
    ready_for_query: AtomicBool,
    fallback_directory_walk: AtomicBool,
    cold_usn_batching: AtomicBool,
    volume_removed: AtomicBool,
    stop_listening: AtomicBool,
    is_rotational_disk: AtomicBool,
}

#[derive(Debug, Clone, Default)]
struct ExternalFolderRuntime {
    owner_sid: String,
    folder_id: String,
    remote_unc: String,
    is_network_drive: bool,
    online: bool,
    phase: String,
    last_sync_epoch_sec: u64,
    last_error: String,
}

impl VolumeIndex {
    /// 创建本地物理/目录挂载卷实例。
    pub fn new_local(desc: VolumeDescriptor) -> Self {
        let store = FileIndexStore::new(desc.drive_letter, desc.mount_root.clone());
        Self {
            desc,
            is_external_folder: false,
            external_meta: RwLock::new(ExternalFolderRuntime::default()),
            store: RwLock::new(store),
            volume_handle: Mutex::new(None),
            cold_usn_queue: Mutex::new(VecDeque::new()),
            prefix_cache: Mutex::new(None),
            usn_journal_id: AtomicU64::new(0),
            current_usn: AtomicU64::new(0),
            last_persisted_usn: AtomicU64::new(0),
            meaningful_mutations_since_persist: AtomicU64::new(0),
            index_generation: AtomicU64::new(1),
            scanned_records: AtomicU64::new(0),
            estimated_records: AtomicU64::new(0),
            scan_start_tick_ms: AtomicU64::new(0),
            scan_phase: AtomicU8::new(VolumeScanPhase::Idle as u8),
            ready_for_query: AtomicBool::new(false),
            fallback_directory_walk: AtomicBool::new(false),
            cold_usn_batching: AtomicBool::new(false),
            volume_removed: AtomicBool::new(false),
            stop_listening: AtomicBool::new(false),
            is_rotational_disk: AtomicBool::new(false),
        }
    }

    /// 创建外部文件夹 / 网络盘 / UNC 索引卷实例。
    pub fn new_external(ext: ExternalFolderDescriptor) -> Option<Self> {
        let norm_root = normalize_folder_root(&ext.root_path)?;
        let volume_key = make_external_folder_volume_key(&norm_root)?;
        let drive_letter = if is_drive_letter_root(&norm_root) {
            norm_root.chars().next().and_then(to_upper_ascii_drive)
        } else {
            None
        };
        let desc = VolumeDescriptor {
            volume_guid: String::new(),
            device_path: String::new(),
            mount_root: norm_root.clone(),
            drive_letter,
            host_drive_letter: drive_letter,
            volume_key,
            guid_bytes: [0u8; 16],
            has_guid_bytes: false,
            drive_type: if ext.is_network_drive { 4 } else { 3 },
            file_system: "ExternalFolder".to_string(),
            volume_label: ext.display_label.clone(),
            volume_serial: 0,
            total_bytes: 0,
            free_bytes: 0,
        };
        let owner_sid = ext.owner_sid.trim().to_ascii_uppercase();
        let store = FileIndexStore::new(drive_letter, norm_root);
        Some(Self {
            desc,
            is_external_folder: true,
            external_meta: RwLock::new(ExternalFolderRuntime {
                owner_sid,
                folder_id: ext.folder_id,
                remote_unc: ext.remote_unc,
                is_network_drive: ext.is_network_drive,
                online: ext.online,
                phase: "ready".to_string(),
                last_sync_epoch_sec: ext.last_sync_epoch_sec,
                last_error: String::new(),
            }),
            store: RwLock::new(store),
            volume_handle: Mutex::new(None),
            cold_usn_queue: Mutex::new(VecDeque::new()),
            prefix_cache: Mutex::new(None),
            usn_journal_id: AtomicU64::new(0),
            current_usn: AtomicU64::new(0),
            last_persisted_usn: AtomicU64::new(0),
            meaningful_mutations_since_persist: AtomicU64::new(0),
            index_generation: AtomicU64::new(1),
            scanned_records: AtomicU64::new(0),
            estimated_records: AtomicU64::new(0),
            scan_start_tick_ms: AtomicU64::new(0),
            scan_phase: AtomicU8::new(VolumeScanPhase::Ready as u8),
            ready_for_query: AtomicBool::new(true),
            fallback_directory_walk: AtomicBool::new(true),
            cold_usn_batching: AtomicBool::new(false),
            volume_removed: AtomicBool::new(false),
            stop_listening: AtomicBool::new(false),
            is_rotational_disk: AtomicBool::new(false),
        })
    }

    pub fn with_store_read<R>(&self, f: impl FnOnce(&FileIndexStore) -> R) -> R {
        let guard = self.store.read().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn with_store_write<R>(&self, f: impl FnOnce(&mut FileIndexStore) -> R) -> R {
        let mut guard = self.store.write().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    pub fn file_count(&self) -> usize {
        self.with_store_read(FileIndexStore::live_count)
    }

    pub fn slot_count(&self) -> usize {
        self.with_store_read(FileIndexStore::slot_count)
    }

    pub fn is_ready_for_query(&self) -> bool {
        self.ready_for_query.load(Ordering::Acquire)
    }

    pub fn set_ready_for_query(&self, ready: bool) {
        self.ready_for_query.store(ready, Ordering::Release);
        if ready {
            self.scan_phase.store(VolumeScanPhase::Ready as u8, Ordering::Release);
        }
    }

    pub fn scan_phase(&self) -> VolumeScanPhase {
        VolumeScanPhase::from_u8(self.scan_phase.load(Ordering::Acquire))
    }

    pub fn is_fallback_directory_walk(&self) -> bool {
        self.fallback_directory_walk.load(Ordering::Acquire)
    }

    pub fn is_rotational_disk(&self) -> bool {
        self.is_rotational_disk.load(Ordering::Acquire)
    }

    pub fn set_rotational_disk(&self, rotational: bool) {
        self.is_rotational_disk.store(rotational, Ordering::Release);
    }

    /// 探测当前卷底层物理介质是否为机械旋转硬盘并写入 `is_rotational_disk`。
    pub fn probe_and_set_rotational_disk(&self) -> bool {
        if self.is_external_folder {
            self.set_rotational_disk(false);
            return false;
        }
        let rot = if !self.desc.device_path.is_empty() {
            detect_volume_rotational_disk(&self.desc.device_path)
        } else if let Some(d) = self.desc.drive_letter {
            detect_drive_rotational_disk(d)
        } else {
            false
        };
        self.set_rotational_disk(rot);
        rot
    }

    pub fn meaningful_mutations_since_persist(&self) -> u64 {
        self.meaningful_mutations_since_persist.load(Ordering::Acquire)
    }

    pub fn usn_span_since_persist_bytes(&self) -> u64 {
        let cur = self.current_usn.load(Ordering::Acquire);
        let prev = self.last_persisted_usn.load(Ordering::Acquire);
        cur.saturating_sub(prev)
    }

    pub fn has_usn_advanced_since_persist(&self) -> bool {
        self.current_usn.load(Ordering::Acquire) > self.last_persisted_usn.load(Ordering::Acquire)
    }

    pub fn is_near_usn_wrap(&self) -> bool {
        let limit = if self.is_rotational_disk() {
            HDD_MAX_INCREMENTAL_USN_SPAN_BYTES
        } else {
            SSD_MAX_INCREMENTAL_USN_SPAN_BYTES
        };
        self.usn_span_since_persist_bytes() >= (limit / 2)
    }

    /// 标记当前卷快照或 Delta 侧车已完成持久化，归零待落盘变更计数器。
    pub fn mark_persisted(&self, persisted_usn: u64) {
        self.last_persisted_usn.store(persisted_usn, Ordering::Release);
        self.meaningful_mutations_since_persist
            .store(0, Ordering::Release);
    }

    pub fn index_generation(&self) -> u64 {
        self.index_generation.load(Ordering::Acquire)
    }

    pub fn bump_generation(&self) {
        self.index_generation.fetch_add(1, Ordering::AcqRel);
    }

    pub fn current_usn(&self) -> u64 {
        self.current_usn.load(Ordering::Acquire)
    }

    pub fn usn_journal_id(&self) -> u64 {
        self.usn_journal_id.load(Ordering::Acquire)
    }

    pub fn scanned_records(&self) -> u64 {
        self.scanned_records.load(Ordering::Acquire)
    }

    pub fn estimated_records(&self) -> u64 {
        self.estimated_records.load(Ordering::Acquire)
    }

    pub fn scan_start_tick_ms(&self) -> u64 {
        self.scan_start_tick_ms.load(Ordering::Acquire)
    }

    pub fn is_volume_removed(&self) -> bool {
        self.volume_removed.load(Ordering::Acquire)
    }

    pub fn set_cold_usn_batching(&self, enabled: bool) {
        self.cold_usn_batching.store(enabled, Ordering::Release);
    }

    pub fn pending_usn_change_count(&self) -> usize {
        self.cold_usn_queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// 打开或复用底层卷句柄并只读查询实时 `UsnJournalID`（供冷启 EASYDB03 快照有效性核验）。
    pub fn query_live_usn_journal_id(&self) -> Option<u64> {
        if self.is_external_folder || self.is_volume_removed() {
            return None;
        }
        let has_handle = self
            .volume_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        if !has_handle && !self.open_volume_handle_with_heal() {
            return None;
        }
        let handle_raw = {
            let guard = self.volume_handle.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref()?.raw()
        };
        let mut journal = USN_JOURNAL_DATA_V0::default();
        let mut returned: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                handle_raw,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some((&mut journal as *mut USN_JOURNAL_DATA_V0).cast()),
                std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
                Some(&mut returned),
                None,
            )
        };
        if ok.is_ok() && journal.UsnJournalID != 0 {
            Some(journal.UsnJournalID)
        } else {
            None
        }
    }

    /// 挂载只读 EASYDB03 基线并继承其 USN 游标。
    pub fn attach_snapshot_baseline(&self, baseline: std::sync::Arc<ReadOnlyVolumeBaseline>) {
        let base_usn = baseline.last_usn;
        self.current_usn.store(base_usn, Ordering::Release);
        self.last_persisted_usn.store(base_usn, Ordering::Release);
        self.meaningful_mutations_since_persist
            .store(0, Ordering::Release);
        self.usn_journal_id
            .store(baseline.usn_journal_id, Ordering::Release);
        let live = baseline.live_record_count() as u64;
        self.with_store_write(|s| s.attach_baseline(baseline));
        self.scanned_records.store(live, Ordering::Release);
        self.bump_generation();
        self.set_ready_for_query(true);
    }

    /// 存盘成功后尝试无缝热切为新的只读 mmap 基线，立即释放全部私有堆内存。
    pub fn try_swap_mapped_baseline_after_save(
        &self,
        baseline: std::sync::Arc<ReadOnlyVolumeBaseline>,
        exported_generation: u64,
    ) -> bool {
        if self.index_generation() != exported_generation {
            self.last_persisted_usn
                .store(baseline.last_usn, Ordering::Release);
            return false;
        }
        self.attach_snapshot_baseline(baseline);
        true
    }

    /// 启动阶段回放与当前基线匹配的 `EASYDL01` 增量侧车并推进 USN 游标。
    pub fn apply_delta_sidecar_volume(&self, delta: &LoadedDeltaVolume) -> bool {
        if self.is_external_folder {
            return false;
        }
        if delta.volume_serial != 0
            && self.desc.volume_serial != 0
            && delta.volume_serial != self.desc.volume_serial
        {
            return false;
        }
        let cur_jid = self.usn_journal_id.load(Ordering::Acquire);
        if delta.usn_journal_id != 0
            && cur_jid != 0
            && should_rebuild_for_usn_journal_id_mismatch(delta.usn_journal_id, cur_jid)
        {
            return false;
        }
        let base_usn = self.current_usn.load(Ordering::Acquire);
        if delta.last_usn > 0 && base_usn > 0 && delta.last_usn < base_usn {
            return false;
        }

        self.with_store_write(|store| {
            for &frn in &delta.deleted_frns {
                store.erase(frn);
            }
            for (init, hydrated) in &delta.live_records {
                store.upsert(init, *hydrated, true);
            }
            store.recompute_hierarchy_metadata();
        });

        let new_usn = delta.last_usn.max(base_usn);
        self.current_usn.store(new_usn, Ordering::Release);
        self.last_persisted_usn.store(new_usn, Ordering::Release);
        self.meaningful_mutations_since_persist
            .store(0, Ordering::Release);
        if delta.usn_journal_id != 0 && cur_jid == 0 {
            self.usn_journal_id
                .store(delta.usn_journal_id, Ordering::Release);
        }
        self.bump_generation();
        true
    }

    /// 尝试打开底层 NTFS 卷设备句柄（支持 3 次退避自愈）。
    pub fn open_volume_handle_with_heal(&self) -> bool {
        if self.is_external_folder || self.desc.device_path.is_empty() {
            return false;
        }
        let wide = to_wide_null(&self.desc.device_path);
        for attempt in 0..MAX_HANDLE_SELF_HEAL_ATTEMPTS {
            // SAFETY: wide 为合法设备路径（\\?\Volume{...} 或 \\.\X:）。
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_GENERIC_READ.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    None,
                )
            };
            if let Ok(h) = res
                && let Some(owned) = OwnedHandle::new(h)
            {
                *self.volume_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(owned);
                self.volume_removed.store(false, Ordering::Release);
                return true;
            }
            if attempt + 1 < MAX_HANDLE_SELF_HEAL_ATTEMPTS {
                std::thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
            }
        }
        false
    }

    /// 收到 `DBT_DEVICEQUERYREMOVE` 时 `<50ms` 内立即释放卷设备句柄，零死锁放行安全弹出。
    pub fn release_volume_handle_for_removal(&self) -> bool {
        self.volume_removed.store(true, Ordering::Release);
        self.stop_listening.store(true, Ordering::Release);
        let mut guard = self.volume_handle.lock().unwrap_or_else(|e| e.into_inner());
        guard.take().is_some()
    }

    /// 收到 `DBT_DEVICEQUERYREMOVEFAILED` 时重新打开卷句柄恢复监听。
    pub fn reopen_volume_handle_and_resume(&self) -> bool {
        self.stop_listening.store(false, Ordering::Release);
        self.open_volume_handle_with_heal()
    }

    pub fn stop_listening(&self) {
        self.stop_listening.store(true, Ordering::Release);
    }

    /// 执行全卷枚举：优先 NTFS MFT `FSCTL_ENUM_USN_DATA`，无权限或非 NTFS 自动无缝降级至 `FindFirstFileExW`。
    pub fn enumerate_files(&self) -> usize {
        self.scan_start_tick_ms.store(monotonic_tick_ms(), Ordering::Release);
        if self.is_external_folder {
            self.set_ready_for_query(true);
            return self.file_count();
        }

        if self.open_volume_handle_with_heal() && self.enumerate_ntfs_mft() {
            self.fallback_directory_walk.store(false, Ordering::Release);
            self.set_ready_for_query(true);
            return self.file_count();
        }

        // 自动降级目录遍历（兼容非管理员便携模式、FAT32/exFAT/ReFS 或隔离测试目录）
        self.fallback_directory_walk.store(true, Ordering::Release);
        self.scan_phase.store(VolumeScanPhase::FallbackWalking as u8, Ordering::Release);
        let root_path = Path::new(&self.desc.mount_root).to_path_buf();
        let count = self.enumerate_directory_walk(&root_path);
        self.set_ready_for_query(true);
        count
    }

    fn enumerate_ntfs_mft(&self) -> bool {
        self.scan_phase.store(VolumeScanPhase::EnumeratingMft as u8, Ordering::Release);
        let handle_raw: HANDLE = {
            let guard = self.volume_handle.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(h) => h.raw(),
                None => return false,
            }
        };

        let mut journal = USN_JOURNAL_DATA_V0::default();
        let mut returned: u32 = 0;
        // SAFETY: journal 为有效可写缓冲，FSCTL_QUERY_USN_JOURNAL 为只读查询。
        let q_ok = unsafe {
            DeviceIoControl(
                handle_raw,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some((&mut journal as *mut USN_JOURNAL_DATA_V0).cast()),
                std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
                Some(&mut returned),
                None,
            )
        };
        if q_ok.is_err() {
            return false;
        }

        // 清空既有基线与冷态暂存队列，避免 USN 断层自愈或全量重建时残留历史已删幽灵记录
        self.cold_usn_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.with_store_write(FileIndexStore::clear);
        self.scanned_records.store(0, Ordering::Release);

        self.usn_journal_id.store(journal.UsnJournalID, Ordering::Release);
        let mut enum_data = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: 0,
            LowUsn: 0,
            HighUsn: journal.NextUsn,
        };
        let mut buf = vec![0u8; USN_IO_BUFFER_BYTES];
        let mut batch_records: Vec<FileRecordInit> = Vec::with_capacity(4096);

        loop {
            if self.stop_listening.load(Ordering::Acquire) || self.volume_removed.load(Ordering::Acquire) {
                break;
            }
            let mut bytes_ret: u32 = 0;
            // SAFETY: enum_data 与 buf 均满足 Win32 内存布局与长度约束。
            let ok = unsafe {
                DeviceIoControl(
                    handle_raw,
                    FSCTL_ENUM_USN_DATA,
                    Some((&enum_data as *const MFT_ENUM_DATA_V0).cast()),
                    std::mem::size_of::<MFT_ENUM_DATA_V0>() as u32,
                    Some(buf.as_mut_ptr().cast()),
                    buf.len() as u32,
                    Some(&mut bytes_ret),
                    None,
                )
            };
            if ok.is_err() {
                let err = unsafe { GetLastError() };
                if err == ERROR_HANDLE_EOF {
                    break;
                }
                return false;
            }
            if (bytes_ret as usize) <= 8 {
                break;
            }

            let next_frn = u64::from_le_bytes(buf[0..8].try_into().unwrap());
            for rec in parse_usn_records_buffer(&buf, bytes_ret as usize, true) {
                let is_dir = (rec.file_attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                batch_records.push(FileRecordInit {
                    frn: rec.frn,
                    parent_frn: rec.parent_frn,
                    file_name: rec.file_name,
                    is_directory: is_dir,
                    file_attributes: rec.file_attributes,
                    file_size: 0,
                    creation_time: 0,
                    last_write_time: 0,
                });
            }

            if batch_records.len() >= 8192 {
                let n = batch_records.len() as u64;
                self.with_store_write(|store| {
                    for rec in batch_records.drain(..) {
                        store.upsert(&rec, false, true);
                    }
                });
                self.scanned_records.fetch_add(n, Ordering::Relaxed);
            }
            enum_data.StartFileReferenceNumber = next_frn;
        }

        if !batch_records.is_empty() {
            let n = batch_records.len() as u64;
            self.with_store_write(|store| {
                for rec in batch_records.drain(..) {
                    store.upsert(&rec, false, true);
                }
            });
            self.scanned_records.fetch_add(n, Ordering::Relaxed);
        }

        self.with_store_write(FileIndexStore::recompute_hierarchy_metadata);
        let next_usn = journal.NextUsn.max(0) as u64;
        self.current_usn.store(next_usn, Ordering::Release);
        self.meaningful_mutations_since_persist
            .fetch_add(1, Ordering::AcqRel);
        self.bump_generation();
        true
    }

    /// 降级目录树遍历（跳过全部重解析点防环 + 跳过 `SensitivePathGuard` 敏感目录）。
    pub fn enumerate_directory_walk(&self, root_dir: &Path) -> usize {
        if !root_dir.exists() {
            return 0;
        }
        let mut stack: Vec<(String, u64)> = vec![(root_dir.to_string_lossy().into_owned(), 5)];
        let mut next_synthetic_frn: u64 = 100;
        const BATCH_FLUSH_SIZE: usize = 16_384;
        let mut collected = Vec::with_capacity(4096);
        let mut total_inserted: usize = 0;
        let mut dirs_visited: usize = 0;
        self.with_store_write(FileIndexStore::clear);

        while let Some((dir_path, parent_frn)) = stack.pop() {
            if self.stop_listening.load(Ordering::Acquire) {
                break;
            }
            dirs_visited += 1;
            if dirs_visited.is_multiple_of(512) {
                std::thread::yield_now();
            }
            if should_skip_metadata_handle_touch("", &dir_path) {
                continue;
            }
            let pattern = if dir_path.ends_with('\\') {
                format!("{dir_path}*")
            } else {
                format!("{dir_path}\\*")
            };
            let wide_pat = to_wide_null(&pattern);
            let mut fd = WIN32_FIND_DATAW::default();
            // SAFETY: wide_pat 以 NUL 结尾，FindFirstFileExW 句柄在循环结束由 FindClose 释放。
            let Ok(h_find) = (unsafe {
                FindFirstFileExW(
                    PCWSTR(wide_pat.as_ptr()),
                    FindExInfoBasic,
                    (&mut fd as *mut WIN32_FIND_DATAW).cast(),
                    FindExSearchNameMatch,
                    None,
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            }) else {
                continue;
            };

            loop {
                let name = utf16_to_string(&fd.cFileName);
                if name != "." && name != ".." && !name.is_empty() {
                    let full_child = if dir_path.ends_with('\\') {
                        format!("{dir_path}{name}")
                    } else {
                        format!("{dir_path}\\{name}")
                    };
                    let attrs = fd.dwFileAttributes;
                    let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
                    if !should_skip_metadata_handle_touch(&name, &full_child) {
                        let frn = next_synthetic_frn;
                        next_synthetic_frn += 1;
                        let size = if is_dir {
                            0
                        } else {
                            ((fd.nFileSizeHigh as u64) << 32) | (fd.nFileSizeLow as u64)
                        };
                        collected.push(FileRecordInit {
                            frn,
                            parent_frn,
                            file_name: name,
                            is_directory: is_dir,
                            file_attributes: attrs,
                            file_size: size,
                            creation_time: filetime_to_u64(fd.ftCreationTime),
                            last_write_time: filetime_to_u64(fd.ftLastWriteTime),
                        });
                        // 严格跳过重解析点（目录联接/符号链接），防止无限循环
                        if is_dir && !is_reparse {
                            stack.push((full_child, frn));
                        }
                    }
                }
                let next_ok = unsafe { FindNextFileW(h_find, &mut fd) };
                if next_ok.is_err() {
                    break;
                }
            }
            unsafe {
                let _ = FindClose(h_find);
            }
            if collected.len() >= BATCH_FLUSH_SIZE {
                let batch_len = collected.len();
                self.with_store_write(|store| {
                    for item in &collected {
                        store.upsert(item, true, true);
                    }
                });
                collected.clear();
                total_inserted += batch_len;
                self.scanned_records.store(total_inserted as u64, Ordering::Release);
            }
        }

        if !collected.is_empty() {
            let batch_len = collected.len();
            self.with_store_write(|store| {
                for item in &collected {
                    store.upsert(item, true, true);
                }
            });
            collected.clear();
            collected.shrink_to_fit();
            total_inserted += batch_len;
        }
        self.with_store_write(FileIndexStore::recompute_hierarchy_metadata);
        self.scanned_records.store(total_inserted as u64, Ordering::Release);
        self.bump_generation();
        total_inserted
    }

    /// 执行一次非阻塞增量 USN Journal 追平 (`FSCTL_READ_USN_JOURNAL`)，返回兼容布尔值（是否有更新）。
    pub fn catch_up_usn_journal(&self) -> bool {
        self.catch_up_usn_journal_detailed().is_updated()
    }

    /// 执行结构化 USN Journal 追平：
    /// - 取消 64 批硬截断（持续追平至最新或安全上限 `MAX_USN_CATCH_UP_BATCHES`）；
    /// - 显式区分 `ERROR_JOURNAL_ENTRY_DELETED (1181)` / `ERROR_JOURNAL_NOT_ACTIVE (1179)` /
    ///   `ERROR_JOURNAL_DELETE_IN_PROGRESS (1178)` 及 `UsnJournalID` 变更并返回 `UsnCatchUpOutcome::JournalGap`；
    /// - 绝不静默吞掉断层，供调用方立即触发全量 `enumerate_files()` 自愈重建。
    pub fn catch_up_usn_journal_detailed(&self) -> UsnCatchUpOutcome {
        if self.is_external_folder || self.is_fallback_directory_walk() || self.is_volume_removed() {
            return UsnCatchUpOutcome::UpToDate;
        }
        let has_handle = self
            .volume_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        if !has_handle && !self.open_volume_handle_with_heal() {
            return UsnCatchUpOutcome::TransientError("volume_handle_unavailable".to_string());
        }
        let handle_raw = {
            let guard = self.volume_handle.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(h) => h.raw(),
                None => {
                    return UsnCatchUpOutcome::TransientError(
                        "volume_handle_unavailable".to_string(),
                    );
                }
            }
        };
        let journal_id = self.usn_journal_id.load(Ordering::Acquire);
        if journal_id == 0 {
            return UsnCatchUpOutcome::UpToDate;
        }

        let initial_usn = self.current_usn.load(Ordering::Acquire);
        let mut start_usn = initial_usn as i64;
        let reason_mask = USN_REASON_FILE_CREATE
            | USN_REASON_FILE_DELETE
            | USN_REASON_RENAME_OLD_NAME
            | USN_REASON_RENAME_NEW_NAME
            | USN_REASON_DATA_EXTEND
            | USN_REASON_DATA_OVERWRITE
            | USN_REASON_DATA_TRUNCATION
            | USN_REASON_BASIC_INFO_CHANGE
            | USN_REASON_CLOSE;

        let mut buf = vec![0u8; USN_IO_BUFFER_BYTES];
        let mut applied_events = 0usize;
        let is_rotational = self.is_rotational_disk();
        let mut prefer_v1_read = true;

        for batch_idx in 0..MAX_USN_CATCH_UP_BATCHES {
            if self.stop_listening.load(Ordering::Acquire) || self.volume_removed.load(Ordering::Acquire)
            {
                break;
            }
            let mut bytes_ret: u32 = 0;
            let ok = if prefer_v1_read {
                let read_v1 = ReadUsnJournalDataV1Raw {
                    start_usn,
                    reason_mask,
                    return_only_on_close: 0,
                    timeout: 0,
                    bytes_to_wait_for: 0,
                    usn_journal_id: journal_id,
                    min_major_version: 2,
                    max_major_version: 3,
                };
                let res_v1 = unsafe {
                    DeviceIoControl(
                        handle_raw,
                        FSCTL_READ_USN_JOURNAL,
                        Some((&read_v1 as *const ReadUsnJournalDataV1Raw).cast()),
                        std::mem::size_of::<ReadUsnJournalDataV1Raw>() as u32,
                        Some(buf.as_mut_ptr().cast()),
                        buf.len() as u32,
                        Some(&mut bytes_ret),
                        None,
                    )
                };
                if res_v1.is_err() && unsafe { GetLastError().0 } == 87 {
                    prefer_v1_read = false;
                    let read_data = READ_USN_JOURNAL_DATA_V0 {
                        StartUsn: start_usn,
                        ReasonMask: reason_mask,
                        ReturnOnlyOnClose: 0,
                        Timeout: 0,
                        BytesToWaitFor: 0,
                        UsnJournalID: journal_id,
                    };
                    unsafe {
                        DeviceIoControl(
                            handle_raw,
                            FSCTL_READ_USN_JOURNAL,
                            Some((&read_data as *const READ_USN_JOURNAL_DATA_V0).cast()),
                            std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                            Some(buf.as_mut_ptr().cast()),
                            buf.len() as u32,
                            Some(&mut bytes_ret),
                            None,
                        )
                    }
                } else {
                    res_v1
                }
            } else {
                let read_data = READ_USN_JOURNAL_DATA_V0 {
                    StartUsn: start_usn,
                    ReasonMask: reason_mask,
                    ReturnOnlyOnClose: 0,
                    Timeout: 0,
                    BytesToWaitFor: 0,
                    UsnJournalID: journal_id,
                };
                unsafe {
                    DeviceIoControl(
                        handle_raw,
                        FSCTL_READ_USN_JOURNAL,
                        Some((&read_data as *const READ_USN_JOURNAL_DATA_V0).cast()),
                        std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                        Some(buf.as_mut_ptr().cast()),
                        buf.len() as u32,
                        Some(&mut bytes_ret),
                        None,
                    )
                }
            };
            if ok.is_err() {
                let err_code = unsafe { GetLastError().0 };
                if is_usn_journal_gap_win32_error(err_code) {
                    return UsnCatchUpOutcome::JournalGap(format!(
                        "usn_journal_gap:win32={err_code}"
                    ));
                }
                if let Some(live_jid) = self.query_live_usn_journal_id()
                    && should_rebuild_for_usn_journal_id_mismatch(journal_id, live_jid)
                {
                    return UsnCatchUpOutcome::JournalGap(format!(
                        "usn_journal_gap:journal_id_mismatch:saved={journal_id}:live={live_jid}"
                    ));
                }
                if applied_events > 0 {
                    self.current_usn
                        .store(start_usn.max(0) as u64, Ordering::Release);
                    return UsnCatchUpOutcome::Updated(applied_events);
                }
                return UsnCatchUpOutcome::TransientError(format!(
                    "usn_read_failed:win32={err_code}"
                ));
            }
            if (bytes_ret as usize) <= 8 {
                break;
            }
            let next_usn = i64::from_le_bytes(buf[0..8].try_into().unwrap());
            let mut hot_batch: Vec<PendingUsnEvent> = Vec::new();
            let cold_mode = self.cold_usn_batching.load(Ordering::Acquire);
            for rec in parse_usn_records_buffer(&buf, bytes_ret as usize, false) {
                let ev = if (rec.reason & USN_REASON_FILE_DELETE) != 0 {
                    PendingUsnEvent::Delete(rec.frn)
                } else {
                    PendingUsnEvent::Upsert(FileRecordInit {
                        frn: rec.frn,
                        parent_frn: rec.parent_frn,
                        file_name: rec.file_name,
                        is_directory: (rec.file_attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0,
                        file_attributes: rec.file_attributes,
                        file_size: 0,
                        creation_time: 0,
                        last_write_time: 0,
                    })
                };
                if cold_mode {
                    self.enqueue_or_apply_usn_event(ev);
                } else {
                    hot_batch.push(ev);
                    if hot_batch.len() >= USN_HOT_APPLY_BATCH_SIZE {
                        self.apply_usn_events_batch(std::mem::take(&mut hot_batch));
                    }
                }
                applied_events += 1;
            }
            if !hot_batch.is_empty() {
                self.apply_usn_events_batch(hot_batch);
            }
            if next_usn <= start_usn {
                break;
            }
            start_usn = next_usn;
            if is_rotational && batch_idx > 0 && batch_idx.is_multiple_of(16) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        let final_usn = start_usn.max(0) as u64;
        if final_usn > initial_usn {
            self.current_usn.store(final_usn, Ordering::Release);
        }
        if applied_events > 0 {
            UsnCatchUpOutcome::Updated(applied_events)
        } else {
            UsnCatchUpOutcome::UpToDate
        }
    }

    /// 冷态 USN 攒批入队或热态直写索引。
    pub fn enqueue_or_apply_usn_event(&self, event: PendingUsnEvent) {
        if self.cold_usn_batching.load(Ordering::Acquire) {
            let mut q = self.cold_usn_queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.len() < MAX_COLD_USN_BATCH_QUEUE {
                q.push_back(event);
                return;
            }
        }
        self.apply_usn_events_batch(vec![event]);
    }

    /// 批量合批拿单次 `RwLock` 写锁应用一组 USN 事件，并仅对受影响 FRN 增量重算层级、合并触发一次 `bump_generation()`；
    /// 释放写锁后对非移动/非机械盘小批量非敏感文件执行限额 `<= 64` 同步元数据刷新，既保留既有大小/时间戳又保证增量文件新鲜准确。
    pub fn apply_usn_events_batch(&self, events: Vec<PendingUsnEvent>) -> usize {
        if events.is_empty() {
            return 0;
        }
        let count = events.len();
        let mut upserted_frns: Vec<u64> = Vec::with_capacity(count);
        let mut refresh_targets: Vec<(u64, String)> = Vec::new();
        let allow_sync_refresh = !self.is_external_folder
            && !self.is_rotational_disk()
            && (self.desc.drive_type == 0 || self.desc.drive_type == 3);
        let refresh_cap = MAX_USN_SYNC_METADATA_REFRESH;

        self.with_store_write(|store| {
            for ev in events {
                match ev {
                    PendingUsnEvent::Upsert(init) => {
                        let frn = init.frn;
                        let is_dir = init.is_directory;
                        let file_name = init.file_name.clone();
                        let needs_refresh = allow_sync_refresh
                            && !is_dir
                            && init.file_size == 0
                            && init.last_write_time == 0
                            && refresh_targets.len() < refresh_cap;
                        store.upsert(&init, false, true);
                        upserted_frns.push(frn);
                        if needs_refresh {
                            let full_path = store.build_full_path(frn);
                            if !full_path.is_empty()
                                && !should_skip_metadata_handle_touch(&file_name, &full_path)
                            {
                                refresh_targets.push((frn, full_path));
                            }
                        }
                    }
                    PendingUsnEvent::Delete(frn) => {
                        store.erase(frn);
                    }
                }
            }
            for frn in upserted_frns {
                store.recompute_tier_for_frn(frn);
            }
        });

        // 写锁外执行有界无句柄元数据查询，绝不持锁做磁盘 I/O
        if !refresh_targets.is_empty() {
            let mut hydrated: Vec<(u64, u64, u64, u64)> = Vec::new();
            for (frn, full_path) in refresh_targets {
                if let Some((sz, ct, mt)) = query_disk_file_metadata_no_open(&full_path) {
                    hydrated.push((frn, sz, ct, mt));
                }
            }
            if !hydrated.is_empty() {
                self.with_store_write(|store| {
                    for (frn, sz, ct, mt) in hydrated {
                        let _ = store.update_metadata(frn, sz, ct, mt);
                    }
                });
            }
        }

        self.meaningful_mutations_since_persist
            .fetch_add(count as u64, Ordering::AcqRel);
        self.invalidate_prefix_cache();
        self.bump_generation();
        count
    }

    /// 清空本卷增量前缀搜索缓存。
    pub fn invalidate_prefix_cache(&self) {
        *self.prefix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// 查询是否存在可复用的增量前缀候选槽位集（满足同代际、同选项指纹、且新查询是旧查询的纯前景追加）。
    pub fn lookup_prefix_cache(
        &self,
        new_query_lower: &str,
        options_fingerprint: u64,
    ) -> Option<Vec<u32>> {
        let cur_gen = self.index_generation();
        let guard = self.prefix_cache.lock().unwrap_or_else(|e| e.into_inner());
        let cached = guard.as_ref()?;
        if cached.index_generation != cur_gen
            || cached.options_fingerprint != options_fingerprint
            || cached.query_lower.is_empty()
        {
            return None;
        }
        if new_query_lower.len() >= cached.query_lower.len()
            && new_query_lower.starts_with(cached.query_lower.as_str())
        {
            Some(cached.candidate_slots.clone())
        } else {
            None
        }
    }

    /// 保存当前单卷命中槽位集作为后续连续击键的增量前缀缓存（超上限不存防大内存）。
    pub fn store_prefix_cache(
        &self,
        query_lower: String,
        options_fingerprint: u64,
        slots: Vec<u32>,
    ) {
        if query_lower.is_empty() || slots.len() > MAX_PREFIX_CACHE_SLOTS {
            return;
        }
        let cur_gen = self.index_generation();
        *self.prefix_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(VolumePrefixCache {
            index_generation: cur_gen,
            query_lower,
            options_fingerprint,
            candidate_slots: slots,
        });
    }

    /// 批量合并冷态暂存的 USN 事件。
    pub fn flush_pending_usn_changes(&self) -> usize {
        let drained: Vec<PendingUsnEvent> = {
            let mut q = self.cold_usn_queue.lock().unwrap_or_else(|e| e.into_inner());
            q.drain(..).collect()
        };
        self.apply_usn_events_batch(drained)
    }

    // ── 外部文件夹索引操作 ──────────────────────────────────────────────────────

    pub fn replace_external_records(
        &self,
        records: Vec<FileRecordInit>,
        online: bool,
        last_sync_epoch_sec: u64,
    ) -> bool {
        if !self.is_external_folder {
            return false;
        }
        let count = records.len();
        self.with_store_write(|store| {
            store.clear();
            for rec in &records {
                store.upsert(rec, true, true);
            }
            store.recompute_hierarchy_metadata();
        });
        {
            let mut meta = self.external_meta.write().unwrap_or_else(|e| e.into_inner());
            meta.online = online;
            meta.last_sync_epoch_sec = last_sync_epoch_sec;
            meta.phase = "ready".to_string();
        }
        self.scanned_records.store(count as u64, Ordering::Release);
        self.set_ready_for_query(true);
        self.bump_generation();
        true
    }

    pub fn apply_external_delta(
        &self,
        deletes: &[u64],
        upserts: &[FileRecordInit],
        online: bool,
        last_sync_epoch_sec: u64,
    ) -> usize {
        if !self.is_external_folder {
            return 0;
        }
        let mut mutations = 0usize;
        self.with_store_write(|store| {
            for &frn in deletes {
                if store.erase(frn) {
                    mutations += 1;
                }
            }
            for rec in upserts {
                store.upsert(rec, true, false);
                mutations += 1;
            }
        });
        {
            let mut meta = self.external_meta.write().unwrap_or_else(|e| e.into_inner());
            meta.online = online;
            if last_sync_epoch_sec > 0 {
                meta.last_sync_epoch_sec = last_sync_epoch_sec;
            }
        }
        if mutations > 0 {
            self.bump_generation();
        }
        mutations
    }

    /// 有界小规模未水合文件大小按需回填（1:1 对齐 `main:MftParser::hydrateSmallUnhydratedSizesBounded`）。
    ///
    /// 解决 NTFS MFT/USN 初始扫描只含文件名/FRN 不含字节数导致 `sizedupe:` 命中为空的问题；
    /// 仅在候选集较小且非外部/机械硬盘卷时触发，严控时间预算并刷新 CoW 迁槽后的逻辑索引。
    pub fn hydrate_small_unhydrated_sizes_bounded<F>(
        &self,
        in_out_candidate_slots: &mut [u32],
        max_budget_ms: u64,
        is_cancelled: &F,
    ) where
        F: Fn() -> bool,
    {
        if in_out_candidate_slots.is_empty()
            || self.is_external_folder
            || self.is_rotational_disk()
        {
            return;
        }

        struct PendingItem {
            input_index: usize,
            frn: u64,
            full_path: String,
        }

        let mut pending = Vec::with_capacity(in_out_candidate_slots.len());
        self.with_store_read(|store| {
            for (input_index, &slot_idx) in in_out_candidate_slots.iter().enumerate() {
                let Some((rec, is_base)) = store.at(slot_idx as usize) else {
                    continue;
                };
                if rec.is_directory() || rec.is_metadata_hydrated() {
                    continue;
                }
                if store.file_size_of(rec, is_base) != 0 {
                    continue;
                }
                let full_path = store.build_full_path(rec.frn);
                let name = store.record_name(rec, is_base);
                if full_path.is_empty() || should_skip_metadata_handle_touch(&name, &full_path) {
                    continue;
                }
                pending.push(PendingItem {
                    input_index,
                    frn: rec.frn,
                    full_path,
                });
            }
        });

        if pending.is_empty() {
            return;
        }

        struct HydratedMeta {
            input_index: usize,
            frn: u64,
            file_size: u64,
            creation_time: u64,
            last_write_time: u64,
        }

        let mut hydrated = Vec::with_capacity(pending.len());
        let started = std::time::Instant::now();
        let budget = Duration::from_millis(max_budget_ms);

        for (i, item) in pending.iter().enumerate() {
            if is_cancelled() {
                break;
            }
            if (i & 0x03) == 0 && started.elapsed() >= budget {
                break;
            }
            if let Some((file_size, creation_time, last_write_time)) =
                query_disk_file_metadata_no_open(&item.full_path)
            {
                hydrated.push(HydratedMeta {
                    input_index: item.input_index,
                    frn: item.frn,
                    file_size,
                    creation_time,
                    last_write_time,
                });
            }
        }

        if !hydrated.is_empty() {
            self.with_store_write(|store| {
                for h in hydrated {
                    if let Some(refreshed) = store.update_metadata(
                        h.frn,
                        h.file_size,
                        h.creation_time,
                        h.last_write_time,
                    ) && h.input_index < in_out_candidate_slots.len()
                    {
                        in_out_candidate_slots[h.input_index] = refreshed;
                    }
                }
            });
        }
    }

    pub fn set_external_online_state(
        &self,
        online: bool,
        last_sync_epoch_sec: u64,
        phase: String,
        scanned_count: u64,
        last_error: String,
    ) {
        if !self.is_external_folder {
            return;
        }
        let mut meta = self.external_meta.write().unwrap_or_else(|e| e.into_inner());
        meta.online = online;
        if last_sync_epoch_sec > 0 {
            meta.last_sync_epoch_sec = last_sync_epoch_sec;
        }
        if !phase.is_empty() {
            meta.phase = phase;
        }
        meta.last_error = last_error;
        if scanned_count > 0 {
            self.scanned_records.store(scanned_count, Ordering::Release);
        }
    }

    pub fn external_owner_sid(&self) -> String {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .owner_sid
            .clone()
    }

    pub fn is_owned_by_sid(&self, client_sid: &str) -> bool {
        if !self.is_external_folder {
            return false;
        }
        let target = client_sid.trim();
        if target.is_empty() {
            return false;
        }
        let meta = self.external_meta.read().unwrap_or_else(|e| e.into_inner());
        !meta.owner_sid.is_empty() && meta.owner_sid.eq_ignore_ascii_case(target)
    }

    pub fn external_folder_id(&self) -> String {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .folder_id
            .clone()
    }

    pub fn external_remote_unc(&self) -> String {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .remote_unc
            .clone()
    }

    pub fn is_external_network_drive(&self) -> bool {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_network_drive
    }

    pub fn is_external_online(&self) -> bool {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .online
    }

    pub fn external_phase(&self) -> String {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .phase
            .clone()
    }

    pub fn external_last_sync_epoch_sec(&self) -> u64 {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .last_sync_epoch_sec
    }

    pub fn external_last_error(&self) -> String {
        self.external_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .last_error
            .clone()
    }
}

/// 零句柄打开快速读取文件大小与时间戳（仅查询目录项属性，绝不触发云占位回源）。
pub(crate) fn query_disk_file_metadata_no_open(full_path: &str) -> Option<(u64, u64, u64)> {
    let wide = to_wide_null(full_path);
    let mut fad = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: wide 以 NUL 结尾，fad 有效可写。
    let ok = unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            (&mut fad as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    if (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return None;
    }
    if (fad.dwFileAttributes & crate::win_utils::CLOUD_PLACEHOLDER_ATTR_MASK) != 0 {
        return None;
    }
    let size = (u64::from(fad.nFileSizeHigh) << 32) | u64::from(fad.nFileSizeLow);
    let ctime = filetime_to_u64(fad.ftCreationTime);
    let mtime = filetime_to_u64(fad.ftLastWriteTime);
    Some((size, ctime, mtime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win_utils::unix_sec_to_filetime;

    #[test]
    fn parse_usn_records_buffer_supports_v2_and_v3_records() {
        let name_v2: Vec<u16> = "v2_note.txt".encode_utf16().collect();
        let v2_hdr = std::mem::size_of::<USN_RECORD_V2>();
        let v2_len = (v2_hdr + name_v2.len() * 2 + 7) & !7;

        let name_v3: Vec<u16> = "v3_refs.log".encode_utf16().collect();
        let v3_hdr = USN_RECORD_V3_HEADER_SIZE;
        let v3_len = (v3_hdr + name_v3.len() * 2 + 7) & !7;

        let mut buf = vec![0u8; 8 + v2_len + v3_len];
        buf[0..8].copy_from_slice(&12345i64.to_le_bytes());

        // 构造 V2 记录
        let off2 = 8usize;
        buf[off2..off2 + 4].copy_from_slice(&(v2_len as u32).to_le_bytes());
        buf[off2 + 4..off2 + 6].copy_from_slice(&2u16.to_le_bytes());
        buf[off2 + 8..off2 + 16].copy_from_slice(&1001u64.to_le_bytes());
        buf[off2 + 16..off2 + 24].copy_from_slice(&5u64.to_le_bytes());
        buf[off2 + 40..off2 + 44].copy_from_slice(&USN_REASON_FILE_CREATE.to_le_bytes());
        buf[off2 + 52..off2 + 56].copy_from_slice(&0x20u32.to_le_bytes());
        buf[off2 + 56..off2 + 58].copy_from_slice(&((name_v2.len() * 2) as u16).to_le_bytes());
        buf[off2 + 58..off2 + 60].copy_from_slice(&(v2_hdr as u16).to_le_bytes());
        for (i, u) in name_v2.iter().enumerate() {
            buf[off2 + v2_hdr + i * 2..off2 + v2_hdr + i * 2 + 2]
                .copy_from_slice(&u.to_le_bytes());
        }

        // 构造 V3 记录 (128-bit FILE_ID_128)
        let off3 = off2 + v2_len;
        buf[off3..off3 + 4].copy_from_slice(&(v3_len as u32).to_le_bytes());
        buf[off3 + 4..off3 + 6].copy_from_slice(&3u16.to_le_bytes());
        let mut frn128 = [0u8; 16];
        frn128[0..8].copy_from_slice(&2002u64.to_le_bytes());
        frn128[8..16].copy_from_slice(&9u64.to_le_bytes());
        buf[off3 + 8..off3 + 24].copy_from_slice(&frn128);
        let mut p128 = [0u8; 16];
        p128[0..8].copy_from_slice(&5u64.to_le_bytes());
        buf[off3 + 24..off3 + 40].copy_from_slice(&p128);
        buf[off3 + 56..off3 + 60].copy_from_slice(&USN_REASON_RENAME_NEW_NAME.to_le_bytes());
        buf[off3 + 68..off3 + 72].copy_from_slice(&0x20u32.to_le_bytes());
        buf[off3 + 72..off3 + 74].copy_from_slice(&((name_v3.len() * 2) as u16).to_le_bytes());
        buf[off3 + 74..off3 + 76].copy_from_slice(&(v3_hdr as u16).to_le_bytes());
        for (i, u) in name_v3.iter().enumerate() {
            buf[off3 + v3_hdr + i * 2..off3 + v3_hdr + i * 2 + 2]
                .copy_from_slice(&u.to_le_bytes());
        }

        let parsed = parse_usn_records_buffer(&buf, buf.len(), false);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].major_version, 2);
        assert_eq!(parsed[0].frn, 1001);
        assert_eq!(parsed[0].file_name, "v2_note.txt");

        assert_eq!(parsed[1].major_version, 3);
        assert_eq!(parsed[1].frn, fold_file_id_128_to_frn(&frn128));
        assert_eq!(parsed[1].parent_frn, 5);
        assert_eq!(parsed[1].file_name, "v3_refs.log");
    }

    #[test]
    fn apply_usn_events_batch_preserves_metadata_and_sync_refreshes_disk_file() {
        let dir = std::env::temp_dir().join(format!("t3k_usn_refresh_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let disk_file = dir.join("live_update.txt");
        std::fs::write(&disk_file, b"hello-12345").unwrap();

        let mount_root = format!("{}\\", dir.to_string_lossy().trim_end_matches('\\'));
        let vol = VolumeIndex::new_local(VolumeDescriptor {
            volume_key: "T".to_string(),
            drive_letter: Some('T'),
            host_drive_letter: Some('T'),
            mount_root,
            drive_type: 3,
            ..Default::default()
        });

        let old_mtime = unix_sec_to_filetime(1_700_000_000);
        vol.with_store_write(|s| {
            s.upsert(
                &FileRecordInit {
                    frn: 500,
                    parent_frn: 5,
                    file_name: "cached_only.bin".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 4096,
                    creation_time: old_mtime,
                    last_write_time: old_mtime,
                },
                true,
                false,
            );
        });

        // 1) cached_only.bin 在磁盘上不存在，USN 事件携带 0 大小/时间时必须保留原 4096 和 old_mtime；
        // 2) live_update.txt 在磁盘上存在，USN 事件应用后应同步刷新到真实大小 11 字节。
        vol.apply_usn_events_batch(vec![
            PendingUsnEvent::Upsert(FileRecordInit {
                frn: 500,
                parent_frn: 5,
                file_name: "cached_only_renamed.bin".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 0,
                creation_time: 0,
                last_write_time: 0,
            }),
            PendingUsnEvent::Upsert(FileRecordInit {
                frn: 501,
                parent_frn: 5,
                file_name: "live_update.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 0,
                creation_time: 0,
                last_write_time: 0,
            }),
        ]);

        vol.with_store_read(|s| {
            let mut found_500 = None;
            let mut found_501 = None;
            s.for_each_live(|slot, rec, _| {
                if rec.frn == 500 {
                    found_500 = s.materialize_slot(slot);
                } else if rec.frn == 501 {
                    found_501 = s.materialize_slot(slot);
                }
            });
            let item500 = found_500.unwrap();
            assert_eq!(item500.file_size, 4096);
            assert_eq!(item500.last_write_time, old_mtime);

            let item501 = found_501.unwrap();
            assert_eq!(item501.file_size, 11);
            assert!(item501.last_write_time > 0);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
