//! 托盘菜单多屏 / 负坐标 / 高 DPI / 第三方 Dock 锚点决议与双方向定位纯算法。
//!
//! 1:1 对照原 C++ `src/tray/TrayPlacement.h`，核心纯函数零 Win32 副作用，支持 100% 离线确定性单测。

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEFAULT_ICON_HIT_TOLERANCE_PX, DEFAULT_MAX_CURSOR_DEVIATION_PX, MONITOR_SEAM_SNAP_TOLERANCE_PX,
    TASKBAR_AND_OVERFLOW_CLASS_NAMES, XAML_CONTENT_BRIDGE_CLASS,
};

/// 物理像素屏幕坐标（支持主屏左侧/上方负坐标多屏拓扑）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

impl ScreenPoint {
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// 物理像素屏幕矩形（半开区间 `[left, right) x [top, bottom)`，兼容负坐标副屏）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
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
    pub const fn is_valid(&self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    #[inline]
    pub const fn center(&self) -> ScreenPoint {
        ScreenPoint {
            x: self.left + (self.right - self.left) / 2,
            y: self.top + (self.bottom - self.top) / 2,
        }
    }

    #[inline]
    pub const fn contains_with_tolerance(&self, pt: ScreenPoint, tol: i32) -> bool {
        let safe_tol = if tol > 0 { tol } else { 0 };
        pt.x >= self.left.saturating_sub(safe_tol)
            && pt.x <= self.right.saturating_add(safe_tol)
            && pt.y >= self.top.saturating_sub(safe_tol)
            && pt.y <= self.bottom.saturating_add(safe_tol)
    }
}

/// 托盘锚点决议输入快照（纯数据结构，支持多屏与第三方 Dock 场景）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayAnchorInput {
    pub requested_pt: ScreenPoint,
    pub has_requested_coords: bool,
    pub requested_monitor_id: usize,

    pub cursor_pt: ScreenPoint,
    pub has_cursor_pt: bool,
    pub cursor_monitor_id: usize,

    pub icon_rect: ScreenRect,
    pub has_icon_rect: bool,
    pub icon_monitor_id: usize,

    pub fallback_pt: ScreenPoint,
    pub max_cursor_deviation_px: i32,
    pub icon_hit_tolerance_px: i32,
}

impl Default for TrayAnchorInput {
    fn default() -> Self {
        Self {
            requested_pt: ScreenPoint::default(),
            has_requested_coords: false,
            requested_monitor_id: 0,
            cursor_pt: ScreenPoint::default(),
            has_cursor_pt: false,
            cursor_monitor_id: 0,
            icon_rect: ScreenRect::default(),
            has_icon_rect: false,
            icon_monitor_id: 0,
            fallback_pt: ScreenPoint::default(),
            max_cursor_deviation_px: DEFAULT_MAX_CURSOR_DEVIATION_PX,
            icon_hit_tolerance_px: DEFAULT_ICON_HIT_TOLERANCE_PX,
        }
    }
}

/// 托盘锚点决议输出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResolvedTrayAnchor {
    pub anchor: ScreenPoint,
    pub preferred_monitor_id: usize,
    pub used_cursor: bool,
}

/// 结合高 DPI 物理像素换算后的托盘卡片完整定位结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayWindowPlacement {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width_px: i32,
    pub height_px: i32,
    pub open_downward: bool,
    pub dpi: u32,
}

#[inline]
const fn abs_diff_i64(a: i32, b: i32) -> i64 {
    (a as i64 - b as i64).abs()
}

/// 按显示器 DPI 将逻辑 DIP 换算为物理像素（96 DPI = 100%，192 DPI = 200%）。
#[inline]
pub fn scale_dip_for_dpi(dip: i32, dpi: u32) -> i32 {
    let safe_dpi = if dpi == 0 { 96 } else { dpi };
    ((dip as f64) * (safe_dpi as f64) / 96.0).round() as i32
}

/// 纯函数：决议右键托盘菜单应锚定的物理坐标与首选显示器 ID。
///
/// 规则优先级：
/// 1. 消息显式携带坐标且落在有效显示器上时：若存在真实光标且跨屏或偏差超出 `max_cursor_deviation_px`
///    （如上下双屏交界线压边、混合 DPI 漂移或第三方 Dock 伪坐标 `(1, 0)`），果断采信真实光标；
/// 2. 消息未携带有效坐标时：若真实光标在同屏图标容差内则对齐图标中心，否则直接使用光标坐标；
/// 3. 无真实光标时回退原生图标中心，最终兜底 `fallback_pt`。
pub fn resolve_tray_menu_anchor(input: &TrayAnchorInput) -> ResolvedTrayAnchor {
    let requested_valid = input.has_requested_coords && input.requested_monitor_id != 0;
    let cursor_valid = input.has_cursor_pt && input.cursor_monitor_id != 0;
    let icon_valid =
        input.has_icon_rect && input.icon_monitor_id != 0 && input.icon_rect.is_valid();

    if requested_valid {
        if cursor_valid {
            let cross_monitor = input.requested_monitor_id != input.cursor_monitor_id;
            let max_dev = i64::from(input.max_cursor_deviation_px.max(0));
            let deviated_too_far = abs_diff_i64(input.requested_pt.x, input.cursor_pt.x) > max_dev
                || abs_diff_i64(input.requested_pt.y, input.cursor_pt.y) > max_dev;
            if cross_monitor || deviated_too_far {
                return ResolvedTrayAnchor {
                    anchor: input.cursor_pt,
                    preferred_monitor_id: input.cursor_monitor_id,
                    used_cursor: true,
                };
            }
        }
        return ResolvedTrayAnchor {
            anchor: input.requested_pt,
            preferred_monitor_id: input.requested_monitor_id,
            used_cursor: false,
        };
    }

    if cursor_valid {
        if icon_valid
            && input.icon_monitor_id == input.cursor_monitor_id
            && input
                .icon_rect
                .contains_with_tolerance(input.cursor_pt, input.icon_hit_tolerance_px)
        {
            return ResolvedTrayAnchor {
                anchor: input.icon_rect.center(),
                preferred_monitor_id: input.icon_monitor_id,
                used_cursor: false,
            };
        }
        return ResolvedTrayAnchor {
            anchor: input.cursor_pt,
            preferred_monitor_id: input.cursor_monitor_id,
            used_cursor: true,
        };
    }

    if icon_valid {
        return ResolvedTrayAnchor {
            anchor: input.icon_rect.center(),
            preferred_monitor_id: input.icon_monitor_id,
            used_cursor: false,
        };
    }

    ResolvedTrayAnchor {
        anchor: input.fallback_pt,
        preferred_monitor_id: 0,
        used_cursor: false,
    }
}

/// 纯函数：计算托盘悬浮卡片左上角物理坐标，支持底部向上弹出与顶部（顶部任务栏/顶部 Dock）向下弹出，
/// 并 100% 钳制在目标显示器 `work_area`（完整支持负坐标副屏）内，杜绝越界到相邻屏幕。
pub fn compute_tray_window_origin(
    anchor: ScreenPoint,
    width: i32,
    height: i32,
    work_area: ScreenRect,
    margin: i32,
) -> ScreenPoint {
    let safe_margin = margin.max(0);
    let safe_w = width.max(1);
    let safe_h = height.max(1);

    let min_x = work_area.left.saturating_add(safe_margin);
    let max_x = min_x.max(work_area.right.saturating_sub(safe_w).saturating_sub(safe_margin));
    let min_y = work_area.top.saturating_add(safe_margin);
    let max_y = min_y.max(work_area.bottom.saturating_sub(safe_h).saturating_sub(safe_margin));

    let x = anchor.x.saturating_sub(safe_w / 2).clamp(min_x, max_x);

    let preferred_above_y = anchor.y.saturating_sub(safe_h).saturating_sub(safe_margin);
    let preferred_below_y = anchor.y.saturating_add(safe_margin);
    let space_above = i64::from(anchor.y) - i64::from(min_y);
    let space_below = i64::from(work_area.bottom.saturating_sub(safe_margin)) - i64::from(anchor.y);

    let raw_y = if preferred_above_y < min_y && space_below > space_above {
        preferred_below_y
    } else {
        preferred_above_y
    };

    let y = raw_y.clamp(min_y, max_y);
    ScreenPoint::new(x, y)
}

/// 纯函数：按逻辑尺寸 (DIP) 与目标屏 DPI 计算完整托盘菜单物理定位（含向上/向下展开方向判定）。
pub fn compute_tray_window_placement_dpi(
    anchor: ScreenPoint,
    width_dip: i32,
    height_dip: i32,
    work_area_px: ScreenRect,
    base_margin_dip: i32,
    dpi: u32,
) -> TrayWindowPlacement {
    let safe_dpi = if dpi == 0 { 96 } else { dpi };
    let width_px = scale_dip_for_dpi(width_dip.max(1), safe_dpi).max(1);
    let height_px = scale_dip_for_dpi(height_dip.max(1), safe_dpi).max(1);
    let margin_px = scale_dip_for_dpi(base_margin_dip.max(0), safe_dpi).max(0);
    let origin = compute_tray_window_origin(anchor, width_px, height_px, work_area_px, margin_px);
    let open_downward = should_tray_menu_open_downward(anchor, work_area_px);
    TrayWindowPlacement {
        origin_x: origin.x,
        origin_y: origin.y,
        width_px,
        height_px,
        open_downward,
        dpi: safe_dpi,
    }
}

/// 判定原生 `TrackPopupMenuEx` 在当前锚点处是否应向下展开（锚点位于工作区上半部返回 `true`）。
#[inline]
pub const fn should_tray_menu_open_downward(anchor: ScreenPoint, work_area: ScreenRect) -> bool {
    let mid_y = work_area.top + (work_area.bottom - work_area.top) / 2;
    anchor.y < mid_y
}

/// 纯算法：针对上下双屏交界线压边（`y == upper.bottom == lower.top`）校正目标显示器归属。
/// 当锚点紧贴所判显示器的上下边缘（`<= 8px`）且真实光标就在邻近区域内（`<= 180px`）时，锁回光标所在屏。
pub fn resolve_monitor_seam_correction(
    anchor: ScreenPoint,
    anchor_mon_id: usize,
    anchor_mon_rect: ScreenRect,
    cursor: Option<(ScreenPoint, usize)>,
) -> usize {
    let Some((cur_pt, cur_mon_id)) = cursor else {
        return anchor_mon_id;
    };
    if cur_mon_id == 0 || cur_mon_id == anchor_mon_id {
        return anchor_mon_id;
    }
    let dist_top = abs_diff_i64(anchor.y, anchor_mon_rect.top);
    let dist_bottom = abs_diff_i64(anchor.y, anchor_mon_rect.bottom);
    let dx = abs_diff_i64(anchor.x, cur_pt.x);
    let dy = abs_diff_i64(anchor.y, cur_pt.y);
    let seam_tol = i64::from(MONITOR_SEAM_SNAP_TOLERANCE_PX);
    let max_dev = i64::from(DEFAULT_MAX_CURSOR_DEVIATION_PX);
    if (dist_top <= seam_tol || dist_bottom <= seam_tol) && dx <= max_dev && dy <= max_dev {
        cur_mon_id
    } else {
        anchor_mon_id
    }
}

/// 纯函数：判断窗口类名是否命中任务栏或托盘溢出区白名单。
pub fn is_taskbar_or_overflow_class_name(class_name: &str, owned_by_shell_process: bool) -> bool {
    if TASKBAR_AND_OVERFLOW_CLASS_NAMES
        .iter()
        .any(|cls| cls.eq_ignore_ascii_case(class_name))
    {
        return true;
    }
    owned_by_shell_process && class_name.eq_ignore_ascii_case(XAML_CONTENT_BRIDGE_CLASS)
}

/// Win32 运行期显示器归属解析（含上下双屏交界线压边校正）。
#[cfg(windows)]
pub fn resolve_monitor_for_tray_anchor_win32(
    anchor: ScreenPoint,
) -> windows::Win32::Graphics::Gdi::HMONITOR {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
        MonitorFromPoint,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    // SAFETY: 标准只读 Win32 显示器与光标坐标查询。
    unsafe {
        let anchor_pt = POINT {
            x: anchor.x,
            y: anchor.y,
        };
        let mon = MonitorFromPoint(anchor_pt, MONITOR_DEFAULTTONEAREST);
        let mut cur = POINT::default();
        if GetCursorPos(&mut cur).is_ok() {
            let cur_mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONULL);
            if !cur_mon.is_invalid() && cur_mon != mon {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let mon_rect = ScreenRect::new(
                        mi.rcMonitor.left,
                        mi.rcMonitor.top,
                        mi.rcMonitor.right,
                        mi.rcMonitor.bottom,
                    );
                    let chosen = resolve_monitor_seam_correction(
                        anchor,
                        mon.0 as usize,
                        mon_rect,
                        Some((ScreenPoint::new(cur.x, cur.y), cur_mon.0 as usize)),
                    );
                    if chosen == cur_mon.0 as usize {
                        return cur_mon;
                    }
                }
            }
        }
        mon
    }
}

/// Win32 运行期判定窗口句柄是否归属任务栏或托盘溢出区。
#[cfg(windows)]
pub fn is_taskbar_or_overflow_window_win32(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetClassNameW, GetShellWindow, GetWindowThreadProcessId, IsWindow,
    };

    fn match_single(h: HWND) -> bool {
        // SAFETY: 标准只读窗口类名与归属进程查询。
        unsafe {
            let mut buf = [0u16; 128];
            let len = GetClassNameW(h, &mut buf);
            if len <= 0 {
                return false;
            }
            let cls = String::from_utf16_lossy(&buf[..len as usize]);
            let mut owned_by_shell = false;
            if cls.eq_ignore_ascii_case(XAML_CONTENT_BRIDGE_CLASS) {
                let shell = GetShellWindow();
                if !shell.0.is_null() {
                    let mut shell_pid = 0u32;
                    let mut target_pid = 0u32;
                    GetWindowThreadProcessId(shell, Some(&mut shell_pid));
                    GetWindowThreadProcessId(h, Some(&mut target_pid));
                    owned_by_shell = shell_pid != 0 && target_pid == shell_pid;
                }
            }
            is_taskbar_or_overflow_class_name(&cls, owned_by_shell)
        }
    }

    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: IsWindow / GetAncestor 只读检查窗口有效性。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        if match_single(hwnd) {
            return true;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        !root.0.is_null() && root != hwnd && match_single(root)
    }
}
