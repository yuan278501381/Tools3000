//! 跨配置硬件分层自适应内存与 I/O 治理中枢 (`resource_profile.rs`, SSOT)。
//!
//! 1:1 移植并超越原正式版 `main:src/core/utils/SystemResourceProfile.h`：
//! - 物理内存分层：`Constrained` (`<= 10 GiB`, `"constrained"`) / `Balanced` (`10..28 GiB`, `"balanced"`) /
//!   `HighCapacity` (`>= 28 GiB`, `"high_capacity"`)；
//! - 显卡能力分层：`NoneOrSoftware` (`"software"`) / `Integrated` (`"integrated"`) / `Discrete` (`"discrete"`)；
//! - 存储介质分层：`Ssd` / `Hdd` / `Unknown`（直接复用 `fs_atomic::is_path_on_rotational_disk`）；
//! - 隔离沙箱测试支持：仅当 `TOOLS3000_RUNTIME_NS=Tools3000RustE2E` 时生效 `TOOLS3000_TEST_SIMULATE_RAM_GB=8|16|32`；
//! - P1 全生命期零 GPU DLL 门禁：`HostHardwareSnapshot::probe_base()` 与 `HostHardwareSnapshot::probe()`
//!   均走纯 `advapi32` 注册表探测物理显卡与显存，**严禁静态链接或运行期动态加载 `dxgi.dll`/`d3d11.dll`/`d2d1.dll`**。

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_isolation::HostOsSnapshot;

use crate::constants::WIN11_FIRST_BUILD;
use crate::fs_atomic::is_path_on_rotational_disk;

pub const GIB_BYTES: u64 = 1024 * 1024 * 1024;
pub const MIB_BYTES: u64 = 1024 * 1024;
pub const CONSTRAINED_MAX_BYTES: u64 = 10 * GIB_BYTES;
pub const HIGH_CAPACITY_MIN_BYTES: u64 = 28 * GIB_BYTES;
pub const DISCRETE_VRAM_THRESHOLD_BYTES: u64 = 1536 * MIB_BYTES; // 1.5 GiB

pub const OVERLAY_IDLE_RELEASE_CONSTRAINED_MS: u32 = 15_000;
pub const OVERLAY_IDLE_RELEASE_BALANCED_MS: u32 = 25_000;
pub const OVERLAY_IDLE_RELEASE_HIGH_CAPACITY_MS: u32 = 45_000;

pub const ENV_TEST_SIMULATE_RAM_GB: &str = "TOOLS3000_TEST_SIMULATE_RAM_GB";
pub const SANDBOX_RUNTIME_NS_E2E: &str = "Tools3000RustE2E";

/// 跨窗体与子进程固定内存治理阈值 (SSOT，1:1 对齐 `ResourceGovernanceConstants`)。
pub struct ResourceGovernanceConstants;

impl ResourceGovernanceConstants {
    pub const SETTINGS_IDLE_DESTROY_SSD_MIN: u32 = 3;
    pub const SETTINGS_IDLE_DESTROY_HDD_MIN: u32 = 45;
    pub const CLIPBOARD_SUSPEND_SEC: u32 = 25;
    pub const QUICKLOOK_SUSPEND_SEC: u32 = 15;
    pub const QUICKLOOK_IDLE_DESTROY_SEC: u32 = 90;
    pub const SEARCH_SUSPEND_SEC: u32 = 25;
    pub const TRAY_SUSPEND_SEC: u32 = 30;
    pub const OCR_WORKER_SOFT_TRIM_SEC: u32 = 90;
    pub const OCR_WORKER_AUTO_EXIT_CAP_SEC: u32 = 90;
    pub const DEEP_OCR_IDLE_UNLOAD_SEC: u32 = 120;
    pub const SEARCH_HISTORY_MAX_RECORDS: u32 = 1000;
    pub const CLIPBOARD_THUMB_MAX_EDGE_PX: u32 = 360;

    // GPUI 0.3 四级双模内存治理 SSOT 阈值（与 `gpui_host/src/memory_governor.rs` 1:1 对齐）
    pub const GPUI_POPUP_IDLE_DESTROY_SSD_SEC: u32 = 45;
    pub const GPUI_POPUP_IDLE_DESTROY_HDD_SEC: u32 = 120;
    pub const GPUI_SEARCH_IDLE_DESTROY_SSD_SEC: u32 = 180;
    pub const GPUI_SEARCH_IDLE_DESTROY_HDD_SEC: u32 = 600;
    pub const GPUI_QUICKLOOK_IDLE_DESTROY_SSD_SEC: u32 = 45;
    pub const GPUI_QUICKLOOK_IDLE_DESTROY_HDD_SEC: u32 = 120;
    pub const GPUI_IDLE_EXIT_SSD_CONSTRAINED_SEC: u32 = 45;
    pub const GPUI_IDLE_EXIT_SSD_BALANCED_SEC: u32 = 90;
    pub const GPUI_IDLE_EXIT_SSD_HIGH_CAPACITY_SEC: u32 = 180;
    pub const GPUI_IDLE_EXIT_HDD_SEC: u32 = 600;
}

/// 主机物理内存分层。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTier {
    /// `<= 10 GiB` (4GB / 8GB 设备)
    Constrained,
    /// `10 GiB < RAM < 28 GiB` (12GB / 16GB / 24GB 主力设备)
    #[default]
    Balanced,
    /// `>= 28 GiB` (32GB / 64GB / 128GB+ 高配设备)
    HighCapacity,
}

impl MemoryTier {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Constrained => "constrained",
            Self::Balanced => "balanced",
            Self::HighCapacity => "high_capacity",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "constrained" | "low" | "compact" => Self::Constrained,
            "high_capacity" | "highcapacity" | "high" | "workstation" => Self::HighCapacity,
            _ => Self::Balanced,
        }
    }
}

/// 显卡计算能力分层（用于 AI 修复等 DirectML 推理安全选路）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuAdapterClass {
    /// 虚拟机 / 无物理 GPU / WARP 软件光栅 / RDP
    #[serde(rename = "software")]
    NoneOrSoftware,
    /// 集成核显（共享内存，`< 1.5 GiB` 独立显存）
    #[default]
    Integrated,
    /// 独立显卡（`>= 1.5 GiB` 专用显存）
    Discrete,
}

impl GpuAdapterClass {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoneOrSoftware => "software",
            Self::Integrated => "integrated",
            Self::Discrete => "discrete",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "discrete" | "dedicated" => Self::Discrete,
            "software" | "none_or_software" | "warp" | "cpu" => Self::NoneOrSoftware,
            _ => Self::Integrated,
        }
    }
}

/// 存储介质类别。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageMediaKind {
    #[default]
    Ssd,
    Hdd,
    Unknown,
}

impl StorageMediaKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ssd => "ssd",
            Self::Hdd => "hdd",
            Self::Unknown => "unknown",
        }
    }
}

/// 读盘型原生轻量弹窗错峰预热档位。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskAwarePrewarmMode {
    None,
    OsCachePrefetchOnly,
    #[default]
    PrefetchAndWarmRuntime,
}

impl DiskAwarePrewarmMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::OsCachePrefetchOnly => "os_cache_prefetch",
            Self::PrefetchAndWarmRuntime => "prefetch_and_warm_runtime",
        }
    }
}

/// 读盘型原生轻量弹窗（剪贴板 / 搜索等）分级治理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskAwarePopupPolicy {
    pub memory_tier: MemoryTier,
    pub prewarm_mode: DiskAwarePrewarmMode,
    pub effective_rotational_storage: bool,
    pub is_win10_legacy_chrome: bool,
    pub use_background_io_for_prefetch: bool,
    pub prewarm_delay_ms: u32,
    pub preview_trim_idle_ms: u32,
    pub thumb_trim_idle_ms: u32,
    pub max_thumb_entries: u32,
    pub keep_hot_thumbs_on_trim: u32,
    pub window_purge_idle_ms: u32,
    pub trim_working_set_on_purge: bool,
    pub app_meta_batch_limit: u32,
}

/// AI 智能消除 (MI-GAN 512) 推理硬件执行计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InpaintExecutionPlan {
    pub use_directml_gpu: bool,
    pub max_infer_side: u32,
    pub idle_unload_timeout_ms: u64,
}

impl Default for InpaintExecutionPlan {
    fn default() -> Self {
        Self {
            use_directml_gpu: false,
            max_infer_side: 256,
            idle_unload_timeout_ms: 90_000,
        }
    }
}

/// 主机硬件环境只读快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostHardwareSnapshot {
    pub total_phys_memory_bytes: u64,
    pub os_build_number: u32,
    pub system_drive_rotational: bool,
    pub storage_media: StorageMediaKind,
    pub is_remote_session: bool,
    pub gpu_class: GpuAdapterClass,
    pub best_dedicated_vram_bytes: u64,
    pub simulated_ram_override_gb: Option<u64>,
}

impl Default for HostHardwareSnapshot {
    fn default() -> Self {
        Self {
            total_phys_memory_bytes: 16 * GIB_BYTES,
            os_build_number: WIN11_FIRST_BUILD,
            system_drive_rotational: false,
            storage_media: StorageMediaKind::Ssd,
            is_remote_session: false,
            gpu_class: GpuAdapterClass::Integrated,
            best_dedicated_vram_bytes: 0,
            simulated_ram_override_gb: None,
        }
    }
}

impl HostHardwareSnapshot {
    /// 探测当前主机基础硬件画像（**0 GPU DLL 加载**，安全用于 P1 冷启动）。
    pub fn probe_base() -> Self {
        let raw_phys = query_physical_memory_bytes();
        let (total_phys_memory_bytes, simulated_ram_override_gb) =
            apply_sandbox_ram_simulation_with_lookup(raw_phys, |k| std::env::var(k).ok());
        let os = HostOsSnapshot::probe_current();
        let os_build_number = if os.build > 0 {
            if os.is_server && os.build >= WIN11_FIRST_BUILD {
                19_045
            } else {
                os.build
            }
        } else {
            WIN11_FIRST_BUILD
        };
        let is_remote_session = query_is_remote_session();
        let system_drive_rotational = query_system_drive_rotational();
        let storage_media = if system_drive_rotational {
            StorageMediaKind::Hdd
        } else {
            StorageMediaKind::Ssd
        };

        Self {
            total_phys_memory_bytes,
            os_build_number,
            system_drive_rotational,
            storage_media,
            is_remote_session,
            gpu_class: GpuAdapterClass::Integrated,
            best_dedicated_vram_bytes: 0,
            simulated_ram_override_gb,
        }
    }

    /// 完整探测主机硬件画像（含动态 `LoadLibraryExW("dxgi.dll")` 探测物理显卡与专用显存）。
    ///
    /// 严禁在 P1 `Tools3000.exe` 冷启动路径调用；仅在设置性能页、`capture.getInpaintModelStatus`
    /// 或 P3 合成器初始化时按需调用。
    pub fn probe() -> Self {
        let mut snap = Self::probe_base();
        let (gpu_class, vram) = probe_best_gpu_adapter_dynamic();
        snap.gpu_class = gpu_class;
        snap.best_dedicated_vram_bytes = vram;
        snap
    }

    #[inline]
    pub const fn memory_tier(&self) -> MemoryTier {
        classify_memory_tier(self.total_phys_memory_bytes)
    }
}

/// 跨模块统一自适应资源预算 (`AdaptiveResourceBudgets`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveResourceBudgets {
    pub memory_tier: MemoryTier,
    pub default_gpui_memory_policy_id: String,

    // 1. 桌面贴图热像素池与 OCR 预热治理
    pub pin_hot_pixel_budget_bytes: u64,
    pub pin_hot_pixel_budget_mb: u64,
    pub pin_warm_compress_idle_ms: u64,
    pub pin_auto_warmup_max_pixels: u64,
    pub pin_auto_warmup_max_active_pins: usize,

    // 2. 截图历史内存预算
    pub capture_history_max_memory_bytes: u64,
    pub capture_history_max_memory_mb: u64,

    // 3. 智能消除临时 LRU 缓存预算 & 硬件推理计划
    pub inpaint_cache_max_bytes: u64,
    pub inpaint_cache_max_entries: usize,
    pub inpaint_plan: InpaintExecutionPlan,
    pub inpaint_use_directml_gpu: bool,
    pub inpaint_max_infer_side: u32,

    // 4. OCR 独立子进程闲置退场周期
    pub ocr_worker_idle_exit_sec: i32,

    // 5. 静默工作集水位守卫
    pub idle_trim_cooldown_ms: u64,
    pub idle_private_ws_watermark_bytes: u64,
    pub idle_private_ws_watermark_mb: u64,
    pub idle_total_ws_watermark_bytes: u64,
    pub idle_com_unload_grace_ms: u32,
    pub hdd_pagefile_guard_active: bool,

    // 6. 原生 GPUI 宿主与 D3D11/DComp 浮层分级生命周期预算
    pub search_idle_destroy_ms: u32,
    pub tray_idle_destroy_ms: u32,
    pub clipboard_idle_destroy_ms: u32,
    pub clipboard_idle_destroy_min: u32,
    pub overlay_compositor_idle_release_ms: u32,
    pub stats_save_interval_ms: u32,
    pub reduced_gpu_effects: bool,

    // 7. GPUI 四级双模显式秒级阈值
    pub gpui_idle_exit_ssd_sec: u32,
    pub gpui_idle_exit_hdd_sec: u32,
    pub gpui_popup_idle_destroy_ssd_sec: u32,
    pub gpui_popup_idle_destroy_hdd_sec: u32,
    pub gpui_search_idle_destroy_ssd_sec: u32,
    pub gpui_search_idle_destroy_hdd_sec: u32,
    pub gpui_quicklook_idle_destroy_ssd_sec: u32,
    pub gpui_quicklook_idle_destroy_hdd_sec: u32,
}

impl AdaptiveResourceBudgets {
    pub fn from_hardware(hw: &HostHardwareSnapshot, app_data_on_hdd: bool) -> Self {
        compute_adaptive_resource_budgets_with_app_data(hw, app_data_on_hdd)
    }
}

impl Default for AdaptiveResourceBudgets {
    fn default() -> Self {
        Self::from_hardware(&HostHardwareSnapshot::default(), false)
    }
}

/// 面向跨进程共享与设置页看板的完整资源治理快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceProfileSnapshot {
    pub hardware: HostHardwareSnapshot,
    pub budgets: AdaptiveResourceBudgets,
    pub app_data_on_hdd: bool,
    pub total_memory_gb: u32,
    pub dedicated_vram_mb: u32,
    pub settings_idle_destroy_min: u32,
    pub gpui_idle_exit_ssd_sec: u32,
    pub hdd_pagefile_guard_active: bool,
}

impl Default for ResourceProfileSnapshot {
    fn default() -> Self {
        build_resource_profile_snapshot(&HostHardwareSnapshot::default(), false)
    }
}

impl ResourceProfileSnapshot {
    pub fn from_hardware(hw: &HostHardwareSnapshot, app_data_on_hdd: bool) -> Self {
        build_resource_profile_snapshot(hw, app_data_on_hdd)
    }

    /// 零 GPU DLL 基础探测并绑定指定 `data_dir` 的 HDD 状态（安全用于 P1 组合根冷启动）。
    pub fn probe_base_for_data_dir(data_dir: &Path) -> Self {
        let hw = HostHardwareSnapshot::probe_base();
        let app_data_on_hdd = if data_dir.as_os_str().is_empty() {
            hw.system_drive_rotational
        } else {
            is_path_on_rotational_disk(data_dir)
        };
        build_resource_profile_snapshot(&hw, app_data_on_hdd)
    }

    /// 完整探测（含动态 `dxgi.dll` 显卡分级）并绑定指定 `data_dir`。
    pub fn probe_full_for_data_dir(data_dir: &Path) -> Self {
        let hw = HostHardwareSnapshot::probe();
        let app_data_on_hdd = if data_dir.as_os_str().is_empty() {
            hw.system_drive_rotational
        } else {
            is_path_on_rotational_disk(data_dir)
        };
        build_resource_profile_snapshot(&hw, app_data_on_hdd)
    }

    /// 序列化为与 `perf.getResourceProfile` 及跨进程 `system:resourceProfile` 1:1 对齐的完整 JSON。
    pub fn to_ipc_payload(
        &self,
        active_gpui_policy: Option<&str>,
        ocr_idle_minutes: Option<i32>,
        ocr_compute_backend: Option<&str>,
    ) -> Value {
        let b = &self.budgets;
        let hw = &self.hardware;
        let is_win11 = hw.os_build_number >= WIN11_FIRST_BUILD;
        let max_mp = ((b.pin_auto_warmup_max_pixels / 100_000) as f64) / 10.0;

        let active_policy = active_gpui_policy
            .map(str::trim)
            .filter(|s| matches!(*s, "auto_exit" | "warm_standby"))
            .unwrap_or(&b.default_gpui_memory_policy_id);

        let raw_ocr_min = ocr_idle_minutes.unwrap_or(-1);
        let norm_ocr_min = if raw_ocr_min < 0 {
            -1
        } else {
            raw_ocr_min.min(1440)
        };
        let eff_ocr_idle_sec = if norm_ocr_min == 0 {
            0
        } else if norm_ocr_min > 0 {
            norm_ocr_min * 60
        } else {
            resolve_policy_adjusted_ocr_worker_idle_seconds(
                b.ocr_worker_idle_exit_sec,
                active_policy,
            )
        };

        let norm_ocr_backend = match ocr_compute_backend
            .unwrap_or("auto")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "gpu" => "gpu",
            "cpu" => "cpu",
            _ => "auto",
        };

        let hardware = json!({
            "memoryTier": b.memory_tier.as_str(),
            "totalMemoryGB": self.total_memory_gb,
            "storageType": hw.storage_media.as_str(),
            "appDataOnHdd": self.app_data_on_hdd,
            "osGeneration": if is_win11 { "win11" } else { "win10" },
            "osBuildNumber": hw.os_build_number,
            "isRemoteSession": hw.is_remote_session,
            "gpuClass": hw.gpu_class.as_str(),
            "dedicatedVramMB": self.dedicated_vram_mb,
            "reducedGpuEffects": b.reduced_gpu_effects,
        });

        let mut budgets = serde_json::Map::new();
        budgets.insert("defaultGpuiMemoryPolicy".into(), json!(b.default_gpui_memory_policy_id));
        budgets.insert("pinHotPixelBudgetMB".into(), json!(b.pin_hot_pixel_budget_mb));
        budgets.insert("pinWarmCompressIdleSec".into(), json!(b.pin_warm_compress_idle_ms / 1000));
        budgets.insert("pinAutoWarmupMaxMP".into(), json!(max_mp));
        budgets.insert("pinAutoWarmupMaxActivePins".into(), json!(b.pin_auto_warmup_max_active_pins));
        budgets.insert("captureHistoryMaxMemoryMB".into(), json!(b.capture_history_max_memory_mb));
        budgets.insert("inpaintCacheMaxMB".into(), json!(b.inpaint_cache_max_bytes / MIB_BYTES));
        budgets.insert("inpaintUseDirectMlGpu".into(), json!(b.inpaint_use_directml_gpu));
        budgets.insert("inpaintMaxInferSide".into(), json!(b.inpaint_max_infer_side));
        budgets.insert("inpaintIdleUnloadSec".into(), json!(b.inpaint_plan.idle_unload_timeout_ms / 1000));
        budgets.insert("ocrWorkerSoftTrimSec".into(), json!(ResourceGovernanceConstants::OCR_WORKER_SOFT_TRIM_SEC));
        budgets.insert("ocrWorkerIdleExitSec".into(), json!(eff_ocr_idle_sec));
        budgets.insert("ocrWorkerIdleMinutes".into(), json!(norm_ocr_min));
        budgets.insert("ocrComputeBackend".into(), json!(norm_ocr_backend));
        budgets.insert("deepOcrIdleUnloadSec".into(), json!(ResourceGovernanceConstants::DEEP_OCR_IDLE_UNLOAD_SEC));
        budgets.insert("settingsIdleDestroyMin".into(), json!(self.settings_idle_destroy_min));
        budgets.insert("settingsIdleDestroySsdMin".into(), json!(ResourceGovernanceConstants::SETTINGS_IDLE_DESTROY_SSD_MIN));
        budgets.insert("settingsIdleDestroyHddMin".into(), json!(ResourceGovernanceConstants::SETTINGS_IDLE_DESTROY_HDD_MIN));
        budgets.insert("clipboardSuspendSec".into(), json!(ResourceGovernanceConstants::CLIPBOARD_SUSPEND_SEC));
        budgets.insert("clipboardIdleDestroyMin".into(), json!(b.clipboard_idle_destroy_min));
        budgets.insert("clipboardThumbMaxEdgePx".into(), json!(ResourceGovernanceConstants::CLIPBOARD_THUMB_MAX_EDGE_PX));
        budgets.insert("quickLookSuspendSec".into(), json!(ResourceGovernanceConstants::QUICKLOOK_SUSPEND_SEC));
        budgets.insert("quickLookIdleDestroySec".into(), json!(ResourceGovernanceConstants::QUICKLOOK_IDLE_DESTROY_SEC));
        budgets.insert("searchSuspendSec".into(), json!(ResourceGovernanceConstants::SEARCH_SUSPEND_SEC));
        budgets.insert("searchIdleDestroyMin".into(), json!(b.search_idle_destroy_ms / 60_000));
        budgets.insert("searchHistoryMaxRecords".into(), json!(ResourceGovernanceConstants::SEARCH_HISTORY_MAX_RECORDS));
        budgets.insert("traySuspendSec".into(), json!(ResourceGovernanceConstants::TRAY_SUSPEND_SEC));
        budgets.insert("trayIdleDestroyMin".into(), json!(b.tray_idle_destroy_ms / 60_000));
        budgets.insert("overlayCompositorIdleReleaseMs".into(), json!(b.overlay_compositor_idle_release_ms));
        budgets.insert("overlayCompositorIdleReleaseSec".into(), json!(b.overlay_compositor_idle_release_ms / 1000));
        budgets.insert("idleTrimCooldownSec".into(), json!(b.idle_trim_cooldown_ms / 1000));
        budgets.insert("idlePrivateWsWatermarkMB".into(), json!(b.idle_private_ws_watermark_mb));
        budgets.insert("idleTotalWsWatermarkMB".into(), json!(b.idle_total_ws_watermark_bytes / MIB_BYTES));
        budgets.insert("statsSaveIntervalSec".into(), json!(b.stats_save_interval_ms / 1000));
        budgets.insert("hddPagefileGuardActive".into(), json!(self.hdd_pagefile_guard_active));
        budgets.insert("gpuiMemoryPolicy".into(), json!(active_policy));
        budgets.insert("gpuiIdleExitSsdSec".into(), json!(b.gpui_idle_exit_ssd_sec));
        budgets.insert("gpuiIdleExitHddSec".into(), json!(b.gpui_idle_exit_hdd_sec));
        budgets.insert("gpuiPopupIdleDestroySsdSec".into(), json!(b.gpui_popup_idle_destroy_ssd_sec));
        budgets.insert("gpuiPopupIdleDestroyHddSec".into(), json!(b.gpui_popup_idle_destroy_hdd_sec));
        budgets.insert("gpuiSearchIdleDestroySsdSec".into(), json!(b.gpui_search_idle_destroy_ssd_sec));
        budgets.insert("gpuiSearchIdleDestroyHddSec".into(), json!(b.gpui_search_idle_destroy_hdd_sec));
        budgets.insert("gpuiQuickLookIdleDestroySsdSec".into(), json!(b.gpui_quicklook_idle_destroy_ssd_sec));
        budgets.insert("gpuiQuickLookIdleDestroyHddSec".into(), json!(b.gpui_quicklook_idle_destroy_hdd_sec));

        json!({
            "hardware": hardware,
            "budgets": Value::Object(budgets),
        })
    }

    /// 从跨进程 `system:resourceProfile` JSON 载荷还原 `ResourceProfileSnapshot`。
    pub fn from_ipc_payload(payload: &Value) -> Option<Self> {
        let hw_obj = payload.get("hardware")?.as_object()?;
        let mem_tier_str = hw_obj
            .get("memoryTier")
            .and_then(Value::as_str)
            .unwrap_or("balanced");
        let total_gb = hw_obj
            .get("totalMemoryGB")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| match MemoryTier::parse(mem_tier_str) {
                MemoryTier::Constrained => 8,
                MemoryTier::Balanced => 16,
                MemoryTier::HighCapacity => 32,
            });
        let storage_str = hw_obj
            .get("storageType")
            .and_then(Value::as_str)
            .unwrap_or("ssd");
        let system_drive_rotational = storage_str.eq_ignore_ascii_case("hdd");
        let app_data_on_hdd = hw_obj
            .get("appDataOnHdd")
            .and_then(Value::as_bool)
            .unwrap_or(system_drive_rotational);
        let os_build_number = hw_obj
            .get("osBuildNumber")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| {
                if hw_obj
                    .get("osGeneration")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case("win10"))
                {
                    19_045
                } else {
                    WIN11_FIRST_BUILD
                }
            });
        let is_remote_session = hw_obj
            .get("isRemoteSession")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let gpu_class = hw_obj
            .get("gpuClass")
            .and_then(Value::as_str)
            .map(GpuAdapterClass::parse)
            .unwrap_or(GpuAdapterClass::Integrated);
        let dedicated_vram_mb = hw_obj
            .get("dedicatedVramMB")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let hw = HostHardwareSnapshot {
            total_phys_memory_bytes: total_gb.saturating_mul(GIB_BYTES),
            os_build_number,
            system_drive_rotational,
            storage_media: if system_drive_rotational {
                StorageMediaKind::Hdd
            } else {
                StorageMediaKind::Ssd
            },
            is_remote_session,
            gpu_class,
            best_dedicated_vram_bytes: dedicated_vram_mb.saturating_mul(MIB_BYTES),
            simulated_ram_override_gb: None,
        };
        let mut snap = build_resource_profile_snapshot(&hw, app_data_on_hdd);
        if let Some(b_obj) = payload.get("budgets").and_then(Value::as_object) {
            if let Some(ms) = b_obj
                .get("overlayCompositorIdleReleaseMs")
                .and_then(Value::as_u64)
                .filter(|&v| v > 0)
            {
                snap.budgets.overlay_compositor_idle_release_ms = ms as u32;
            } else if let Some(sec) = b_obj
                .get("overlayCompositorIdleReleaseSec")
                .and_then(Value::as_u64)
                .filter(|&v| v > 0)
            {
                snap.budgets.overlay_compositor_idle_release_ms = (sec as u32) * 1000;
            }
            if let Some(hdd_guard) = b_obj.get("hddPagefileGuardActive").and_then(Value::as_bool) {
                snap.budgets.hdd_pagefile_guard_active = hdd_guard;
                snap.hdd_pagefile_guard_active = hdd_guard;
            }
        }
        Some(snap)
    }
}

/// 纯函数：根据物理内存总字节数划分内存等级 (`<=10GiB` / `10..28GiB` / `>=28GiB`)。
#[inline]
pub const fn classify_memory_tier(total_phys_bytes: u64) -> MemoryTier {
    if total_phys_bytes == 0 {
        return MemoryTier::Balanced;
    }
    if total_phys_bytes <= CONSTRAINED_MAX_BYTES {
        MemoryTier::Constrained
    } else if total_phys_bytes >= HIGH_CAPACITY_MIN_BYTES {
        MemoryTier::HighCapacity
    } else {
        MemoryTier::Balanced
    }
}

/// 纯函数：按内存等级返回 Overlay GPU 合成器完全释放延时（`15s / 25s / 45s`）。
#[inline]
pub const fn overlay_compositor_idle_release_ms(tier: MemoryTier) -> u32 {
    match tier {
        MemoryTier::Constrained => OVERLAY_IDLE_RELEASE_CONSTRAINED_MS,
        MemoryTier::Balanced => OVERLAY_IDLE_RELEASE_BALANCED_MS,
        MemoryTier::HighCapacity => OVERLAY_IDLE_RELEASE_HIGH_CAPACITY_MS,
    }
}

/// 纯函数：按主机内存分档返回默认 GPUI 内存治理策略 ID（`<=10GB`: `"auto_exit"`，`>10GB`: `"warm_standby"`）。
#[inline]
pub const fn default_gpui_memory_policy_id(tier: MemoryTier) -> &'static str {
    match tier {
        MemoryTier::Constrained => "auto_exit",
        MemoryTier::Balanced | MemoryTier::HighCapacity => "warm_standby",
    }
}

/// 归一化前端/配置文件中的 `gpuiMemoryPolicy` 策略名（兼容旧版 `"balanced"` 自动迁移至档位默认）。
pub fn normalize_gpui_memory_policy_id(raw: &str, tier: MemoryTier) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto_exit" | "exit" | "zero" => "auto_exit",
        "warm_standby" | "standby" | "resident" => "warm_standby",
        _ => default_gpui_memory_policy_id(tier),
    }
}

/// 联动用户「内存策略 (`gpuiMemoryPolicy`)」收敛 OCR Worker 退场超时 (SSOT)。
#[inline]
pub fn resolve_policy_adjusted_ocr_worker_idle_seconds(
    hardware_base_idle_sec: i32,
    memory_policy_id: &str,
) -> i32 {
    let safe_base = hardware_base_idle_sec.max(1);
    let cap = ResourceGovernanceConstants::OCR_WORKER_AUTO_EXIT_CAP_SEC as i32;
    if memory_policy_id == "auto_exit" {
        safe_base.min(cap)
    } else {
        safe_base
    }
}

/// 纯函数：计算 MI-GAN 512 AI 修复推理的硬件安全路由。
pub const fn resolve_inpaint_execution_plan(hw: &HostHardwareSnapshot) -> InpaintExecutionPlan {
    let tier = classify_memory_tier(hw.total_phys_memory_bytes);
    let is_win11 = hw.os_build_number >= WIN11_FIRST_BUILD;

    let mut base_unload_ms = match tier {
        MemoryTier::Constrained => 45_000,
        MemoryTier::Balanced => 90_000,
        MemoryTier::HighCapacity => 150_000,
    };
    if hw.system_drive_rotational {
        base_unload_ms += 30_000;
    }

    if hw.is_remote_session || matches!(hw.gpu_class, GpuAdapterClass::NoneOrSoftware) {
        return InpaintExecutionPlan {
            use_directml_gpu: false,
            max_infer_side: 256,
            idle_unload_timeout_ms: base_unload_ms,
        };
    }

    if matches!(hw.gpu_class, GpuAdapterClass::Discrete) {
        return InpaintExecutionPlan {
            use_directml_gpu: true,
            max_infer_side: if matches!(tier, MemoryTier::Constrained) {
                384
            } else {
                512
            },
            idle_unload_timeout_ms: base_unload_ms,
        };
    }

    // Integrated GPU
    if !is_win11 || matches!(tier, MemoryTier::Constrained) {
        return InpaintExecutionPlan {
            use_directml_gpu: false,
            max_infer_side: 256,
            idle_unload_timeout_ms: base_unload_ms,
        };
    }

    let igpu_unload = match (tier, hw.system_drive_rotational) {
        (MemoryTier::Balanced, true) => 90_000,
        (MemoryTier::Balanced, false) => 60_000,
        (_, true) => 120_000,
        (_, false) => 90_000,
    };
    InpaintExecutionPlan {
        use_directml_gpu: true,
        max_infer_side: 384,
        idle_unload_timeout_ms: igpu_unload,
    }
}

/// 纯函数：求解读盘型原生轻量弹窗分级治理策略。
pub const fn resolve_disk_aware_popup_policy(
    hw: &HostHardwareSnapshot,
    exe_drive_rotational: bool,
    data_drive_rotational: bool,
) -> DiskAwarePopupPolicy {
    let tier = classify_memory_tier(hw.total_phys_memory_bytes);
    let on_hdd = hw.system_drive_rotational || exe_drive_rotational || data_drive_rotational;
    let is_win10 = hw.os_build_number < WIN11_FIRST_BUILD;
    let prewarm_delay_ms = if on_hdd { 30_000 } else { 12_000 };

    if on_hdd {
        let prewarm_mode = if matches!(tier, MemoryTier::Constrained) {
            DiskAwarePrewarmMode::OsCachePrefetchOnly
        } else {
            DiskAwarePrewarmMode::PrefetchAndWarmRuntime
        };
        let thumb_trim_idle_ms = if matches!(tier, MemoryTier::HighCapacity) {
            1_800_000
        } else {
            1_200_000
        };
        let max_thumb_entries = match tier {
            MemoryTier::Constrained => 36,
            MemoryTier::Balanced => 72,
            MemoryTier::HighCapacity => 96,
        };
        let keep_hot_thumbs_on_trim = match tier {
            MemoryTier::Constrained => 16,
            MemoryTier::Balanced => 24,
            MemoryTier::HighCapacity => 32,
        };
        return DiskAwarePopupPolicy {
            memory_tier: tier,
            prewarm_mode,
            effective_rotational_storage: true,
            is_win10_legacy_chrome: is_win10,
            use_background_io_for_prefetch: true,
            prewarm_delay_ms,
            preview_trim_idle_ms: 45_000,
            thumb_trim_idle_ms,
            max_thumb_entries,
            keep_hot_thumbs_on_trim,
            window_purge_idle_ms: 0,
            trim_working_set_on_purge: false,
            app_meta_batch_limit: 8,
        };
    }

    match tier {
        MemoryTier::Constrained => DiskAwarePopupPolicy {
            memory_tier: tier,
            prewarm_mode: DiskAwarePrewarmMode::None,
            effective_rotational_storage: false,
            is_win10_legacy_chrome: is_win10,
            use_background_io_for_prefetch: true,
            prewarm_delay_ms,
            preview_trim_idle_ms: 15_000,
            thumb_trim_idle_ms: 180_000,
            max_thumb_entries: 32,
            keep_hot_thumbs_on_trim: 0,
            window_purge_idle_ms: 300_000,
            trim_working_set_on_purge: true,
            app_meta_batch_limit: 16,
        },
        MemoryTier::HighCapacity => DiskAwarePopupPolicy {
            memory_tier: tier,
            prewarm_mode: if hw.is_remote_session {
                DiskAwarePrewarmMode::OsCachePrefetchOnly
            } else {
                DiskAwarePrewarmMode::PrefetchAndWarmRuntime
            },
            effective_rotational_storage: false,
            is_win10_legacy_chrome: is_win10,
            use_background_io_for_prefetch: true,
            prewarm_delay_ms,
            preview_trim_idle_ms: 30_000,
            thumb_trim_idle_ms: 900_000,
            max_thumb_entries: 96,
            keep_hot_thumbs_on_trim: 24,
            window_purge_idle_ms: 1_800_000,
            trim_working_set_on_purge: true,
            app_meta_batch_limit: 24,
        },
        MemoryTier::Balanced => DiskAwarePopupPolicy {
            memory_tier: tier,
            prewarm_mode: if hw.is_remote_session {
                DiskAwarePrewarmMode::OsCachePrefetchOnly
            } else {
                DiskAwarePrewarmMode::PrefetchAndWarmRuntime
            },
            effective_rotational_storage: false,
            is_win10_legacy_chrome: is_win10,
            use_background_io_for_prefetch: true,
            prewarm_delay_ms,
            preview_trim_idle_ms: 25_000,
            thumb_trim_idle_ms: 600_000,
            max_thumb_entries: 72,
            keep_hot_thumbs_on_trim: 16,
            window_purge_idle_ms: 1_200_000,
            trim_working_set_on_purge: true,
            app_meta_batch_limit: 24,
        },
    }
}

/// 纯函数：计算自适应资源治理预算。
pub fn compute_adaptive_resource_budgets(hw: &HostHardwareSnapshot) -> AdaptiveResourceBudgets {
    compute_adaptive_resource_budgets_with_app_data(hw, hw.system_drive_rotational)
}

fn compute_adaptive_resource_budgets_with_app_data(
    hw: &HostHardwareSnapshot,
    app_data_on_hdd: bool,
) -> AdaptiveResourceBudgets {
    let tier = classify_memory_tier(hw.total_phys_memory_bytes);
    let is_win11 = hw.os_build_number >= WIN11_FIRST_BUILD;
    let inpaint_plan = resolve_inpaint_execution_plan(hw);
    let reduced_gpu_effects =
        hw.is_remote_session || matches!(hw.gpu_class, GpuAdapterClass::NoneOrSoftware) || !is_win11;
    let overlay_ms = overlay_compositor_idle_release_ms(tier);
    let default_policy = default_gpui_memory_policy_id(tier).to_string();

    let (
        pin_hot_bytes,
        pin_warm_idle_ms,
        pin_max_px,
        pin_max_active,
        cap_hist_bytes,
        inpaint_cache_bytes,
        inpaint_cache_entries,
        ocr_idle_sec,
        mut idle_trim_cooldown_ms,
        mut idle_priv_ws,
        mut idle_tot_ws,
        mut search_destroy_ms,
        mut tray_destroy_ms,
        mut clip_destroy_ms,
        gpui_idle_exit_ssd_sec,
    ) = match tier {
        MemoryTier::Constrained => (
            96 * MIB_BYTES,
            15_000u64,
            2_100_000u64,
            3usize,
            16 * MIB_BYTES,
            8 * MIB_BYTES,
            12usize,
            60i32,
            45_000u64,
            10 * MIB_BYTES,
            18 * MIB_BYTES,
            300_000u32,
            120_000u32,
            180_000u32,
            ResourceGovernanceConstants::GPUI_IDLE_EXIT_SSD_CONSTRAINED_SEC,
        ),
        MemoryTier::HighCapacity => (
            384 * MIB_BYTES,
            45_000u64,
            4_500_000u64,
            8usize,
            48 * MIB_BYTES,
            36 * MIB_BYTES,
            48usize,
            if hw.is_remote_session { 60 } else { 300 },
            90_000u64,
            18 * MIB_BYTES,
            30 * MIB_BYTES,
            1_200_000u32,
            300_000u32,
            600_000u32,
            ResourceGovernanceConstants::GPUI_IDLE_EXIT_SSD_HIGH_CAPACITY_SEC,
        ),
        MemoryTier::Balanced => (
            224 * MIB_BYTES,
            30_000u64,
            3_800_000u64,
            6usize,
            32 * MIB_BYTES,
            20 * MIB_BYTES,
            24usize,
            if hw.is_remote_session { 60 } else { 300 },
            60_000u64,
            14 * MIB_BYTES,
            24 * MIB_BYTES,
            600_000u32,
            180_000u32,
            300_000u32,
            ResourceGovernanceConstants::GPUI_IDLE_EXIT_SSD_BALANCED_SEC,
        ),
    };

    let stats_save_interval_ms = if hw.system_drive_rotational {
        if idle_trim_cooldown_ms < 120_000 {
            idle_trim_cooldown_ms = 120_000;
        }
        idle_priv_ws += 4 * MIB_BYTES;
        idle_tot_ws += 6 * MIB_BYTES;
        search_destroy_ms += 600_000;
        tray_destroy_ms += 180_000;
        clip_destroy_ms += 300_000;
        300_000
    } else {
        180_000
    };

    AdaptiveResourceBudgets {
        memory_tier: tier,
        default_gpui_memory_policy_id: default_policy,
        pin_hot_pixel_budget_bytes: pin_hot_bytes,
        pin_hot_pixel_budget_mb: pin_hot_bytes / MIB_BYTES,
        pin_warm_compress_idle_ms: pin_warm_idle_ms,
        pin_auto_warmup_max_pixels: pin_max_px,
        pin_auto_warmup_max_active_pins: pin_max_active,
        capture_history_max_memory_bytes: cap_hist_bytes,
        capture_history_max_memory_mb: cap_hist_bytes / MIB_BYTES,
        inpaint_cache_max_bytes: inpaint_cache_bytes,
        inpaint_cache_max_entries: inpaint_cache_entries,
        inpaint_plan,
        inpaint_use_directml_gpu: inpaint_plan.use_directml_gpu,
        inpaint_max_infer_side: inpaint_plan.max_infer_side,
        ocr_worker_idle_exit_sec: ocr_idle_sec,
        idle_trim_cooldown_ms,
        idle_private_ws_watermark_bytes: idle_priv_ws,
        idle_private_ws_watermark_mb: idle_priv_ws / MIB_BYTES,
        idle_total_ws_watermark_bytes: idle_tot_ws,
        idle_com_unload_grace_ms: if is_win11 { 10_000 } else { 15_000 },
        hdd_pagefile_guard_active: hw.system_drive_rotational || app_data_on_hdd,
        search_idle_destroy_ms: search_destroy_ms,
        tray_idle_destroy_ms: tray_destroy_ms,
        clipboard_idle_destroy_ms: clip_destroy_ms,
        clipboard_idle_destroy_min: clip_destroy_ms / 60_000,
        overlay_compositor_idle_release_ms: overlay_ms,
        stats_save_interval_ms,
        reduced_gpu_effects,
        gpui_idle_exit_ssd_sec,
        gpui_idle_exit_hdd_sec: ResourceGovernanceConstants::GPUI_IDLE_EXIT_HDD_SEC,
        gpui_popup_idle_destroy_ssd_sec:
            ResourceGovernanceConstants::GPUI_POPUP_IDLE_DESTROY_SSD_SEC,
        gpui_popup_idle_destroy_hdd_sec:
            ResourceGovernanceConstants::GPUI_POPUP_IDLE_DESTROY_HDD_SEC,
        gpui_search_idle_destroy_ssd_sec:
            ResourceGovernanceConstants::GPUI_SEARCH_IDLE_DESTROY_SSD_SEC,
        gpui_search_idle_destroy_hdd_sec:
            ResourceGovernanceConstants::GPUI_SEARCH_IDLE_DESTROY_HDD_SEC,
        gpui_quicklook_idle_destroy_ssd_sec:
            ResourceGovernanceConstants::GPUI_QUICKLOOK_IDLE_DESTROY_SSD_SEC,
        gpui_quicklook_idle_destroy_hdd_sec:
            ResourceGovernanceConstants::GPUI_QUICKLOOK_IDLE_DESTROY_HDD_SEC,
    }
}

/// 纯函数：构造 `ResourceProfileSnapshot`。
pub fn build_resource_profile_snapshot(
    hw: &HostHardwareSnapshot,
    app_data_on_hdd: bool,
) -> ResourceProfileSnapshot {
    let budgets = AdaptiveResourceBudgets::from_hardware(hw, app_data_on_hdd);
    let total_memory_gb = ((hw.total_phys_memory_bytes + (GIB_BYTES / 2)) / GIB_BYTES) as u32;
    let dedicated_vram_mb = (hw.best_dedicated_vram_bytes / MIB_BYTES) as u32;
    let settings_idle_destroy_min = if app_data_on_hdd {
        ResourceGovernanceConstants::SETTINGS_IDLE_DESTROY_HDD_MIN
    } else {
        ResourceGovernanceConstants::SETTINGS_IDLE_DESTROY_SSD_MIN
    };
    let gpui_idle_exit_ssd_sec = budgets.gpui_idle_exit_ssd_sec;
    let hdd_pagefile_guard_active = budgets.hdd_pagefile_guard_active;

    ResourceProfileSnapshot {
        hardware: *hw,
        budgets,
        app_data_on_hdd,
        total_memory_gb,
        dedicated_vram_mb,
        settings_idle_destroy_min,
        gpui_idle_exit_ssd_sec,
        hdd_pagefile_guard_active,
    }
}

/// 依赖注入纯函数：仅当 `TOOLS3000_RUNTIME_NS=Tools3000RustE2E` 时允许 `TOOLS3000_TEST_SIMULATE_RAM_GB=8|16|32` 生效。
pub fn apply_sandbox_ram_simulation_with_lookup<F>(
    real_phys_bytes: u64,
    mut lookup: F,
) -> (u64, Option<u64>)
where
    F: FnMut(&str) -> Option<String>,
{
    let ns = lookup(t3k_isolation::constants::ENV_RUNTIME_NS).unwrap_or_default();
    if ns.trim() == SANDBOX_RUNTIME_NS_E2E
        && let Some(raw_gb) = lookup(ENV_TEST_SIMULATE_RAM_GB)
        && let Ok(gb) = raw_gb.trim().parse::<u64>()
        && matches!(gb, 8 | 16 | 32)
    {
        return (gb * GIB_BYTES, Some(gb));
    }
    (real_phys_bytes, None)
}

fn query_physical_memory_bytes() -> u64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() && status.ullTotalPhys > 0 {
            return status.ullTotalPhys;
        }
    }
    16 * GIB_BYTES
}

fn query_is_remote_session() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
        unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn query_system_drive_rotational() -> bool {
    crate::memory::is_system_drive_rotational()
}

fn classify_registry_gpu_adapter(
    matching_device_id: &str,
    driver_desc: &str,
    qw_memory_size: u64,
    dw_memory_size: u64,
) -> Option<u64> {
    let dev_low = matching_device_id.trim().to_ascii_lowercase();
    let desc_low = driver_desc.trim().to_ascii_lowercase();
    if dev_low.is_empty() && desc_low.is_empty() {
        return None;
    }
    let is_physical_bus = dev_low.starts_with("pci\\ven_") || dev_low.starts_with("acpi\\");
    if !is_physical_bus {
        return None;
    }
    if dev_low.contains("ven_1414")
        || dev_low.contains("basicdisplay")
        || desc_low.contains("microsoft basic display")
        || desc_low.contains("microsoft basic render")
    {
        return None;
    }
    if qw_memory_size > 0 {
        return Some(qw_memory_size);
    }
    // Intel 核显 (VEN_8086 非 Arc 独显) 注册表 MemorySize 通常上报最大动态共享窗口而非独立显存
    let is_intel_igpu = dev_low.contains("ven_8086") && !desc_low.contains("arc");
    if is_intel_igpu {
        return Some(128 * MIB_BYTES);
    }
    Some(dw_memory_size)
}

/// 纯注册表探测物理 GPU 适配器与专用显存（严禁静态链接或 `LoadLibraryExW("dxgi.dll")` 污染 P1）。
fn probe_best_gpu_adapter_dynamic() -> (GpuAdapterClass, u64) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, REG_DWORD, REG_QWORD, REG_SZ,
            REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
        };
        use windows::core::{PCWSTR, PWSTR};

        struct RegKeyGuard(HKEY);
        impl Drop for RegKeyGuard {
            fn drop(&mut self) {
                if !self.0.0.is_null() {
                    unsafe {
                        let _ = RegCloseKey(self.0);
                    }
                }
            }
        }

        fn to_wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        fn query_reg_string(hkey: HKEY, name: &str) -> String {
            let name_w = to_wide_null(name);
            let mut val_type = REG_VALUE_TYPE(0);
            let mut byte_len = 0u32;
            if unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR(name_w.as_ptr()),
                    None,
                    Some(&mut val_type),
                    None,
                    Some(&mut byte_len),
                )
            } != ERROR_SUCCESS
                || val_type != REG_SZ
                || !(2..=2048).contains(&byte_len)
            {
                return String::new();
            }
            let mut buf = vec![0u8; byte_len as usize];
            if unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR(name_w.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr()),
                    Some(&mut byte_len),
                )
            } != ERROR_SUCCESS
            {
                return String::new();
            }
            let wide: Vec<u16> = buf
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&ch| ch != 0)
                .collect();
            String::from_utf16_lossy(&wide)
        }

        fn query_reg_u64(hkey: HKEY, name: &str) -> u64 {
            let name_w = to_wide_null(name);
            let mut val_type = REG_VALUE_TYPE(0);
            let mut buf = [0u8; 8];
            let mut byte_len = buf.len() as u32;
            if unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR(name_w.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr()),
                    Some(&mut byte_len),
                )
            } != ERROR_SUCCESS
            {
                return 0;
            }
            match (val_type, byte_len) {
                (REG_QWORD, 8) | (REG_BINARY, 8) => u64::from_le_bytes(buf),
                (REG_DWORD, 4) | (REG_BINARY, 4) => {
                    u64::from(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
                }
                _ => 0,
            }
        }

        let class_path = to_wide_null(
            r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}",
        );
        let mut h_class = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(class_path.as_ptr()),
                None,
                KEY_READ,
                &mut h_class,
            )
        } != ERROR_SUCCESS
            || h_class.0.is_null()
        {
            return (GpuAdapterClass::NoneOrSoftware, 0);
        }
        let _class_guard = RegKeyGuard(h_class);

        let mut found_hardware = false;
        let mut max_dedicated: u64 = 0;
        let mut name_buf = [0u16; 64];
        let mut idx = 0u32;

        loop {
            let mut name_len = name_buf.len() as u32;
            let res = unsafe {
                RegEnumKeyExW(
                    h_class,
                    idx,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            idx = idx.saturating_add(1);
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != ERROR_SUCCESS || name_len != 4 {
                continue;
            }
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !sub_name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let sub_w = to_wide_null(&sub_name);
            let mut h_sub = HKEY::default();
            if unsafe {
                RegOpenKeyExW(h_class, PCWSTR(sub_w.as_ptr()), None, KEY_READ, &mut h_sub)
            } != ERROR_SUCCESS
                || h_sub.0.is_null()
            {
                continue;
            }
            let _sub_guard = RegKeyGuard(h_sub);

            let dev_id = query_reg_string(h_sub, "MatchingDeviceId");
            let desc = query_reg_string(h_sub, "DriverDesc");
            let qw_mem = query_reg_u64(h_sub, "HardwareInformation.qwMemorySize");
            let dw_mem = query_reg_u64(h_sub, "HardwareInformation.MemorySize");

            if let Some(vram) = classify_registry_gpu_adapter(&dev_id, &desc, qw_mem, dw_mem) {
                found_hardware = true;
                if vram > max_dedicated {
                    max_dedicated = vram;
                }
            }
        }

        if !found_hardware {
            (GpuAdapterClass::NoneOrSoftware, 0)
        } else if max_dedicated >= DISCRETE_VRAM_THRESHOLD_BYTES {
            (GpuAdapterClass::Discrete, max_dedicated)
        } else {
            (GpuAdapterClass::Integrated, max_dedicated)
        }
    }
    #[cfg(not(windows))]
    {
        (GpuAdapterClass::NoneOrSoftware, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_tier_thresholds_and_overlay_release_durations_match_spec() {
        assert_eq!(classify_memory_tier(8 * GIB_BYTES), MemoryTier::Constrained);
        assert_eq!(classify_memory_tier(10 * GIB_BYTES), MemoryTier::Constrained);
        assert_eq!(classify_memory_tier(12 * GIB_BYTES), MemoryTier::Balanced);
        assert_eq!(classify_memory_tier(16 * GIB_BYTES), MemoryTier::Balanced);
        assert_eq!(classify_memory_tier(24 * GIB_BYTES), MemoryTier::Balanced);
        assert_eq!(classify_memory_tier(28 * GIB_BYTES), MemoryTier::HighCapacity);
        assert_eq!(classify_memory_tier(32 * GIB_BYTES), MemoryTier::HighCapacity);
        assert_eq!(classify_memory_tier(0), MemoryTier::Balanced);

        assert_eq!(MemoryTier::Constrained.as_str(), "constrained");
        assert_eq!(MemoryTier::Balanced.as_str(), "balanced");
        assert_eq!(MemoryTier::HighCapacity.as_str(), "high_capacity");

        assert_eq!(overlay_compositor_idle_release_ms(MemoryTier::Constrained), 15_000);
        assert_eq!(overlay_compositor_idle_release_ms(MemoryTier::Balanced), 25_000);
        assert_eq!(overlay_compositor_idle_release_ms(MemoryTier::HighCapacity), 45_000);

        assert_eq!(default_gpui_memory_policy_id(MemoryTier::Constrained), "auto_exit");
        assert_eq!(default_gpui_memory_policy_id(MemoryTier::Balanced), "warm_standby");
        assert_eq!(default_gpui_memory_policy_id(MemoryTier::HighCapacity), "warm_standby");
        assert_eq!(normalize_gpui_memory_policy_id("balanced", MemoryTier::Constrained), "auto_exit");
        assert_eq!(normalize_gpui_memory_policy_id("balanced", MemoryTier::Balanced), "warm_standby");
    }

    #[test]
    fn sandbox_simulated_ram_gb_only_applies_in_e2e_namespace() {
        let real = 16 * GIB_BYTES;

        // 生产或非 E2E 命名空间绝不允许覆写
        let (b1, o1) = apply_sandbox_ram_simulation_with_lookup(real, |k| match k {
            "TOOLS3000_RUNTIME_NS" => Some("Tools3000".to_string()),
            "TOOLS3000_TEST_SIMULATE_RAM_GB" => Some("8".to_string()),
            _ => None,
        });
        assert_eq!(b1, real);
        assert_eq!(o1, None);

        // E2E 沙箱下允许 8 | 16 | 32
        for gb in [8u64, 16, 32] {
            let (b, o) = apply_sandbox_ram_simulation_with_lookup(real, |k| match k {
                "TOOLS3000_RUNTIME_NS" => Some(SANDBOX_RUNTIME_NS_E2E.to_string()),
                "TOOLS3000_TEST_SIMULATE_RAM_GB" => Some(gb.to_string()),
                _ => None,
            });
            assert_eq!(b, gb * GIB_BYTES);
            assert_eq!(o, Some(gb));
        }

        // 非白名单值被拒绝
        let (b_bad, o_bad) = apply_sandbox_ram_simulation_with_lookup(real, |k| match k {
            "TOOLS3000_RUNTIME_NS" => Some(SANDBOX_RUNTIME_NS_E2E.to_string()),
            "TOOLS3000_TEST_SIMULATE_RAM_GB" => Some("99".to_string()),
            _ => None,
        });
        assert_eq!(b_bad, real);
        assert_eq!(o_bad, None);
    }

    #[test]
    fn inpaint_execution_plan_covers_gpu_os_ram_and_rdp_matrix() {
        // 1. 独显 + 16GB Win11 -> DirectML 512px
        let discrete_16g = HostHardwareSnapshot {
            total_phys_memory_bytes: 16 * GIB_BYTES,
            os_build_number: 22_631,
            gpu_class: GpuAdapterClass::Discrete,
            best_dedicated_vram_bytes: 8 * GIB_BYTES,
            ..Default::default()
        };
        let p_disc = resolve_inpaint_execution_plan(&discrete_16g);
        assert!(p_disc.use_directml_gpu);
        assert_eq!(p_disc.max_infer_side, 512);

        // 2. 独显 + 8GB -> DirectML 384px
        let discrete_8g = HostHardwareSnapshot {
            total_phys_memory_bytes: 8 * GIB_BYTES,
            ..discrete_16g
        };
        let p_disc_8g = resolve_inpaint_execution_plan(&discrete_8g);
        assert!(p_disc_8g.use_directml_gpu);
        assert_eq!(p_disc_8g.max_infer_side, 384);

        // 3. Win11 + 16GB 核显 -> DirectML 384px
        let igpu_win11 = HostHardwareSnapshot {
            total_phys_memory_bytes: 16 * GIB_BYTES,
            os_build_number: 22_631,
            gpu_class: GpuAdapterClass::Integrated,
            ..Default::default()
        };
        let p_igpu_w11 = resolve_inpaint_execution_plan(&igpu_win11);
        assert!(p_igpu_w11.use_directml_gpu);
        assert_eq!(p_igpu_w11.max_infer_side, 384);

        // 4. Win10 核显或 8GB 核显 -> 安全 CPU 256px
        let igpu_win10 = HostHardwareSnapshot {
            os_build_number: 19_045,
            ..igpu_win11
        };
        let p_igpu_w10 = resolve_inpaint_execution_plan(&igpu_win10);
        assert!(!p_igpu_w10.use_directml_gpu);
        assert_eq!(p_igpu_w10.max_infer_side, 256);

        let igpu_8g = HostHardwareSnapshot {
            total_phys_memory_bytes: 8 * GIB_BYTES,
            ..igpu_win11
        };
        let p_igpu_8g = resolve_inpaint_execution_plan(&igpu_8g);
        assert!(!p_igpu_8g.use_directml_gpu);
        assert_eq!(p_igpu_8g.max_infer_side, 256);

        // 5. RDP / WARP 软件渲染 -> CPU 256px
        let rdp = HostHardwareSnapshot {
            is_remote_session: true,
            ..discrete_16g
        };
        let p_rdp = resolve_inpaint_execution_plan(&rdp);
        assert!(!p_rdp.use_directml_gpu);
        assert_eq!(p_rdp.max_infer_side, 256);
    }

    #[test]
    fn adaptive_budgets_and_ipc_roundtrip_preserve_all_governance_fields() {
        let hw_8g_hdd = HostHardwareSnapshot {
            total_phys_memory_bytes: 8 * GIB_BYTES,
            os_build_number: 22_631,
            system_drive_rotational: true,
            storage_media: StorageMediaKind::Hdd,
            is_remote_session: false,
            gpu_class: GpuAdapterClass::Integrated,
            best_dedicated_vram_bytes: 0,
            simulated_ram_override_gb: None,
        };
        let snap = ResourceProfileSnapshot::from_hardware(&hw_8g_hdd, true);
        assert_eq!(snap.budgets.memory_tier, MemoryTier::Constrained);
        assert_eq!(snap.budgets.overlay_compositor_idle_release_ms, 15_000);
        assert_eq!(snap.budgets.default_gpui_memory_policy_id, "auto_exit");
        assert!(snap.hdd_pagefile_guard_active);
        assert_eq!(snap.settings_idle_destroy_min, 45);
        assert_eq!(snap.budgets.gpui_idle_exit_ssd_sec, 45);
        assert_eq!(snap.budgets.gpui_idle_exit_hdd_sec, 600);
        assert_eq!(snap.budgets.pin_hot_pixel_budget_mb, 96);
        assert_eq!(snap.budgets.capture_history_max_memory_mb, 16);

        let payload = snap.to_ipc_payload(None, Some(-1), Some("auto"));
        let decoded = ResourceProfileSnapshot::from_ipc_payload(&payload)
            .expect("roundtrip IPC payload");
        assert_eq!(decoded.budgets.memory_tier, MemoryTier::Constrained);
        assert_eq!(decoded.budgets.overlay_compositor_idle_release_ms, 15_000);
        assert!(decoded.hdd_pagefile_guard_active);
    }

    #[test]
    fn host_hardware_snapshot_probe_succeeds_on_live_machine() {
        let snap = HostHardwareSnapshot::probe();
        assert!(snap.total_phys_memory_bytes >= 2 * GIB_BYTES);
        assert!(snap.os_build_number > 0);
        // 回归门禁：probe() 必须纯注册表识别 GPU，绝不向当前进程加载 dxgi.dll
        #[cfg(windows)]
        {
            use windows::Win32::System::LibraryLoader::GetModuleHandleW;
            use windows::core::PCWSTR;
            let dxgi_w: Vec<u16> = "dxgi.dll\0".encode_utf16().collect();
            assert!(
                unsafe { GetModuleHandleW(PCWSTR(dxgi_w.as_ptr())) }.is_err(),
                "HostHardwareSnapshot::probe() must never load dxgi.dll into P1"
            );
        }
    }

    #[test]
    fn registry_gpu_classifier_distinguishes_discrete_igpu_and_virtual_adapters() {
        assert_eq!(
            classify_registry_gpu_adapter(
                r"pci\ven_10de&dev_25a0&subsys_0a611028",
                "NVIDIA GeForce RTX 3050 Ti Laptop GPU",
                4 * GIB_BYTES,
                4_293_918_720,
            ),
            Some(4 * GIB_BYTES)
        );
        assert_eq!(
            classify_registry_gpu_adapter(
                r"PCI\VEN_8086&DEV_9A60&SUBSYS_0A611028",
                "Intel(R) UHD Graphics",
                0,
                2_147_479_552,
            ),
            Some(128 * MIB_BYTES)
        );
        assert_eq!(
            classify_registry_gpu_adapter(r"Root\OrayIddDriver", "OrayIddDriver Device", 0, 0),
            None
        );
        assert_eq!(
            classify_registry_gpu_adapter(
                r"PCI\VEN_1414&DEV_008C",
                "Microsoft Basic Render Driver",
                0,
                0,
            ),
            None
        );
    }
}
