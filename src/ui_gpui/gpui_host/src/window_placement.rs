// ─────────────────────────────────────────────────────────────────────────────
// window_placement.rs — 多显示器 / 混合 DPI / 多虚拟桌面窗口位置与尺寸记忆引擎
//
// 职责：
//   - 统一持久化与还原搜索窗 / 设置中心 / 独立翻译工作台的逻辑尺寸、同屏 1:1 绝对坐标、
//     跨屏相对比例 (rel_x, rel_y) 与最大化态；
//   - 构造带记忆坐标与 `show: false` 隐身初始状态的 `WindowOptions`，彻底杜绝居中闪现再跳位；
//   - 提供带记忆顶层窗口的首帧 GPU 提交同步揭幕管线（色域同步 + DWM 强制刷材质 + 140ms 兜底）。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    point, px, size, AnyWindowHandle, App, AsyncApp, Bounds, WindowBounds, WindowKind,
    WindowOptions,
};
use serde::{Deserialize, Serialize};
use tools3000_design_tokens::ui_scale::clamp_user_scale;
use tools3000_win32_shell::{
    apply_window_rect_two_stage, force_hide_hwnd, resize_frame_thickness_for_dpi, window_dpi_scale,
};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, IsWindow, IsWindowVisible, ShowWindowAsync,
};

use crate::power_monitor;
use crate::theme_bridge::{
    apply_gpui_theme, current_effective_dark_mode, current_surface_material,
    desired_gpui_background_appearance,
};
use crate::window_shell::{
    find_own_window_by_title, is_hwnd_on_current_virtual_desktop, query_monitor_work_and_scale,
    reveal_and_focus_own_window_with_maximize, sync_color_profile_for_window_title,
    sync_own_window_backdrop_by_title, sync_own_window_backdrop_by_title_force,
    sync_ui_scale_for_hmonitor,
};

const SEARCH_PLACEMENT_FILE_NAME: &str = "search_window_placement.json";
const SETTINGS_PLACEMENT_FILE_NAME: &str = "settings_window_placement.json";
const TRANSLATOR_PLACEMENT_FILE_NAME: &str = "translator_window_placement.json";
const DEFAULT_SEARCH_WIDTH_DIP: f32 = 980.0;
const DEFAULT_SEARCH_HEIGHT_DIP: f32 = 640.0;
pub const DEFAULT_SETTINGS_WIDTH_DIP: f32 = 1120.0;
pub const DEFAULT_SETTINGS_HEIGHT_DIP: f32 = 820.0;
pub const DEFAULT_TRANSLATOR_WIDTH_DIP: f32 = 680.0;
pub const DEFAULT_TRANSLATOR_HEIGHT_DIP: f32 = 720.0;
pub const MIN_TRANSLATOR_WIDTH_DIP: f32 = 460.0;
pub const MIN_TRANSLATOR_HEIGHT_DIP: f32 = 480.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchWindowPlacement {
    #[serde(default = "default_placement_version")]
    pub version: u32,
    pub width_dip: f32,
    pub height_dip: f32,
    /// 在原显示器工作区内的水平相对比例 `[0.0, 1.0]`（跨显示器迁移时保持视觉一致位置）
    pub rel_x: f32,
    /// 在原显示器工作区内的垂直相对比例 `[0.0, 1.0]`
    pub rel_y: f32,
    #[serde(default)]
    pub last_monitor_device: String,
    #[serde(default)]
    pub abs_left_px: i32,
    #[serde(default)]
    pub abs_top_px: i32,
    #[serde(default)]
    pub has_abs_pos: bool,
    #[serde(default)]
    pub maximized: bool,
}

fn default_placement_version() -> u32 {
    1
}

impl SearchWindowPlacement {
    pub fn storage_path_for(file_name: &str) -> Option<std::path::PathBuf> {
        let root = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()?;
        Some(root.join(file_name))
    }

    pub fn storage_path() -> Option<std::path::PathBuf> {
        Self::storage_path_for(SEARCH_PLACEMENT_FILE_NAME)
    }

    pub fn load_from_file(
        file_name: &str,
        default_w: f32,
        default_h: f32,
        min_w: f32,
        min_h: f32,
    ) -> Option<Self> {
        tools3000_win32_shell::portable_paths::migrate_legacy_file_if_portable(file_name);
        let path = Self::storage_path_for(file_name)?;
        let raw = std::fs::read_to_string(path).ok()?;
        let mut p = serde_json::from_str::<Self>(&raw).ok()?;
        if !p.width_dip.is_finite() || p.width_dip < min_w {
            p.width_dip = default_w;
        }
        if !p.height_dip.is_finite() || p.height_dip < min_h {
            p.height_dip = default_h;
        }
        p.rel_x = if p.rel_x.is_finite() { p.rel_x.clamp(0.0, 1.0) } else { 0.5 };
        p.rel_y = if p.rel_y.is_finite() { p.rel_y.clamp(0.0, 1.0) } else { 0.30 };
        Some(p)
    }

    pub fn load_from_default_path() -> Option<Self> {
        Self::load_from_file(
            SEARCH_PLACEMENT_FILE_NAME,
            DEFAULT_SEARCH_WIDTH_DIP,
            DEFAULT_SEARCH_HEIGHT_DIP,
            640.0,
            440.0,
        )
    }

    pub fn save_to_file(&self, file_name: &str) {
        let Some(path) = Self::storage_path_for(file_name) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp_path = path.with_extension("json.tmp");
            if std::fs::write(&tmp_path, json.as_bytes()).is_ok() {
                if std::fs::rename(&tmp_path, &path).is_err() {
                    let _ = std::fs::write(&path, json.as_bytes());
                    let _ = std::fs::remove_file(&tmp_path);
                }
            } else {
                let _ = std::fs::write(&path, json.as_bytes());
            }
        }
    }

    pub fn clear_default_path() {
        if let Some(path) = Self::storage_path() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 按当前显示器可用工作区逻辑尺寸与全局 UI 缩放倍率自适应计算搜索窗首次默认尺寸（绝不越屏）：
/// - 兼顾 1366×768 轻薄本、1080p@100%/125%、2.5K@150% 与 4K@200% 超宽屏；
/// - 始终保留工作区四周呼吸边距，绝不超屏或过于局促。
pub fn compute_adaptive_search_initial_size_dip_scaled(
    work_w_dip: f32,
    work_h_dip: f32,
    ui_scale: f32,
) -> (f32, f32) {
    let s = clamp_user_scale(ui_scale);
    let safe_w = work_w_dip.max(680.0);
    let safe_h = work_h_dip.max(480.0);
    let max_w = (safe_w - 48.0).max(640.0);
    let max_h = (safe_h - 48.0).max(440.0);
    let base_w = (safe_w * 0.68).clamp(860.0, 1220.0);
    let base_h = (safe_h * 0.72).clamp(580.0, 760.0);
    let ideal_w = (base_w * s).round().clamp(640.0, max_w);
    let ideal_h = (base_h * s).round().clamp(440.0, max_h);
    (ideal_w, ideal_h)
}

#[cfg(test)]
pub fn compute_adaptive_search_initial_size_dip(work_w_dip: f32, work_h_dip: f32) -> (f32, f32) {
    compute_adaptive_search_initial_size_dip_scaled(work_w_dip, work_h_dip, 1.0)
}

/// 纯函数：将 Win32 外框物理矩形 (`GetWindowRect`) 换算为 GPUI `WindowBounds::Windowed`
/// 期望的客户区逻辑矩形 `(ox_dip, oy_dip, client_w_dip, client_h_dip)`。
///
/// 根因防护：
/// - `save_named_window_placement` 持久化的是 Win32 外框尺寸 (`GetWindowRect`)；
/// - GPUI 无标题栏窗口 (`WS_THICKFRAME`) 在 `calculate_window_rect` 中会把 `WindowBounds::Windowed`
///   视为客户区尺寸，并向外加回左右 `2 * frame_x` 与底 `1 * frame_y`（顶部无非客户区边框 = `0`）；
/// - 建窗前统一扣除 `(2 * frame_x, 1 * frame_y)` 并按 `left += frame_x`、`top += frame_y / 2`
///   逆推逻辑原点，彻底根治每次重开膨胀 `+2*frame_x` / `+1*frame_y`（如 150% DPI 下 `+22×12`、
///   100% WinServer 下 `+16×8`）的累积漂移。
pub fn compute_client_bounds_from_outer_rect(
    x_phys: i32,
    y_phys: i32,
    outer_w: i32,
    outer_h: i32,
    frame_x: i32,
    frame_y: i32,
    scale: f64,
) -> (f32, f32, f32, f32) {
    let eff_scale = if scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let fx = frame_x.max(0);
    let fy = frame_y.max(0);
    let safe_outer_w = outer_w.max(1);
    let safe_outer_h = outer_h.max(1);
    let min_client_w_phys = ((320.0 * eff_scale).round() as i32).min(safe_outer_w);
    let min_client_h_phys = ((240.0 * eff_scale).round() as i32).min(safe_outer_h);
    let client_w_phys = (safe_outer_w - fx.saturating_mul(2)).max(min_client_w_phys);
    let client_h_phys = (safe_outer_h - fy).max(min_client_h_phys);
    let client_x_phys = x_phys.saturating_add(fx);
    let client_y_phys = y_phys.saturating_add(fy / 2);
    let ox_dip = (client_x_phys as f64 / eff_scale) as f32;
    let oy_dip = (client_y_phys as f64 / eff_scale) as f32;
    let client_w_dip = (client_w_phys as f64 / eff_scale) as f32;
    let client_h_dip = (client_h_phys as f64 / eff_scale) as f32;
    (ox_dip, oy_dip, client_w_dip, client_h_dip)
}

/// 构造轻量悬浮搜索窗选项（支持 8 向调整尺寸 + 置顶聚焦 + 无原生绿标题栏 + 5 档材质透底）：
/// - 首次打开按当前鼠标所在显示器工作区自适应黄金尺寸（含 UI 缩放倍率自适应与工作区安全钳制）；
/// - 后续直接以记忆的精准坐标与尺寸 + `show: false` 静默创建，经 `restore_search_window_placement_on_cursor_monitor`
///   1:1 落位后再原地显现，彻底杜绝「先在屏幕正中央闪现、再跳回记忆位置」或冷启失焦覆盖记忆位置！
pub fn build_search_window_options(title: &str, width_px: f32, height_px: f32, cx: &App) -> WindowOptions {
    let saved = SearchWindowPlacement::load_from_default_path();
    let bounds = unsafe {
        use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon);
        let (device, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let work_w = rc_work.right - rc_work.left;
        let work_h = rc_work.bottom - rc_work.top;
        if work_w >= 640 && work_h >= 440 {
            let eff_scale = scale.clamp(1.0, 4.0);
            let (x_phys, y_phys, phys_w, phys_h, _maximized) = resolve_search_target_rect_phys_scaled(
                saved.as_ref(),
                &device,
                rc_work.left,
                rc_work.top,
                rc_work.right,
                rc_work.bottom,
                eff_scale,
                ui_scale,
            );
            let (frame_x, frame_y) =
                resize_frame_thickness_for_dpi((eff_scale * 96.0).round() as u32);
            let (ox, oy, cw, ch) = compute_client_bounds_from_outer_rect(
                x_phys, y_phys, phys_w, phys_h, frame_x, frame_y, eff_scale,
            );
            WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), size(px(cw), px(ch))))
        } else {
            let (eff_w, eff_h) = saved
                .as_ref()
                .map(|p| (p.width_dip.clamp(640.0, 2400.0), p.height_dip.clamp(440.0, 1600.0)))
                .unwrap_or_else(|| {
                    (
                        (width_px * ui_scale).round().clamp(640.0, 2400.0),
                        (height_px * ui_scale).round().clamp(440.0, 1600.0),
                    )
                });
            WindowBounds::Windowed(Bounds::centered(None, size(px(eff_w), px(eff_h)), cx))
        }
    };
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(640.0), px(440.0))),
        is_resizable: true,
        is_minimizable: true,
        is_movable: true,
        focus: true,
        show: false,
        kind: WindowKind::Normal,
        window_background: desired_gpui_background_appearance(current_surface_material()),
        ..TitleBar::window_options()
    }
}

/// 纯函数：计算设置中心/独立工作台目标物理矩形（支持同屏 1:1 复原、跨屏按比例落位、首次按 UI 缩放同比放大并严格工作区安全钳制居中）
pub fn resolve_settings_target_rect_phys_scaled(
    saved: Option<&SearchWindowPlacement>,
    target_monitor_device: &str,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    target_scale: f64,
    default_w_dip: f32,
    default_h_dip: f32,
    min_w_dip: f32,
    min_h_dip: f32,
    ui_scale: f32,
) -> (i32, i32, i32, i32, bool) {
    let scale = target_scale.clamp(1.0, 4.0);
    let user_scale = clamp_user_scale(ui_scale);
    let work_w = (work_right - work_left).max(640);
    let work_h = (work_bottom - work_top).max(480);
    let margin = (20.0 * scale).round() as i32;
    let max_w = (work_w - margin * 2).max(640).min(work_w);
    let max_h = (work_h - margin * 2).max(480).min(work_h);

    let (w_dip, h_dip, maximized) = match saved {
        Some(p) => (
            p.width_dip.clamp(min_w_dip, 2400.0),
            p.height_dip.clamp(min_h_dip, 1600.0),
            p.maximized,
        ),
        None => (
            (default_w_dip * user_scale).round().clamp(min_w_dip, 2400.0),
            (default_h_dip * user_scale).round().clamp(min_h_dip, 1600.0),
            false,
        ),
    };

    let min_phys_w = ((min_w_dip as f64 * scale).round() as i32).min(max_w);
    let min_phys_h = ((min_h_dip as f64 * scale).round() as i32).min(max_h);
    let phys_w = ((w_dip as f64 * scale).round() as i32).clamp(min_phys_w, max_w);
    let phys_h = ((h_dip as f64 * scale).round() as i32).clamp(min_phys_h, max_h);
    let slack_x = (work_w - phys_w).max(0);
    let slack_y = (work_h - phys_h).max(0);

    let (raw_x, raw_y) = match saved {
        Some(p)
            if p.has_abs_pos
                && !p.last_monitor_device.is_empty()
                && p.last_monitor_device == target_monitor_device =>
        {
            (p.abs_left_px, p.abs_top_px)
        }
        Some(p) => (
            work_left + ((slack_x as f64) * (p.rel_x.clamp(0.0, 1.0) as f64)).round() as i32,
            work_top + ((slack_y as f64) * (p.rel_y.clamp(0.0, 1.0) as f64)).round() as i32,
        ),
        None => (work_left + slack_x / 2, work_top + slack_y / 2),
    };

    let min_x = work_left;
    let max_x = (work_right - phys_w).max(min_x);
    let min_y = work_top;
    let max_y = (work_bottom - phys_h).max(min_y);
    let x = raw_x.clamp(min_x, max_x);
    let y = raw_y.clamp(min_y, max_y);
    (x, y, phys_w, phys_h, maximized)
}

/// 纯函数：计算设置中心目标物理矩形（默认 1.0 倍率兼容入口，供确定性几何单测复用）
#[cfg(test)]
pub fn resolve_settings_target_rect_phys(
    saved: Option<&SearchWindowPlacement>,
    target_monitor_device: &str,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    target_scale: f64,
    default_w_dip: f32,
    default_h_dip: f32,
    min_w_dip: f32,
    min_h_dip: f32,
) -> (i32, i32, i32, i32, bool) {
    resolve_settings_target_rect_phys_scaled(
        saved,
        target_monitor_device,
        work_left,
        work_top,
        work_right,
        work_bottom,
        target_scale,
        default_w_dip,
        default_h_dip,
        min_w_dip,
        min_h_dip,
        1.0,
    )
}

fn build_remembered_window_options(
    file_name: &str,
    title: &str,
    default_w: f32,
    default_h: f32,
    min_w: f32,
    min_h: f32,
    cx: &App,
) -> WindowOptions {
    let saved = SearchWindowPlacement::load_from_file(file_name, default_w, default_h, min_w, min_h);
    let bounds = unsafe {
        use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon);
        let (device, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let work_w = rc_work.right - rc_work.left;
        let work_h = rc_work.bottom - rc_work.top;
        if work_w >= 640 && work_h >= 480 {
            let eff_scale = scale.clamp(1.0, 4.0);
            let (x_phys, y_phys, phys_w, phys_h, _maximized) = resolve_settings_target_rect_phys_scaled(
                saved.as_ref(),
                &device,
                rc_work.left,
                rc_work.top,
                rc_work.right,
                rc_work.bottom,
                eff_scale,
                default_w,
                default_h,
                min_w,
                min_h,
                ui_scale,
            );
            let (frame_x, frame_y) =
                resize_frame_thickness_for_dpi((eff_scale * 96.0).round() as u32);
            let (ox, oy, cw, ch) = compute_client_bounds_from_outer_rect(
                x_phys, y_phys, phys_w, phys_h, frame_x, frame_y, eff_scale,
            );
            WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), size(px(cw), px(ch))))
        } else {
            let (eff_w, eff_h) = saved
                .as_ref()
                .map(|p| (p.width_dip.clamp(min_w, 2400.0), p.height_dip.clamp(min_h, 1600.0)))
                .unwrap_or_else(|| {
                    (
                        (default_w * ui_scale).round().clamp(min_w, 2400.0),
                        (default_h * ui_scale).round().clamp(min_h, 1600.0),
                    )
                });
            WindowBounds::Windowed(Bounds::centered(None, size(px(eff_w), px(eff_h)), cx))
        }
    };

    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(min_w), px(min_h))),
        is_resizable: true,
        is_minimizable: true,
        is_movable: true,
        focus: true,
        show: false,
        kind: WindowKind::Normal,
        window_background: desired_gpui_background_appearance(current_surface_material()),
        ..TitleBar::window_options()
    }
}

fn restore_named_window_placement_and_check_maximized(
    expected_title: &str,
    file_name: &str,
    default_w: f32,
    default_h: f32,
    min_w: f32,
    min_h: f32,
) -> (bool, bool) {
    let saved = SearchWindowPlacement::load_from_file(file_name, default_w, default_h, min_w, min_h);
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, SW_RESTORE};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return (false, false);
    };
    let want_maximized = unsafe {
        if !IsWindow(hwnd).as_bool() {
            return (false, false);
        }
        if IsWindowVisible(hwnd).as_bool() && !is_hwnd_on_current_virtual_desktop(hwnd) {
            force_hide_hwnd(hwnd);
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon);
        let (device, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let (x, y, phys_w, phys_h, maximized) = resolve_settings_target_rect_phys_scaled(
            saved.as_ref(),
            &device,
            rc_work.left,
            rc_work.top,
            rc_work.right,
            rc_work.bottom,
            scale,
            default_w,
            default_h,
            min_w,
            min_h,
            ui_scale,
        );
        if IsZoomed(hwnd).as_bool() && !maximized {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, false, true);
        maximized
    };
    (saved.is_some(), want_maximized)
}

/// 构造设置中心窗口选项（零跳动核心：直接以记忆的精准坐标与尺寸 + `show: false` 隐身构建）：
/// - 首次无记录时按舒展挺拔的 1120x820 × UI 缩放倍率居中于当前鼠标所在屏并经工作区安全钳制；
/// - 关闭后再次打开直接以原位置与尺寸隐身构建，待两阶段跨 DPI 落位 + 强制 DWM 同步 + 首帧渲染就绪后原地揭幕，
///   彻底消灭「先在屏幕正中央闪现、再瞬间跳回上次位置」以及浅色 DWM 闪帧！
pub fn build_settings_window_options(
    title: &str,
    default_w: f32,
    default_h: f32,
    min_w: f32,
    min_h: f32,
    cx: &App,
) -> WindowOptions {
    build_remembered_window_options(
        SETTINGS_PLACEMENT_FILE_NAME,
        title,
        default_w,
        default_h,
        min_w,
        min_h,
        cx,
    )
}

/// 持久化设置中心窗口的位置、尺寸、所属显示器与相对比例（独立落盘 settings_window_placement.json）
pub fn save_settings_window_placement(expected_title: &str) {
    save_named_window_placement(expected_title, SETTINGS_PLACEMENT_FILE_NAME, 820.0, 580.0);
}

/// 在隐藏态精准落位设置中心窗口至目标显示器（支持 1:1 原坐标复原与跨屏 DPI 缩放），
/// 返回 `(restored, want_maximized)`，避免在隐藏态提前调用 `ShowWindow(SW_SHOWMAXIMIZED)` 引发二次跳动。
pub fn restore_settings_window_placement_and_check_maximized(expected_title: &str) -> (bool, bool) {
    restore_named_window_placement_and_check_maximized(
        expected_title,
        SETTINGS_PLACEMENT_FILE_NAME,
        DEFAULT_SETTINGS_WIDTH_DIP,
        DEFAULT_SETTINGS_HEIGHT_DIP,
        820.0,
        580.0,
    )
}

/// 构造独立翻译工作台 (`Alt+Shift+T`) 窗口选项（独立落盘 `translator_window_placement.json`）：
/// - 首次打开严格按当前鼠标所在显示器工作区精准居中，杜绝多屏偏屏；
/// - 后续打开直接以记忆的精准坐标与尺寸 + `show: false` 隐身创建，经两阶段跨 DPI 落位后原地揭幕。
pub fn build_translator_window_options(
    title: &str,
    default_w: f32,
    default_h: f32,
    min_w: f32,
    min_h: f32,
    cx: &App,
) -> WindowOptions {
    build_remembered_window_options(
        TRANSLATOR_PLACEMENT_FILE_NAME,
        title,
        default_w,
        default_h,
        min_w,
        min_h,
        cx,
    )
}

/// 持久化独立翻译工作台窗口的位置、尺寸、所属显示器与相对比例（独立落盘 translator_window_placement.json）
pub fn save_translator_window_placement(expected_title: &str) {
    save_named_window_placement(
        expected_title,
        TRANSLATOR_PLACEMENT_FILE_NAME,
        MIN_TRANSLATOR_WIDTH_DIP as f64,
        MIN_TRANSLATOR_HEIGHT_DIP as f64,
    );
}

/// 在隐藏态精准落位独立翻译工作台窗口至目标显示器（支持 1:1 原坐标复原、跨屏 DPI 缩放与虚拟桌面迁移），
/// 返回 `(restored, want_maximized)`。
pub fn restore_translator_window_placement_and_check_maximized(expected_title: &str) -> (bool, bool) {
    restore_named_window_placement_and_check_maximized(
        expected_title,
        TRANSLATOR_PLACEMENT_FILE_NAME,
        DEFAULT_TRANSLATOR_WIDTH_DIP,
        DEFAULT_TRANSLATOR_HEIGHT_DIP,
        MIN_TRANSLATOR_WIDTH_DIP,
        MIN_TRANSLATOR_HEIGHT_DIP,
    )
}

/// 纯几何目标矩形计算（跨多显示器 + 混合 DPI + 拔屏兜底 + UI 缩放自适应，完整单元测试覆盖）
pub fn resolve_search_target_rect_phys_scaled(
    saved: Option<&SearchWindowPlacement>,
    target_monitor_device: &str,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    target_scale: f64,
    ui_scale: f32,
) -> (i32, i32, i32, i32, bool) {
    let scale = target_scale.clamp(1.0, 4.0);
    let work_w = (work_right - work_left).max(640);
    let work_h = (work_bottom - work_top).max(440);
    let margin = (12.0 * scale).round() as i32;
    let max_w = (work_w - margin * 2).max(640).min(work_w);
    let max_h = (work_h - margin * 2).max(440).min(work_h);

    let work_w_dip = (work_w as f64 / scale) as f32;
    let work_h_dip = (work_h as f64 / scale) as f32;
    let (w_dip, h_dip, maximized) = match saved {
        Some(p) => (
            p.width_dip.clamp(640.0, 2400.0),
            p.height_dip.clamp(440.0, 1600.0),
            p.maximized,
        ),
        None => {
            let (aw, ah) =
                compute_adaptive_search_initial_size_dip_scaled(work_w_dip, work_h_dip, ui_scale);
            (aw, ah, false)
        }
    };

    let phys_w = ((w_dip as f64 * scale).round() as i32).clamp(640.min(max_w), max_w);
    let phys_h = ((h_dip as f64 * scale).round() as i32).clamp(440.min(max_h), max_h);
    let slack_x = (work_w - phys_w).max(0);
    let slack_y = (work_h - phys_h).max(0);

    let (raw_x, raw_y) = match saved {
        Some(p)
            if p.has_abs_pos
                && !p.last_monitor_device.is_empty()
                && p.last_monitor_device == target_monitor_device =>
        {
            (p.abs_left_px, p.abs_top_px)
        }
        Some(p) => (
            work_left + ((slack_x as f64) * (p.rel_x.clamp(0.0, 1.0) as f64)).round() as i32,
            work_top + ((slack_y as f64) * (p.rel_y.clamp(0.0, 1.0) as f64)).round() as i32,
        ),
        None => (
            work_left + slack_x / 2,
            work_top + ((slack_y as f64) * 0.28).round() as i32,
        ),
    };

    let min_x = work_left;
    let max_x = (work_right - phys_w).max(min_x);
    let min_y = work_top;
    let max_y = (work_bottom - phys_h).max(min_y);
    let x = raw_x.clamp(min_x, max_x);
    let y = raw_y.clamp(min_y, max_y);
    (x, y, phys_w, phys_h, maximized)
}

/// 纯几何目标矩形计算（默认 1.0 倍率兼容入口，供确定性几何单测复用）
#[cfg(test)]
pub fn resolve_search_target_rect_phys(
    saved: Option<&SearchWindowPlacement>,
    target_monitor_device: &str,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    target_scale: f64,
) -> (i32, i32, i32, i32, bool) {
    resolve_search_target_rect_phys_scaled(
        saved,
        target_monitor_device,
        work_left,
        work_top,
        work_right,
        work_bottom,
        target_scale,
        1.0,
    )
}

/// 持久化当前搜索窗口的位置、尺寸、所属显示器与相对比例（在移动/缩放/隐藏/关闭时调用）
pub fn save_search_window_placement(expected_title: &str) {
    save_named_window_placement(expected_title, SEARCH_PLACEMENT_FILE_NAME, 640.0, 440.0);
}

fn save_named_window_placement(expected_title: &str, file_name: &str, min_w: f64, min_h: f64) {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, WINDOWPLACEMENT,
    };
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return;
    };
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return;
        }
        let maximized = IsZoomed(hwnd).as_bool();
        let mut rc = RECT::default();
        if maximized {
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                rc = wp.rcNormalPosition;
            } else if GetWindowRect(hwnd, &mut rc).is_err() {
                return;
            }
        } else if GetWindowRect(hwnd, &mut rc).is_err() {
            return;
        }

        let phys_w = rc.right - rc.left;
        let phys_h = rc.bottom - rc.top;
        if phys_w < 320 || phys_h < 220 {
            return;
        }

        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let (device, rc_work, mon_scale) = query_monitor_work_and_scale(hmon);
        let win_scale = window_dpi_scale(hwnd) as f64;
        let scale = if win_scale >= 1.0 {
            win_scale
        } else {
            mon_scale.max(1.0)
        };
        let width_dip = (phys_w as f64 / scale).clamp(min_w, 2400.0) as f32;
        let height_dip = (phys_h as f64 / scale).clamp(min_h, 1600.0) as f32;

        let work_w = (rc_work.right - rc_work.left).max(1);
        let work_h = (rc_work.bottom - rc_work.top).max(1);
        let slack_x = (work_w - phys_w).max(1) as f64;
        let slack_y = (work_h - phys_h).max(1) as f64;
        let rel_x = (((rc.left - rc_work.left) as f64) / slack_x).clamp(0.0, 1.0) as f32;
        let rel_y = (((rc.top - rc_work.top) as f64) / slack_y).clamp(0.0, 1.0) as f32;

        let placement = SearchWindowPlacement {
            version: 1,
            width_dip: (width_dip * 2.0).round() / 2.0,
            height_dip: (height_dip * 2.0).round() / 2.0,
            rel_x,
            rel_y,
            last_monitor_device: device,
            abs_left_px: rc.left,
            abs_top_px: rc.top,
            has_abs_pos: true,
            maximized,
        };
        placement.save_to_file(file_name);
    }
}

/// 将搜索窗口精准落位到「当前鼠标所在显示器 + 当前活动虚拟桌面」，1:1 复原记忆的尺寸与位置；
/// 返回 `(restored, want_maximized)`，避免在隐藏态过早调用 `ShowWindowAsync(SW_SHOWMAXIMIZED)` 引发二次闪烁。
pub fn restore_search_window_placement_and_check_maximized(expected_title: &str) -> (bool, bool) {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, SW_RESTORE};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return (false, false);
    };
    let want_maximized = unsafe {
        if !IsWindow(hwnd).as_bool() {
            return (false, false);
        }
        // 多虚拟桌面守护：若窗口仍挂在旧虚拟桌面上，先异步隐藏再显现即可自动迁移至当前活动虚拟桌面，绝不强切桌面，也不重入 WndProc
        if IsWindowVisible(hwnd).as_bool() && !is_hwnd_on_current_virtual_desktop(hwnd) {
            force_hide_hwnd(hwnd);
        }

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon);
        let (device, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let saved = SearchWindowPlacement::load_from_default_path();
        let (x, y, phys_w, phys_h, maximized) = resolve_search_target_rect_phys_scaled(
            saved.as_ref(),
            &device,
            rc_work.left,
            rc_work.top,
            rc_work.right,
            rc_work.bottom,
            scale,
            ui_scale,
        );

        if IsZoomed(hwnd).as_bool() && !maximized {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, false, true);
        maximized
    };
    (true, want_maximized)
}

/// 将搜索窗口精准落位到「当前鼠标所在显示器 + 当前活动虚拟桌面」，1:1 复原记忆的尺寸与位置
pub fn restore_search_window_placement_on_cursor_monitor(expected_title: &str) -> bool {
    let (ok, want_max) = restore_search_window_placement_and_check_maximized(expected_title);
    if ok && want_max {
        if let Some(hwnd) = find_own_window_by_title(expected_title) {
            unsafe {
                let _ = ShowWindowAsync(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED,
                );
            }
        }
    }
    ok
}

/// 隐身创建的带位置记忆顶层窗口首帧同步揭幕管线（设置中心 / 独立翻译工作台共用）：
/// 1. 隐藏态同步广色域色彩配置并强制刷写 DWM 沉浸暗色与材质，防止浅色亚克力灰白惨雾；
/// 2. 等待首帧 GPU 提交 (`window.on_next_frame`) 后再原地一次性显现并恢复最大化态；
/// 3. 140ms 兜底定时器防隐藏态未触发 VSync 导致窗口无法显现。
pub(crate) async fn reveal_remembered_window_after_first_frame(
    title: &'static str,
    handle: AnyWindowHandle,
    want_max: bool,
    live_dark: bool,
    accent_after: String,
    cx: &mut AsyncApp,
) {
    if sync_color_profile_for_window_title(title) {
        let _ = cx.update(|cx| {
            let _ = handle.update(cx, |_, window, cx| {
                apply_gpui_theme(live_dark, &accent_after, Some(window), cx);
            });
        });
    }
    let mat_now = current_surface_material();
    sync_own_window_backdrop_by_title_force(title, live_dark, mat_now);

    let revealed_once = Arc::new(AtomicBool::new(false));
    let reveal_on_frame_once = revealed_once.clone();
    let _ = cx.update(|cx| {
        let _ = handle.update(cx, |_, window, _cx| {
            if power_monitor::is_display_power_off() {
                return;
            }
            window.refresh();
            window.on_next_frame(move |_window, cx| {
                if reveal_on_frame_once.swap(true, Ordering::AcqRel) {
                    return;
                }
                cx.spawn(async move |_cx| {
                    let eff_dark = current_effective_dark_mode(live_dark);
                    let eff_mat = current_surface_material();
                    sync_own_window_backdrop_by_title_force(title, eff_dark, eff_mat);
                    reveal_and_focus_own_window_with_maximize(title, want_max);
                    sync_own_window_backdrop_by_title_force(title, eff_dark, eff_mat);
                })
                .detach();
            });
        });
    });

    cx.background_executor()
        .timer(Duration::from_millis(140))
        .await;
    if revealed_once.swap(true, Ordering::AcqRel) {
        return;
    }
    let eff_dark = current_effective_dark_mode(live_dark);
    let eff_mat = current_surface_material();
    sync_own_window_backdrop_by_title_force(title, eff_dark, eff_mat);
    reveal_and_focus_own_window_with_maximize(title, want_max);
    sync_own_window_backdrop_by_title_force(title, eff_dark, eff_mat);
}

/// 同步已创建顶层窗口所在显示器的色彩配置与 DWM 材质背景（设置中心 / 独立翻译工作台复显共用）
pub(crate) fn sync_existing_window_color_and_backdrop(
    title: &str,
    handle: AnyWindowHandle,
    dark: bool,
    accent: &str,
    force_backdrop: bool,
    cx: &mut App,
) {
    if sync_color_profile_for_window_title(title) {
        let _ = handle.update(cx, |_, window, cx| {
            apply_gpui_theme(dark, accent, Some(window), cx);
        });
    }
    let mat = current_surface_material();
    if force_backdrop {
        sync_own_window_backdrop_by_title_force(title, current_effective_dark_mode(dark), mat);
    } else {
        sync_own_window_backdrop_by_title(title, dark, mat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_shell::compute_scaled_window_size_dip;

    #[test]
    fn search_window_placement_restores_exact_same_monitor_and_maps_cross_monitor_dpi() {
        let saved = SearchWindowPlacement {
            version: 1,
            width_dip: 1080.0,
            height_dip: 680.0,
            rel_x: 0.25,
            rel_y: 0.20,
            last_monitor_device: "\\\\.\\DISPLAY1".into(),
            abs_left_px: 310,
            abs_top_px: 170,
            has_abs_pos: true,
            maximized: false,
        };

        // 1. 同一显示器：1:1 像素精准复原位置与尺寸
        let (x1, y1, w1, h1, m1) = resolve_search_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY1",
            0,
            0,
            2560,
            1392,
            1.5,
        );
        assert_eq!((x1, y1, w1, h1, m1), (310, 170, 1620, 1020, false));

        // 2. 鼠标移至右侧副屏 DISPLAY2 (1920x1040 @ 100% DPI)：等比缩放并按相对比例 (0.25, 0.20) 落位
        let (x2, y2, w2, h2, m2) = resolve_search_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY2",
            2560,
            0,
            4480,
            1040,
            1.0,
        );
        assert_eq!((w2, h2, m2), (1080, 680, false));
        assert!(x2 >= 2560 && x2 + w2 <= 4480);
        assert!(y2 >= 0 && y2 + h2 <= 1040);
        // slack_x = 1920 - 1080 = 840 -> 0.25 * 840 = 210 => 2560 + 210 = 2770
        assert_eq!(x2, 2770);
        // slack_y = 1040 - 680 = 360 -> 0.20 * 360 = 72
        assert_eq!(y2, 72);

        // 3. 拔屏后副屏变小屏 (1280x720 @ 100%)：自动夹紧不越界
        let (x3, y3, w3, h3, _) = resolve_search_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY3",
            0,
            0,
            1280,
            720,
            1.0,
        );
        assert!(x3 >= 0 && x3 + w3 <= 1280);
        assert!(y3 >= 0 && y3 + h3 <= 720);
    }

    #[test]
    fn adaptive_search_initial_size_fits_every_display_gracefully() {
        // 1366x728 轻薄本 @100%
        let (w1, h1) = compute_adaptive_search_initial_size_dip(1366.0, 728.0);
        assert!((860.0..=1000.0).contains(&w1) && (560.0..=680.0).contains(&h1));
        assert!(w1 <= 1366.0 - 48.0 && h1 <= 728.0 - 48.0);

        // 2560x1392 @150% (1706x928 DIP)
        let (w2, h2) = compute_adaptive_search_initial_size_dip(1706.0, 928.0);
        assert!((1100.0..=1220.0).contains(&w2) && (640.0..=720.0).contains(&h2));

        // 3840x2100 @200% (1920x1050 DIP) -> 封顶 1220x756
        let (w3, h3) = compute_adaptive_search_initial_size_dip(1920.0, 1050.0);
        assert_eq!((w3, h3), (1220.0, 756.0));

        // 极窄小屏 800x540 -> 安全夹紧留边不越界
        let (w4, h4) = compute_adaptive_search_initial_size_dip(800.0, 540.0);
        assert!(w4 <= 752.0 && h4 <= 492.0 && w4 >= 640.0 && h4 >= 440.0);
    }

    #[test]
    fn settings_window_placement_centers_initially_and_restores_without_jump() {
        // 1. 首次无记忆：严格在目标屏居中（而非搜索窗偏上的 28%）
        let (x0, y0, w0, h0, m0) = resolve_settings_target_rect_phys(
            None,
            "\\\\.\\DISPLAY1",
            0,
            0,
            2560,
            1392,
            1.5,
            DEFAULT_SETTINGS_WIDTH_DIP,
            DEFAULT_SETTINGS_HEIGHT_DIP,
            820.0,
            580.0,
        );
        assert!(!m0);
        assert_eq!(w0, 1680); // 1120 * 1.5
        assert_eq!(h0, 1230); // 820 * 1.5
        assert_eq!(x0, (2560 - 1680) / 2);
        assert_eq!(y0, (1392 - 1230) / 2);

        // 2. 同屏关闭重开：1:1 像素零漂移原坐标复原
        let saved = SearchWindowPlacement {
            version: 1,
            width_dip: 1040.0,
            height_dip: 740.0,
            rel_x: 0.15,
            rel_y: 0.22,
            last_monitor_device: "\\\\.\\DISPLAY1".to_string(),
            abs_left_px: 188,
            abs_top_px: 96,
            has_abs_pos: true,
            maximized: false,
        };
        let (x1, y1, w1, h1, m1) = resolve_settings_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY1",
            0,
            0,
            2560,
            1392,
            1.5,
            DEFAULT_SETTINGS_WIDTH_DIP,
            DEFAULT_SETTINGS_HEIGHT_DIP,
            820.0,
            580.0,
        );
        assert_eq!((x1, y1, w1, h1, m1), (188, 96, 1560, 1110, false));
    }

    #[test]
    fn translator_window_placement_centers_on_active_monitor_and_restores_across_monitors() {
        // 1. 首次无记忆：在副屏 (-1920..0, 1040 @ 100%) 严格精准居中，不偏屏
        let (x0, y0, w0, h0, m0) = resolve_settings_target_rect_phys(
            None,
            "\\\\.\\DISPLAY2",
            -1920,
            0,
            0,
            1040,
            1.0,
            DEFAULT_TRANSLATOR_WIDTH_DIP,
            DEFAULT_TRANSLATOR_HEIGHT_DIP,
            MIN_TRANSLATOR_WIDTH_DIP,
            MIN_TRANSLATOR_HEIGHT_DIP,
        );
        assert!(!m0);
        assert_eq!((w0, h0), (680, 720));
        assert_eq!(x0, -1920 + (1920 - 680) / 2);
        assert_eq!(y0, (1040 - 720) / 2);

        // 2. 同屏 1:1 复原 + 跨小屏按相对比例安全钳制不越界
        let saved = SearchWindowPlacement {
            version: 1,
            width_dip: 760.0,
            height_dip: 780.0,
            rel_x: 0.85,
            rel_y: 0.90,
            last_monitor_device: "\\\\.\\DISPLAY2".to_string(),
            abs_left_px: -880,
            abs_top_px: 120,
            has_abs_pos: true,
            maximized: false,
        };
        let (x1, y1, w1, h1, _) = resolve_settings_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY2",
            -1920,
            0,
            0,
            1040,
            1.0,
            DEFAULT_TRANSLATOR_WIDTH_DIP,
            DEFAULT_TRANSLATOR_HEIGHT_DIP,
            MIN_TRANSLATOR_WIDTH_DIP,
            MIN_TRANSLATOR_HEIGHT_DIP,
        );
        assert_eq!((x1, y1, w1, h1), (-880, 120, 760, 780));

        let (x2, y2, w2, h2, _) = resolve_settings_target_rect_phys(
            Some(&saved),
            "\\\\.\\DISPLAY1",
            0,
            0,
            1280,
            720,
            1.0,
            DEFAULT_TRANSLATOR_WIDTH_DIP,
            DEFAULT_TRANSLATOR_HEIGHT_DIP,
            MIN_TRANSLATOR_WIDTH_DIP,
            MIN_TRANSLATOR_HEIGHT_DIP,
        );
        assert!(x2 >= 0 && x2 + w2 <= 1280);
        assert!(y2 >= 0 && y2 + h2 <= 720);
    }

    #[test]
    fn scaled_window_sizes_expand_on_hidpi_and_clamp_safely_within_work_area() {
        // 1. 标准应用窗 (To Do / QuickLook / 翻译工作台)：2.5K@150% (1706x1018 DIP) 下按 1.12x 同比放大
        let (tw, th) = compute_scaled_window_size_dip(1120.0, 720.0, 330.0, 420.0, 1706.0, 1018.0, 1.12);
        assert_eq!(tw, (1120.0 * 1.12_f32).round());
        assert_eq!(th, (720.0 * 1.12_f32).round());
        assert!(tw <= 1706.0 - 32.0 && th <= 1018.0 - 32.0);

        // 2. 窄屏 1366x728 即便用户手动设置 150% 缩放也绝不越屏
        let (nw, nh) = compute_scaled_window_size_dip(1120.0, 820.0, 820.0, 580.0, 1366.0, 728.0, 1.50);
        assert!(nw <= 1366.0 - 32.0 && nh <= 728.0 - 32.0);

        // 3. 搜索命令面板在 2.5K@150% 自动 1.12x 时宽敞舒展，且窄屏 150% 安全钳制
        let (sw1, sh1) = compute_adaptive_search_initial_size_dip_scaled(1706.0, 1018.0, 1.12);
        let (sw_base, sh_base) = compute_adaptive_search_initial_size_dip(1706.0, 1018.0);
        assert!(sw1 > sw_base && sh1 > sh_base);
        assert!(sw1 <= 1706.0 - 48.0 && sh1 <= 1018.0 - 48.0);

        let (sw_small, sh_small) = compute_adaptive_search_initial_size_dip_scaled(1366.0, 728.0, 1.50);
        assert!(sw_small <= 1366.0 - 48.0 && sh_small <= 728.0 - 48.0);

        // 4. 设置中心首次打开在 4K@200% (1920x1050 DIP -> 3840x2100 phys) 1.12x 时同比放大并严格居中于工作区
        let (sx, sy, sw_phys, sh_phys, smax) = resolve_settings_target_rect_phys_scaled(
            None,
            "\\\\.\\DISPLAY1",
            0,
            0,
            3840,
            2100,
            2.0,
            DEFAULT_SETTINGS_WIDTH_DIP,
            DEFAULT_SETTINGS_HEIGHT_DIP,
            820.0,
            580.0,
            1.12,
        );
        assert!(!smax);
        assert_eq!(sw_phys, ((1120.0 * 1.12_f32).round() * 2.0) as i32);
        assert_eq!(sh_phys, ((820.0 * 1.12_f32).round() * 2.0) as i32);
        assert!(sx >= 0 && sx + sw_phys <= 3840);
        assert!(sy >= 0 && sy + sh_phys <= 2100);

        // 5. 搜索面板首次打开 1.25x 物理尺寸不越出工作区
        let (qx, qy, qw_phys, qh_phys, _) = resolve_search_target_rect_phys_scaled(
            None,
            "\\\\.\\DISPLAY1",
            0,
            0,
            2560,
            1392,
            1.5,
            1.25,
        );
        assert!(qx >= 0 && qx + qw_phys <= 2560);
        assert!(qy >= 0 && qy + qh_phys <= 1392);
    }

    #[test]
    fn outer_to_client_bounds_roundtrip_has_zero_drift_across_100_125_150_200_dpi_for_10_reopens() {
        // 模拟 GPUI `calculate_window_rect(bounds.to_device_pixels(scale), border_offset)` 的真实外扩逻辑：
        // width_offset = 2 * frame_x, height_offset = 1 * frame_y
        let simulate_gpui_create_outer_rect =
            |ox_dip: f32, oy_dip: f32, cw_dip: f32, ch_dip: f32, fx: i32, fy: i32, scale: f64| {
                let left_c = (ox_dip as f64 * scale).round() as i32;
                let top_c = (oy_dip as f64 * scale).round() as i32;
                let w_c = (cw_dip as f64 * scale).round() as i32;
                let h_c = (ch_dip as f64 * scale).round() as i32;
                let width_offset = fx * 2;
                let height_offset = fy;
                let left_off = width_offset / 2;
                let top_off = height_offset / 2;
                let right_off = width_offset - left_off;
                let bottom_off = height_offset - top_off;
                let outer_left = left_c - left_off;
                let outer_top = top_c - top_off;
                let outer_right = left_c + w_c + right_off;
                let outer_bottom = top_c + h_c + bottom_off;
                (
                    outer_left,
                    outer_top,
                    outer_right - outer_left,
                    outer_bottom - outer_top,
                )
            };

        // 覆盖 100% (WinServer)、125%、150% 与 200% 四档标准 Windows DPI 与真实边框厚度
        let cases = [
            ("WinServer-100%", 1.0_f64, 8_i32, 8_i32, 1920_i32, 1040_i32, 160_i32, 90_i32, 1120_i32, 820_i32),
            ("Win11-125%", 1.25_f64, 10_i32, 10_i32, 2400_i32, 1300_i32, 200_i32, 100_i32, 1400_i32, 1025_i32),
            ("Win11-150%", 1.5_f64, 11_i32, 12_i32, 2560_i32, 1392_i32, 310_i32, 80_i32, 1680_i32, 1230_i32),
            ("Win11-200%", 2.0_f64, 16_i32, 16_i32, 3840_i32, 2100_i32, 420_i32, 150_i32, 2240_i32, 1640_i32),
        ];

        for (label, scale, fx, fy, work_w, work_h, init_x, init_y, init_w, init_h) in cases {
            let mut cur_x = init_x;
            let mut cur_y = init_y;
            let mut cur_w = init_w;
            let mut cur_h = init_h;

            for round in 0..10 {
                // 1. 模拟 save_named_window_placement（0.5 DIP 步长落盘）
                let raw_w_dip = (cur_w as f64 / scale).clamp(820.0, 2400.0) as f32;
                let raw_h_dip = (cur_h as f64 / scale).clamp(580.0, 1600.0) as f32;
                let saved = SearchWindowPlacement {
                    version: 1,
                    width_dip: (raw_w_dip * 2.0).round() / 2.0,
                    height_dip: (raw_h_dip * 2.0).round() / 2.0,
                    rel_x: ((cur_x as f64) / (work_w - cur_w).max(1) as f64).clamp(0.0, 1.0) as f32,
                    rel_y: ((cur_y as f64) / (work_h - cur_h).max(1) as f64).clamp(0.0, 1.0) as f32,
                    last_monitor_device: "\\\\.\\DISPLAY1".into(),
                    abs_left_px: cur_x,
                    abs_top_px: cur_y,
                    has_abs_pos: true,
                    maximized: false,
                };

                // 2. 模拟 build_remembered_window_options 解析目标外框并换算客户区给 GPUI
                let (rx, ry, rw, rh, max_flag) = resolve_settings_target_rect_phys(
                    Some(&saved),
                    "\\\\.\\DISPLAY1",
                    0,
                    0,
                    work_w,
                    work_h,
                    scale,
                    DEFAULT_SETTINGS_WIDTH_DIP,
                    DEFAULT_SETTINGS_HEIGHT_DIP,
                    820.0,
                    580.0,
                );
                assert!(!max_flag);
                let (ox, oy, cw, ch) =
                    compute_client_bounds_from_outer_rect(rx, ry, rw, rh, fx, fy, scale);

                // 3. 模拟 GPUI 建窗外扩回 Win32 外框，验证 10 轮后 0 像素膨胀、0 像素漂移
                let (next_x, next_y, next_w, next_h) =
                    simulate_gpui_create_outer_rect(ox, oy, cw, ch, fx, fy, scale);
                assert_eq!(
                    (next_x, next_y, next_w, next_h),
                    (init_x, init_y, init_w, init_h),
                    "{label} 第 {round} 次重开外框漂移：got=({next_x},{next_y},{next_w}x{next_h}) expected=({init_x},{init_y},{init_w}x{init_h})"
                );
                cur_x = next_x;
                cur_y = next_y;
                cur_w = next_w;
                cur_h = next_h;
            }
        }

        // 异常极小外框下安全钳制不产生负值或 0 宽高
        let (_ox, _oy, cw_small, ch_small) =
            compute_client_bounds_from_outer_rect(0, 0, 100, 80, 16, 16, 1.0);
        assert!(cw_small > 0.0 && ch_small > 0.0);
    }
}
