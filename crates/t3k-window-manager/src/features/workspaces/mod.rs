// ─────────────────────────────────────────────────────────────────────────────
// features/workspaces/mod.rs — Workspaces v2：纯算法核心（事件队列/抑制门禁/目标落位/状态纠偏）
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(feature = "windows-pal")]
mod win_host;
#[cfg(feature = "windows-pal")]
pub use win_host::*;

#[cfg(test)]
mod tests;

use crate::core::config::{WindowKitConfig, WorkspaceAppEntry, WorkspaceProfile, ZoneLayoutType};
use crate::core::constants::{
    WORKSPACE_POST_VERIFY_TOLERANCE_PX,
};
#[cfg(feature = "windows-pal")]
use crate::core::constants::WM_WK_INTERNAL_WORKSPACE_PROGRESS;
use crate::core::geometry::{
    clamp_i32_safe, max_edge_diff_px, merge_zone_rects, resolve_zone_by_index, RectI,
};
use crate::core::topology::{
    match_monitor_with_fallback, MonitorMatchQuality,
};
use crate::core::win_utils::MonitorInfo;
use std::collections::HashSet;
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
#[cfg(feature = "windows-pal")]
use std::ffi::c_void;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

// 1. 后台编排线程 -> 主线程无阻塞回调事件队列（零锁死风险）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum WorkspaceRuntimeEvent {
    BindSnapLayout {
        monitor_id: String,
        desktop_id: String,
        layout_id: String,
    },
    MinimizeWindowToTray {
        hwnd_raw: isize,
    },
    ApplySceneWindowState {
        hwnd_raw: isize,
        always_on_top: bool,
        opacity_percent: u8,
    },
    Progress {
        workspace_name: String,
        placed: usize,
        total: usize,
        collapsed_screens: usize,
        finished: bool,
    },
}

pub(super) fn event_queue() -> &'static Mutex<Vec<WorkspaceRuntimeEvent>> {
    static Q: OnceLock<Mutex<Vec<WorkspaceRuntimeEvent>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Vec::new()))
}

pub(super) fn push_runtime_event(ctrl_raw: isize, evt: WorkspaceRuntimeEvent) {
    if let Ok(mut q) = event_queue().lock() {
        q.push(evt);
    }
    #[cfg(feature = "windows-pal")]
    if ctrl_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(ctrl_raw as *mut c_void)),
                WM_WK_INTERNAL_WORKSPACE_PROGRESS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
    #[cfg(not(feature = "windows-pal"))]
    let _ = ctrl_raw;
}

/// 由主线程在收到 WM_WK_INTERNAL_WORKSPACE_PROGRESS 时一次性取出全部待处理事件
pub fn drain_workspace_runtime_events() -> Vec<WorkspaceRuntimeEvent> {
    if let Ok(mut q) = event_queue().lock() {
        std::mem::take(&mut *q)
    } else {
        Vec::new()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 1.5 工作区启动期间 EVENT_OBJECT_SHOW 抑制门禁（消除 rememberLastZone / centerNewWindows 左右手互搏）
// ─────────────────────────────────────────────────────────────────────────────

/// 单调时钟原点（用于把 Instant 映射为原子毫秒截止戳，实现非启动期 0 锁、0 进程查询的亚纳秒快路径）
pub(super) fn suppression_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

#[inline]
pub(super) fn monotonic_ms_now() -> u64 {
    suppression_epoch().elapsed().as_millis().min(u64::MAX as u128) as u64 + 1
}

/// 原子截止时间戳（相对 suppression_epoch 的毫秒数；0 表示当前无抑制）
pub(super) static SUPPRESSION_FAST_DEADLINE_MS: AtomicU64 = AtomicU64::new(0);

/// 线程安全的工作区启动抑制窗口状态机（可脱离 Win32 独立单元测试）
#[derive(Debug, Default)]
pub(super) struct WorkspaceLaunchSuppression {
    active_launches: u32,
    grace_until: Option<Instant>,
    suppressed_processes: HashSet<String>,
    suppressed_hwnds: HashSet<isize>,
    suppress_uwp_fallback: bool,
}

impl WorkspaceLaunchSuppression {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn begin_launch(
        &mut self,
        process_names: impl IntoIterator<Item = String>,
        has_uwp_without_proc: bool,
        now: Instant,
    ) {
        self.prune_if_expired(now);
        self.active_launches = self.active_launches.saturating_add(1);
        self.grace_until = None;
        if has_uwp_without_proc {
            self.suppress_uwp_fallback = true;
            self.suppressed_processes
                .insert("applicationframehost.exe".to_string());
        }
        for name in process_names {
            let norm = name.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                self.suppressed_processes.insert(norm);
            }
        }
    }

    pub(super) fn register_hwnd(&mut self, hwnd_raw: isize, process_name: Option<&str>, now: Instant) {
        if hwnd_raw == 0 {
            return;
        }
        if self.active_launches == 0 && self.grace_until.is_none_or(|until| now >= until) {
            return;
        }
        self.suppressed_hwnds.insert(hwnd_raw);
        if let Some(proc_name) = process_name {
            let norm = proc_name.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                self.suppressed_processes.insert(norm);
            }
        }
    }

    pub(super) fn finish_launch(&mut self, now: Instant, grace: Duration) {
        self.active_launches = self.active_launches.saturating_sub(1);
        if self.active_launches == 0 {
            let until = now + grace;
            self.grace_until = Some(match self.grace_until {
                Some(prev) if prev > until => prev,
                _ => until,
            });
        }
    }

    pub(super) fn is_active(&mut self, now: Instant) -> bool {
        self.prune_if_expired(now);
        self.active_launches > 0 || self.grace_until.is_some_and(|until| now < until)
    }

    pub(super) fn is_suppressed(&mut self, hwnd_raw: isize, process_name: &str, now: Instant) -> bool {
        if !self.is_active(now) {
            return false;
        }
        if hwnd_raw != 0 && self.suppressed_hwnds.contains(&hwnd_raw) {
            return true;
        }
        let norm = process_name.trim().to_ascii_lowercase();
        if !norm.is_empty() && self.suppressed_processes.contains(&norm) {
            return true;
        }
        self.suppress_uwp_fallback
    }

    fn prune_if_expired(&mut self, now: Instant) {
        if self.active_launches == 0
            && let Some(until) = self.grace_until
                && now >= until {
                    self.grace_until = None;
                    self.suppressed_processes.clear();
                    self.suppressed_hwnds.clear();
                    self.suppress_uwp_fallback = false;
                }
    }
}


/// 安置后二次稳态复核动作（专治 Chrome / Edge / VS Code / Electron / Explorer / WinUI3 冷启自我复位）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostPlacementCorrection {
    None,
    RestoreAndReposition,
    Maximize,
    Minimize,
}

/// 纯函数：判断已安置窗口当前真实视觉状态是否偏离工作区期望目标（<= 8px 容差不重放，> 8px 或最大/最小化态不符触发补拉）
pub fn evaluate_post_placement_correction(
    target_rect: Option<RectI>,
    expected_maximized: bool,
    expected_minimized: bool,
    actual_rect: Option<RectI>,
    actual_maximized: bool,
    actual_minimized: bool,
    user_dragging: bool,
) -> PostPlacementCorrection {
    if user_dragging {
        return PostPlacementCorrection::None;
    }
    if expected_minimized {
        return if actual_minimized {
            PostPlacementCorrection::None
        } else {
            PostPlacementCorrection::Minimize
        };
    }
    if expected_maximized {
        return if actual_maximized {
            PostPlacementCorrection::None
        } else {
            PostPlacementCorrection::Maximize
        };
    }
    // 期望普通还原态窗口：若被应用自行最大化/最小化则强力还原并重定位
    if actual_maximized || actual_minimized {
        return PostPlacementCorrection::RestoreAndReposition;
    }
    if let (Some(target), Some(actual)) = (target_rect, actual_rect)
        && max_edge_diff_px(target, actual) > WORKSPACE_POST_VERIFY_TOLERANCE_PX {
            return PostPlacementCorrection::RestoreAndReposition;
        }
    PostPlacementCorrection::None
}

// 3. Workspaces v2 异步编排启动引擎（整套工作区 + 任意单项独立启动）
// ─────────────────────────────────────────────────────────────────────────────

/// 单项独立启动模式（供前端工作台与原生 WorkspaceHubWindow 复用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleLaunchMode {
    /// 默认：文件夹聚焦已有窗口或按路径打开；IDE/应用聚焦同项目窗口或按项目路径启动
    Default,
    /// 在终端（Windows Terminal / PowerShell）中打开文件夹或项目目录
    Terminal,
    /// 将真实文件夹或项目路径（普通应用为 exe 路径）复制到剪贴板
    CopyPath,
}

impl SingleLaunchMode {
    pub fn from_str_value(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "terminal" | "open_terminal" => Self::Terminal,
            "copy" | "copy_path" | "copypath" => Self::CopyPath,
            _ => Self::Default,
        }
    }
}

/// 精确计算并放置工作区单个应用窗口（支持 4 级缺屏折叠、SnapZones 单/多区槽位、归一化自适应）
pub fn resolve_workspace_app_target_rect(
    app: &WorkspaceAppEntry,
    profile: &WorkspaceProfile,
    cfg: &WindowKitConfig,
    monitors: &[MonitorInfo],
) -> Option<RectI> {
    let matched = match_monitor_with_fallback(
        &app.monitor_id,
        &app.monitor_friendly,
        app.monitor_orientation,
        app.monitor_index,
        monitors,
    )?;
    let mon = matched.monitor;

    // 1. 若绑定了 SnapZones 分区槽位（单区或跨多区），优先贴合工作区关联布局或当前屏布局
    let zone_indices: Vec<usize> = if !app.zone_indices.is_empty() {
        app.zone_indices.clone()
    } else if let Some(zi) = app.zone_index {
        vec![zi]
    } else {
        Vec::new()
    };
    if !zone_indices.is_empty() {
        let layout = if !profile.bound_layout_id.trim().is_empty() {
            cfg.find_layout(&profile.bound_layout_id)
                .unwrap_or_else(|| cfg.resolve_layout_for_monitor(mon, None))
        } else {
            cfg.resolve_layout_for_monitor(mon, None)
        };
        if layout.layout_type != ZoneLayoutType::None {
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            if zone_indices.len() == 1 {
                if let Some(r) = resolve_zone_by_index(&zones, zone_indices[0]) {
                    return Some(r);
                }
            } else if let Some(merged) = merge_zone_rects(&zones, &zone_indices) {
                return Some(merged);
            }
        }
    }

    // 2. 缺屏/换屏/换分辨率时优先用归一化相对坐标按比例安全落地，绝不飞出屏幕外！
    if matches!(
        matched.quality,
        MonitorMatchQuality::HardwareFingerprint
            | MonitorMatchQuality::IndexFallback
            | MonitorMatchQuality::PrimaryFallback
    )
        && let Some(rel) = app.rel_rect {
            return Some(rel.resolve_in_work_area(mon.work_rect, 240, 160));
        }

    // 3. 精确同屏且有绝对矩形：当窗口尺寸不超出当前显示器工作区时像素级精确恢复；
    //    若同屏分辨率大幅缩水导致原绝对尺寸溢屏，则自动走 rel_rect 按比例无损还原
    if let Some(raw) = app.rect
        && matched.quality == MonitorMatchQuality::ExactId && mon.work_rect.intersect(&raw).is_some()
        {
            let fits_current_resolution =
                raw.width() <= mon.work_rect.width() + 24 && raw.height() <= mon.work_rect.height() + 24;
            if fits_current_resolution || app.rel_rect.is_none() {
                return Some(clamp_rect_inside_work(raw, mon.work_rect));
            }
        }

    // 4. 最终回退归一化相对坐标
    app.rel_rect
        .map(|rel| rel.resolve_in_work_area(mon.work_rect, 120, 80))
        .or_else(|| app.rect.map(|r| clamp_rect_inside_work(r, mon.work_rect)))
}

fn clamp_rect_inside_work(rect: RectI, work: RectI) -> RectI {
    if !work.is_valid() {
        return rect;
    }
    let w = clamp_i32_safe(rect.width(), 120.min(work.width()), work.width());
    let h = clamp_i32_safe(rect.height(), 80.min(work.height()), work.height());
    let x = clamp_i32_safe(rect.left, work.left, (work.right - w).max(work.left));
    let y = clamp_i32_safe(rect.top, work.top, (work.bottom - h).max(work.top));
    RectI::from_xywh(x, y, w, h)
}

