//! DirectML GPU 探针健康凭据持久化缓存（硬件 LUID + 驱动 + 模型指纹 SSOT）。
//!
//! 任一显卡更换、驱动升级、模型版本/大小/修改时间变化时自动失效，并采用原子落盘
//! (`t3k_system::atomic_write_str`) 杜绝半写损坏。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use t3k_system::atomic_write_str;

/// 缓存 Schema 版本号（与 C++ `OcrProbeCache::kSchemaVersion` 对齐）。
pub const PROBE_CACHE_SCHEMA_VERSION: u32 = 1;
/// 单文件最大安全读取体积（64 KiB，防恶意超大缓存文件 OOM）。
pub const MAX_PROBE_CACHE_BYTES: u64 = 64 * 1024;

/// 硬件适配器 + 模型文件指纹构建输入。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrGpuProbeSignatureInput {
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid_low: u32,
    pub luid_high: i32,
    pub driver_version_quad: i64,
    pub dedicated_vram_bytes: u64,
    pub engine_generation: String,
    pub model_tier: String,
    pub det_file_bytes: u64,
    pub det_mtime_ticks: i64,
    pub rec_file_bytes: u64,
    pub rec_mtime_ticks: i64,
}

/// 持久化探针缓存记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrGpuProbeCacheRecord {
    pub signature: String,
    pub supports_batch_eval: bool,
    pub prefer_cpu: bool,
    pub gpu_probe_ms: i64,
    pub cpu_probe_ms: i64,
    pub demotion_reason: String,
}

impl Default for OcrGpuProbeCacheRecord {
    fn default() -> Self {
        Self {
            signature: String::new(),
            supports_batch_eval: true,
            prefer_cpu: false,
            gpu_probe_ms: 0,
            cpu_probe_ms: 0,
            demotion_reason: String::new(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedProbeDoc {
    version: u32,
    signature: String,
    #[serde(default = "default_true")]
    supports_batch_eval: bool,
    #[serde(default)]
    prefer_cpu: bool,
    #[serde(default)]
    gpu_probe_ms: i64,
    #[serde(default)]
    cpu_probe_ms: i64,
    #[serde(default)]
    demotion_reason: String,
}

const fn default_true() -> bool {
    true
}

/// 探针健康凭据缓存控制器。
pub struct OcrProbeCache;

impl OcrProbeCache {
    /// 构建指定应用数据目录下的默认缓存路径：`<data_dir>/cache/ocr_gpu_probe_cache.json`。
    pub fn default_cache_path(data_dir: &Path) -> PathBuf {
        data_dir.join("cache").join("ocr_gpu_probe_cache.json")
    }

    /// 读取模型文件大小与修改时间刻（纳秒时间戳；文件缺失返回 `(0, 0)`）。
    pub fn query_file_stamp(file_path: &Path) -> (u64, i64) {
        let Ok(meta) = fs::metadata(file_path) else {
            return (0, 0);
        };
        let sz = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        (sz, mtime)
    }

    /// 构建确定性硬件 + 驱动 + 模型指纹串。
    pub fn build_signature(input: &OcrGpuProbeSignatureInput) -> String {
        format!(
            "v{}|{:04X}:{:04X}|{:X}:{:X}|drv={:X}|vram={}|gen={}|tier={}|det={}:{}|rec={}:{}",
            PROBE_CACHE_SCHEMA_VERSION,
            input.vendor_id,
            input.device_id,
            input.luid_high as u32,
            input.luid_low,
            input.driver_version_quad as u64,
            input.dedicated_vram_bytes,
            input.engine_generation,
            input.model_tier,
            input.det_file_bytes,
            input.det_mtime_ticks,
            input.rec_file_bytes,
            input.rec_mtime_ticks,
        )
    }

    fn read_doc(cache_path: &Path) -> Option<PersistedProbeDoc> {
        let meta = fs::metadata(cache_path).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_PROBE_CACHE_BYTES {
            return None;
        }
        let body = fs::read_to_string(cache_path).ok()?;
        let doc: PersistedProbeDoc = serde_json::from_str(&body).ok()?;
        if doc.version != PROBE_CACHE_SCHEMA_VERSION {
            return None;
        }
        Some(doc)
    }

    /// 仅当磁盘记录与期望硬件/模型指纹严格匹配时返回缓存记录。
    pub fn load_if_matches(
        expected_signature: &str,
        cache_path: &Path,
    ) -> Option<OcrGpuProbeCacheRecord> {
        if expected_signature.is_empty() {
            return None;
        }
        let doc = Self::read_doc(cache_path)?;
        if doc.signature != expected_signature {
            return None;
        }
        Some(OcrGpuProbeCacheRecord {
            signature: doc.signature,
            supports_batch_eval: doc.supports_batch_eval,
            prefer_cpu: doc.prefer_cpu,
            gpu_probe_ms: doc.gpu_probe_ms,
            cpu_probe_ms: doc.cpu_probe_ms,
            demotion_reason: doc.demotion_reason,
        })
    }

    /// 原子落盘探针缓存记录。
    pub fn save(record: &OcrGpuProbeCacheRecord, cache_path: &Path) -> bool {
        if record.signature.is_empty() {
            return false;
        }
        let doc = PersistedProbeDoc {
            version: PROBE_CACHE_SCHEMA_VERSION,
            signature: record.signature.clone(),
            supports_batch_eval: record.supports_batch_eval,
            prefer_cpu: record.prefer_cpu,
            gpu_probe_ms: record.gpu_probe_ms,
            cpu_probe_ms: record.cpu_probe_ms,
            demotion_reason: record.demotion_reason.clone(),
        };
        let Ok(body) = serde_json::to_string(&doc) else {
            return false;
        };
        atomic_write_str(cache_path, &body).is_ok()
    }

    /// 持久化慢 GPU 自动淘汰决定（`prefer_cpu = true`）。
    pub fn save_prefer_cpu_decision(
        signature: &str,
        gpu_probe_ms: i64,
        cpu_probe_ms: i64,
        demotion_reason: &str,
        cache_path: &Path,
    ) -> bool {
        if signature.is_empty() {
            return false;
        }
        let rec = OcrGpuProbeCacheRecord {
            signature: signature.to_string(),
            supports_batch_eval: false,
            prefer_cpu: true,
            gpu_probe_ms,
            cpu_probe_ms,
            demotion_reason: demotion_reason.to_string(),
        };
        Self::save(&rec, cache_path)
    }

    /// 宿主侧兜底：保留已有硬件指纹并将 `prefer_cpu` 置为 `true`。
    pub fn mark_existing_as_prefer_cpu(
        gpu_probe_ms: i64,
        demotion_reason: &str,
        cache_path: &Path,
    ) -> bool {
        let Some(doc) = Self::read_doc(cache_path) else {
            return false;
        };
        if doc.signature.is_empty() {
            return false;
        }
        Self::save_prefer_cpu_decision(
            &doc.signature,
            gpu_probe_ms,
            doc.cpu_probe_ms,
            demotion_reason,
            cache_path,
        )
    }

    /// 只读查询缓存是否已标记慢 GPU 自动淘汰。
    pub fn is_prefer_cpu_cached(cache_path: &Path) -> bool {
        Self::read_doc(cache_path)
            .map(|d| d.prefer_cpu)
            .unwrap_or(false)
    }

    /// 主动清除缓存（换卡、重探 GPU 或运行期黑名单清除时调用）。
    pub fn invalidate(cache_path: &Path) {
        let _ = fs::remove_file(cache_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_cache_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("t3k_ocr_probe_{tag}_{nanos}"))
            .join("ocr_gpu_probe_cache.json")
    }

    #[test]
    fn signature_changes_on_luid_driver_or_model_change() {
        let base = OcrGpuProbeSignatureInput {
            vendor_id: 0x10DE,
            device_id: 0x2684,
            luid_low: 0x1234,
            luid_high: 0,
            driver_version_quad: 0x001F_0000_000F_1234,
            dedicated_vram_bytes: 8 * 1024 * 1024 * 1024,
            engine_generation: "v6".into(),
            model_tier: "mobile".into(),
            det_file_bytes: 4_500_000,
            det_mtime_ticks: 100,
            rec_file_bytes: 12_000_000,
            rec_mtime_ticks: 200,
        };
        let sig1 = OcrProbeCache::build_signature(&base);
        let mut drv_up = base.clone();
        drv_up.driver_version_quad += 1;
        assert_ne!(sig1, OcrProbeCache::build_signature(&drv_up));

        let mut model_changed = base.clone();
        model_changed.rec_file_bytes += 1;
        assert_ne!(sig1, OcrProbeCache::build_signature(&model_changed));
    }

    #[test]
    fn roundtrip_save_match_demote_and_invalidate() {
        let path = temp_cache_path("rt");
        let sig = "v1|10DE:2684|0:1234|drv=1|vram=8|gen=v6|tier=mobile|det=1:1|rec=2:2";
        let rec = OcrGpuProbeCacheRecord {
            signature: sig.into(),
            supports_batch_eval: true,
            prefer_cpu: false,
            gpu_probe_ms: 420,
            cpu_probe_ms: 1100,
            demotion_reason: String::new(),
        };
        assert!(OcrProbeCache::save(&rec, &path));
        assert_eq!(OcrProbeCache::load_if_matches(sig, &path), Some(rec));
        assert!(OcrProbeCache::load_if_matches("wrong_sig", &path).is_none());
        assert!(!OcrProbeCache::is_prefer_cpu_cached(&path));

        assert!(OcrProbeCache::mark_existing_as_prefer_cpu(
            9200,
            "runtime_slow_gpu",
            &path
        ));
        assert!(OcrProbeCache::is_prefer_cpu_cached(&path));
        let reloaded = OcrProbeCache::load_if_matches(sig, &path).unwrap();
        assert!(reloaded.prefer_cpu);
        assert_eq!(reloaded.gpu_probe_ms, 9200);
        assert_eq!(reloaded.demotion_reason, "runtime_slow_gpu");

        OcrProbeCache::invalidate(&path);
        assert!(OcrProbeCache::load_if_matches(sig, &path).is_none());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
