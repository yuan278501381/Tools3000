//! 跨卷两遍重复文件引擎（200 万安全上限 + 非管理员经 ACL 过滤后二次判重防侧信道）。
//!
//! 100% 对齐 `src/service/DuplicateFileEngine.h`：
//! - `dupe:` / `namedupe:` / `重复:`：按文件名不区分大小写找出计数 >= 2 的重复文件，排除目录；
//! - `sizedupe:` / `同大小:`：按精确 `file_size > 0` 找出计数 >= 2 的同大小文件，排除目录与 0B 文件；
//! - 非管理员先执行 `is_path_allowed_for_client`，再二次判重剔除跨账户孤立“伪重复项”，
//!   100% 根治通过 `dupe:` / `sizedupe:` 探测其他用户私密文件存在性的侧信道！

use std::collections::HashMap;
use std::sync::Arc;

use crate::index::mft_usn::VolumeIndex;
use crate::index::store::SearchResultItem;
use crate::query::expression::SearchDuplicateMode;

/// 单次重复文件过滤最大候选上限（防极端查询 OOM）。
pub const MAX_DUPLICATE_FILTER_CANDIDATES: usize = 2_000_000;

/// 跨卷视口命中槽位引用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportSlotHit {
    pub volume_idx: u16,
    pub slot_idx: u32,
    pub flags: u16,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DuplicateFilterOutcome {
    pub total_groups: usize,
    pub truncated_candidates: bool,
}

/// FNV-1a 64-bit 小写文件名哈希（与 C++ `hashLowerNameFnv1a64` 同构）。
pub fn hash_lower_name_fnv1a64(name: &str) -> u64 {
    let mut h: u64 = 14_695_981_039_346_656_037;
    for unit in name.to_lowercase().encode_utf16() {
        h ^= (unit & 0xFF) as u64;
        h = h.wrapping_mul(1_099_511_628_211);
        h ^= (unit >> 8) as u64;
        h = h.wrapping_mul(1_099_511_628_211);
    }
    if h == 0 { 1 } else { h }
}

/// 跨多卷两遍哈希重复文件过滤（在逻辑槽位层执行，零路径提前物化）。
pub fn filter_duplicate_viewport_hits<F>(
    volumes: &[Arc<VolumeIndex>],
    mode: SearchDuplicateMode,
    hits: &mut Vec<ViewportSlotHit>,
    is_cancelled: F,
) -> DuplicateFilterOutcome
where
    F: Fn() -> bool,
{
    let mut outcome = DuplicateFilterOutcome::default();
    if mode == SearchDuplicateMode::None || hits.is_empty() || volumes.is_empty() {
        return outcome;
    }
    if is_cancelled() {
        hits.clear();
        return outcome;
    }

    if hits.len() > MAX_DUPLICATE_FILTER_CANDIDATES {
        hits.truncate(MAX_DUPLICATE_FILTER_CANDIDATES);
        outcome.truncated_candidates = true;
    }

    let n = hits.len();
    let mut keep_mask = vec![false; n];

    match mode {
        SearchDuplicateMode::FileSize => {
            const SMALL_DUPE_HYDRATE_THRESHOLD: usize = 4096;
            const SMALL_DUPE_HYDRATE_BUDGET_MS: u64 = 150;
            if n <= SMALL_DUPE_HYDRATE_THRESHOLD {
                for (vi, vol) in volumes.iter().enumerate() {
                    if is_cancelled() {
                        hits.clear();
                        return outcome;
                    }
                    if vol.is_external_folder || vol.is_rotational_disk() {
                        continue;
                    }
                    let mut hit_indices = Vec::new();
                    let mut slots_to_check = Vec::new();
                    for (idx, h) in hits.iter().enumerate() {
                        if (h.volume_idx as usize) == vi && (h.flags & 1) == 0 {
                            hit_indices.push(idx);
                            slots_to_check.push(h.slot_idx);
                        }
                    }
                    if !slots_to_check.is_empty() {
                        vol.hydrate_small_unhydrated_sizes_bounded(
                            &mut slots_to_check,
                            SMALL_DUPE_HYDRATE_BUDGET_MS,
                            &is_cancelled,
                        );
                        for (k, &orig_idx) in hit_indices.iter().enumerate() {
                            hits[orig_idx].slot_idx = slots_to_check[k];
                        }
                    }
                }
            }

            let mut hit_sizes = vec![0u64; n];
            let mut size_counts: HashMap<u64, u32> = HashMap::with_capacity(n.min(65_536));

            for (idx, h) in hits.iter().enumerate() {
                if (idx & 0xFFF) == 0 && is_cancelled() {
                    hits.clear();
                    return outcome;
                }
                let Some(vol) = volumes.get(h.volume_idx as usize) else {
                    continue;
                };
                let sz = vol.with_store_read(|store| {
                    let Some((rec, is_base)) = store.at(h.slot_idx as usize) else {
                        return 0;
                    };
                    if rec.is_directory() {
                        return 0;
                    }
                    store.file_size_of(rec, is_base)
                });
                if sz > 0 {
                    hit_sizes[idx] = sz;
                    *size_counts.entry(sz).or_insert(0) += 1;
                }
            }

            outcome.total_groups = size_counts.values().filter(|&&c| c >= 2).count();
            for i in 0..n {
                if hit_sizes[i] > 0 && size_counts.get(&hit_sizes[i]).copied().unwrap_or(0) >= 2 {
                    keep_mask[i] = true;
                }
            }
        }
        SearchDuplicateMode::FileName => {
            // 第一遍：FNV-1a 64-bit 哈希快筛
            let mut hit_hashes = vec![0u64; n];
            let mut hash_counts: HashMap<u64, u32> = HashMap::with_capacity(n.min(65_536));

            for (idx, h) in hits.iter().enumerate() {
                if (idx & 0xFFF) == 0 && is_cancelled() {
                    hits.clear();
                    return outcome;
                }
                let Some(vol) = volumes.get(h.volume_idx as usize) else {
                    continue;
                };
                let hash_opt = vol.with_store_read(|store| {
                    let (rec, is_base) = store.at(h.slot_idx as usize)?;
                    if rec.is_directory() {
                        return None;
                    }
                    let name = store.record_name(rec, is_base);
                    if name.is_empty() {
                        return None;
                    }
                    Some(hash_lower_name_fnv1a64(&name))
                });
                if let Some(hv) = hash_opt {
                    hit_hashes[idx] = hv;
                    *hash_counts.entry(hv).or_insert(0) += 1;
                }
            }

            // 第二遍：仅对哈希冲突 >= 2 的候选做精确小写文件名计数
            let mut exact_names: Vec<Option<String>> = vec![None; n];
            let mut exact_counts: HashMap<String, u32> = HashMap::new();
            for (idx, h) in hits.iter().enumerate() {
                if hit_hashes[idx] == 0
                    || hash_counts.get(&hit_hashes[idx]).copied().unwrap_or(0) < 2
                {
                    continue;
                }
                if (idx & 0xFFF) == 0 && is_cancelled() {
                    hits.clear();
                    return outcome;
                }
                let Some(vol) = volumes.get(h.volume_idx as usize) else {
                    continue;
                };
                let lower_opt = vol.with_store_read(|store| {
                    let (rec, is_base) = store.at(h.slot_idx as usize)?;
                    if rec.is_directory() {
                        return None;
                    }
                    let name = store.record_name(rec, is_base).to_lowercase();
                    if name.is_empty() { None } else { Some(name) }
                });
                if let Some(lower) = lower_opt {
                    *exact_counts.entry(lower.clone()).or_insert(0) += 1;
                    exact_names[idx] = Some(lower);
                }
            }

            outcome.total_groups = exact_counts.values().filter(|&&c| c >= 2).count();
            for i in 0..n {
                if let Some(ref lower) = exact_names[i]
                    && exact_counts.get(lower).copied().unwrap_or(0) >= 2
                {
                    keep_mask[i] = true;
                }
            }
        }
        SearchDuplicateMode::None => {}
    }

    let mut write_idx = 0usize;
    for read_idx in 0..n {
        if keep_mask[read_idx] {
            hits[write_idx] = hits[read_idx];
            write_idx += 1;
        }
    }
    hits.truncate(write_idx);
    outcome
}

/// 面向已物化 `SearchResultItem` 的重复文件过滤与分组排序（同时用作非管理员 ACL 过滤后的二次防侧信道确认）。
///
/// 返回有效重复组数量。
pub fn filter_and_sort_duplicate_results(
    results: &mut Vec<SearchResultItem>,
    mode: SearchDuplicateMode,
) -> usize {
    if mode == SearchDuplicateMode::None || results.is_empty() {
        return 0;
    }

    results.retain(|r| !r.is_directory);

    match mode {
        SearchDuplicateMode::FileSize => {
            let mut counts: HashMap<u64, u32> = HashMap::with_capacity(results.len());
            for r in results.iter() {
                if r.file_size > 0 {
                    *counts.entry(r.file_size).or_insert(0) += 1;
                }
            }
            let groups = counts.values().filter(|&&c| c >= 2).count();
            results.retain(|r| r.file_size > 0 && counts.get(&r.file_size).copied().unwrap_or(0) >= 2);
            results.sort_by(|a, b| {
                b.file_size
                    .cmp(&a.file_size)
                    .then_with(|| a.full_path.to_lowercase().cmp(&b.full_path.to_lowercase()))
            });
            groups
        }
        SearchDuplicateMode::FileName => {
            let mut counts: HashMap<String, u32> = HashMap::with_capacity(results.len());
            for r in results.iter() {
                let lower = r.file_name.to_lowercase();
                if !lower.is_empty() {
                    *counts.entry(lower).or_insert(0) += 1;
                }
            }
            let groups = counts.values().filter(|&&c| c >= 2).count();
            results.retain(|r| {
                let lower = r.file_name.to_lowercase();
                !lower.is_empty() && counts.get(&lower).copied().unwrap_or(0) >= 2
            });
            results.sort_by(|a, b| {
                a.file_name
                    .to_lowercase()
                    .cmp(&b.file_name.to_lowercase())
                    .then_with(|| b.file_size.cmp(&a.file_size))
                    .then_with(|| a.full_path.to_lowercase().cmp(&b.full_path.to_lowercase()))
            });
            groups
        }
        SearchDuplicateMode::None => 0,
    }
}

/// 非管理员防侧信道完整流水线：先按 `is_path_allowed` 过滤跨账户私密路径，再二次确认每组 >= 2。
pub fn filter_duplicates_with_acl_guard<F>(
    results: &mut Vec<SearchResultItem>,
    mode: SearchDuplicateMode,
    is_admin: bool,
    is_path_allowed: F,
) -> usize
where
    F: Fn(&str) -> bool,
{
    if !is_admin {
        results.retain(|r| is_path_allowed(&r.full_path));
    }
    filter_and_sort_duplicate_results(results, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::store::FileRecordInit;
    use crate::index::volume_mount::VolumeDescriptor;

    #[test]
    fn sizedupe_hydrates_unhydrated_mft_records_from_disk_and_matches_same_size_files() {
        let dir = std::env::temp_dir().join(format!("t3k_sizedupe_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p_a = dir.join("alpha.bin");
        let p_b = dir.join("beta.bin");
        let p_u = dir.join("unique.txt");
        std::fs::write(&p_a, vec![b'A'; 1357]).unwrap();
        std::fs::write(&p_b, vec![b'B'; 1357]).unwrap();
        std::fs::write(&p_u, vec![b'U'; 97]).unwrap();

        let desc = VolumeDescriptor {
            mount_root: format!("{}\\", dir.display()),
            volume_key: "test_sizedupe".to_string(),
            file_system: "NTFS".to_string(),
            ..Default::default()
        };
        let vol = Arc::new(VolumeIndex::new_local(desc));
        let mut s_a = 0u32;
        let mut s_b = 0u32;
        let mut s_u = 0u32;
        // 模拟真实 NTFS MFT/USN 初始扫描：file_size=0 且 metadata_hydrated=false
        vol.with_store_write(|store| {
            store.upsert(
                &FileRecordInit {
                    frn: 1001,
                    parent_frn: 5,
                    file_name: "alpha.bin".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 0,
                    creation_time: 0,
                    last_write_time: 0,
                },
                false,
                true,
            );
            store.upsert(
                &FileRecordInit {
                    frn: 1002,
                    parent_frn: 5,
                    file_name: "beta.bin".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 0,
                    creation_time: 0,
                    last_write_time: 0,
                },
                false,
                true,
            );
            store.upsert(
                &FileRecordInit {
                    frn: 1003,
                    parent_frn: 5,
                    file_name: "unique.txt".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 0,
                    creation_time: 0,
                    last_write_time: 0,
                },
                false,
                true,
            );
            s_a = store.find_slot(1001).unwrap().0;
            s_b = store.find_slot(1002).unwrap().0;
            s_u = store.find_slot(1003).unwrap().0;
        });

        let mut hits = vec![
            ViewportSlotHit { volume_idx: 0, slot_idx: s_a, flags: 0 },
            ViewportSlotHit { volume_idx: 0, slot_idx: s_b, flags: 0 },
            ViewportSlotHit { volume_idx: 0, slot_idx: s_u, flags: 0 },
        ];
        let vols = vec![Arc::clone(&vol)];
        let outcome = filter_duplicate_viewport_hits(&vols, SearchDuplicateMode::FileSize, &mut hits, || false);
        assert_eq!(outcome.total_groups, 1);
        assert_eq!(hits.len(), 2);

        let names: Vec<String> = hits
            .iter()
            .filter_map(|h| vol.with_store_read(|s| s.materialize_slot(h.slot_idx as usize)).map(|m| m.file_name))
            .collect();
        assert!(names.contains(&"alpha.bin".to_string()));
        assert!(names.contains(&"beta.bin".to_string()));
        assert!(!names.contains(&"unique.txt".to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
