//! 外部文件夹（UNC/NAS/映射网络盘/自定义目录）7 条管道指令处理与活跃卷去重筛选器。
//!
//! 100% 对齐 `src/service/FolderIndexPipeHandlers.h/cpp`：
//! `folderIndexBegin`, `folderIndexChunk`, `folderIndexCommit`, `folderIndexDelta`,
//! `folderIndexSetState`, `folderIndexRemove`, `folderIndexStatus`。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{Value, json};

use crate::index::mft_usn::{ExternalFolderDescriptor, VolumeIndex};
use crate::index::store::FileRecordInit;
use crate::index::volume_mount::{
    is_external_folder_volume_key, is_path_within_root, make_external_folder_volume_key,
    normalize_folder_root, to_upper_ascii_drive,
};
use crate::ipc::protocol::MAX_FOLDER_SNAPSHOT_RECORDS;
use crate::win_utils::monotonic_tick_ms;

const STAGING_ORPHAN_TIMEOUT_MS: u64 = 300_000;

struct ExternalFolderStagingBuffer {
    sync_token: u64,
    desc: ExternalFolderDescriptor,
    records: Vec<FileRecordInit>,
    updated_tick_ms: u64,
}

/// 外部文件夹分块同步暂存仓（单帧 < 1 MiB，Commit 时原子换表）。
#[derive(Default)]
pub struct ExternalFolderStagingStore {
    buffers: Mutex<HashMap<String, ExternalFolderStagingBuffer>>,
}

impl ExternalFolderStagingStore {
    pub fn new() -> Self {
        Self::default()
    }
}

/// 判断 action 是否属于外部文件夹 7 指令族。
pub fn is_folder_index_pipe_action(action: &str) -> bool {
    matches!(
        action,
        "folderIndexBegin"
            | "folderIndexChunk"
            | "folderIndexCommit"
            | "folderIndexDelta"
            | "folderIndexSetState"
            | "folderIndexRemove"
            | "folderIndexStatus"
    )
}

fn resolve_volume_key_from_json(req: &Value) -> Option<String> {
    if let Some(vk) = req.get("volumeKey").and_then(Value::as_str)
        && is_external_folder_volume_key(vk)
    {
        return Some(vk.to_string());
    }
    if let Some(root) = req.get("rootPath").and_then(Value::as_str) {
        return make_external_folder_volume_key(root);
    }
    None
}

fn parse_compact_external_record(row: &Value) -> Option<FileRecordInit> {
    if let Some(arr) = row.as_array() {
        if arr.len() < 8 {
            return None;
        }
        let frn = arr[0].as_u64()?;
        let parent_frn = arr[1].as_u64()?;
        let name = arr[2].as_str()?.to_string();
        let is_dir = arr[3]
            .as_bool()
            .or_else(|| arr[3].as_i64().map(|v| v != 0))
            .unwrap_or(false);
        let attrs = arr[4].as_u64().unwrap_or(0) as u32;
        let size = if is_dir { 0 } else { arr[5].as_u64().unwrap_or(0) };
        let ctime = arr[6].as_u64().unwrap_or(0);
        let mtime = arr[7].as_u64().unwrap_or(0);
        if frn == 0 || name.is_empty() {
            return None;
        }
        return Some(FileRecordInit {
            frn,
            parent_frn,
            file_name: name,
            is_directory: is_dir,
            file_attributes: attrs,
            file_size: size,
            creation_time: ctime,
            last_write_time: mtime,
        });
    }
    if let Some(obj) = row.as_object() {
        let frn = obj.get("id").and_then(Value::as_u64).unwrap_or(0);
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if frn == 0 || name.is_empty() {
            return None;
        }
        let is_dir = obj.get("isDir").and_then(Value::as_bool).unwrap_or(false);
        return Some(FileRecordInit {
            frn,
            parent_frn: obj.get("parentId").and_then(Value::as_u64).unwrap_or(0),
            file_name: name,
            is_directory: is_dir,
            file_attributes: obj.get("attrs").and_then(Value::as_u64).unwrap_or(0) as u32,
            file_size: if is_dir {
                0
            } else {
                obj.get("size").and_then(Value::as_u64).unwrap_or(0)
            },
            creation_time: obj.get("ctime").and_then(Value::as_u64).unwrap_or(0),
            last_write_time: obj.get("mtime").and_then(Value::as_u64).unwrap_or(0),
        });
    }
    None
}

fn parse_descriptor(req: &Value, vol_key: &str, default_online: bool) -> ExternalFolderDescriptor {
    let raw_root = req.get("rootPath").and_then(Value::as_str).unwrap_or("");
    ExternalFolderDescriptor {
        folder_id: req
            .get("folderId")
            .and_then(Value::as_str)
            .unwrap_or(vol_key)
            .to_string(),
        root_path: normalize_folder_root(raw_root).unwrap_or_default(),
        display_label: req
            .get("displayLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        remote_unc: req
            .get("remoteUnc")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        is_network_drive: req
            .get("isNetworkDrive")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        online: req
            .get("online")
            .and_then(Value::as_bool)
            .unwrap_or(default_online),
        last_sync_epoch_sec: req
            .get("lastSyncEpochSec")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }
}

fn find_or_create_external_volume(
    volumes: &RwLock<Vec<Arc<VolumeIndex>>>,
    volume_key: &str,
    desc: &ExternalFolderDescriptor,
    create_if_missing: bool,
) -> Option<Arc<VolumeIndex>> {
    {
        let guard = volumes.read().unwrap_or_else(|e| e.into_inner());
        for v in guard.iter() {
            if v.is_external_folder && v.desc.volume_key == volume_key {
                return Some(Arc::clone(v));
            }
        }
    }
    if !create_if_missing {
        return None;
    }
    let created = Arc::new(VolumeIndex::new_external(desc.clone())?);
    let mut guard = volumes.write().unwrap_or_else(|e| e.into_inner());
    for v in guard.iter() {
        if v.is_external_folder && v.desc.volume_key == volume_key {
            return Some(Arc::clone(v));
        }
    }
    guard.push(Arc::clone(&created));
    Some(created)
}

/// 分发并处理全部 7 条 `folderIndex*` 指令；命中返回 `Some(response)`。
pub fn try_handle_folder_index_action<F>(
    action: &str,
    req: &Value,
    volumes: &RwLock<Vec<Arc<VolumeIndex>>>,
    staging: &ExternalFolderStagingStore,
    on_invalidate_plan_cache: F,
) -> Option<Value>
where
    F: Fn(),
{
    match action {
        "folderIndexBegin" => {
            let raw_root = req.get("rootPath").and_then(Value::as_str).unwrap_or("");
            let Some(norm_root) = normalize_folder_root(raw_root) else {
                return Some(json!({ "success": false, "error": "invalid rootPath" }));
            };
            let Some(vol_key) = make_external_folder_volume_key(&norm_root) else {
                return Some(json!({ "success": false, "error": "invalid rootPath" }));
            };
            let now = monotonic_tick_ms();
            let sync_token = req.get("syncToken").and_then(Value::as_u64).unwrap_or(now);
            let expected = (req
                .get("totalExpectedRecords")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize)
                .min(MAX_FOLDER_SNAPSHOT_RECORDS);
            let mut desc = parse_descriptor(req, &vol_key, true);
            desc.root_path = norm_root;

            {
                let mut guard = staging.buffers.lock().unwrap_or_else(|e| e.into_inner());
                guard.retain(|_, b| now.saturating_sub(b.updated_tick_ms) <= STAGING_ORPHAN_TIMEOUT_MS);
                guard.insert(
                    vol_key.clone(),
                    ExternalFolderStagingBuffer {
                        sync_token,
                        desc,
                        records: Vec::with_capacity(expected.min(65_536)),
                        updated_tick_ms: now,
                    },
                );
            }
            Some(json!({
                "success": true,
                "volumeKey": vol_key,
                "syncToken": sync_token
            }))
        }
        "folderIndexChunk" => {
            let Some(vol_key) = resolve_volume_key_from_json(req) else {
                return Some(json!({ "success": false, "error": "invalid folderIndexChunk payload" }));
            };
            let Some(rows) = req.get("records").and_then(Value::as_array) else {
                return Some(json!({ "success": false, "error": "invalid folderIndexChunk payload" }));
            };
            let sync_token = req.get("syncToken").and_then(Value::as_u64).unwrap_or(0);
            let mut guard = staging.buffers.lock().unwrap_or_else(|e| e.into_inner());
            let Some(buf) = guard.get_mut(&vol_key) else {
                return Some(
                    json!({ "success": false, "error": "staging session not found or token mismatch" }),
                );
            };
            if sync_token != 0 && buf.sync_token != sync_token {
                return Some(
                    json!({ "success": false, "error": "staging session not found or token mismatch" }),
                );
            }
            let mut added = 0usize;
            for row in rows {
                if buf.records.len() >= MAX_FOLDER_SNAPSHOT_RECORDS {
                    break;
                }
                if let Some(rec) = parse_compact_external_record(row) {
                    buf.records.push(rec);
                    added += 1;
                }
            }
            buf.updated_tick_ms = monotonic_tick_ms();
            Some(json!({
                "success": true,
                "volumeKey": vol_key,
                "added": added
            }))
        }
        "folderIndexCommit" => {
            let Some(vol_key) = resolve_volume_key_from_json(req) else {
                return Some(json!({ "success": false, "error": "missing volumeKey/rootPath" }));
            };
            let sync_token = req.get("syncToken").and_then(Value::as_u64).unwrap_or(0);
            let staged = {
                let mut guard = staging.buffers.lock().unwrap_or_else(|e| e.into_inner());
                let matched = guard
                    .get(&vol_key)
                    .is_some_and(|b| sync_token == 0 || b.sync_token == sync_token);
                if !matched {
                    return Some(
                        json!({ "success": false, "error": "staging session not found or token mismatch" }),
                    );
                }
                guard.remove(&vol_key)?
            };
            let online = req
                .get("online")
                .and_then(Value::as_bool)
                .unwrap_or(staged.desc.online);
            let last_sync = req
                .get("lastSyncEpochSec")
                .and_then(Value::as_u64)
                .unwrap_or(staged.desc.last_sync_epoch_sec);
            let Some(vol) = find_or_create_external_volume(volumes, &vol_key, &staged.desc, true)
            else {
                return Some(
                    json!({ "success": false, "error": "failed to initialize external folder parser" }),
                );
            };
            let ok = vol.replace_external_records(staged.records, online, last_sync);
            if ok {
                on_invalidate_plan_cache();
            }
            Some(json!({
                "success": ok,
                "volumeKey": vol_key,
                "fileCount": vol.file_count(),
                "online": vol.is_external_online()
            }))
        }
        "folderIndexDelta" => {
            let Some(vol_key) = resolve_volume_key_from_json(req) else {
                return Some(json!({ "success": false, "error": "missing volumeKey/rootPath" }));
            };
            let desc = parse_descriptor(req, &vol_key, true);
            let Some(vol) =
                find_or_create_external_volume(volumes, &vol_key, &desc, !desc.root_path.is_empty())
            else {
                return Some(json!({ "success": false, "error": "external folder volume not found" }));
            };
            let deletes: Vec<u64> = req
                .get("deletes")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default();
            let upserts: Vec<FileRecordInit> = req
                .get("upserts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(parse_compact_external_record)
                        .collect()
                })
                .unwrap_or_default();
            let mutations =
                vol.apply_external_delta(&deletes, &upserts, desc.online, desc.last_sync_epoch_sec);
            if mutations > 0 {
                on_invalidate_plan_cache();
            }
            Some(json!({
                "success": true,
                "volumeKey": vol_key,
                "mutations": mutations,
                "fileCount": vol.file_count()
            }))
        }
        "folderIndexSetState" => {
            let Some(vol_key) = resolve_volume_key_from_json(req) else {
                return Some(json!({ "success": false, "error": "missing volumeKey/rootPath" }));
            };
            let desc = parse_descriptor(req, &vol_key, false);
            let Some(vol) =
                find_or_create_external_volume(volumes, &vol_key, &desc, !desc.root_path.is_empty())
            else {
                return Some(json!({ "success": false, "error": "external folder volume not found" }));
            };
            vol.set_external_online_state(
                desc.online,
                desc.last_sync_epoch_sec,
                req.get("phase")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                req.get("scannedCount").and_then(Value::as_u64).unwrap_or(0),
                req.get("lastError")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
            Some(json!({
                "success": true,
                "volumeKey": vol_key,
                "online": vol.is_external_online(),
                "fileCount": vol.file_count()
            }))
        }
        "folderIndexRemove" => {
            let vol_key = resolve_volume_key_from_json(req).unwrap_or_default();
            let folder_id = req
                .get("folderId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !vol_key.is_empty() {
                staging
                    .buffers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&vol_key);
            }
            let removed = {
                let mut guard = volumes.write().unwrap_or_else(|e| e.into_inner());
                let before = guard.len();
                guard.retain(|v| {
                    if !v.is_external_folder {
                        return true;
                    }
                    let match_key = !vol_key.is_empty() && v.desc.volume_key == vol_key;
                    let match_id = !folder_id.is_empty() && v.external_folder_id() == folder_id;
                    !(match_key || match_id)
                });
                before - guard.len()
            };
            if removed > 0 {
                on_invalidate_plan_cache();
            }
            Some(json!({ "success": true, "removed": removed }))
        }
        "folderIndexStatus" => {
            let guard = volumes.read().unwrap_or_else(|e| e.into_inner());
            let mut list = Vec::new();
            for v in guard.iter() {
                if !v.is_external_folder {
                    continue;
                }
                list.push(json!({
                    "folderId": v.external_folder_id(),
                    "volumeKey": v.desc.volume_key,
                    "rootPath": v.desc.mount_root,
                    "displayLabel": v.desc.volume_label,
                    "remoteUnc": v.external_remote_unc(),
                    "isNetworkDrive": v.is_external_network_drive(),
                    "online": v.is_external_online(),
                    "phase": v.external_phase(),
                    "fileCount": v.file_count(),
                    "scannedCount": v.scanned_records(),
                    "lastSyncEpochSec": v.external_last_sync_epoch_sec(),
                    "lastError": v.external_last_error()
                }));
            }
            Some(json!({ "success": true, "folders": list }))
        }
        _ => None,
    }
}

/// 统一筛选参与搜索/虚拟视口的活跃卷集合（本地卷 + 映射网络盘 + UNC + 自定义目录去重）。
pub fn select_active_search_volumes(
    all_volumes: &[Arc<VolumeIndex>],
    requested_drives: &[char],
) -> (Vec<Arc<VolumeIndex>>, Vec<char>, usize, u64) {
    let drive_match = |dl: Option<char>| -> bool {
        if requested_drives.is_empty() {
            return true;
        }
        let Some(up) = dl.and_then(to_upper_ascii_drive) else {
            return false;
        };
        requested_drives
            .iter()
            .filter_map(|&d| to_upper_ascii_drive(d))
            .any(|d| d == up)
    };

    let mut active = Vec::with_capacity(all_volumes.len());
    let mut local_ready_roots = Vec::new();
    let mut indexing_drives = Vec::new();
    let mut total_indexed = 0usize;
    let mut combined_gen = 0u64;

    for v in all_volumes {
        if v.is_external_folder {
            continue;
        }
        if !drive_match(v.desc.host_drive_letter) {
            continue;
        }
        if v.is_ready_for_query() {
            total_indexed += v.file_count();
            combined_gen = combined_gen.wrapping_add(v.index_generation());
            local_ready_roots.push(v.desc.mount_root.clone());
            active.push(Arc::clone(v));
        } else if let Some(d) = v.desc.drive_letter {
            indexing_drives.push(d);
        }
    }

    for v in all_volumes {
        if !v.is_external_folder || !v.is_ready_for_query() {
            continue;
        }
        if v.is_external_network_drive() && v.desc.drive_letter.is_some() {
            if !drive_match(v.desc.drive_letter) {
                continue;
            }
        } else if !v.is_external_network_drive()
            && local_ready_roots
                .iter()
                .any(|local_root| is_path_within_root(&v.desc.mount_root, local_root))
        {
            continue;
        }
        total_indexed += v.file_count();
        combined_gen = combined_gen.wrapping_add(v.index_generation());
        active.push(Arc::clone(v));
    }

    (active, indexing_drives, total_indexed, combined_gen)
}
