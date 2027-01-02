// ─────────────────────────────────────────────────────────────────────────────
// memory_governor.rs — GPUI 0.3 专属四级双模内存治理引擎
//
// 核心设计原则（充分利用 GPUI 0.3 相比 WebView2 的毫秒级冷/温建窗红利）：
//   - L0 活跃期瘦身：离开重图页/隐藏搜索窗立即释放 RenderImage 纹理与历史缩略图；
//   - L1 单窗隐藏精准回收：隐藏浮窗（托盘/超级面板/提醒/非驻留搜索）超时后真正
//     `window.remove_window()` 销毁 D3D11 SwapChain，立省 20~45 MB/窗；
//   - L2 双模式共存（按主机硬件档位自动推荐默认策略，同时支持用户随时切换）：
//       * Constrained (<=10GB) 默认 AutoExit（智能退场归零）：全窗归零后 SSD 45s / HDD 10min
//         优雅退出进程，后台内存彻底归 0.0 MB（托盘/热键/待办提醒守护仍由 2MB 主引擎承接）；
//       * Balanced (16~24GB) & HighCapacity (>=28GB) 默认 WarmStandby（极速热待命）：关闭窗口后
//         自动销毁空闲窗释放全部 D3D11 SwapChain 帧缓冲并执行工作集软修剪，仅留 ~10~18 MB 空壳
//         换取托盘右键、设置中心与 Alt+Space 永久 15ms 级瞬弹；用户亦可在性能页随时切回 AutoExit；
//   - L3 一键显式修剪：响应性能页「立即释放闲置内存」即时清缓存 + 销毁隐藏浮窗 + 修剪。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

static HOST_SYSTEM_DRIVE_IS_HDD: AtomicBool = AtomicBool::new(false);

pub fn set_host_is_hdd(is_hdd: bool) {
    HOST_SYSTEM_DRIVE_IS_HDD.store(is_hdd, Ordering::Release);
}

pub fn current_host_is_hdd() -> bool {
    HOST_SYSTEM_DRIVE_IS_HDD.load(Ordering::Acquire)
}

use serde_json::json;
use tools3000_ipc_client::emit_event;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

// 以下常量与 C++ `src/core/utils/SystemResourceProfile.h::ResourceGovernanceConstants` 1:1 对齐 (SSOT)
pub const POPUP_IDLE_DESTROY_SSD_SECS: u64 = 45;
pub const POPUP_IDLE_DESTROY_HDD_SECS: u64 = 120;
pub const SEARCH_IDLE_DESTROY_SSD_SECS: u64 = 180;
pub const SEARCH_IDLE_DESTROY_HDD_SECS: u64 = 600;
pub const CLIPBOARD_IDLE_DESTROY_SSD_SECS: u64 = 180;
pub const CLIPBOARD_IDLE_DESTROY_HDD_SECS: u64 = 600;
pub const QUICKLOOK_IDLE_DESTROY_SSD_SECS: u64 = 45;
pub const QUICKLOOK_IDLE_DESTROY_HDD_SECS: u64 = 120;
pub const ZERO_WINDOW_EXIT_SSD_CONSTRAINED_SECS: u64 = 45;
pub const ZERO_WINDOW_EXIT_SSD_BALANCED_SECS: u64 = 90;
pub const ZERO_WINDOW_EXIT_SSD_HIGH_CAPACITY_SECS: u64 = 180;
pub const ZERO_WINDOW_EXIT_HDD_SECS: u64 = 600;
pub const REMINDER_IDLE_DESTROY_SECS: u64 = 15;

const GIB_BYTES: u64 = 1024 * 1024 * 1024;
const CONSTRAINED_MAX_BYTES: u64 = 10 * GIB_BYTES;
const HIGH_CAPACITY_MIN_BYTES: u64 = 28 * GIB_BYTES;
const ENV_RUNTIME_NS: &str = "TOOLS3000_RUNTIME_NS";
const ENV_TEST_SIMULATE_RAM_GB: &str = "TOOLS3000_TEST_SIMULATE_RAM_GB";
const SANDBOX_RUNTIME_NS_E2E: &str = "Tools3000RustE2E";

/// P1 通过 `system:resourceProfile` 下发的进程级硬件自适应阈值快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuiResourceProfileOverrides {
    pub received: bool,
    pub memory_tier: MemoryTier,
    pub default_policy: GpuiMemoryPolicy,
    pub is_hdd: bool,
    pub popup_idle_destroy_ssd_secs: u64,
    pub popup_idle_destroy_hdd_secs: u64,
    pub search_idle_destroy_ssd_secs: u64,
    pub search_idle_destroy_hdd_secs: u64,
    pub clipboard_idle_destroy_ssd_secs: u64,
    pub clipboard_idle_destroy_hdd_secs: u64,
    pub quicklook_idle_destroy_ssd_secs: u64,
    pub quicklook_idle_destroy_hdd_secs: u64,
    pub idle_exit_ssd_secs: u64,
    pub idle_exit_hdd_secs: u64,
    pub overlay_compositor_idle_release_ms: u32,
}

impl Default for GpuiResourceProfileOverrides {
    fn default() -> Self {
        let tier = detect_host_memory_tier();
        Self {
            received: false,
            memory_tier: tier,
            default_policy: GpuiMemoryPolicy::default_for_tier(tier),
            is_hdd: false,
            popup_idle_destroy_ssd_secs: POPUP_IDLE_DESTROY_SSD_SECS,
            popup_idle_destroy_hdd_secs: POPUP_IDLE_DESTROY_HDD_SECS,
            search_idle_destroy_ssd_secs: SEARCH_IDLE_DESTROY_SSD_SECS,
            search_idle_destroy_hdd_secs: SEARCH_IDLE_DESTROY_HDD_SECS,
            clipboard_idle_destroy_ssd_secs: CLIPBOARD_IDLE_DESTROY_SSD_SECS,
            clipboard_idle_destroy_hdd_secs: CLIPBOARD_IDLE_DESTROY_HDD_SECS,
            quicklook_idle_destroy_ssd_secs: QUICKLOOK_IDLE_DESTROY_SSD_SECS,
            quicklook_idle_destroy_hdd_secs: QUICKLOOK_IDLE_DESTROY_HDD_SECS,
            idle_exit_ssd_secs: match tier {
                MemoryTier::Constrained => ZERO_WINDOW_EXIT_SSD_CONSTRAINED_SECS,
                MemoryTier::Balanced => ZERO_WINDOW_EXIT_SSD_BALANCED_SECS,
                MemoryTier::HighCapacity => ZERO_WINDOW_EXIT_SSD_HIGH_CAPACITY_SECS,
            },
            idle_exit_hdd_secs: ZERO_WINDOW_EXIT_HDD_SECS,
            overlay_compositor_idle_release_ms: match tier {
                MemoryTier::Constrained => 15_000,
                MemoryTier::Balanced => 25_000,
                MemoryTier::HighCapacity => 45_000,
            },
        }
    }
}

static RESOURCE_PROFILE_OVERRIDES: OnceLock<RwLock<GpuiResourceProfileOverrides>> = OnceLock::new();

fn resource_profile_slot() -> &'static RwLock<GpuiResourceProfileOverrides> {
    RESOURCE_PROFILE_OVERRIDES.get_or_init(|| RwLock::new(GpuiResourceProfileOverrides::default()))
}

pub fn apply_host_resource_profile_json(payload: &serde_json::Value) -> GpuiResourceProfileOverrides {
    let hw = payload.get("hardware");
    let budgets = payload.get("budgets");

    let tier = hw
        .and_then(|h| h.get("memoryTier"))
        .and_then(serde_json::Value::as_str)
        .map(|raw| match raw.trim().to_ascii_lowercase().as_str() {
            "constrained" | "low" | "compact" => MemoryTier::Constrained,
            "high_capacity" | "highcapacity" | "high" | "workstation" => MemoryTier::HighCapacity,
            _ => MemoryTier::Balanced,
        })
        .unwrap_or_else(detect_host_memory_tier);

    let is_hdd = budgets
        .and_then(|b| b.get("hddPagefileGuardActive"))
        .and_then(serde_json::Value::as_bool)
        .or_else(|| hw.and_then(|h| h.get("appDataOnHdd")).and_then(serde_json::Value::as_bool))
        .unwrap_or_else(|| {
            hw.and_then(|h| h.get("storageType"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("hdd"))
        });

    let policy_raw = budgets
        .and_then(|b| b.get("gpuiMemoryPolicy"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let default_policy = GpuiMemoryPolicy::from_id_or_default(policy_raw, tier);

    let read_u64 = |key: &str, fallback: u64| -> u64 {
        budgets
            .and_then(|b| b.get(key))
            .and_then(serde_json::Value::as_u64)
            .filter(|&v| v > 0)
            .unwrap_or(fallback)
    };

    let overlay_ms = budgets
        .and_then(|b| b.get("overlayCompositorIdleReleaseMs"))
        .and_then(serde_json::Value::as_u64)
        .filter(|&v| v > 0)
        .map(|v| v as u32)
        .or_else(|| {
            budgets
                .and_then(|b| b.get("overlayCompositorIdleReleaseSec"))
                .and_then(serde_json::Value::as_u64)
                .filter(|&v| v > 0)
                .map(|v| (v as u32) * 1000)
        })
        .unwrap_or(match tier {
            MemoryTier::Constrained => 15_000,
            MemoryTier::Balanced => 25_000,
            MemoryTier::HighCapacity => 45_000,
        });

    let next = GpuiResourceProfileOverrides {
        received: true,
        memory_tier: tier,
        default_policy,
        is_hdd,
        popup_idle_destroy_ssd_secs: read_u64(
            "gpuiPopupIdleDestroySsdSec",
            POPUP_IDLE_DESTROY_SSD_SECS,
        ),
        popup_idle_destroy_hdd_secs: read_u64(
            "gpuiPopupIdleDestroyHddSec",
            POPUP_IDLE_DESTROY_HDD_SECS,
        ),
        search_idle_destroy_ssd_secs: read_u64(
            "gpuiSearchIdleDestroySsdSec",
            SEARCH_IDLE_DESTROY_SSD_SECS,
        ),
        search_idle_destroy_hdd_secs: read_u64(
            "gpuiSearchIdleDestroyHddSec",
            SEARCH_IDLE_DESTROY_HDD_SECS,
        ),
        clipboard_idle_destroy_ssd_secs: read_u64(
            "gpuiClipboardIdleDestroySsdSec",
            CLIPBOARD_IDLE_DESTROY_SSD_SECS,
        ),
        clipboard_idle_destroy_hdd_secs: read_u64(
            "gpuiClipboardIdleDestroyHddSec",
            CLIPBOARD_IDLE_DESTROY_HDD_SECS,
        ),
        quicklook_idle_destroy_ssd_secs: read_u64(
            "gpuiQuickLookIdleDestroySsdSec",
            QUICKLOOK_IDLE_DESTROY_SSD_SECS,
        ),
        quicklook_idle_destroy_hdd_secs: read_u64(
            "gpuiQuickLookIdleDestroyHddSec",
            QUICKLOOK_IDLE_DESTROY_HDD_SECS,
        ),
        idle_exit_ssd_secs: read_u64(
            "gpuiIdleExitSsdSec",
            match tier {
                MemoryTier::Constrained => ZERO_WINDOW_EXIT_SSD_CONSTRAINED_SECS,
                MemoryTier::Balanced => ZERO_WINDOW_EXIT_SSD_BALANCED_SECS,
                MemoryTier::HighCapacity => ZERO_WINDOW_EXIT_SSD_HIGH_CAPACITY_SECS,
            },
        ),
        idle_exit_hdd_secs: read_u64("gpuiIdleExitHddSec", ZERO_WINDOW_EXIT_HDD_SECS),
        overlay_compositor_idle_release_ms: overlay_ms,
    };

    set_host_is_hdd(is_hdd);
    if let Ok(mut g) = resource_profile_slot().write() {
        *g = next;
    }
    next
}

pub fn current_host_resource_profile() -> GpuiResourceProfileOverrides {
    resource_profile_slot()
        .read()
        .map(|g| *g)
        .unwrap_or_default()
}

pub struct ResolvedGpuiMemoryDelays {
    pub popup_idle_destroy_delay: Duration,
    pub quicklook_idle_destroy_delay: Duration,
    pub clipboard_idle_destroy_delay: Duration,
    pub search_idle_destroy_delay: Option<Duration>,
    pub zero_window_exit_delay: Option<Duration>,
}

pub fn resolve_gpui_memory_delays_with_overrides(
    cfg: GpuiMemoryConfig,
    ov: &GpuiResourceProfileOverrides,
) -> ResolvedGpuiMemoryDelays {
    if !ov.received {
        return ResolvedGpuiMemoryDelays {
            popup_idle_destroy_delay: cfg.popup_idle_destroy_delay(),
            quicklook_idle_destroy_delay: cfg.quicklook_idle_destroy_delay(),
            clipboard_idle_destroy_delay: cfg.clipboard_idle_destroy_delay(),
            search_idle_destroy_delay: cfg.search_idle_destroy_delay(),
            zero_window_exit_delay: cfg.zero_window_exit_delay(),
        };
    }
    let eff = GpuiMemoryConfig {
        memory_tier: ov.memory_tier,
        is_hdd: ov.is_hdd,
        ..cfg
    };
    let popup_secs = if eff.is_hdd {
        ov.popup_idle_destroy_hdd_secs
    } else {
        ov.popup_idle_destroy_ssd_secs
    };
    let ql_secs = if eff.is_hdd {
        ov.quicklook_idle_destroy_hdd_secs
    } else {
        ov.quicklook_idle_destroy_ssd_secs
    };
    let clip_secs = if eff.is_hdd {
        ov.clipboard_idle_destroy_hdd_secs
    } else {
        ov.clipboard_idle_destroy_ssd_secs
    };
    let search_delay = if eff.keep_search_resident {
        None
    } else {
        let secs = if eff.is_hdd {
            ov.search_idle_destroy_hdd_secs
        } else {
            ov.search_idle_destroy_ssd_secs
        };
        Some(Duration::from_secs(secs))
    };
    let exit_delay = match eff.policy {
        GpuiMemoryPolicy::AutoExit => {
            let secs = if eff.is_hdd {
                ov.idle_exit_hdd_secs
            } else {
                ov.idle_exit_ssd_secs
            };
            Some(Duration::from_secs(secs))
        }
        GpuiMemoryPolicy::WarmStandby => None,
    };
    ResolvedGpuiMemoryDelays {
        popup_idle_destroy_delay: Duration::from_secs(popup_secs),
        quicklook_idle_destroy_delay: Duration::from_secs(ql_secs),
        clipboard_idle_destroy_delay: Duration::from_secs(clip_secs),
        search_idle_destroy_delay: search_delay,
        zero_window_exit_delay: exit_delay,
    }
}

pub fn resolve_gpui_memory_delays(cfg: GpuiMemoryConfig) -> ResolvedGpuiMemoryDelays {
    let ov = current_host_resource_profile();
    resolve_gpui_memory_delays_with_overrides(cfg, &ov)
}

pub fn effective_gpui_memory_config(mut cfg: GpuiMemoryConfig) -> GpuiMemoryConfig {
    let ov = current_host_resource_profile();
    if ov.received {
        cfg.memory_tier = ov.memory_tier;
        cfg.is_hdd = ov.is_hdd;
    }
    cfg
}

/// 主机物理内存档位（与 C++ `tools3000::core::MemoryTier` 1:1 同构）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryTier {
    /// <= 10 GiB（覆盖 4GB / 8GB 内存设备，优先激进控内存）
    Constrained,
    /// 10 GiB < RAM < 28 GiB（覆盖 12GB / 16GB / 24GB 主力设备，均衡温保活）
    Balanced,
    /// >= 28 GiB（覆盖 32GB / 64GB+ 工作站，拉长热保活换取零重开延迟）
    HighCapacity,
}

impl MemoryTier {
    pub const fn from_total_phys_bytes(total_bytes: u64) -> Self {
        if total_bytes <= CONSTRAINED_MAX_BYTES {
            Self::Constrained
        } else if total_bytes >= HIGH_CAPACITY_MIN_BYTES {
            Self::HighCapacity
        } else {
            Self::Balanced
        }
    }
}

/// 依赖注入纯函数：在 `TOOLS3000_RUNTIME_NS=Tools3000RustE2E` 下支持 `TOOLS3000_TEST_SIMULATE_RAM_GB=8|16|32`。
pub fn resolve_host_memory_tier_with_lookup<F>(real_phys_bytes: u64, mut lookup: F) -> MemoryTier
where
    F: FnMut(&str) -> Option<String>,
{
    if lookup(ENV_RUNTIME_NS).as_deref().map(str::trim) == Some(SANDBOX_RUNTIME_NS_E2E)
        && let Some(raw_gb) = lookup(ENV_TEST_SIMULATE_RAM_GB)
        && let Ok(gb) = raw_gb.trim().parse::<u64>()
        && matches!(gb, 8 | 16 | 32)
    {
        return MemoryTier::from_total_phys_bytes(gb * GIB_BYTES);
    }
    if real_phys_bytes > 0 {
        MemoryTier::from_total_phys_bytes(real_phys_bytes)
    } else {
        MemoryTier::Balanced
    }
}

/// 进程级单次探测并缓存主机物理内存档位（0 热路径开销）
pub fn detect_host_memory_tier() -> MemoryTier {
    static CACHED_TIER: OnceLock<MemoryTier> = OnceLock::new();
    *CACHED_TIER.get_or_init(|| {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status).is_ok() };
        let phys = if ok { status.ullTotalPhys } else { 0 };
        resolve_host_memory_tier_with_lookup(phys, |k| std::env::var(k).ok())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuiMemoryPolicy {
    /// 智能退场归零（<=10GB 内存档位默认）：全部窗口关闭/销毁且静置达标后进程优雅退出（0 MB）
    AutoExit,
    /// 极速热待命（16GB+ 内存档位默认）：销毁空闲窗释放显存帧缓冲后保留 ~10~18 MB 空壳进程（15ms 级瞬弹）
    WarmStandby,
}

impl GpuiMemoryPolicy {
    /// 按主机物理内存档位返回默认推荐策略：
    /// - `Constrained` (<=10GB)：默认 `AutoExit`（极致省内存，全窗关闭后彻底归 0 MB）；
    /// - `Balanced` (16~24GB) 与 `HighCapacity` (>=28GB)：默认 `WarmStandby`（~10~18MB 换取永久 15ms 瞬弹）。
    pub const fn default_for_tier(tier: MemoryTier) -> Self {
        match tier {
            MemoryTier::Constrained => Self::AutoExit,
            MemoryTier::Balanced | MemoryTier::HighCapacity => Self::WarmStandby,
        }
    }

    pub fn from_id_or_default(raw: &str, tier: MemoryTier) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warm_standby" | "standby" | "resident" => Self::WarmStandby,
            "auto_exit" | "exit" | "zero" => Self::AutoExit,
            _ => Self::default_for_tier(tier),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoExit => "auto_exit",
            Self::WarmStandby => "warm_standby",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuiMemoryConfig {
    pub policy: GpuiMemoryPolicy,
    pub keep_search_resident: bool,
    pub is_hdd: bool,
    pub memory_tier: MemoryTier,
}

impl GpuiMemoryConfig {
    pub const fn default_for_tier(memory_tier: MemoryTier) -> Self {
        Self {
            policy: GpuiMemoryPolicy::default_for_tier(memory_tier),
            keep_search_resident: false,
            is_hdd: false,
            memory_tier,
        }
    }
}

impl Default for GpuiMemoryConfig {
    fn default() -> Self {
        Self::default_for_tier(detect_host_memory_tier())
    }
}

impl GpuiMemoryConfig {
    /// 隐藏浮窗（托盘菜单 / 超级面板）的销毁宽限时长
    pub const fn popup_idle_destroy_delay(self) -> Duration {
        let secs = if self.is_hdd {
            POPUP_IDLE_DESTROY_HDD_SECS
        } else {
            POPUP_IDLE_DESTROY_SSD_SECS
        };
        Duration::from_secs(secs)
    }

    /// 隐藏 QuickLook 预览窗的销毁宽限时长（保留连按空格 0ms 瞬开热态，超期彻底销毁 D3D11 SwapChain）
    pub const fn quicklook_idle_destroy_delay(self) -> Duration {
        let secs = if self.is_hdd {
            QUICKLOOK_IDLE_DESTROY_HDD_SECS
        } else {
            QUICKLOOK_IDLE_DESTROY_SSD_SECS
        };
        Duration::from_secs(secs)
    }

    /// 隐藏历史剪贴板高频面板的销毁宽限时长（与全局秒搜同级保活，避免 45s 即销毁重建 D3D11 管线）
    pub const fn clipboard_idle_destroy_delay(self) -> Duration {
        let secs = if self.is_hdd {
            CLIPBOARD_IDLE_DESTROY_HDD_SECS
        } else {
            CLIPBOARD_IDLE_DESTROY_SSD_SECS
        };
        Duration::from_secs(secs)
    }

    /// 隐藏搜索窗口的销毁宽限时长（若用户启用「搜索窗口常驻秒开」，返回 None 永不销毁）
    pub const fn search_idle_destroy_delay(self) -> Option<Duration> {
        if self.keep_search_resident {
            return None;
        }
        let secs = if self.is_hdd {
            SEARCH_IDLE_DESTROY_HDD_SECS
        } else {
            SEARCH_IDLE_DESTROY_SSD_SECS
        };
        Some(Duration::from_secs(secs))
    }

    /// 全窗归零后的进程优雅退场宽限时长（按总物理内存档位与磁盘介质自适应；WarmStandby 返回 None）
    pub const fn zero_window_exit_delay(self) -> Option<Duration> {
        match self.policy {
            GpuiMemoryPolicy::AutoExit => {
                let secs = if self.is_hdd {
                    ZERO_WINDOW_EXIT_HDD_SECS
                } else {
                    match self.memory_tier {
                        MemoryTier::Constrained => ZERO_WINDOW_EXIT_SSD_CONSTRAINED_SECS,
                        MemoryTier::Balanced => ZERO_WINDOW_EXIT_SSD_BALANCED_SECS,
                        MemoryTier::HighCapacity => ZERO_WINDOW_EXIT_SSD_HIGH_CAPACITY_SECS,
                    }
                };
                Some(Duration::from_secs(secs))
            }
            GpuiMemoryPolicy::WarmStandby => None,
        }
    }
}

/// 冷路径物理工作集修剪（严格遵循 HDD 防抖护栏：机械盘非强制显式点击时跳过，避免 Pagefile 抖盘）
pub fn trim_own_working_set(force_on_hdd: bool, is_hdd: bool) -> bool {
    if is_hdd && !force_on_hdd {
        return false;
    }
    unsafe {
        let proc = GetCurrentProcess();
        let _ = SetProcessWorkingSetSize(proc, usize::MAX, usize::MAX);
        EmptyWorkingSet(proc).is_ok()
    }
}

/// 在全窗归零自退出前通知 C++ 主进程：此为正常省电退场（0 MB 待机），严禁触发崩溃自动重启
pub fn announce_graceful_idle_exit() {
    let _ = emit_event("lifecycle", "idleExit", json!({ "reason": "idle_zero_windows" }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_tier_classification_matches_cpp_thresholds() {
        assert_eq!(MemoryTier::from_total_phys_bytes(8 * GIB_BYTES), MemoryTier::Constrained);
        assert_eq!(MemoryTier::from_total_phys_bytes(10 * GIB_BYTES), MemoryTier::Constrained);
        assert_eq!(MemoryTier::from_total_phys_bytes(16 * GIB_BYTES), MemoryTier::Balanced);
        assert_eq!(MemoryTier::from_total_phys_bytes(24 * GIB_BYTES), MemoryTier::Balanced);
        assert_eq!(MemoryTier::from_total_phys_bytes(28 * GIB_BYTES), MemoryTier::HighCapacity);
        assert_eq!(MemoryTier::from_total_phys_bytes(64 * GIB_BYTES), MemoryTier::HighCapacity);
    }

    #[test]
    fn gpui_memory_policy_respects_ssd_hdd_tier_and_dual_mode_budgets() {
        // 按硬件档位自适应默认策略：
        // <=10GB (Constrained) 默认 AutoExit；16~24GB (Balanced) 与 >=28GB (HighCapacity) 默认 WarmStandby
        assert_eq!(
            GpuiMemoryPolicy::default_for_tier(MemoryTier::Constrained),
            GpuiMemoryPolicy::AutoExit
        );
        assert_eq!(
            GpuiMemoryPolicy::default_for_tier(MemoryTier::Balanced),
            GpuiMemoryPolicy::WarmStandby
        );
        assert_eq!(
            GpuiMemoryPolicy::default_for_tier(MemoryTier::HighCapacity),
            GpuiMemoryPolicy::WarmStandby
        );
        assert_eq!(
            GpuiMemoryPolicy::from_id_or_default("", MemoryTier::Constrained),
            GpuiMemoryPolicy::AutoExit
        );
        assert_eq!(
            GpuiMemoryPolicy::from_id_or_default("auto", MemoryTier::Balanced),
            GpuiMemoryPolicy::WarmStandby
        );

        let constrained_default = GpuiMemoryConfig::default_for_tier(MemoryTier::Constrained);
        assert_eq!(constrained_default.policy, GpuiMemoryPolicy::AutoExit);
        assert_eq!(
            constrained_default.zero_window_exit_delay(),
            Some(Duration::from_secs(45))
        );

        let balanced_default = GpuiMemoryConfig::default_for_tier(MemoryTier::Balanced);
        assert_eq!(balanced_default.policy, GpuiMemoryPolicy::WarmStandby);
        assert_eq!(balanced_default.popup_idle_destroy_delay(), Duration::from_secs(45));
        assert_eq!(balanced_default.quicklook_idle_destroy_delay(), Duration::from_secs(45));
        assert_eq!(balanced_default.clipboard_idle_destroy_delay(), Duration::from_secs(180));
        assert_eq!(
            balanced_default.search_idle_destroy_delay(),
            Some(Duration::from_secs(180))
        );
        assert_eq!(balanced_default.zero_window_exit_delay(), None);

        let high_default = GpuiMemoryConfig::default_for_tier(MemoryTier::HighCapacity);
        assert_eq!(high_default.policy, GpuiMemoryPolicy::WarmStandby);
        assert_eq!(high_default.zero_window_exit_delay(), None);

        // 用户在任意档位均可显式切回「智能退场归零」：按 8GB / 16GB / 32GB+ 与 HDD 精确分层
        let ssd_8g = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id_or_default("auto_exit", MemoryTier::Constrained),
            keep_search_resident: false,
            is_hdd: false,
            memory_tier: MemoryTier::Constrained,
        };
        assert_eq!(ssd_8g.zero_window_exit_delay(), Some(Duration::from_secs(45)));

        let ssd_16g = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id_or_default("auto_exit", MemoryTier::Balanced),
            memory_tier: MemoryTier::Balanced,
            ..ssd_8g
        };
        assert_eq!(ssd_16g.zero_window_exit_delay(), Some(Duration::from_secs(90)));

        let ssd_32g = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id_or_default("auto_exit", MemoryTier::HighCapacity),
            memory_tier: MemoryTier::HighCapacity,
            ..ssd_8g
        };
        assert_eq!(ssd_32g.zero_window_exit_delay(), Some(Duration::from_secs(180)));

        let hdd_auto = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::AutoExit,
            keep_search_resident: false,
            is_hdd: true,
            memory_tier: MemoryTier::Constrained,
        };
        assert_eq!(hdd_auto.popup_idle_destroy_delay(), Duration::from_secs(120));
        assert_eq!(hdd_auto.quicklook_idle_destroy_delay(), Duration::from_secs(120));
        assert_eq!(hdd_auto.clipboard_idle_destroy_delay(), Duration::from_secs(600));
        assert_eq!(hdd_auto.search_idle_destroy_delay(), Some(Duration::from_secs(600)));
        assert_eq!(hdd_auto.zero_window_exit_delay(), Some(Duration::from_secs(600)));

        let warm_resident = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id_or_default("warm_standby", MemoryTier::Constrained),
            keep_search_resident: true,
            is_hdd: false,
            memory_tier: MemoryTier::HighCapacity,
        };
        assert_eq!(warm_resident.policy.as_str(), "warm_standby");
        assert_eq!(warm_resident.search_idle_destroy_delay(), None);
        assert_eq!(warm_resident.zero_window_exit_delay(), None);
    }

    #[test]
    fn resource_profile_payload_updates_gpui_overrides_and_simulated_ram() {
        assert_eq!(
            resolve_host_memory_tier_with_lookup(16 * GIB_BYTES, |k| match k {
                "TOOLS3000_RUNTIME_NS" => Some("Tools3000RustE2E".into()),
                "TOOLS3000_TEST_SIMULATE_RAM_GB" => Some("8".into()),
                _ => None,
            }),
            MemoryTier::Constrained
        );
        assert_eq!(
            resolve_host_memory_tier_with_lookup(16 * GIB_BYTES, |k| match k {
                "TOOLS3000_RUNTIME_NS" => Some("Tools3000".into()),
                "TOOLS3000_TEST_SIMULATE_RAM_GB" => Some("8".into()),
                _ => None,
            }),
            MemoryTier::Balanced
        );

        let ov = apply_host_resource_profile_json(&json!({
            "hardware": {
                "memoryTier": "constrained",
                "storageType": "hdd",
                "appDataOnHdd": true,
            },
            "budgets": {
                "gpuiMemoryPolicy": "auto_exit",
                "hddPagefileGuardActive": true,
                "overlayCompositorIdleReleaseMs": 15000,
                "gpuiIdleExitSsdSec": 45,
                "gpuiIdleExitHddSec": 600,
            }
        }));
        assert!(ov.received);
        assert_eq!(ov.memory_tier, MemoryTier::Constrained);
        assert!(ov.is_hdd);
        assert_eq!(ov.overlay_compositor_idle_release_ms, 15_000);
        assert_eq!(ov.default_policy, GpuiMemoryPolicy::AutoExit);
        assert!(current_host_is_hdd());

        let delays = resolve_gpui_memory_delays_with_overrides(
            GpuiMemoryConfig::default_for_tier(MemoryTier::Balanced),
            &ov,
        );
        assert_eq!(delays.popup_idle_destroy_delay, Duration::from_secs(120));
    }
}
