// ─────────────────────────────────────────────────────────────────────────────
// maximize_guard.rs — 无边框窗口最大化安全工作区几何引擎与全屏覆盖守卫 (Issue #444)
//
// 职责（纯底层零反向依赖，x64 / ARM64 全兼容）：
//   1. 精确计算无边框窗口最大化后的目标客户区矩形 (`compute_maximized_work_rect`)，
//      严格贴合 `MONITORINFO.rcWork` 绝不遮挡任务栏、4 边 0 溢出 0 裁切；
//   2. 多屏异构 DPI 探测自动隐藏任务栏 (`ABS_AUTOHIDE` + `ABM_GETAUTOHIDEBAREX`) 并保留 2px 边缘唤醒热区，
//      同时在 `rcWork == rcMonitor` 且启用硬件半透 DWM 材质时底部安全退让 1px，
//      物理阻断 Windows 11 DWM 全屏 DirectFlip 撤销 Mica/MicaAlt/Acrylic 暴露 `(0,0,0,0)` 纯黑底色；
//   3. 统一收敛 `WM_GETMINMAXINFO` / `WM_WINDOWPOSCHANGING` 溢出收敛裁决与全屏覆盖状态 O(1) 缓存。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, ABM_GETSTATE,
    ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongPtrW, IsIconic, IsWindow, GWL_STYLE, MONITORINFOF_PRIMARY,
    SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME, WS_CAPTION, WS_THICKFRAME,
};

/// 自动隐藏任务栏所在边保留的避让像素（兼顾边缘唤醒热区与打破 Windows 11 DWM 全屏 DirectFlip 判定）
pub const AUTOHIDE_TASKBAR_INSET_PX: i32 = 2;
/// 当显示器工作区与物理整屏完全重合且窗口启用硬件半透 DWM 材质时的底部安全退让像素（阻断 DWM 撤销 Mica 暴露纯黑底色）
pub const FULLSCREEN_DWM_GUARD_INSET_PX: i32 = 1;
/// 最大化外框覆盖目标工作区的最小百分比阈值：低于此尺度视为非最大化/分屏/异常缩框，严禁盲目覆写客户区
pub const MAXIMIZED_OUTER_COVERAGE_PERCENT: i32 = 85;
/// 最大化显现自愈最小覆盖百分比阈值：真实外框宽高低于目标最大化外框 95% 立即判定为异常缩框
pub const MAXIMIZED_HEAL_COVERAGE_PERCENT: i32 = 95;
/// 最大化显现自愈像素容差：允许常规边框/任务栏微小差异，短缺或原点偏移超过 32px 立即判定需自愈
pub const MAXIMIZED_HEAL_TOLERANCE_PX: i32 = 32;

/// 物理像素矩形（支持多屏负坐标与跨 DPI 纯逻辑几何计算）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PhysicalRect {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    #[inline]
    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }
}

impl From<RECT> for PhysicalRect {
    #[inline]
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

impl From<PhysicalRect> for RECT {
    #[inline]
    fn from(r: PhysicalRect) -> Self {
        RECT {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

/// Windows 自动隐藏任务栏停靠边（与 Shell `ABE_*` 一一对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoHideTaskbarEdge {
    None,
    Left,
    Top,
    Right,
    Bottom,
}

impl AutoHideTaskbarEdge {
    #[inline]
    pub const fn from_shell_edge(edge: u32) -> Self {
        match edge {
            ABE_LEFT => Self::Left,
            ABE_TOP => Self::Top,
            ABE_RIGHT => Self::Right,
            ABE_BOTTOM => Self::Bottom,
            _ => Self::None,
        }
    }
}

/// 纯函数：计算无边框窗口最大化后的精准安全客户区矩形（根治 Issue #444 覆盖任务栏与 DWM 全屏黑底）：
/// 1. 常规常驻任务栏场景 (`work != monitor`)：严格贴合 `work`（支持底/顶/左/右任意任务栏及多屏负坐标），
///    4 边 0 溢出、0 裁切，绝不遮挡任务栏；
/// 2. 自动隐藏任务栏场景 (`work == monitor && autohide_edge != None`)：在任务栏停靠边内缩
///    `AUTOHIDE_TASKBAR_INSET_PX` (2px)，既保障鼠标滑至屏边可正常呼出任务栏，又物理打破 DWM 全屏判定；
/// 3. 无任务栏副屏且启用硬件半透材质 (`work == monitor && preserve_backdrop_guard`)：
///    底部安全退让 `FULLSCREEN_DWM_GUARD_INSET_PX` (1px)，防止窗口客户端精确贴满 `rcMonitor` 触发
///    Windows 11 DWM 全屏优化撤销 `Mica`/`MicaAlt`/`Acrylic` 暴露 D3D11 `(0,0,0,0)` 纯黑底色。
pub fn compute_maximized_work_rect(
    monitor: PhysicalRect,
    work: PhysicalRect,
    autohide_edge: AutoHideTaskbarEdge,
    preserve_backdrop_guard: bool,
) -> PhysicalRect {
    let mut target = if work.is_valid() {
        if monitor.is_valid() {
            let clamped = PhysicalRect::new(
                work.left.max(monitor.left),
                work.top.max(monitor.top),
                work.right.min(monitor.right),
                work.bottom.min(monitor.bottom),
            );
            if clamped.is_valid() {
                clamped
            } else {
                monitor
            }
        } else {
            work
        }
    } else {
        monitor
    };

    if !target.is_valid() || !monitor.is_valid() {
        return target;
    }

    if target == monitor {
        match autohide_edge {
            AutoHideTaskbarEdge::Bottom => {
                if target.height() > AUTOHIDE_TASKBAR_INSET_PX {
                    target.bottom -= AUTOHIDE_TASKBAR_INSET_PX;
                }
            }
            AutoHideTaskbarEdge::Top => {
                if target.height() > AUTOHIDE_TASKBAR_INSET_PX {
                    target.top += AUTOHIDE_TASKBAR_INSET_PX;
                }
            }
            AutoHideTaskbarEdge::Left => {
                if target.width() > AUTOHIDE_TASKBAR_INSET_PX {
                    target.left += AUTOHIDE_TASKBAR_INSET_PX;
                }
            }
            AutoHideTaskbarEdge::Right => {
                if target.width() > AUTOHIDE_TASKBAR_INSET_PX {
                    target.right -= AUTOHIDE_TASKBAR_INSET_PX;
                }
            }
            AutoHideTaskbarEdge::None => {
                if preserve_backdrop_guard && target.height() > FULLSCREEN_DWM_GUARD_INSET_PX {
                    target.bottom -= FULLSCREEN_DWM_GUARD_INSET_PX;
                }
            }
        }
    }

    target
}

/// 纯函数：计算 `WM_GETMINMAXINFO` 的 `(ptMaxPosition.x, ptMaxPosition.y, ptMaxSize.x, ptMaxSize.y)`
/// - `ptMaxPosition` 相对于当前显示器 `monitor.left / monitor.top` 偏移；
/// - 带 `WS_CAPTION | WS_THICKFRAME` 的标准无边框窗四周外扩 `(frame_x, frame_y)` 以隐藏隐形缩放框；
/// - 剥离 `WS_CAPTION` 的纯无边框窗传 `(0, 0)` 直接精准贴合 `target_client`。
#[inline]
pub fn compute_minmax_maximize_bounds(
    monitor: PhysicalRect,
    target_client: PhysicalRect,
    frame_x: i32,
    frame_y: i32,
) -> (i32, i32, i32, i32) {
    let fx = frame_x.max(0);
    let fy = frame_y.max(0);
    let outer_left = target_client.left.saturating_sub(fx);
    let outer_top = target_client.top.saturating_sub(fy);
    let outer_right = target_client.right.saturating_add(fx);
    let outer_bottom = target_client.bottom.saturating_add(fy);
    (
        outer_left.saturating_sub(monitor.left),
        outer_top.saturating_sub(monitor.top),
        outer_right.saturating_sub(outer_left).max(1),
        outer_bottom.saturating_sub(outer_top).max(1),
    )
}

/// 纯函数：按目标安全客户区与窗口标题栏/缩放框厚度计算期望最大化物理外框（单一事实源）
#[inline]
pub const fn compute_desired_maximized_outer_rect(
    target_client: PhysicalRect,
    has_caption: bool,
    frame_x: i32,
    frame_y: i32,
) -> PhysicalRect {
    let fx = if has_caption && frame_x > 0 {
        frame_x
    } else {
        0
    };
    let fy = if has_caption && frame_y > 0 {
        frame_y
    } else {
        0
    };
    PhysicalRect::new(
        target_client.left.saturating_sub(fx),
        target_client.top.saturating_sub(fy),
        target_client.right.saturating_add(fx),
        target_client.bottom.saturating_add(fy),
    )
}

/// 纯函数：将屏幕物理矩形换算为 Win32 `WINDOWPLACEMENT::rcNormalPosition` 工作区坐标系
/// （减去主显示器工作区原点偏移，消除顶部/左侧停靠任务栏引起的坐标漂移）。
#[inline]
pub const fn screen_rect_to_workspace_rect(
    screen: PhysicalRect,
    primary_work_origin: (i32, i32),
) -> PhysicalRect {
    PhysicalRect::new(
        screen.left.saturating_sub(primary_work_origin.0),
        screen.top.saturating_sub(primary_work_origin.1),
        screen.right.saturating_sub(primary_work_origin.0),
        screen.bottom.saturating_sub(primary_work_origin.1),
    )
}

/// 纯函数：将 Win32 `WINDOWPLACEMENT::rcNormalPosition` 工作区坐标系还原为屏幕物理矩形
/// （加回主显示器工作区原点偏移）。
#[inline]
pub const fn workspace_rect_to_screen_rect(
    workspace: PhysicalRect,
    primary_work_origin: (i32, i32),
) -> PhysicalRect {
    PhysicalRect::new(
        workspace.left.saturating_add(primary_work_origin.0),
        workspace.top.saturating_add(primary_work_origin.1),
        workspace.right.saturating_add(primary_work_origin.0),
        workspace.bottom.saturating_add(primary_work_origin.1),
    )
}

/// 纯函数（Issue #525 几何不变量护城河）：裁决最大化态 `WM_NCCALCSIZE` 对 `params.rgrc[0]` 的安全收敛结果。
///
/// 铁律不变量：
/// - 绝对禁止把客户区撑大超过 `incoming_outer` 的真实物理边界；
/// - 仅当 `incoming_outer` 确实达到最大化尺度（宽高均 >= `target_client` 的 85%）时，
///   取 `incoming_outer` 与 `target_client` 的交集（仅向内裁剪，绝不向外扩张）；
/// - 一旦 `incoming_outer` 远小于 `target_client`（如 `WS_MAXIMIZE` 窗被意外缩成 1950px 外框），
///   返回 `None` 透传，物理阻断“Win32 外框 1950px vs GPUI SwapChain/客户区 2880px”撕裂！
#[inline]
pub fn clamp_maximized_nccalcsize_rect(
    incoming_outer: PhysicalRect,
    target_client: PhysicalRect,
) -> Option<PhysicalRect> {
    if !incoming_outer.is_valid() || !target_client.is_valid() {
        return None;
    }
    let near_full_w = incoming_outer.width()
        >= (target_client.width() * MAXIMIZED_OUTER_COVERAGE_PERCENT) / 100;
    let near_full_h = incoming_outer.height()
        >= (target_client.height() * MAXIMIZED_OUTER_COVERAGE_PERCENT) / 100;
    if !near_full_w || !near_full_h {
        return None;
    }
    let clamped = PhysicalRect::new(
        incoming_outer.left.max(target_client.left),
        incoming_outer.top.max(target_client.top),
        incoming_outer.right.min(target_client.right),
        incoming_outer.bottom.min(target_client.bottom),
    );
    if clamped.is_valid() {
        Some(clamped)
    } else {
        None
    }
}

/// 纯函数（Issue #525 显现自愈判定）：检测已带 `WS_MAXIMIZE` 窗口的真实外框是否显著小于
/// 或显著偏离目标显示器的期望最大化外框（如 2880x1800 @ 200% 下卡在 1950x1084 缩框态）。
///
/// 正常最大化态（含边框微小误差、自动隐藏任务栏 2px 避让、DWM 1px 防护）返回 `false` 绝不误触发。
#[inline]
pub fn should_heal_shrunken_maximized_window(
    window_rect: PhysicalRect,
    target_outer: PhysicalRect,
) -> bool {
    if !window_rect.is_valid() || !target_outer.is_valid() {
        return false;
    }
    let target_w = target_outer.width();
    let target_h = target_outer.height();
    let cur_w = window_rect.width();
    let cur_h = window_rect.height();

    let width_shrunk = cur_w < (target_w * MAXIMIZED_HEAL_COVERAGE_PERCENT) / 100
        || (target_w - cur_w) > MAXIMIZED_HEAL_TOLERANCE_PX;
    let height_shrunk = cur_h < (target_h * MAXIMIZED_HEAL_COVERAGE_PERCENT) / 100
        || (target_h - cur_h) > MAXIMIZED_HEAL_TOLERANCE_PX;
    let origin_shifted = (window_rect.left - target_outer.left).abs()
        > MAXIMIZED_HEAL_TOLERANCE_PX
        || (window_rect.top - target_outer.top).abs() > MAXIMIZED_HEAL_TOLERANCE_PX;

    width_shrunk || height_shrunk || origin_shifted
}

/// 纯函数：在 `WM_WINDOWPOSCHANGING` 中裁决最大化窗口是否溢出目标外框（例如盖住任务栏或全屏边界）；
/// 仅在 `proposed` 任一边超出 `desired_outer` 且确实具备覆盖屏幕尺度时返回收缩后的精确 `desired_outer`，
/// 绝不误放大正常分屏或正在还原的窗口。
#[inline]
pub fn clamp_maximized_windowpos_rect(
    proposed: PhysicalRect,
    desired_outer: PhysicalRect,
) -> Option<PhysicalRect> {
    if !proposed.is_valid() || !desired_outer.is_valid() {
        return None;
    }
    let overflows = proposed.left < desired_outer.left
        || proposed.top < desired_outer.top
        || proposed.right > desired_outer.right
        || proposed.bottom > desired_outer.bottom;
    if !overflows {
        return None;
    }
    let near_full_w =
        proposed.width() >= (desired_outer.width() * MAXIMIZED_OUTER_COVERAGE_PERCENT) / 100;
    let near_full_h =
        proposed.height() >= (desired_outer.height() * MAXIMIZED_OUTER_COVERAGE_PERCENT) / 100;
    if near_full_w && near_full_h {
        Some(desired_outer)
    } else {
        None
    }
}

/// 纯函数：判定窗口客户区屏幕矩形是否完全覆盖所在显示器物理整屏（可能触发 DWM 撤销 Mica/Acrylic 合成）
#[inline]
pub const fn is_rect_covering_full_monitor(
    client_screen: PhysicalRect,
    monitor: PhysicalRect,
) -> bool {
    monitor.is_valid()
        && client_screen.is_valid()
        && client_screen.left <= monitor.left
        && client_screen.top <= monitor.top
        && client_screen.right >= monitor.right
        && client_screen.bottom >= monitor.bottom
}

/// 纯函数：识别 `WM_SETTINGCHANGE` 是否为系统沉浸主题色变化广播 (`"ImmersiveColorSet"`)
#[inline]
pub fn is_immersive_color_set_setting_name(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("ImmersiveColorSet")
}

static FULL_MONITOR_COVERED_HWNDS: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();

fn full_monitor_covered_set() -> &'static Mutex<HashSet<isize>> {
    FULL_MONITOR_COVERED_HWNDS.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn set_hwnd_full_monitor_covered(hwnd: HWND, covered: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    if let Ok(mut set) = full_monitor_covered_set().lock() {
        if covered {
            set.insert(raw);
        } else {
            set.remove(&raw);
        }
    }
}

/// O(1) 无 Win32 系统调用查询：该 HWND 当前是否被守护子类标记为「覆盖显示器物理整屏」（供渲染热路径安全保底）
pub fn is_hwnd_flagged_full_monitor(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    full_monitor_covered_set()
        .lock()
        .ok()
        .map(|set| set.contains(&(hwnd.0 as isize)))
        .unwrap_or(false)
}

/// 实时探测指定 HWND 的客户区是否完全覆盖其所在显示器的物理整屏 `rcMonitor`
pub fn is_window_covering_full_monitor(hwnd: HWND) -> bool {
    if hwnd.0.is_null()
        || !unsafe { IsWindow(Some(hwnd)).as_bool() }
        || unsafe { IsIconic(hwnd).as_bool() }
    {
        return false;
    }
    unsafe {
        let mut cr = RECT::default();
        if GetClientRect(hwnd, &mut cr).is_err() {
            return false;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return false;
        }
        let client_screen = PhysicalRect::new(
            origin.x,
            origin.y,
            origin.x + (cr.right - cr.left),
            origin.y + (cr.bottom - cr.top),
        );
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }
        is_rect_covering_full_monitor(client_screen, PhysicalRect::from(mi.rcMonitor))
    }
}

unsafe fn detect_autohide_taskbar_edge_for_monitor(
    monitor: PhysicalRect,
    is_primary: bool,
) -> AutoHideTaskbarEdge {
    let mut state_abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut state_abd) };
    if (state & (ABS_AUTOHIDE as usize)) == 0 {
        return AutoHideTaskbarEdge::None;
    }

    for edge in [ABE_BOTTOM, ABE_TOP, ABE_LEFT, ABE_RIGHT] {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            uEdge: edge,
            rc: monitor.into(),
            ..Default::default()
        };
        if unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut abd) } != 0 {
            return AutoHideTaskbarEdge::from_shell_edge(edge);
        }
    }

    if is_primary {
        let mut pos_abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut pos_abd) } != 0 {
            let detected = AutoHideTaskbarEdge::from_shell_edge(pos_abd.uEdge);
            if detected != AutoHideTaskbarEdge::None {
                return detected;
            }
        }
        return AutoHideTaskbarEdge::Bottom;
    }

    AutoHideTaskbarEdge::None
}

pub(crate) unsafe fn query_maximized_bounds_for_monitor(
    hmon: HMONITOR,
    preserve_backdrop_guard: bool,
) -> Option<(PhysicalRect, PhysicalRect, PhysicalRect, bool)> {
    if hmon.0.is_null() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        return None;
    }
    let monitor = PhysicalRect::from(mi.rcMonitor);
    let work = PhysicalRect::from(mi.rcWork);
    let is_primary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
    let autohide_edge = if work == monitor {
        unsafe { detect_autohide_taskbar_edge_for_monitor(monitor, is_primary) }
    } else {
        AutoHideTaskbarEdge::None
    };
    let target_client =
        compute_maximized_work_rect(monitor, work, autohide_edge, preserve_backdrop_guard);
    Some((monitor, work, target_client, is_primary))
}

/// 查询主显示器工作区相对其物理原点的偏移 `(rcWork.left - rcMonitor.left, rcWork.top - rcMonitor.top)`
/// 用于 Win32 `WINDOWPLACEMENT::rcNormalPosition` 工作区坐标与屏幕坐标精确互转。
pub fn query_primary_monitor_work_origin() -> (i32, i32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if hmon.0.is_null() {
            return (0, 0);
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return (0, 0);
        }
        (
            mi.rcWork.left.saturating_sub(mi.rcMonitor.left),
            mi.rcWork.top.saturating_sub(mi.rcMonitor.top),
        )
    }
}

/// 按指定 `HMONITOR` 读取其有效 DPI（跨屏混合 DPI 时确保使用目标显示器而非旧窗口 DPI 计算边框厚度）
pub(crate) unsafe fn query_monitor_effective_dpi(hmon: HMONITOR) -> Option<u32> {
    if hmon.0.is_null() {
        return None;
    }
    let mut dpi_x: u32 = 0;
    let mut dpi_y: u32 = 0;
    if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() }
        && dpi_x >= 96
    {
        Some(dpi_x)
    } else {
        None
    }
}

/// 按指定 DPI 查询标准可调窗口 (`WS_THICKFRAME`) 单边非客户区缩放边框物理像素厚度 `(frame_x, frame_y)`。
/// 单一事实源：供最大化外框收敛、外框↔客户区坐标系换算共用，彻底消除 100%/125%/150%/200% DPI 边框偏差。
pub fn resize_frame_thickness_for_dpi(dpi: u32) -> (i32, i32) {
    let eff_dpi = if dpi < 96 { 96 } else { dpi };
    unsafe {
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, eff_dpi);
        let fx = GetSystemMetricsForDpi(SM_CXSIZEFRAME, eff_dpi) + pad;
        let fy = GetSystemMetricsForDpi(SM_CYSIZEFRAME, eff_dpi) + pad;
        (fx.max(0), fy.max(0))
    }
}

pub(crate) unsafe fn window_resize_frame_thickness(hwnd: HWND) -> (i32, i32) {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    if (style & (WS_THICKFRAME.0 as isize)) == 0 {
        return (0, 0);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    resize_frame_thickness_for_dpi(if dpi == 0 { 96 } else { dpi })
}

pub(crate) unsafe fn window_resize_frame_thickness_for_monitor(
    hwnd: HWND,
    hmon: HMONITOR,
) -> (i32, i32) {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    if (style & (WS_THICKFRAME.0 as isize)) == 0 {
        return (0, 0);
    }
    let dpi = unsafe { query_monitor_effective_dpi(hmon) }.unwrap_or_else(|| {
        let d = unsafe { GetDpiForWindow(hwnd) };
        if d == 0 {
            96
        } else {
            d
        }
    });
    resize_frame_thickness_for_dpi(dpi)
}

/// 单一事实源：计算指定窗口在目标显示器 `hmon` 上的期望最大化物理外框矩形（支持异构 DPI、
/// 常驻/自动隐藏任务栏避让与 DWM 半透材质全屏保护），供复显落位与消息钩子共用。
pub fn query_desired_maximized_outer_rect_for_monitor(
    hwnd: HWND,
    hmon: HMONITOR,
    preserve_backdrop_guard: bool,
) -> Option<PhysicalRect> {
    if hwnd.0.is_null() || hmon.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    unsafe {
        let (_mon, _work, target_client, _is_primary) =
            query_maximized_bounds_for_monitor(hmon, preserve_backdrop_guard)?;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let has_caption = (style & (WS_CAPTION.0 as isize)) == (WS_CAPTION.0 as isize);
        let (fx, fy) = if has_caption {
            window_resize_frame_thickness_for_monitor(hwnd, hmon)
        } else {
            (0, 0)
        };
        Some(compute_desired_maximized_outer_rect(
            target_client,
            has_caption,
            fx,
            fy,
        ))
    }
}

pub(crate) unsafe fn is_immersive_color_set_lparam(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let ptr = lparam.0 as *const u16;
    let mut len = 0usize;
    unsafe {
        while len < 64 {
            if *ptr.add(len) == 0 {
                break;
            }
            len += 1;
        }
        if len == 0 {
            return false;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let name = String::from_utf16_lossy(slice);
        is_immersive_color_set_setting_name(&name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximized_work_rect_respects_taskbar_on_all_four_edges_without_overflow() {
        let mon = PhysicalRect::new(0, 0, 2560, 1440);

        // 底部常驻任务栏 (48px)：精准贴齐 rcWork，绝不覆盖任务栏，且 4 边 0 裁切
        let bottom_work = PhysicalRect::new(0, 0, 2560, 1392);
        assert_eq!(
            compute_maximized_work_rect(mon, bottom_work, AutoHideTaskbarEdge::None, true),
            bottom_work
        );

        // 顶部/左侧/右侧停靠任务栏：同样严格贴齐 rcWork
        let top_work = PhysicalRect::new(0, 48, 2560, 1440);
        assert_eq!(
            compute_maximized_work_rect(mon, top_work, AutoHideTaskbarEdge::None, true),
            top_work
        );
        let left_work = PhysicalRect::new(64, 0, 2560, 1440);
        assert_eq!(
            compute_maximized_work_rect(mon, left_work, AutoHideTaskbarEdge::None, true),
            left_work
        );
        let right_work = PhysicalRect::new(0, 0, 2496, 1440);
        assert_eq!(
            compute_maximized_work_rect(mon, right_work, AutoHideTaskbarEdge::None, true),
            right_work
        );
    }

    #[test]
    fn maximized_work_rect_insets_autohide_taskbar_edge_and_prevents_dwm_fullscreen_black() {
        let mon = PhysicalRect::new(0, 0, 3456, 2160);
        // 自动隐藏任务栏开启时 rcWork == rcMonitor
        let bottom = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::Bottom, true);
        assert_eq!(bottom, PhysicalRect::new(0, 0, 3456, 2160 - AUTOHIDE_TASKBAR_INSET_PX));
        assert!(!is_rect_covering_full_monitor(bottom, mon));

        let top = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::Top, true);
        assert_eq!(top, PhysicalRect::new(0, AUTOHIDE_TASKBAR_INSET_PX, 3456, 2160));
        assert!(!is_rect_covering_full_monitor(top, mon));

        let left = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::Left, true);
        assert_eq!(left, PhysicalRect::new(AUTOHIDE_TASKBAR_INSET_PX, 0, 3456, 2160));
        assert!(!is_rect_covering_full_monitor(left, mon));

        let right = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::Right, true);
        assert_eq!(right, PhysicalRect::new(0, 0, 3456 - AUTOHIDE_TASKBAR_INSET_PX, 2160));
        assert!(!is_rect_covering_full_monitor(right, mon));

        // 无任务栏副屏（rcWork == rcMonitor, edge == None）：
        // - 开启 Mica/Acrylic 半透材质 -> 底部安全退让 1px，彻底阻断 DWM 全屏撤销 Backdrop 暴露纯黑；
        // - 实体材质 (Solid/Warm, preserve_backdrop_guard = false) -> 允许全贴满无退让。
        let backdrop_guarded =
            compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::None, true);
        assert_eq!(
            backdrop_guarded,
            PhysicalRect::new(0, 0, 3456, 2160 - FULLSCREEN_DWM_GUARD_INSET_PX)
        );
        assert!(!is_rect_covering_full_monitor(backdrop_guarded, mon));

        let opaque_full = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::None, false);
        assert_eq!(opaque_full, mon);
    }

    #[test]
    fn maximized_work_rect_and_minmax_handle_negative_secondary_monitor_and_hidpi() {
        // 左侧负坐标副屏 (-1920, -120) .. (0, 960)，底部 40px 任务栏，125% DPI 边框 10px
        let mon = PhysicalRect::new(-1920, -120, 0, 960);
        let work = PhysicalRect::new(-1920, -120, 0, 920);
        let target = compute_maximized_work_rect(mon, work, AutoHideTaskbarEdge::None, true);
        assert_eq!(target, work);

        // 纯无边框 (frame = 0,0)：ptMaxPosition 相对显示器原点为 (0,0)，尺寸严格为工作区 1920x1040
        let (px0, py0, sx0, sy0) = compute_minmax_maximize_bounds(mon, target, 0, 0);
        assert_eq!((px0, py0, sx0, sy0), (0, 0, 1920, 1040));

        // 带 WS_CAPTION|WS_THICKFRAME (frame = 10,10)：外框四边外扩 10px，客户区经 WM_NCCALCSIZE 仍精确为 work
        let (px1, py1, sx1, sy1) = compute_minmax_maximize_bounds(mon, target, 10, 10);
        assert_eq!((px1, py1, sx1, sy1), (-10, -10, 1940, 1060));

        // 左侧自动隐藏副屏：仅左侧内缩 2px，不越出负坐标边界
        let left_auto = compute_maximized_work_rect(mon, mon, AutoHideTaskbarEdge::Left, true);
        assert_eq!(left_auto, PhysicalRect::new(-1918, -120, 0, 960));
        let (px2, py2, sx2, sy2) = compute_minmax_maximize_bounds(mon, left_auto, 0, 0);
        assert_eq!((px2, py2, sx2, sy2), (2, 0, 1918, 1080));
    }

    #[test]
    fn windowpos_clamp_stops_taskbar_overflow_without_disturbing_normal_or_snapped_windows() {
        // 3456x2160@150% (frame=11)，目标最大化外框 (-11,-11)-(3467,2099)
        let desired_outer = PhysicalRect::new(-11, -11, 3467, 2099);

        // 缺陷复现场景：最大化溢出盖住任务栏 (-11,-11)-(3467,2171) -> 必须立即收敛至 desired_outer
        let overflowing = PhysicalRect::new(-11, -11, 3467, 2171);
        assert_eq!(
            clamp_maximized_windowpos_rect(overflowing, desired_outer),
            Some(desired_outer)
        );

        // 已精确贴齐 desired_outer -> None（零多余改写）
        assert_eq!(
            clamp_maximized_windowpos_rect(desired_outer, desired_outer),
            None
        );

        // 左半屏 Aero Snap (0,0)-(1728,2088) -> 不触发误放大
        let left_snap = PhysicalRect::new(0, 0, 1728, 2088);
        assert_eq!(clamp_maximized_windowpos_rect(left_snap, desired_outer), None);
    }

    #[test]
    fn full_monitor_detection_and_immersive_color_setting_matching_are_exact() {
        let mon = PhysicalRect::new(0, 0, 1920, 1080);
        assert!(is_rect_covering_full_monitor(
            PhysicalRect::new(0, 0, 1920, 1080),
            mon
        ));
        assert!(is_rect_covering_full_monitor(
            PhysicalRect::new(-8, -8, 1928, 1088),
            mon
        ));
        assert!(!is_rect_covering_full_monitor(
            PhysicalRect::new(0, 0, 1920, 1079),
            mon
        ));
        assert!(!is_rect_covering_full_monitor(
            PhysicalRect::new(0, 0, 1920, 1040),
            mon
        ));

        assert!(is_immersive_color_set_setting_name("ImmersiveColorSet"));
        assert!(is_immersive_color_set_setting_name("immersivecolorset"));
        assert!(!is_immersive_color_set_setting_name("Environment"));
        assert!(!is_immersive_color_set_setting_name(""));
    }
}
