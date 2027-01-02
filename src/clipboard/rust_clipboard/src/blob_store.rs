// ─────────────────────────────────────────────────────────────────────────────
// blob_store.rs — 剪贴板媒体/富文本 Blob 256 分桶存储、向下兼容寻址与 O(1) 精准回收
//
// 设计契约:
//   1. 数据库与 IPC 中仍严格仅存单段安全文件名（如 "img_a1b2.png" / "h_1234.html"），
//      杜绝任何路径穿越面；
//   2. 新写入文件按文件名 FNV-1a 哈希首字节落入 `blobs/<xx>/<filename>`（256 桶），
//      十万张图片每桶仅约 390 个文件，彻底消除 NTFS 单目录退化；
//   3. 读取优先查分桶路径，未命中自动回退旧版平铺 `blobs/<filename>`，对 5,000+ 存量用户 100% 无损兼容；
//   4. 物理删除/淘汰时优先精确 unlink 目标文件及派生 `*_thumb.jpg`（O(1)），全目录 GC 仅在首次启动或必要修复时运行。
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{has_path_traversal_or_invalid_blob_name, sanitize_blob_filename};
use crate::storage::blobs_dir;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// 计算安全文件名的稳定 2 字符十六进制分桶名（`"00".."ff"`，大小写不敏感）。
#[inline]
pub fn blob_shard_bucket(safe_filename: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in safe_filename.bytes() {
        h ^= b.to_ascii_lowercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    let byte = ((h >> 24) ^ (h & 0xFF)) as u8;
    format!("{:02x}", byte)
}

/// 推导图片的派生缩略图安全文件名（与 `t3k-clipboard-ui-core` 及历史 GC 契约严格一致）。
#[inline]
pub fn derived_thumb_filename(safe_image_name: &str) -> Option<String> {
    let lower = safe_image_name.to_ascii_lowercase();
    if lower.ends_with(".png") && safe_image_name.len() > 4 {
        let stem = &safe_image_name[..safe_image_name.len() - 4];
        Some(format!("{}_thumb.jpg", stem))
    } else {
        None
    }
}

/// 计算新写入 Blob 的分桶目标路径（自动确保 `blobs/<xx>/` 存在）。
pub fn resolve_blob_write_path(blobs_root: &Path, raw_name: &str) -> Result<PathBuf, String> {
    if has_path_traversal_or_invalid_blob_name(raw_name) {
        return Err("invalid_blob_filename".to_string());
    }
    let safe = sanitize_blob_filename(raw_name);
    if safe.is_empty() {
        return Err("empty_blob_filename".to_string());
    }
    let bucket_dir = blobs_root.join(blob_shard_bucket(&safe));
    fs::create_dir_all(&bucket_dir).map_err(|e| format!("create_blob_bucket_failed: {}", e))?;
    let dest = bucket_dir.join(&safe);
    if dest.parent() != Some(bucket_dir.as_path()) {
        return Err("blob_path_escape".to_string());
    }
    Ok(dest)
}

/// 向下兼容解析 Blob 读取路径：
/// 优先命中新版分桶路径 `blobs/<xx>/<safe>`，未命中则回退旧版平铺路径 `blobs/<safe>`。
pub fn resolve_blob_read_path(blobs_root: &Path, raw_name: &str) -> PathBuf {
    let p = Path::new(raw_name);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let safe = sanitize_blob_filename(raw_name);
    if safe.is_empty() {
        return blobs_root.join(raw_name);
    }
    let sharded = blobs_root.join(blob_shard_bucket(&safe)).join(&safe);
    if sharded.is_file() {
        return sharded;
    }
    blobs_root.join(&safe)
}

/// 将字节内容安全写入分桶目录。
pub fn write_sharded_blob(
    blobs_root: &Path,
    safe_file_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let dest = resolve_blob_write_path(blobs_root, safe_file_name)?;
    fs::write(&dest, bytes).map_err(|e| format!("write_blob_failed: {}", e))?;
    Ok(dest)
}

/// 精确删除单个未再被引用的 Blob 及其派生缩略图（同时覆盖独立分桶、同父桶旁路与旧版平铺路径，返回释放字节数）。
pub fn remove_blob_and_thumb_exact(blobs_root: &Path, raw_name: &str) -> u64 {
    let safe = sanitize_blob_filename(raw_name);
    if safe.is_empty() {
        return 0;
    }
    let parent_bucket = blob_shard_bucket(&safe);
    let mut freed = remove_single_file_both_layouts(blobs_root, &safe);
    if let Some(thumb) = derived_thumb_filename(&safe) {
        freed = freed.saturating_add(remove_single_file_both_layouts(blobs_root, &thumb));
        let sibling_in_parent_bucket = blobs_root.join(&parent_bucket).join(&thumb);
        if let Ok(meta) = fs::metadata(&sibling_in_parent_bucket)
            && meta.is_file()
            && fs::remove_file(&sibling_in_parent_bucket).is_ok()
        {
            freed = freed.saturating_add(meta.len());
        }
    }
    freed
}

fn remove_single_file_both_layouts(blobs_root: &Path, safe_name: &str) -> u64 {
    let mut freed = 0u64;
    let sharded = blobs_root.join(blob_shard_bucket(safe_name)).join(safe_name);
    if let Ok(meta) = fs::metadata(&sharded)
        && meta.is_file()
        && fs::remove_file(&sharded).is_ok()
    {
        freed = freed.saturating_add(meta.len());
    }
    let flat = blobs_root.join(safe_name);
    if let Ok(meta) = fs::metadata(&flat)
        && meta.is_file()
        && fs::remove_file(&flat).is_ok()
    {
        freed = freed.saturating_add(meta.len());
    }
    freed
}

/// 判断目录名是否为合法的 2 字符小写十六进制分桶目录（`"00".."ff"`）。
#[inline]
fn is_shard_bucket_dirname(name: &str) -> bool {
    name.len() == 2 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 扫描 `blobs/` 根目录与 256 分桶子目录，删除不在 `referenced_lower` 中的孤儿文件，
/// 并返回存活 Blob 文件总字节数（用于冷启/GC 后校准 `blob_disk_bytes` 统计）。
pub fn gc_unreferenced_blobs_by_set(
    data_dir: &Path,
    referenced_lower: &HashSet<String>,
) -> u64 {
    let dir = blobs_dir(data_dir);
    let Ok(rd) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut remaining_bytes = 0u64;

    for item in rd.flatten() {
        let path = item.path();
        let Ok(ft) = item.file_type() else {
            continue;
        };
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if ft.is_dir() && is_shard_bucket_dirname(&name) {
            if let Ok(sub_rd) = fs::read_dir(&path) {
                for sub_item in sub_rd.flatten() {
                    let sub_path = sub_item.path();
                    let Ok(sub_name) = sub_item.file_name().into_string() else {
                        continue;
                    };
                    if !referenced_lower.contains(&sub_name.to_ascii_lowercase()) {
                        let _ = fs::remove_file(&sub_path);
                    } else if let Ok(meta) = sub_item.metadata() {
                        remaining_bytes = remaining_bytes.saturating_add(meta.len());
                    }
                }
            }
        } else if ft.is_file() {
            if !referenced_lower.contains(&name.to_ascii_lowercase()) {
                let _ = fs::remove_file(&path);
            } else if let Ok(meta) = item.metadata() {
                remaining_bytes = remaining_bytes.saturating_add(meta.len());
            }
        }
    }
    remaining_bytes
}

/// 统计 `blobs/` 目录（含平铺与 256 分桶子目录）当前物理占用字节数（仅在建库/迁移/对账时调用）。
pub fn scan_total_blobs_disk_bytes(data_dir: &Path) -> u64 {
    let dir = blobs_dir(data_dir);
    let Ok(rd) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut total = 0u64;
    for item in rd.flatten() {
        let Ok(ft) = item.file_type() else {
            continue;
        };
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if ft.is_dir() && is_shard_bucket_dirname(&name) {
            if let Ok(sub_rd) = fs::read_dir(item.path()) {
                for sub_item in sub_rd.flatten() {
                    if let Ok(meta) = sub_item.metadata()
                        && meta.is_file()
                    {
                        total = total.saturating_add(meta.len());
                    }
                }
            }
        } else if ft.is_file()
            && let Ok(meta) = item.metadata()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// 获取单个 Blob（含可能存在的派生缩略图）的当前磁盘字节数（优先分桶，回退平铺）。
pub fn measure_blob_disk_bytes(blobs_root: &Path, raw_name: &str) -> u64 {
    let safe = sanitize_blob_filename(raw_name);
    if safe.is_empty() {
        return 0;
    }
    let mut total = fs::metadata(resolve_blob_read_path(blobs_root, &safe))
        .map(|m| m.len())
        .unwrap_or(0);
    if let Some(thumb) = derived_thumb_filename(&safe) {
        total = total.saturating_add(
            fs::metadata(resolve_blob_read_path(blobs_root, &thumb))
                .map(|m| m.len())
                .unwrap_or(0),
        );
    }
    total
}
