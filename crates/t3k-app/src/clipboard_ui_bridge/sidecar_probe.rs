//! 剪贴板 Sidecar 规范目录单一事实源、有界像素哈希探针、同底图反查与独立重标注载荷构造。
//!
//! 严格对齐：
//! - `main:src/capture/MarkupSidecarStore.h` (`<data_dir>/capture_sidecars`)
//! - `t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME`
//! - `crates/t3k-overlay-host/src/capture/pin_windows/save_and_sidecar.rs`
//!
//! 确保 P1/P2 探测 `hasSidecar` 与 P3 `MarkupSidecarStore` 写盘目录 100% 为同一物理路径。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};
use t3k_capture_markup::constants::{CONFIG_REANNOTATE_CLIPBOARD_POLICY, SIDECAR_SUBDIR_NAME};
use t3k_capture_markup::sidecar::{
    ReannotateClipboardPolicy, SidecarDocument, compute_image_pixel_hash_hex,
    decode_png_bytes_to_bgra,
};
use t3k_ipc::{HostEnvelope, OutboundPriority};

use crate::clipboard_win32::resolve_blob_path;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::P1RuntimeCoordinator;

const MAX_SIDECAR_PROBE_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const PIXEL_HASH_CACHE_CAPACITY: usize = 512;
const SIDECAR_ASYNC_FIRST_FLUSH_COUNT: usize = 12;
const SIDECAR_ASYNC_BATCH_FLUSH_COUNT: usize = 24;

static SIDECAR_PROBE_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub(crate) struct PendingSidecarProbe {
    pub(crate) item_id: u64,
    pub(crate) full_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileFingerprintKey {
    path: PathBuf,
    len: u64,
    modified_nanos: u128,
}

fn pixel_hash_cache() -> &'static Mutex<HashMap<FileFingerprintKey, String>> {
    static CACHE: OnceLock<Mutex<HashMap<FileFingerprintKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 规范 Sidecar 物理目录唯一事实源（与 P3 `MarkupSidecarStore` 和 `main` 100% 一致）。
#[inline]
pub(crate) fn resolve_canonical_sidecar_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(SIDECAR_SUBDIR_NAME)
}

/// 读取当前生效的 `/capture/reannotateClipboardPolicy` 是否为 `replace_base`。
pub(crate) fn is_replace_base_reannotate_policy(cfg: &t3k_config::ConfigStore) -> bool {
    let raw = cfg
        .get_value(CONFIG_REANNOTATE_CLIPBOARD_POLICY)
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "append".to_string());
    ReannotateClipboardPolicy::parse(&raw) == ReannotateClipboardPolicy::ReplaceBase
}

/// 扫描规范 Sidecar 目录，收集成对存在 (`<hash>.t3kmark.json` + `<hash>.base.png`) 的有效 64 位 SHA-256 哈希集合。
pub(crate) fn collect_active_sidecar_hashes(sidecar_dir: &Path) -> HashSet<String> {
    let mut active = HashSet::new();
    if !sidecar_dir.is_dir() {
        return active;
    }
    let Ok(rd) = std::fs::read_dir(sidecar_dir) else {
        return active;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(hash) = name.strip_suffix(".t3kmark.json") else {
            continue;
        };
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && sidecar_dir.join(format!("{hash}.base.png")).is_file()
        {
            active.insert(hash.to_ascii_lowercase());
        }
    }
    active
}

/// 纯内存缓存命中查询：仅读取文件轻量元数据 (`len`, `mtime`) 与内存哈希表，
/// **零文件正文读盘、零 PNG 解码、零 SHA-256 计算**，用于 `Alt+V` 首屏热路径免阻塞。
pub(crate) fn lookup_png_file_pixel_hash_cached_only(full_path: &Path) -> Option<String> {
    let meta = std::fs::metadata(full_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SIDECAR_PROBE_IMAGE_BYTES {
        return None;
    }
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = FileFingerprintKey {
        path: full_path.to_path_buf(),
        len: meta.len(),
        modified_nanos,
    };
    pixel_hash_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).cloned())
}

/// 带文件指纹 (`path, len, mtime`) 的有界内存缓存 PNG 标准化 BGRA 像素 SHA-256 计算。
pub(crate) fn compute_png_file_pixel_hash_cached(full_path: &Path) -> Option<String> {
    let meta = std::fs::metadata(full_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SIDECAR_PROBE_IMAGE_BYTES {
        return None;
    }
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = FileFingerprintKey {
        path: full_path.to_path_buf(),
        len: meta.len(),
        modified_nanos,
    };
    if let Ok(cache) = pixel_hash_cache().lock()
        && let Some(hit) = cache.get(&key)
    {
        return Some(hit.clone());
    }

    let bytes = std::fs::read(full_path).ok()?;
    let bgra = decode_png_bytes_to_bgra(&bytes).ok()?;
    let hash = compute_image_pixel_hash_hex(&bgra);

    if let Ok(mut cache) = pixel_hash_cache().lock() {
        if cache.len() >= PIXEL_HASH_CACHE_CAPACITY {
            cache.clear();
        }
        cache.insert(key, hash.clone());
    }
    Some(hash)
}

/// 读取 `<sidecar_dir>/<rendered_hash>.t3kmark.json` 中的 `base_hash`（若存在且有效）。
pub(crate) fn read_sidecar_base_hash(sidecar_dir: &Path, rendered_hash: &str) -> Option<String> {
    let json_path = sidecar_dir.join(format!("{rendered_hash}.t3kmark.json"));
    let raw = std::fs::read(&json_path).ok()?;
    let doc: SidecarDocument = serde_json::from_slice(&raw).ok()?;
    let bh = doc.base_hash.trim().to_ascii_lowercase();
    (bh.len() == 64 && bh.bytes().all(|b| b.is_ascii_hexdigit())).then_some(bh)
}

/// 探测指定图像文件在规范 Sidecar 目录中是否存在有效成对 Sidecar。
pub(crate) fn sidecar_exists_for_image_path(data_dir: &Path, full_path: &Path) -> bool {
    let sidecar_dir = resolve_canonical_sidecar_dir(data_dir);
    let active = collect_active_sidecar_hashes(&sidecar_dir);
    if active.is_empty() {
        return false;
    }
    let Some(hash) = compute_png_file_pixel_hash_cached(full_path) else {
        return false;
    };
    active.contains(&hash)
}

/// 提取剪贴板条目 JSON 对应的图片相对文件名。
pub(crate) fn extract_item_image_rel(item: &Value) -> Option<&str> {
    item.get("imageFile")
        .or_else(|| item.get("imagePath"))
        .or_else(|| item.get("blobFile"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 单条剪贴板图片条目真实 `hasSidecar` 探测（严格对齐 P3 `capture_sidecars` 路径）。
pub(crate) fn sidecar_exists_for_image_item(coord: &P1RuntimeCoordinator, item: &Value) -> bool {
    if item.get("kind").and_then(Value::as_str) != Some("image") {
        return false;
    }
    let Some(rel) = extract_item_image_rel(item) else {
        return false;
    };
    let full = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), rel);
    sidecar_exists_for_image_path(coord.data_dir(), &full)
}

/// 批量为 `query_items_json` 快照中的全部图片条目注入真实 `hasSidecar: bool` 字段（同步完整版，供测试与离线调用）。
#[allow(dead_code)]
pub(crate) fn hydrate_snapshot_sidecar_flags(coord: &P1RuntimeCoordinator, snapshot: &mut Value) {
    let Some(items) = snapshot.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    let sidecar_dir = resolve_canonical_sidecar_dir(coord.data_dir());
    let active_hashes = collect_active_sidecar_hashes(&sidecar_dir);
    let blobs_dir = coord.clipboard_mgr().blobs_dir();

    for it in items.iter_mut() {
        if it.get("kind").and_then(Value::as_str) != Some("image") {
            continue;
        }
        let has_sc = if active_hashes.is_empty() {
            false
        } else if let Some(rel) = extract_item_image_rel(it) {
            let full = resolve_blob_path(&blobs_dir, rel);
            compute_png_file_pixel_hash_cached(&full)
                .is_some_and(|h| active_hashes.contains(&h))
        } else {
            false
        };
        if let Some(obj) = it.as_object_mut() {
            obj.insert("hasSidecar".to_string(), json!(has_sc));
        }
    }
}

/// 热路径零阻塞版 `hasSidecar` 注入：
/// - 仅命中内存 `pixel_hash_cache` 时立即写入真值，**绝不在 P1 主线程解码任何冷 PNG**；
/// - 未命中缓存的图片条目标记 `hasSidecar: false` 并按可见顺序收集至返回队列，交由后台线程异步探测后回推 `patchSidecarFlags`。
pub(crate) fn hydrate_snapshot_sidecar_flags_cached_only(
    coord: &P1RuntimeCoordinator,
    snapshot: &mut Value,
) -> (HashSet<String>, Vec<PendingSidecarProbe>) {
    let Some(items) = snapshot.get_mut("items").and_then(Value::as_array_mut) else {
        return (HashSet::new(), Vec::new());
    };
    let sidecar_dir = resolve_canonical_sidecar_dir(coord.data_dir());
    let active_hashes = collect_active_sidecar_hashes(&sidecar_dir);
    let blobs_dir = coord.clipboard_mgr().blobs_dir();
    let mut pending = Vec::new();

    for it in items.iter_mut() {
        if it.get("kind").and_then(Value::as_str) != Some("image") {
            continue;
        }
        let has_sc = if active_hashes.is_empty() {
            false
        } else if let Some(rel) = extract_item_image_rel(it) {
            let full = resolve_blob_path(&blobs_dir, rel);
            if let Some(h) = lookup_png_file_pixel_hash_cached_only(&full) {
                active_hashes.contains(&h)
            } else {
                if let Some(item_id) = it.get("id").and_then(Value::as_u64)
                    && item_id != 0
                {
                    pending.push(PendingSidecarProbe {
                        item_id,
                        full_path: full,
                    });
                }
                false
            }
        } else {
            false
        };
        if let Some(obj) = it.as_object_mut() {
            obj.insert("hasSidecar".to_string(), json!(has_sc));
        }
    }

    (active_hashes, pending)
}

/// 后台异步探测冷缓存图片的 Sidecar 标记，按从上到下可视优先分批回推 `clipboard.patchSidecarFlags`。
/// 使用单调代次 `SIDECAR_PROBE_GENERATION` 确保新快照自动作废陈旧后台任务，且不阻塞首屏唤起。
pub(crate) fn spawn_async_sidecar_flags_probe(
    coord: &P1RuntimeCoordinator,
    active_hashes: HashSet<String>,
    probes: Vec<PendingSidecarProbe>,
) {
    if active_hashes.is_empty() || probes.is_empty() {
        return;
    }
    let probe_gen = SIDECAR_PROBE_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let reg = Arc::clone(coord.registry());
    let _ = thread::Builder::new()
        .name("t3k-clip-sidecar".to_string())
        .spawn(move || {
            let mut batch: serde_json::Map<String, Value> = serde_json::Map::new();
            let mut flushed_first = false;

            for (idx, probe) in probes.into_iter().enumerate() {
                if SIDECAR_PROBE_GENERATION.load(Ordering::Acquire) != probe_gen {
                    return;
                }
                if let Some(hash) = compute_png_file_pixel_hash_cached(&probe.full_path)
                    && active_hashes.contains(&hash)
                {
                    batch.insert(probe.item_id.to_string(), json!(true));
                }
                let hit_first_boundary = !flushed_first && (idx + 1) >= SIDECAR_ASYNC_FIRST_FLUSH_COUNT;
                let hit_batch_boundary = flushed_first && (idx + 1) % SIDECAR_ASYNC_BATCH_FLUSH_COUNT == 0;
                if (hit_first_boundary || hit_batch_boundary) && !batch.is_empty() {
                    flushed_first = true;
                    let flags = std::mem::take(&mut batch);
                    let _ = reg.send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::cmd("clipboard", "patchSidecarFlags", json!({ "flags": flags })),
                        OutboundPriority::Normal,
                    );
                } else if hit_first_boundary {
                    flushed_first = true;
                }
            }

            if !batch.is_empty() && SIDECAR_PROBE_GENERATION.load(Ordering::Acquire) == probe_gen {
                let _ = reg.send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &HostEnvelope::cmd("clipboard", "patchSidecarFlags", json!({ "flags": batch })),
                    OutboundPriority::Normal,
                );
            }
        });
}

/// 为指定图片文件解析 `baseGroupKey`：
/// 1. 若命中 Sidecar，优先返回侧车文档记录的干净底图 `base_hash`；
/// 2. 否则返回该图片自身的标准化 BGRA 像素 SHA-256（首次对干净原图再标注时即为底图哈希）。
pub(crate) fn probe_base_group_key_for_image_path(
    data_dir: &Path,
    full_path: &Path,
) -> Option<String> {
    let rendered_hash = compute_png_file_pixel_hash_cached(full_path)?;
    let sidecar_dir = resolve_canonical_sidecar_dir(data_dir);
    if let Some(bh) = read_sidecar_base_hash(&sidecar_dir, &rendered_hash) {
        return Some(bh);
    }
    Some(rendered_hash)
}

/// 从 PNG 字节流反查规范 Sidecar 目录中记录的 `base_hash`（若未命中则返回 `None`）。
pub(crate) fn probe_sidecar_base_hash_from_png_bytes(
    data_dir: &Path,
    png_bytes: &[u8],
) -> Option<String> {
    let bgra = decode_png_bytes_to_bgra(png_bytes).ok()?;
    let rendered_hash = compute_image_pixel_hash_hex(&bgra);
    let sidecar_dir = resolve_canonical_sidecar_dir(data_dir);
    read_sidecar_base_hash(&sidecar_dir, &rendered_hash)
}

/// 扫描当前活跃剪贴板图片，查找与给定 `base_group_key` 属于同一干净底图的历史条目 ID
/// （匹配维度：条目 `sourceGroupKey` == `base_group_key`、自身像素哈希 == `base_group_key`、
/// 或其关联 Sidecar 的 `base_hash` == `base_group_key`）。
pub(crate) fn find_same_base_clipboard_image_ids(
    coord: &P1RuntimeCoordinator,
    base_group_key: &str,
    exclude_pinned: bool,
) -> Vec<u64> {
    let target_key = base_group_key.trim().to_ascii_lowercase();
    if target_key.is_empty() {
        return Vec::new();
    }
    let snap = coord
        .clipboard_mgr()
        .query_items_json("", "image", "", 2000, 0, exclude_pinned);
    let Some(items) = snap.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    let blobs_dir = coord.clipboard_mgr().blobs_dir();
    let sidecar_dir = resolve_canonical_sidecar_dir(coord.data_dir());
    let active_hashes = collect_active_sidecar_hashes(&sidecar_dir);

    let mut matched = Vec::new();
    for it in items {
        let id = it.get("id").and_then(Value::as_u64).unwrap_or(0);
        if id == 0 {
            continue;
        }
        if exclude_pinned && it.get("pinned").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let item_group = it
            .get("sourceGroupKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if item_group == target_key {
            matched.push(id);
            continue;
        }
        let Some(rel) = extract_item_image_rel(it) else {
            continue;
        };
        let full = resolve_blob_path(&blobs_dir, rel);
        let Some(pixel_hash) = compute_png_file_pixel_hash_cached(&full) else {
            continue;
        };
        if pixel_hash == target_key {
            matched.push(id);
            continue;
        }
        if active_hashes.contains(&pixel_hash)
            && read_sidecar_base_hash(&sidecar_dir, &pixel_hash)
                .is_some_and(|bh| bh == target_key)
        {
            matched.push(id);
        }
    }
    matched
}

/// 构造 P1 -> P3 剪贴板图片独立重新标注协议载荷 (`capture.editImageWithSidecar`)：
/// - 严格携带 `{ imagePath, path, sidecarDir, baseGroupKey?, sourceClipboardId, replaceSameBase, standalone: true }`；
/// - **严禁携带 `pinId`**，确保 P3 直接走独立重标注会话，绝不在桌面新建幽灵临时贴图！
pub(crate) fn build_clipboard_reedit_payload(
    coord: &P1RuntimeCoordinator,
    item_id: u64,
    item: &Value,
) -> Option<Value> {
    let rel = extract_item_image_rel(item)?;
    let full_path = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), rel);
    if !full_path.is_file() {
        return None;
    }
    let sidecar_dir = resolve_canonical_sidecar_dir(coord.data_dir());
    let replace_same_base = is_replace_base_reannotate_policy(coord.config_store());

    let explicit_group = item
        .get("sourceGroupKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let base_group_key = explicit_group
        .or_else(|| probe_base_group_key_for_image_path(coord.data_dir(), &full_path));

    let source_app = item
        .get("sourceApp")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let full_str = full_path.display().to_string();
    let mut payload = json!({
        "imagePath": full_str,
        "path": full_path.display().to_string(),
        "sidecarDir": sidecar_dir.display().to_string(),
        "sourceClipboardId": item_id,
        "replaceSameBase": replace_same_base,
        "standalone": true,
    });
    if let Some(bgk) = base_group_key {
        payload["baseGroupKey"] = json!(bgk);
    }
    if let Some(app) = source_app {
        payload["sourceApp"] = json!(app);
    }
    Some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_only_pixel_hash_lookup_never_decodes_cold_png_and_hits_after_warm() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_sidecar_probe_cold_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 构造合法最小 1x1 PNG 写入临时目录
        let png_path = dir.join("cold_probe_sample.png");
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[0x10, 0x20, 0x30, 0xFF]).unwrap();
        }
        std::fs::write(&png_path, &png_bytes).unwrap();

        // 冷缓存时 cached-only 探针必须直接返回 None（零读盘解码，避免阻塞 Alt+V 首屏）
        assert!(lookup_png_file_pixel_hash_cached_only(&png_path).is_none());

        // 后台线程完成计算预热缓存后，cached-only 探针可 0 解码秒级命中同一哈希
        let computed = compute_png_file_pixel_hash_cached(&png_path).expect("hash computed");
        assert_eq!(computed.len(), 64);
        assert_eq!(
            lookup_png_file_pixel_hash_cached_only(&png_path).as_deref(),
            Some(computed.as_str())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
