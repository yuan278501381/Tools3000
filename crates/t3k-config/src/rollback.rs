//! L2 配置写入自动回滚快照 (`config.rollback.<seq>.json`) 与 `--dry-run` 变更 Diff 计算器。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use t3k_system::fs_atomic::atomic_write_str;

use crate::constants::{
    MAX_ROLLBACK_SNAPSHOTS, ROLLBACK_FILENAME_PREFIX, ROLLBACK_FILENAME_SUFFIX,
};

/// 单个配置回滚快照元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackSnapshotInfo {
    pub seq: u64,
    pub path: PathBuf,
    pub size_bytes: u64,
}

/// L2 受控配置写入执行结果。
#[derive(Debug, Clone, PartialEq)]
pub struct L2PatchOutcome {
    pub dry_run: bool,
    pub changed: bool,
    pub rollback_seq: Option<u64>,
    pub diff: Value,
}

/// 解析快照文件名 `config.rollback.<seq>.json` 的序号。
pub fn parse_rollback_seq(file_name: &str) -> Option<u64> {
    let rest = file_name.strip_prefix(ROLLBACK_FILENAME_PREFIX)?;
    let num = rest.strip_suffix(ROLLBACK_FILENAME_SUFFIX)?;
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    num.parse().ok()
}

/// 列出配置目录下所有回滚快照（按 `seq` 从大到小降序排列）。
pub fn list_rollback_snapshots_in_dir(config_dir: &Path) -> Vec<RollbackSnapshotInfo> {
    let Ok(entries) = fs::read_dir(config_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if let Some(seq) = parse_rollback_seq(&name) {
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(RollbackSnapshotInfo {
                seq,
                path,
                size_bytes,
            });
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.seq));
    out
}

/// 将当前配置快照写入 `config.rollback.<seq>.json` 并按 `MAX_ROLLBACK_SNAPSHOTS` 裁剪旧档。
pub fn write_rollback_snapshot(
    config_dir: &Path,
    snapshot: &Value,
) -> io::Result<RollbackSnapshotInfo> {
    let existing = list_rollback_snapshots_in_dir(config_dir);
    let next_seq = existing.first().map_or(1, |s| s.seq.saturating_add(1));
    let filename = format!("{ROLLBACK_FILENAME_PREFIX}{next_seq}{ROLLBACK_FILENAME_SUFFIX}");
    let path = config_dir.join(filename);
    let payload = serde_json::to_string_pretty(snapshot)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    atomic_write_str(&path, &payload)?;
    let size_bytes = payload.len() as u64;

    // 保留最新 MAX_ROLLBACK_SNAPSHOTS 份，清理多余旧快照
    if existing.len() >= MAX_ROLLBACK_SNAPSHOTS {
        for stale in &existing[MAX_ROLLBACK_SNAPSHOTS - 1..] {
            let _ = fs::remove_file(&stale.path);
        }
    }

    Ok(RollbackSnapshotInfo {
        seq: next_seq,
        path,
        size_bytes,
    })
}

/// 读取并解析指定序号的回滚快照。
pub fn load_rollback_snapshot(config_dir: &Path, seq: u64) -> Result<Value, String> {
    let filename = format!("{ROLLBACK_FILENAME_PREFIX}{seq}{ROLLBACK_FILENAME_SUFFIX}");
    let path = config_dir.join(filename);
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("failed to read rollback snapshot {}: {e}", path.display()))?;
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid JSON in rollback snapshot {}: {e}", path.display()))?;
    if !val.is_object() {
        return Err("rollback snapshot root must be a JSON object".to_string());
    }
    Ok(val)
}

/// 计算 RFC 7396 `patch` 应用于 `before` 前后的结构化变更 Diff (`--dry-run` 预览专用)。
pub fn compute_merge_patch_diff(before: &Value, patch: &Value) -> Value {
    let mut changes = Vec::new();
    collect_diff_entries(before, patch, "", &mut changes);
    Value::Array(changes)
}

fn collect_diff_entries(before: &Value, patch: &Value, prefix: &str, out: &mut Vec<Value>) {
    let Some(patch_obj) = patch.as_object() else {
        return;
    };
    let before_obj = before.as_object();
    for (key, patch_val) in patch_obj {
        let ptr = format!("{prefix}/{key}");
        let old_val = before_obj.and_then(|m| m.get(key));
        if patch_val.is_null() {
            if let Some(ov) = old_val {
                let mut obj = Map::new();
                obj.insert("pointer".to_string(), Value::String(ptr));
                obj.insert("op".to_string(), Value::String("remove".to_string()));
                obj.insert("before".to_string(), ov.clone());
                obj.insert("after".to_string(), Value::Null);
                out.push(Value::Object(obj));
            }
        } else if patch_val.is_object() {
            let sub_before = old_val.cloned().unwrap_or_else(|| Value::Object(Map::new()));
            collect_diff_entries(&sub_before, patch_val, &ptr, out);
        } else if old_val != Some(patch_val) {
            let mut obj = Map::new();
            obj.insert("pointer".to_string(), Value::String(ptr));
            obj.insert(
                "op".to_string(),
                Value::String(if old_val.is_some() { "replace" } else { "add" }.to_string()),
            );
            obj.insert("before".to_string(), old_val.cloned().unwrap_or(Value::Null));
            obj.insert("after".to_string(), patch_val.clone());
            out.push(Value::Object(obj));
        }
    }
}
