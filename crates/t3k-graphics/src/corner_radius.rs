//! `CornerRadiusHelper` — 跨 Win10 / Win11 / WinServer 通用圆角策略、无边框非客户区守护与内角手柄交互框架。
//!
//! 整合两大单一事实源：
//! 1. **跨 OS 通用窗口圆角与无边框防闪烁铁律**（1:1 对齐 `WinUtilsWindowDwm.cpp` 与工程规范第 2.7 条）：
//!    - `radius <= 0`（如最大化）：切换 `DWMWCP_DONOTROUND` 并清理旧 `HRGN`；
//!    - 带 `WS_CAPTION` 的标准无边框窗在 Win11 非 Server 且 DWM 启用、`DWMWCP_ROUND` 成功时，
//!      仅走硬件圆角并清旧 RGN，**严禁叠加 `SetWindowRgn`**（杜绝系统降级绘 Win7 旧式标题栏）；
//!    - 无 `WS_CAPTION` 的 `WS_POPUP` 浮层保留 `DWMWCP_ROUND` + `SetWindowRgn` 双保险；
//!    - `WM_NCPAINT` 仅在非 DWM / RGN 降级态截断返回 `0`，DWM 开启态严禁无条件截断；
//!    - `WM_NCCALCSIZE` 恒返回 `0`；
//!    - `dwmapi.dll` 采用惰性动态解析，零冷启动静态 DLL 预载；
//! 2. **跨选区 / 美化外壳 / 矩形标注通用内角圆角手柄几何与近场渐显引擎**（1:1 对齐 `CornerRadiusHelper.{h,cpp}`）。

use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_NCRENDERING_ENABLED, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DeleteObject, GetWindowRgnBox, HRGN, RGN_ERROR, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, IsIconic, IsWindow, WM_DWMCOMPOSITIONCHANGED, WM_NCACTIVATE,
    WM_NCCALCSIZE, WM_NCPAINT, WS_CAPTION,
};
use windows::core::{HRESULT, PCSTR, PCWSTR};

// ── 1. 跨 Win10 / Win11 / WinServer 通用圆角与无边框非客户区纯策略引擎 ──────────

/// 窗口圆角策略输入上下文（纯值结构体，便于离线全 OS 矩阵测试）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowCornerPolicyInput {
    pub window_style: u32,
    pub is_win11: bool,
    pub is_windows_server: bool,
    pub dwm_composition_enabled: bool,
    pub dwm_corner_succeeded: bool,
    pub radius_px: i32,
}

/// 跨 OS 通用窗口圆角执行动作决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowCornerAction {
    /// 直角态（`radius <= 0`）：设 `DWMWCP_DONOTROUND` 并清理旧 RGN。
    ClearToSquare,
    /// Win11 标准带 `WS_CAPTION` 无边框窗：仅保留硬件 `DWMWCP_ROUND`，清理旧 RGN，**严禁叠加 `SetWindowRgn`**。
    DwmHardwareOnlyClearRgn,
    /// 无 `WS_CAPTION` 的 `WS_POPUP` 浮层：保留 `DWMWCP_ROUND` + `SetWindowRgn` 双保险。
    DwmAndPopupRegionFallback,
    /// Win10 / WinServer / 非 DWM / `DwmSetWindowAttribute` 失败：降级 `CreateRoundRectRgn` + `SetWindowRgn`。
    RegionFallbackOnly { redraw: bool },
}

/// 纯策略：判定标准无边框窗与 `WS_POPUP` 浮层是否应叠加 `SetWindowRgn` 裁剪。
#[inline]
pub const fn should_use_region_fallback_for_rounded_corners(
    window_style: u32,
    is_win11: bool,
    is_windows_server: bool,
    dwm_composition_enabled: bool,
    dwm_corner_succeeded: bool,
) -> bool {
    let has_caption = (window_style & WS_CAPTION.0) == WS_CAPTION.0;
    !(has_caption && is_win11 && !is_windows_server && dwm_composition_enabled && dwm_corner_succeeded)
}

/// 纯策略：依据窗口样式、系统版本、DWM 状态与圆角半径输出唯一权威圆角执行动作。
pub const fn decide_window_corner_action(input: &WindowCornerPolicyInput) -> WindowCornerAction {
    if input.radius_px <= 0 {
        return WindowCornerAction::ClearToSquare;
    }
    let has_caption = (input.window_style & WS_CAPTION.0) == WS_CAPTION.0;
    if !should_use_region_fallback_for_rounded_corners(
        input.window_style,
        input.is_win11,
        input.is_windows_server,
        input.dwm_composition_enabled,
        input.dwm_corner_succeeded,
    ) {
        return WindowCornerAction::DwmHardwareOnlyClearRgn;
    }
    if !has_caption && input.is_win11 && !input.is_windows_server && input.dwm_corner_succeeded {
        return WindowCornerAction::DwmAndPopupRegionFallback;
    }
    WindowCornerAction::RegionFallbackOnly {
        redraw: !has_caption,
    }
}

/// 无边框非客户区消息裁决结果（对应 `WinUtils::handleFramelessNonClientMessage`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramelessNcAction {
    /// 放行交由系统 `DefWindowProcW` 处理（例如 Win11 DWM 开启态下的 `WM_NCPAINT`）。
    PassToDefWindowProc,
    /// 立即截断并返回指定 `LRESULT`（如 `WM_NCCALCSIZE -> 0`、`WM_NCACTIVATE -> 1`、非 DWM `WM_NCPAINT -> 0`）。
    Return(isize),
    /// 刷新 `DwmExtendFrameIntoClientArea({1,1,1,1})` 后返回 `0`。
    ExtendDwmFrameAndReturnZero,
}

/// 纯策略：无边框宿主窗非客户区防闪烁消息裁决。
pub const fn decide_frameless_nc_message(
    msg: u32,
    is_iconic: bool,
    dwm_nc_rendering_enabled: bool,
) -> FramelessNcAction {
    match msg {
        WM_NCCALCSIZE => FramelessNcAction::Return(0),
        WM_NCACTIVATE => {
            if is_iconic {
                FramelessNcAction::PassToDefWindowProc
            } else {
                FramelessNcAction::Return(1)
            }
        }
        WM_NCPAINT => {
            if is_iconic || dwm_nc_rendering_enabled {
                FramelessNcAction::PassToDefWindowProc
            } else {
                FramelessNcAction::Return(0)
            }
        }
        WM_DWMCOMPOSITIONCHANGED => FramelessNcAction::ExtendDwmFrameAndReturnZero,
        _ => FramelessNcAction::PassToDefWindowProc,
    }
}

// ── 动态惰性解析 dwmapi.dll（严禁冷启动静态导入）────────────────────────────────

type FnDwmSetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> HRESULT;
type FnDwmGetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
type FnDwmIsCompositionEnabled = unsafe extern "system" fn(*mut i32) -> HRESULT;
type FnDwmExtendFrameIntoClientArea = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;

fn load_dwmapi_proc(c_symbol: &core::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
    let dll_w: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
    // SAFETY: 优先复用已加载模块，未加载时再按需 LoadLibraryW。
    let module = unsafe {
        GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
            .ok()?
    };
    unsafe { GetProcAddress(module, PCSTR(c_symbol.as_ptr().cast())) }
}

fn dyn_dwm_set_corner_preference(hwnd: HWND, pref: DWM_WINDOW_CORNER_PREFERENCE) -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmSetWindowAttribute") else {
        return false;
    };
    // SAFETY: 符号签名与 Windows SDK dwmapi.h 中 DwmSetWindowAttribute 一致。
    let func: FnDwmSetWindowAttribute = unsafe { std::mem::transmute(proc) };
    let val = pref.0;
    let hr = unsafe {
        func(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE.0 as u32,
            (&val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr.is_ok()
}

fn dyn_dwm_is_composition_enabled() -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmIsCompositionEnabled") else {
        return false;
    };
    let func: FnDwmIsCompositionEnabled = unsafe { std::mem::transmute(proc) };
    let mut enabled: i32 = 0;
    let hr = unsafe { func(&mut enabled) };
    hr.is_ok() && enabled != 0
}

fn dyn_dwm_is_nc_rendering_enabled(hwnd: HWND) -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmGetWindowAttribute") else {
        return false;
    };
    let func: FnDwmGetWindowAttribute = unsafe { std::mem::transmute(proc) };
    let mut enabled: i32 = 0;
    let hr = unsafe {
        func(
            hwnd,
            DWMWA_NCRENDERING_ENABLED.0 as u32,
            (&mut enabled as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr.is_ok() && enabled != 0
}

fn dyn_dwm_extend_frame(hwnd: HWND, margins: &MARGINS) {
    let Some(proc) = load_dwmapi_proc(c"DwmExtendFrameIntoClientArea") else {
        return;
    };
    let func: FnDwmExtendFrameIntoClientArea = unsafe { std::mem::transmute(proc) };
    let _ = unsafe { func(hwnd, margins) };
}

fn clear_window_region_if_set(hwnd: HWND, redraw: bool) {
    let mut box_rc = RECT::default();
    // SAFETY: 仅在窗口已挂接 HRGN 时清除，避免无谓触发重绘闪烁。
    let kind = unsafe { GetWindowRgnBox(hwnd, &mut box_rc) };
    if kind != RGN_ERROR {
        unsafe {
            let _ = SetWindowRgn(hwnd, Some(HRGN::default()), redraw);
        }
    }
}

fn set_window_rgn_owned(hwnd: HWND, rgn: HRGN, redraw: bool) -> bool {
    if rgn.is_invalid() {
        return false;
    }
    // SAFETY: 仅当 SetWindowRgn 返回非 0（成功）时系统接管 HRGN 所有权；失败 (== 0) 必须 DeleteObject 释放防 GDI 泄漏。
    let applied = unsafe { SetWindowRgn(hwnd, Some(rgn), redraw) };
    if applied == 0 {
        unsafe {
            let _ = DeleteObject(rgn.into());
        }
        return false;
    }
    true
}

/// 为任意 Win10 / Win11 / WinServer 通用圆角策略（返回实际采纳的策略动作）。
pub fn apply_universal_rounded_corners(
    hwnd: HWND,
    width: i32,
    height: i32,
    radius: i32,
) -> Option<WindowCornerAction> {
    // SAFETY: IsWindow 只读检查句柄合法性。
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } || width <= 0 || height <= 0 {
        return None;
    }

    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let dwm_enabled = dyn_dwm_is_composition_enabled();
    let dwm_corner_ok = if radius <= 0 {
        dyn_dwm_set_corner_preference(hwnd, DWMWCP_DONOTROUND)
    } else {
        dyn_dwm_set_corner_preference(hwnd, DWMWCP_ROUND)
    };

    let action = decide_window_corner_action(&WindowCornerPolicyInput {
        window_style: style,
        is_win11: caps.is_win11,
        is_windows_server: caps.is_windows_server,
        dwm_composition_enabled: dwm_enabled,
        dwm_corner_succeeded: dwm_corner_ok,
        radius_px: radius,
    });

    match action {
        WindowCornerAction::ClearToSquare => {
            clear_window_region_if_set(hwnd, true);
        }
        WindowCornerAction::DwmHardwareOnlyClearRgn => {
            clear_window_region_if_set(hwnd, false);
        }
        WindowCornerAction::DwmAndPopupRegionFallback => {
            let rgn = unsafe { CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2) };
            let _ = set_window_rgn_owned(hwnd, rgn, true);
        }
        WindowCornerAction::RegionFallbackOnly { redraw } => {
            let rgn = unsafe { CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2) };
            let _ = set_window_rgn_owned(hwnd, rgn, redraw);
        }
    }

    Some(action)
}

/// 统一处理无边框窗非客户区防闪烁消息；返回 `Some(LRESULT)` 表示已截断并应直接返回该值。
pub fn handle_frameless_non_client_message(
    hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    _lparam: LPARAM,
) -> Option<LRESULT> {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let iconic = unsafe { IsIconic(hwnd).as_bool() };
    let dwm_nc = if msg == WM_NCPAINT {
        dyn_dwm_is_nc_rendering_enabled(hwnd)
    } else {
        false
    };
    match decide_frameless_nc_message(msg, iconic, dwm_nc) {
        FramelessNcAction::PassToDefWindowProc => None,
        FramelessNcAction::Return(val) => Some(LRESULT(val)),
        FramelessNcAction::ExtendDwmFrameAndReturnZero => {
            let margins = MARGINS {
                cxLeftWidth: 1,
                cxRightWidth: 1,
                cyTopHeight: 1,
                cyBottomHeight: 1,
            };
            dyn_dwm_extend_frame(hwnd, &margins);
            Some(LRESULT(0))
        }
    }
}

// ── 2. 跨选区 / 美化外壳 / 矩形标注通用内角手柄几何框架 (CornerRadiusHelper.h) ──

/// 圆角手柄调节目标实体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerRadiusTarget {
    Selection,
    BeautifyShell,
    RectangleMarkup,
}

/// 内角控制点几何信息。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CornerHandle {
    pub x: f32,
    pub y: f32,
    pub in_dir_x: f32,
    pub in_dir_y: f32,
    /// `0 = LT`, `1 = RT`, `2 = RB`, `3 = LB`。
    pub corner_index: usize,
}

/// Figma 纯净隐形流：近场感应渐显状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CornerProximityState {
    pub active_corner_index: Option<usize>,
    pub visibility_alpha: f32,
    pub is_direct_hover: bool,
}

/// 框架级内角圆角手柄几何辅助引擎。
pub struct CornerRadiusHelper;

impl CornerRadiusHelper {
    pub const PROXIMITY_REVEAL_RADIUS_LOGICAL: f32 = 56.0;
    pub const DIRECT_HOVER_RADIUS_LOGICAL: f32 = 13.0;
    const INV_SQRT_2: f32 = std::f32::consts::FRAC_1_SQRT_2;

    #[inline]
    pub fn can_show_handles(width: f32, height: f32, scale: f32, min_dimension: f32) -> bool {
        let s = if scale > 0.0 { scale } else { 1.0 };
        let threshold = min_dimension * s;
        width >= threshold && height >= threshold
    }

    pub fn calculate_offset_for_pixel_radius(
        actual_radius_px: f32,
        width: f32,
        height: f32,
        ui_scale: f32,
        min_offset_logical: f32,
        base_min_logical: f32,
    ) -> f32 {
        let s = if ui_scale > 0.0 { ui_scale } else { 1.0 };
        let clamped_r = actual_radius_px.max(0.0);
        let max_offset = width.min(height) * 0.40;
        let min_offset = min_offset_logical * s;
        let base_offset = (base_min_logical * s).max(clamped_r + 8.0 * s);
        if max_offset < min_offset {
            max_offset.max(1.0)
        } else {
            base_offset.clamp(min_offset, max_offset)
        }
    }

    pub fn corner_handles_for_pixel_radius(
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        actual_radius_px: f32,
        ui_scale: f32,
        single_primary_corner: bool,
    ) -> Vec<CornerHandle> {
        let offset = Self::calculate_offset_for_pixel_radius(
            actual_radius_px,
            right - left,
            bottom - top,
            ui_scale,
            16.0,
            22.0,
        );
        let d = Self::INV_SQRT_2;
        let mut handles = Vec::with_capacity(if single_primary_corner { 1 } else { 4 });
        handles.push(CornerHandle {
            x: left + offset,
            y: top + offset,
            in_dir_x: d,
            in_dir_y: d,
            corner_index: 0,
        });
        if single_primary_corner {
            return handles;
        }
        handles.push(CornerHandle {
            x: right - offset,
            y: top + offset,
            in_dir_x: -d,
            in_dir_y: d,
            corner_index: 1,
        });
        handles.push(CornerHandle {
            x: right - offset,
            y: bottom - offset,
            in_dir_x: -d,
            in_dir_y: -d,
            corner_index: 2,
        });
        handles.push(CornerHandle {
            x: left + offset,
            y: bottom - offset,
            in_dir_x: d,
            in_dir_y: -d,
            corner_index: 3,
        });
        handles
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_proximity(
        handles: &[CornerHandle],
        cursor_x: f32,
        cursor_y: f32,
        scale: f32,
        is_dragging: bool,
        drag_corner_index: Option<usize>,
        drag_start_x: f32,
        drag_start_y: f32,
    ) -> CornerProximityState {
        if handles.is_empty() {
            return CornerProximityState::default();
        }
        let s = if scale > 0.0 { scale } else { 1.0 };

        if is_dragging {
            let active = match drag_corner_index {
                Some(idx) if idx < handles.len() => Some(idx),
                _ => handles
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        let da = (drag_start_x - a.x).hypot(drag_start_y - a.y);
                        let db = (drag_start_x - b.x).hypot(drag_start_y - b.y);
                        da.total_cmp(&db)
                    })
                    .map(|(i, _)| i),
            };
            return CornerProximityState {
                active_corner_index: active,
                visibility_alpha: 1.0,
                is_direct_hover: true,
            };
        }

        let reveal_r = Self::PROXIMITY_REVEAL_RADIUS_LOGICAL * s;
        let direct_r = Self::DIRECT_HOVER_RADIUS_LOGICAL * s;
        let mut nearest: Option<(usize, f32)> = None;
        for (i, h) in handles.iter().enumerate() {
            let d = (cursor_x - h.x).hypot(cursor_y - h.y);
            if d <= reveal_r && nearest.is_none_or(|(_, best)| d < best) {
                nearest = Some((i, d));
            }
        }
        let Some((idx, dist)) = nearest else {
            return CornerProximityState::default();
        };
        if dist <= direct_r {
            CornerProximityState {
                active_corner_index: Some(idx),
                visibility_alpha: 1.0,
                is_direct_hover: true,
            }
        } else {
            let t = ((reveal_r - dist) / (reveal_r - direct_r).max(1.0)).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            CornerProximityState {
                active_corner_index: Some(idx),
                visibility_alpha: 0.22 + 0.78 * smooth,
                is_direct_hover: false,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hit_test_handles_for_pixel_radius(
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        actual_radius_px: f32,
        px: f32,
        py: f32,
        ui_scale: f32,
        hit_radius: f32,
    ) -> Option<usize> {
        let handles = Self::corner_handles_for_pixel_radius(
            left,
            top,
            right,
            bottom,
            actual_radius_px,
            ui_scale,
            false,
        );
        let s = if ui_scale > 0.0 { ui_scale } else { 1.0 };
        let eff_r = (Self::DIRECT_HOVER_RADIUS_LOGICAL * s).max(hit_radius);
        let mut best: Option<(usize, f32)> = None;
        for h in handles {
            let d = (px - h.x).hypot(py - h.y);
            if d <= eff_r && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((h.corner_index, d));
            }
        }
        best.map(|(i, _)| i)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calculate_dragged_radius(
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        drag_start_x: f32,
        drag_start_y: f32,
        start_radius: f32,
        cursor_x: f32,
        cursor_y: f32,
        max_radius_limit: f32,
        corner_index: Option<usize>,
        scale: f32,
    ) -> f32 {
        let s = if scale > 0.0 { scale } else { 1.0 };
        let mut max_r = ((right - left).min(bottom - top) * 0.5) / s;
        if max_radius_limit > 0.0 && max_radius_limit < max_r {
            max_r = max_radius_limit;
        }
        let cx = (left + right) * 0.5;
        let cy = (top + bottom) * 0.5;
        let (sign_x, sign_y) = match corner_index {
            Some(0) => (1.0, 1.0),
            Some(1) => (-1.0, 1.0),
            Some(2) => (-1.0, -1.0),
            Some(3) => (1.0, -1.0),
            _ => (
                if drag_start_x < cx { 1.0 } else { -1.0 },
                if drag_start_y < cy { 1.0 } else { -1.0 },
            ),
        };
        let dx = (cursor_x - drag_start_x) * sign_x;
        let dy = (cursor_y - drag_start_y) * sign_y;
        let delta = ((dx + dy) * 0.5) / s;
        (start_radius + delta).clamp(0.0, max_r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WS_POPUP;

    #[test]
    fn universal_rounded_corner_policy_covers_win11_win10_winserver_and_popup_matrix() {
        // 1. Win11 带 WS_CAPTION 标准无边框窗 + DWM 开启 -> 仅硬件圆角，严禁叠加 SetWindowRgn！
        let win11_app = WindowCornerPolicyInput {
            window_style: WS_CAPTION.0,
            is_win11: true,
            is_windows_server: false,
            dwm_composition_enabled: true,
            dwm_corner_succeeded: true,
            radius_px: 12,
        };
        assert_eq!(
            decide_window_corner_action(&win11_app),
            WindowCornerAction::DwmHardwareOnlyClearRgn
        );

        // 2. 无 WS_CAPTION 的 WS_POPUP 浮层 -> 保留 DWM + SetWindowRgn 双保险
        let win11_popup = WindowCornerPolicyInput {
            window_style: WS_POPUP.0,
            is_win11: true,
            is_windows_server: false,
            dwm_composition_enabled: true,
            dwm_corner_succeeded: true,
            radius_px: 12,
        };
        assert_eq!(
            decide_window_corner_action(&win11_popup),
            WindowCornerAction::DwmAndPopupRegionFallback
        );

        // 3. Win10 / WinServer 2019 / 2022 -> RGN 裁剪兜底
        let win10_app = WindowCornerPolicyInput {
            window_style: WS_CAPTION.0,
            is_win11: false,
            is_windows_server: false,
            dwm_composition_enabled: true,
            dwm_corner_succeeded: false,
            radius_px: 12,
        };
        assert_eq!(
            decide_window_corner_action(&win10_app),
            WindowCornerAction::RegionFallbackOnly { redraw: false }
        );

        let server_popup = WindowCornerPolicyInput {
            window_style: WS_POPUP.0,
            is_win11: false,
            is_windows_server: true,
            dwm_composition_enabled: true,
            dwm_corner_succeeded: false,
            radius_px: 12,
        };
        assert_eq!(
            decide_window_corner_action(&server_popup),
            WindowCornerAction::RegionFallbackOnly { redraw: true }
        );

        // 4. 最大化直角态 (radius <= 0) -> 切 DWMWCP_DONOTROUND 并清除旧 RGN
        let maximized = WindowCornerPolicyInput {
            radius_px: 0,
            ..win11_app
        };
        assert_eq!(
            decide_window_corner_action(&maximized),
            WindowCornerAction::ClearToSquare
        );
    }

    #[test]
    fn frameless_non_client_message_policy_protects_dwm_ncpaint_and_nccalcsize() {
        assert_eq!(
            decide_frameless_nc_message(WM_NCCALCSIZE, false, true),
            FramelessNcAction::Return(0)
        );
        // DWM 开启态下的 WM_NCPAINT 绝不可拦截，必须放行给 DefWindowProcW
        assert_eq!(
            decide_frameless_nc_message(WM_NCPAINT, false, true),
            FramelessNcAction::PassToDefWindowProc
        );
        // 非 DWM / Win10 RGN 降级态下 WM_NCPAINT 截断返回 0 封死旧框
        assert_eq!(
            decide_frameless_nc_message(WM_NCPAINT, false, false),
            FramelessNcAction::Return(0)
        );
        assert_eq!(
            decide_frameless_nc_message(WM_NCACTIVATE, false, true),
            FramelessNcAction::Return(1)
        );
        assert_eq!(
            decide_frameless_nc_message(WM_NCACTIVATE, true, true),
            FramelessNcAction::PassToDefWindowProc
        );
    }

    #[test]
    fn corner_radius_handle_geometry_proximity_and_inward_drag_math() {
        assert!(CornerRadiusHelper::can_show_handles(100.0, 80.0, 1.0, 48.0));
        assert!(!CornerRadiusHelper::can_show_handles(40.0, 80.0, 1.0, 48.0));

        let handles = CornerRadiusHelper::corner_handles_for_pixel_radius(
            0.0, 0.0, 200.0, 160.0, 12.0, 1.0, false,
        );
        assert_eq!(handles.len(), 4);
        assert_eq!(
            CornerRadiusHelper::hit_test_handles_for_pixel_radius(
                0.0, 0.0, 200.0, 160.0, 12.0, handles[0].x, handles[0].y, 1.0, 11.0
            ),
            Some(0)
        );
        // 远离角部完全隐形（0 内部噪点）
        let far = CornerRadiusHelper::evaluate_proximity(&handles, 100.0, 80.0, 1.0, false, None, 0.0, 0.0);
        assert_eq!(far.active_corner_index, None);
        assert_eq!(far.visibility_alpha, 0.0);

        // 左上角往中心拉 (+20, +20) -> 半径增大 +20
        let dragged = CornerRadiusHelper::calculate_dragged_radius(
            0.0, 0.0, 200.0, 160.0, 22.0, 22.0, 10.0, 42.0, 42.0, 0.0, Some(0), 1.0,
        );
        assert!((dragged - 30.0).abs() < 1e-4);
    }

    #[test]
    fn failed_set_window_rgn_deletes_hrgn_without_gdi_leak() {
        use windows::Win32::Graphics::Gdi::GetRegionData;

        let rgn = unsafe { CreateRoundRectRgn(0, 0, 100, 60, 12, 12) };
        assert!(!rgn.is_invalid());
        assert!(unsafe { GetRegionData(rgn, 0, None) } > 0);

        let bogus_hwnd = HWND(0xDEADusize as *mut c_void);
        assert!(!set_window_rgn_owned(bogus_hwnd, rgn, true));
        // 确认 HRGN 已被 DeleteObject 释放（GDI 句柄表条目已失效，再次查询区域数据返回 0 且 DeleteObject 返回 false）
        assert_eq!(unsafe { GetRegionData(rgn, 0, None) }, 0);
        assert!(!unsafe { DeleteObject(rgn.into()) }.as_bool());
    }
}
