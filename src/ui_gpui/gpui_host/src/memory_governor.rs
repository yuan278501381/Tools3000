// ─────────────────────────────────────────────────────────────────────────────
// memory_governor.rs — GPUI 0.3 专属四级双模内存治理引擎
//
// 核心设计原则（充分利用 GPUI 0.3 相比 WebView2 的毫秒级冷/温建窗红利）：
//   - L0 活跃期瘦身：离开重图页/隐藏搜索窗立即释放 RenderImage 纹理与历史缩略图；
//   - L1 单窗隐藏精准回收：隐藏浮窗（托盘/超级面板/提醒/非驻留搜索）超时后真正
//     `window.remove_window()` 销毁 D3D11 SwapChain，立省 20~45 MB/窗；
//   - L2 双模式共存（用户自选，与 SystemResourceProfile 硬件画像联动）：
//       * WarmStandby（默认推荐 · 极速热待命）：关闭窗口后自动销毁空闲窗释放全部 D3D11
//         SwapChain 帧缓冲并执行工作集软修剪，仅留 ~10~18 MB 空壳换取右键托盘与 Alt+Space
//         永久 15ms 级瞬弹；
//       * AutoExit（极客省内存 · 智能退场归零）：全窗归零后 SSD 45s / HDD 10min 优雅
//         退出进程，后台内存彻底归 0.0 MB（托盘/热键/待办提醒守护仍由 2MB 主引擎承接）；
//   - L3 一键显式修剪：响应性能页「立即释放闲置内存」即时清缓存 + 销毁隐藏浮窗 + 修剪。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use serde_json::json;
use tools3000_ipc_client::emit_event;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

pub const POPUP_IDLE_DESTROY_SSD_SECS: u64 = 45;
pub const POPUP_IDLE_DESTROY_HDD_SECS: u64 = 120;
pub const SEARCH_IDLE_DESTROY_SSD_SECS: u64 = 180;
pub const SEARCH_IDLE_DESTROY_HDD_SECS: u64 = 600;
pub const ZERO_WINDOW_EXIT_SSD_SECS: u64 = 45;
pub const ZERO_WINDOW_EXIT_HDD_SECS: u64 = 600;
pub const REMINDER_IDLE_DESTROY_SECS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuiMemoryPolicy {
    /// 智能退场归零（极客省内存）：全部窗口关闭/销毁且静置达标后进程优雅退出（0 MB）
    AutoExit,
    /// 极速热待命（默认推荐）：销毁空闲窗释放显存帧缓冲后保留 ~10~18 MB 空壳进程（15ms 级瞬弹）
    WarmStandby,
}

impl GpuiMemoryPolicy {
    pub fn from_id(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_exit" | "exit" | "zero" => Self::AutoExit,
            _ => Self::WarmStandby,
        }
    }

    #[cfg(test)]
    pub fn as_str(self) -> &'static str {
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
}

impl Default for GpuiMemoryConfig {
    fn default() -> Self {
        Self {
            policy: GpuiMemoryPolicy::WarmStandby,
            keep_search_resident: false,
            is_hdd: false,
        }
    }
}

impl GpuiMemoryConfig {
    /// 隐藏浮窗（托盘菜单 / 超级面板）的销毁宽限时长
    pub fn popup_idle_destroy_delay(self) -> Duration {
        Duration::from_secs(if self.is_hdd {
            POPUP_IDLE_DESTROY_HDD_SECS
        } else {
            POPUP_IDLE_DESTROY_SSD_SECS
        })
    }

    /// 隐藏秒搜窗口的销毁宽限时长（若用户启用「搜索窗口常驻秒开」，返回 None 永不销毁）
    pub fn search_idle_destroy_delay(self) -> Option<Duration> {
        if self.keep_search_resident {
            return None;
        }
        Some(Duration::from_secs(if self.is_hdd {
            SEARCH_IDLE_DESTROY_HDD_SECS
        } else {
            SEARCH_IDLE_DESTROY_SSD_SECS
        }))
    }

    /// 全窗归零后的进程优雅退场宽限时长（仅 AutoExit 模式生效，WarmStandby 返回 None）
    pub fn zero_window_exit_delay(self) -> Option<Duration> {
        match self.policy {
            GpuiMemoryPolicy::AutoExit => Some(Duration::from_secs(if self.is_hdd {
                ZERO_WINDOW_EXIT_HDD_SECS
            } else {
                ZERO_WINDOW_EXIT_SSD_SECS
            })),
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
    fn gpui_memory_policy_respects_ssd_hdd_and_dual_mode_budgets() {
        // 方案 A 默认策略：极速热待命（关窗销毁帧缓冲 + 空壳 15ms 瞬弹，永不误杀进程）
        let default_cfg = GpuiMemoryConfig::default();
        assert_eq!(default_cfg.policy, GpuiMemoryPolicy::WarmStandby);
        assert_eq!(default_cfg.popup_idle_destroy_delay(), Duration::from_secs(45));
        assert_eq!(default_cfg.search_idle_destroy_delay(), Some(Duration::from_secs(180)));
        assert_eq!(default_cfg.zero_window_exit_delay(), None);

        // 显式选择「智能退场归零」时：SSD 45s / HDD 600s 优雅退出至 0 MB
        let ssd_auto = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id("auto_exit"),
            keep_search_resident: false,
            is_hdd: false,
        };
        assert_eq!(ssd_auto.policy, GpuiMemoryPolicy::AutoExit);
        assert_eq!(ssd_auto.zero_window_exit_delay(), Some(Duration::from_secs(45)));

        let hdd_auto = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::AutoExit,
            keep_search_resident: false,
            is_hdd: true,
        };
        assert_eq!(hdd_auto.popup_idle_destroy_delay(), Duration::from_secs(120));
        assert_eq!(hdd_auto.search_idle_destroy_delay(), Some(Duration::from_secs(600)));
        assert_eq!(hdd_auto.zero_window_exit_delay(), Some(Duration::from_secs(600)));

        let warm_resident = GpuiMemoryConfig {
            policy: GpuiMemoryPolicy::from_id("warm_standby"),
            keep_search_resident: true,
            is_hdd: false,
        };
        assert_eq!(warm_resident.policy.as_str(), "warm_standby");
        assert_eq!(warm_resident.search_idle_destroy_delay(), None);
        assert_eq!(warm_resident.zero_window_exit_delay(), None);
    }
}
