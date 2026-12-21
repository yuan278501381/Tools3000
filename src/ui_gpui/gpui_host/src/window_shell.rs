// ─────────────────────────────────────────────────────────────────────────────
// window_shell.rs — GPUI 窗口 Win32 底层增强（8 向缩放 + 内存/GPU 诊断 + 前景破锁 + 悬浮弹窗）
//
// 复用 tools3000_win32_shell，对 GPUI 窗口执行：
//   - 硬件/虚拟机/RDP/WARP 渲染策略诊断；
//   - 真实物理工作集内存 (MB) 精确采样；
//   - 居中标准窗 / 搜索窗 / 无边框悬浮托盘与超级面板弹窗 Options 构造；
//   - 跨进程前台激活破锁（强制 SW_SHOW / SW_RESTORE + 置顶聚焦）；
//   - 多屏混合 DPI 两阶段精准落位与任务栏/溢出区外点白名单裁决。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::TitleBar;
use gpui_kit::{
    point, px, size, App, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions,
};
use serde::{Deserialize, Serialize};
use tools3000_win32_shell::{
    apply_dwm_popup_surface_backdrop, apply_dwm_popup_surface_backdrop_force,
    apply_dwm_surface_backdrop, apply_dwm_surface_backdrop_force, apply_window_rect_two_stage,
    cleanup_dwm_backdrop_cache, force_foreground_window, force_hide_hwnd, is_any_mouse_button_down,
    is_cursor_outside_hwnd, probe_windows_gpu_environment, set_window_topmost, window_dpi_scale,
    GpuAdapterClass, GpuEnvironmentReport, RenderFallbackPolicy,
};
use crate::theme_bridge::{
    current_surface_material, desired_gpui_background_appearance,
    desired_gpui_popup_background_appearance, SurfaceMaterial,
};
use crate::typography::{current_ui_scale_factor, sync_ui_scale_for_monitor};
use tools3000_design_tokens::ui_scale::clamp_user_scale;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, ShowWindowAsync,
    WindowFromPoint, GA_ROOT, SM_REMOTESESSION, SW_SHOWNOACTIVATE,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiHostDiagnostics {
    pub engine: &'static str,
    pub gpui_version: &'static str,
    pub gpui_kit_version: &'static str,
    pub pid: u32,
    pub working_set_mb: f64,
    pub gpu: GpuEnvironmentReport,
    pub warp_env_hint_applied: bool,
    pub bundled_font_loaded: Option<String>,
}

/// 实时读取当前 GPUI 宿主进程真实物理工作集内存 (MB)
pub fn current_working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, cb).is_ok() };
    if ok {
        pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)
    } else {
        0.0
    }
}

/// 完整 DXGI 显卡/虚拟机/RDP 环境探针（仅 `--probe-diagnostics` 或后台诊断调用）
pub fn configure_gpu_fallback_before_app_start() -> (GpuEnvironmentReport, bool) {
    let report = probe_windows_gpu_environment();
    let mut applied = false;
    if matches!(report.recommended_policy, RenderFallbackPolicy::SoftwareWarp) {
        if std::env::var("GPUI_WINDOWS_USE_WARP").is_err() {
            std::env::set_var("GPUI_WINDOWS_USE_WARP", "1");
            applied = true;
        }
    }
    (report, applied)
}

fn gpu_policy_cache_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(std::path::PathBuf::from(base).join("Tools3000").join("gpui_gpu_policy.cache"))
}

/// 零 DXGI 极速冷启预判（命中缓存 <0.1 ms）：
/// - 若为 RDP 远程会话或设置 `TOOLS3000_FORCE_WARP`，立即走完整 DXGI 探测；
/// - 首次运行按真实 DXGI 结果落盘轻量缓存（`hw` / `warp`），保障无 3D 加速虚拟机安全回退 WARP；
/// - 后续冷启直接读取缓存并跳过 `CreateDXGIFactory1` 枚举（立省 80~150 ms），零黑屏风险。
pub fn configure_gpu_fallback_fast_before_app_start() -> (GpuEnvironmentReport, bool) {
    let is_remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    let force_warp = std::env::var("TOOLS3000_FORCE_WARP")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    if is_remote || force_warp {
        return configure_gpu_fallback_before_app_start();
    }
    if let Some(cache_path) = gpu_policy_cache_path() {
        if let Ok(raw) = std::fs::read_to_string(&cache_path) {
            match raw.trim() {
                "hw" => {
                    let report = GpuEnvironmentReport {
                        primary_adapter_name: "Direct3D11 Hardware (Cached Fast-Start)".to_string(),
                        vendor_id: 0,
                        dedicated_vram_mb: 0,
                        adapter_class: GpuAdapterClass::IntegratedGpu,
                        is_remote_session: false,
                        recommended_policy: RenderFallbackPolicy::HardwareDx11,
                    };
                    return (report, false);
                }
                "warp" => {
                    let mut applied = false;
                    if std::env::var("GPUI_WINDOWS_USE_WARP").is_err() {
                        std::env::set_var("GPUI_WINDOWS_USE_WARP", "1");
                        applied = true;
                    }
                    let report = GpuEnvironmentReport {
                        primary_adapter_name: "WARP Software Renderer (Cached Fast-Start)".to_string(),
                        vendor_id: 0,
                        dedicated_vram_mb: 0,
                        adapter_class: GpuAdapterClass::SoftwareWarp,
                        is_remote_session: false,
                        recommended_policy: RenderFallbackPolicy::SoftwareWarp,
                    };
                    return (report, applied);
                }
                _ => {}
            }
        }
        // 首次冷启：真实探测一次 DXGI 并落盘缓存供后续毫秒级复用
        let (report, applied) = configure_gpu_fallback_before_app_start();
        let token = match report.recommended_policy {
            RenderFallbackPolicy::HardwareDx11 => "hw",
            RenderFallbackPolicy::SoftwareWarp => "warp",
        };
        if let Some(parent) = cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&cache_path, token);
        return (report, applied);
    }
    configure_gpu_fallback_before_app_start()
}

/// 按当前进程 PID 与精确窗口标题查找自有 GPUI 原生窗口句柄
pub fn find_own_window_by_title(expected_title: &str) -> Option<HWND> {
    struct SearchCtx {
        pid: u32,
        target_utf16: Vec<u16>,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid != ctx.pid {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 && buf[..len as usize] == ctx.target_utf16[..] {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        pid: unsafe { GetCurrentProcessId() },
        target_utf16: expected_title.encode_utf16().collect(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut SearchCtx as isize));
    }
    ctx.found
}

/// 为单个主应用窗句柄应用 Win11 官方 DWM 材质与深浅色同步
pub fn sync_own_window_backdrop_by_title(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return apply_dwm_surface_backdrop(hwnd, dark, material.dwm_mode());
    }
    false
}

/// 强制为单个主应用窗句柄全量重刷 Win11 DWM 沉浸暗色与表面材质（忽略旧 HWND 缓存）
pub fn sync_own_window_backdrop_by_title_force(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return apply_dwm_surface_backdrop_force(hwnd, dark, material.dwm_mode());
    }
    false
}

/// 清除指定自有窗口对应的 DWM 句柄状态缓存（窗口关闭前调用，防止句柄号复用污染新窗）
pub fn cleanup_own_window_backdrop_cache_by_title(expected_title: &str) {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        cleanup_dwm_backdrop_cache(hwnd);
    }
}

/// 为单个全窗悬浮弹窗（托盘右键菜单 / 超级面板）应用 Win11 硬件圆角与官方 DWM 材质同步
pub fn sync_own_popup_backdrop_by_title(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return apply_dwm_popup_surface_backdrop(hwnd, dark, material.dwm_mode());
    }
    false
}

/// 强制为单个全窗悬浮弹窗全量重刷 Win11 硬件圆角与 DWM 材质（忽略旧 HWND 缓存）
pub fn sync_own_popup_backdrop_by_title_force(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return apply_dwm_popup_surface_backdrop_force(hwnd, dark, material.dwm_mode());
    }
    false
}

/// 一次性同步全站全部支持硬件材质的 6 个窗口（4 个主窗 + 托盘菜单 + 超级面板）的 Win11 DWM 表面材质；
/// 全站严格统一跟随用户选中的 5 档材质，确保每处视觉材质零割裂。
pub fn sync_all_app_windows_backdrop(dark: bool, material: SurfaceMaterial) {
    for title in [
        "Tools3000 设置中心",
        "Tools3000 搜索",
        "Tools3000 To Do",
        "Tools3000 QuickLook",
    ] {
        let _ = sync_own_window_backdrop_by_title(title, dark, material);
    }
    for popup_title in ["Tools3000 托盘菜单", "Tools3000 超级面板"] {
        let _ = sync_own_popup_backdrop_by_title(popup_title, dark, material);
    }
}

/// 按窗口标题单向同步显示器 ICC 色彩空间（维护 `color_management <- window_shell` 单向 DAG，零反依赖）
pub fn sync_color_profile_for_window_title(expected_title: &str) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    crate::color_management::sync_to_hwnd(hwnd)
}

/// 获取自有 GPUI 窗口的 HWND 整数句柄（供 C++ 1000Hz 全局钩子零锁判定前台与联动）
pub fn find_own_window_hwnd_u64(expected_title: &str) -> u64 {
    find_own_window_by_title(expected_title)
        .map(|h| h.0 as usize as u64)
        .unwrap_or(0)
}

/// 设置或取消自有窗口置顶 (`HWND_TOPMOST` / `HWND_NOTOPMOST`)
pub fn set_own_window_topmost(expected_title: &str, topmost: bool) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        set_window_topmost(hwnd, topmost);
        return true;
    }
    false
}

/// 按媒体黄金比例定位 QuickLook 窗口：首次居中鼠标所在屏，同会话切换文件保持中心锚点并钳制工作区
pub fn fit_quicklook_window_on_cursor_monitor(
    expected_title: &str,
    width_dip: f32,
    height_dip: f32,
    keep_center: bool,
) -> bool {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    unsafe {
        if !IsWindow(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
            return false;
        }
        let hmon = if keep_center {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        };
        let ui_scale = sync_ui_scale_for_hmonitor(hmon) as f64;
        let (_dev, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let work_w = (rc_work.right - rc_work.left).max(640);
        let work_h = (rc_work.bottom - rc_work.top).max(440);
        let margin = (20.0 * scale).round() as i32;
        let eff_w_dip = (width_dip as f64) * ui_scale;
        let eff_h_dip = (height_dip as f64) * ui_scale;
        let phys_w = ((eff_w_dip * scale).round() as i32).clamp(520, (work_w - margin * 2).max(520));
        let phys_h = ((eff_h_dip * scale).round() as i32).clamp(360, (work_h - margin * 2).max(360));

        let (x, y) = if keep_center {
            let mut cur = RECT::default();
            if GetWindowRect(hwnd, &mut cur).is_ok() {
                let cx = (cur.left + cur.right) / 2;
                let cy = (cur.top + cur.bottom) / 2;
                let nx = (cx - phys_w / 2).clamp(rc_work.left + margin, (rc_work.right - phys_w - margin).max(rc_work.left + margin));
                let ny = (cy - phys_h / 2).clamp(rc_work.top + margin, (rc_work.bottom - phys_h - margin).max(rc_work.top + margin));
                (nx, ny)
            } else {
                (rc_work.left + (work_w - phys_w) / 2, rc_work.top + (work_h - phys_h) / 2)
            }
        } else {
            (rc_work.left + (work_w - phys_w) / 2, rc_work.top + (work_h - phys_h) / 2)
        };
        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, false, false);
        true
    }
}

/// 判定 QuickLook 失焦后是否应当自动隐藏（保护 GPUI 搜索窗与自身焦点，不误关）
pub fn should_auto_dismiss_quicklook(quicklook_title: &str, search_title: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Some(ql_hwnd) = find_own_window_by_title(quicklook_title) else {
        return false;
    };
    unsafe {
        if !IsWindow(ql_hwnd).as_bool() || !IsWindowVisible(ql_hwnd).as_bool() {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let root = windows::Win32::UI::WindowsAndMessaging::GetAncestor(fg, GA_ROOT);
        let eff = if root.0.is_null() { fg } else { root };
        if eff == ql_hwnd {
            return false;
        }
        if let Some(search_hwnd) = find_own_window_by_title(search_title) {
            if eff == search_hwnd && IsWindowVisible(search_hwnd).as_bool() {
                return false;
            }
        }
        true
    }
}

/// 强制显现并突破 Windows 前台锁置顶指定标题的自有 GPUI 窗口（自动保持最大化态）
pub fn reveal_and_focus_own_window(expected_title: &str) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        let want_max = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::IsZoomed;
            IsWindow(hwnd).as_bool() && IsZoomed(hwnd).as_bool()
        };
        return force_foreground_window(hwnd, want_max, false);
    }
    false
}

/// 强制显现并按目标最大化标志置前聚焦指定标题的自有 GPUI 窗口
pub fn reveal_and_focus_own_window_with_maximize(expected_title: &str, want_maximized: bool) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return force_foreground_window(hwnd, want_maximized, false);
    }
    false
}

/// 隐藏自有 GPUI 弹窗（热复用，避免每次右键重建窗口闪烁）
pub fn hide_own_window_by_title(expected_title: &str) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        force_hide_hwnd(hwnd);
        return true;
    }
    false
}

/// 按标题查找自有 GPUI 窗口（供电源监听在亮屏时无损恢复）
pub(crate) fn find_own_window_by_title_pub(expected_title: &str) -> Option<HWND> {
    find_own_window_by_title(expected_title)
}

/// 判断自有 GPUI 窗口当前是否处于可见态
pub fn is_own_window_visible(expected_title: &str) -> bool {
    find_own_window_by_title(expected_title)
        .map(|h| unsafe { IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() })
        .unwrap_or(false)
}

/// 判断自有 GPUI 窗口当前是否处于可见且非最小化态（供后台轮询在隐藏/最小化时跳过磁盘探测）
pub fn is_own_window_visible_and_unminimized(expected_title: &str) -> bool {
    find_own_window_by_title(expected_title)
        .map(|h| unsafe {
            IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()
        })
        .unwrap_or(false)
}

/// 按逻辑宽高 (DIP) 调整自有窗口尺寸并居中于当前显示器工作区（用于搜索窗尺寸预设与重置居中）
pub fn resize_and_center_own_window_dip(
    expected_title: &str,
    width_dip: f32,
    height_dip: f32,
) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let scale = (window_dpi_scale(hwnd) as f64).max(1.0);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (wl, wt, wr, wb, ui_scale) = unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon) as f64;
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
                ui_scale,
            )
        } else {
            (0, 0, 1920, 1040, ui_scale)
        }
    };
    let max_w = (wr - wl).max(480);
    let max_h = (wb - wt).max(360);
    let phys_w = ((width_dip as f64 * ui_scale * scale).round() as i32).clamp(480.min(max_w), max_w);
    let phys_h = ((height_dip as f64 * ui_scale * scale).round() as i32).clamp(360.min(max_h), max_h);
    let x = wl + ((wr - wl - phys_w) / 2).max(0);
    let y = wt + ((wb - wt - phys_h) / 2).max(0);
    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, false, false);
    true
}

/// 记住窗口物理坐标与尺寸，用于「保持在顶部」画中画微窗退出后 1:1 无损复原
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedWindowRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// 进入「保持在顶部 (Alt+向上)」画中画专注模式：
///   - 保存当前正常态物理矩形；
///   - 设为 HWND_TOPMOST 置顶并沿右上角锚点平滑收缩至紧凑单栏尺寸，夹紧在当前显示器工作区内。
pub fn enter_compact_topmost_window(
    expected_title: &str,
    compact_width_dip: f32,
    compact_height_dip: f32,
) -> Option<SavedWindowRect> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let hwnd = find_own_window_by_title(expected_title)?;
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return None;
        }
        // 若此前处于最大化，异步恢复正常窗以便安全收缩，严防同步 ShowWindow 重入 WndProc
        if windows::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd).as_bool() {
            let _ = ShowWindowAsync(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
            );
        }
        let mut rc = RECT::default();
        let saved = if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
            Some(SavedWindowRect {
                left: rc.left,
                top: rc.top,
                width: (rc.right - rc.left).max(320),
                height: (rc.bottom - rc.top).max(320),
            })
        } else {
            None
        };

        let scale = (window_dpi_scale(hwnd) as f64).max(1.0);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (wl, wt, wr, wb, ui_scale) = {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let ui_scale = sync_ui_scale_for_hmonitor(hmon) as f64;
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom, ui_scale)
            } else {
                (0, 0, 1920, 1040, ui_scale)
            }
        };
        let margin = (14.0 * scale).round() as i32;
        let max_w = (wr - wl - margin * 2).max(320);
        let max_h = (wb - wt - margin * 2).max(320);
        let phys_w = ((compact_width_dip as f64 * ui_scale * scale).round() as i32).min(max_w);
        let phys_h = ((compact_height_dip as f64 * ui_scale * scale).round() as i32).min(max_h);

        // 优先贴靠当前窗口右缘，避免用户眼睛大幅跳转
        let anchor_right = saved.map(|r| r.left + r.width).unwrap_or(wr - margin);
        let anchor_top = saved.map(|r| r.top).unwrap_or(wt + margin);
        let x = (anchor_right - phys_w).clamp(wl + margin, (wr - phys_w - margin).max(wl + margin));
        let y = anchor_top.clamp(wt + margin, (wb - phys_h - margin).max(wt + margin));

        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, false);
        set_window_topmost(hwnd, true);
        saved
    }
}

/// 退出「保持在顶部 (Alt+向上)」画中画专注模式：取消置顶并精确还原原窗口几何
pub fn exit_compact_topmost_window(expected_title: &str, saved: Option<SavedWindowRect>) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    set_window_topmost(hwnd, false);
    if let Some(r) = saved {
        apply_window_rect_two_stage(hwnd, r.left, r.top, r.width, r.height, false, false);
    } else {
        let _ = resize_and_center_own_window_dip(expected_title, 1080.0, 700.0);
    }
    true
}

/// 将到点提醒悬浮卡精确定位在主屏幕工作区右下角（置顶、不抢占用户打字焦点）
pub fn place_bottom_right_toast_window(
    expected_title: &str,
    width_dip: f32,
    height_dip: f32,
) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let mut rc = RECT::default();
    let (wl, wt, wr, wb) = if unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    } {
        (rc.left, rc.top, rc.right, rc.bottom)
    } else {
        (0, 0, 1920, 1040)
    };
    let scale = (window_dpi_scale(hwnd) as f64).max(1.0);
    let ui_scale = unsafe {
        use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
        sync_ui_scale_for_hmonitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) as f64
    };
    let margin = (18.0 * scale).round() as i32;
    let max_w = (wr - wl - margin * 2).max(240);
    let max_h = (wb - wt - margin * 2).max(140);
    let phys_w = ((width_dip as f64 * ui_scale * scale).round() as i32).min(max_w);
    let phys_h = ((height_dip as f64 * ui_scale * scale).round() as i32).min(max_h);
    let x = (wr - phys_w - margin).max(wl + margin);
    let y = (wb - phys_h - margin).max(wt + margin);
    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, true);
    set_window_topmost(hwnd, true);
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
    }
    true
}

/// 单一事实源：按锚点、工作区、逻辑宽高与缩放比计算弹窗的物理像素落位矩形 `(x, y, phys_w, phys_h)`
pub fn compute_popup_anchor_rect_phys(
    anchor_x: i32,
    anchor_y: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    width_dip: f32,
    height_dip: f32,
    scale: f64,
    prefer_above: bool,
) -> (i32, i32, i32, i32) {
    let s = scale.max(1.0);
    let margin = (8.0 * s).round() as i32;
    let max_w = (work_right - work_left - margin * 2).max(200);
    let max_h = (work_bottom - work_top - margin * 2).max(160);
    let phys_w = ((width_dip as f64 * s).round() as i32).min(max_w);
    let phys_h = ((height_dip as f64 * s).round() as i32).min(max_h);

    let mut x = anchor_x - phys_w / 2;
    let mut y = if prefer_above {
        anchor_y - phys_h - margin
    } else {
        anchor_y + margin
    };

    // 越界自动翻转与工作区夹紧（严防弹窗半截裁出屏幕外）
    if prefer_above && y < work_top + margin {
        y = anchor_y + margin;
    } else if !prefer_above && y + phys_h > work_bottom - margin {
        y = anchor_y - phys_h - margin;
    }
    let max_x = (work_right - phys_w - margin).max(work_left + margin);
    let max_y = (work_bottom - phys_h - margin).max(work_top + margin);
    x = x.clamp(work_left + margin, max_x);
    y = y.clamp(work_top + margin, max_y);
    (x, y, phys_w, phys_h)
}

/// 解析弹窗锚点物理坐标：仅当 `(0, 0)` 表示未显式指定时读取当前光标位置，保留多屏负坐标
fn resolve_popup_anchor_point(anchor_x: i32, anchor_y: i32) -> (i32, i32) {
    if anchor_x == 0 && anchor_y == 0 {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            return (pt.x, pt.y);
        }
    }
    (anchor_x, anchor_y)
}

/// 单一事实源：查询锚点（`(0, 0)` 时自动取当前光标）所在显示器的真实工作区物理边界与 DPI 缩放比
/// - 兼容多屏负坐标，杜绝退回主屏 `SPI_GETWORKAREA` 或硬编码 `1.0` 缩放比。
pub fn cursor_or_point_monitor_work_and_scale(anchor_x: i32, anchor_y: i32) -> (i32, i32, i32, i32, f64) {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    let (ax, ay) = resolve_popup_anchor_point(anchor_x, anchor_y);
    let hmon = unsafe { MonitorFromPoint(POINT { x: ax, y: ay }, MONITOR_DEFAULTTONEAREST) };
    if !hmon.0.is_null() {
        let (_dev, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let eff_scale = if scale.is_finite() && scale >= 1.0 {
            scale
        } else {
            1.0
        };
        if rc_work.right > rc_work.left && rc_work.bottom > rc_work.top {
            return (rc_work.left, rc_work.top, rc_work.right, rc_work.bottom, eff_scale);
        }
    }
    let mut rc = RECT::default();
    if unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    } && rc.right > rc.left
        && rc.bottom > rc.top
    {
        (rc.left, rc.top, rc.right, rc.bottom, 1.0)
    } else {
        (0, 0, 1920, 1040, 1.0)
    }
}

/// 纯函数：按锚点、目标工作区、逻辑宽高、DPI 缩放比与 UI 缩放倍率计算建窗瞬间的逻辑 DIP 初始坐标
/// - 当传入 `scale <= 0.0` 或非有限值时安全回退为 `1.0`，绝不产生 `NaN`/`Inf` 或越界坐标。
pub fn compute_popup_origin_dip_with_scale(
    anchor_x: i32,
    anchor_y: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    width_dip: f32,
    height_dip: f32,
    scale: f64,
    ui_scale: f32,
    prefer_above: bool,
) -> (f32, f32) {
    let eff_scale = if scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let eff_ui = clamp_user_scale(ui_scale);
    let eff_w_dip = (width_dip * eff_ui).round();
    let eff_h_dip = (height_dip * eff_ui).round();
    let (px_x, px_y, _, _) = compute_popup_anchor_rect_phys(
        anchor_x,
        anchor_y,
        work_left,
        work_top,
        work_right,
        work_bottom,
        eff_w_dip,
        eff_h_dip,
        eff_scale,
        prefer_above,
    );
    ((px_x as f64 / eff_scale) as f32, (px_y as f64 / eff_scale) as f32)
}

/// 预计算悬浮弹窗在建窗瞬间的逻辑 DIP 初始坐标 `(origin_x_dip, origin_y_dip)`，避免先居中再搬家
/// - 若工作区为空或 `scale <= 0.0`（或非有限值），自动查询锚点所在显示器的真实工作区与 DPI。
pub fn predict_popup_origin_dip(
    anchor_x: i32,
    anchor_y: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    width_dip: f32,
    height_dip: f32,
    scale: f64,
    prefer_above: bool,
) -> Option<(f32, f32)> {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    let (ax, ay) = resolve_popup_anchor_point(anchor_x, anchor_y);
    let (mon_wl, mon_wt, mon_wr, mon_wb, mon_scale) = cursor_or_point_monitor_work_and_scale(ax, ay);
    let has_valid_work = work_right > work_left && work_bottom > work_top;
    let (wl, wt, wr, wb) = if has_valid_work {
        (work_left, work_top, work_right, work_bottom)
    } else {
        (mon_wl, mon_wt, mon_wr, mon_wb)
    };
    let eff_scale = if has_valid_work && scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0, 4.0)
    } else {
        mon_scale.clamp(1.0, 4.0)
    };
    let ui_scale = unsafe {
        sync_ui_scale_for_hmonitor(MonitorFromPoint(POINT { x: ax, y: ay }, MONITOR_DEFAULTTONEAREST))
    };
    Some(compute_popup_origin_dip_with_scale(
        ax,
        ay,
        wl,
        wt,
        wr,
        wb,
        width_dip,
        height_dip,
        eff_scale,
        ui_scale,
        prefer_above,
    ))
}

/// 按锚点与工作区边界精确落位无边框悬浮弹窗（托盘/超级面板）并一次性原地显现置顶激活
pub fn place_and_focus_popup_window(
    expected_title: &str,
    anchor_x: i32,
    anchor_y: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    width_dip: f32,
    height_dip: f32,
    scale: f64,
    prefer_above: bool,
) -> bool {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let (anchor_x, anchor_y) = resolve_popup_anchor_point(anchor_x, anchor_y);
    let (mon_wl, mon_wt, mon_wr, mon_wb, mon_scale) =
        cursor_or_point_monitor_work_and_scale(anchor_x, anchor_y);
    let has_valid_work = work_right > work_left && work_bottom > work_top;
    let (work_left, work_top, work_right, work_bottom) = if has_valid_work {
        (work_left, work_top, work_right, work_bottom)
    } else {
        (mon_wl, mon_wt, mon_wr, mon_wb)
    };

    let live_dpi_scale = window_dpi_scale(hwnd) as f64;
    // 优先采用锚点所在目标显示器的真实 DPI（避免跨屏复用旧 HWND 时被来源屏 DPI 放大）
    let s = if mon_scale.is_finite() && mon_scale >= 1.0 {
        mon_scale.clamp(1.0, 4.0)
    } else if has_valid_work && scale.is_finite() && scale >= 1.0 {
        scale.clamp(1.0, 4.0)
    } else {
        live_dpi_scale.max(1.0)
    };
    let ui_scale = unsafe {
        sync_ui_scale_for_hmonitor(MonitorFromPoint(
            POINT { x: anchor_x, y: anchor_y },
            MONITOR_DEFAULTTONEAREST,
        ))
    };
    let eff_w_dip = (width_dip * ui_scale).round();
    let eff_h_dip = (height_dip * ui_scale).round();
    let (x, y, phys_w, phys_h) = compute_popup_anchor_rect_phys(
        anchor_x,
        anchor_y,
        work_left,
        work_top,
        work_right,
        work_bottom,
        eff_w_dip,
        eff_h_dip,
        s,
        prefer_above,
    );

    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, false);
    force_foreground_window(hwnd, false, true)
}

/// 保持托盘弹窗底部与左侧锚点原地不动，仅随内部面板（如贴图分组抽屉/样式编辑器）
/// 展开或收起平滑向上撑高或向下收缩，彻底根治「展开后被底边裁切看不见」或「整窗乱跳」问题。
pub fn resize_popup_keeping_bottom_anchor_dip(
    expected_title: &str,
    width_dip: f32,
    height_dip: f32,
) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut rc = RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
        let scale = (window_dpi_scale(hwnd) as f64).max(1.0);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (wl, wt, wr, wb, ui_scale) = {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let ui_scale = sync_ui_scale_for_hmonitor(hmon) as f64;
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                (
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                    ui_scale,
                )
            } else {
                (0, 0, 1920, 1040, ui_scale)
            }
        };

        let margin = (8.0 * scale).round() as i32;
        let max_w = (wr - wl - margin * 2).max(240);
        let max_h = (wb - wt - margin * 2).max(260);
        let target_w = ((width_dip as f64 * ui_scale * scale).round() as i32).min(max_w);
        let target_h = ((height_dip as f64 * ui_scale * scale).round() as i32).clamp(240, max_h);

        let cur_w = rc.right - rc.left;
        let cur_h = rc.bottom - rc.top;
        if (cur_w - target_w).abs() <= 1 && (cur_h - target_h).abs() <= 1 {
            return true;
        }

        // 锚定现有底边向上生长，越顶时自然贴紧工作区顶边，绝不越界出屏
        let anchored_bottom = rc.bottom.min(wb - margin).max(wt + margin + target_h);
        let new_y = (anchored_bottom - target_h).max(wt + margin);
        let max_x = (wr - target_w - margin).max(wl + margin);
        let new_x = rc.left.clamp(wl + margin, max_x);

        apply_window_rect_two_stage(hwnd, new_x, new_y, target_w, target_h, true, false);
        true
    }
}

/// 实时检测用户是否在弹窗外部点击鼠标，同时对任务栏/溢出区/呼出 Dock 白名单豁免（防托盘图标闪烁）
pub fn should_auto_dismiss_popup(expected_title: &str, invoker_dock_hwnd: i64) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    if !unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() } {
        return false;
    }

    let is_exempt_hwnd = |candidate: HWND| -> bool {
        if candidate.0.is_null() {
            return false;
        }
        let root = unsafe { GetAncestor(candidate, GA_ROOT) };
        let check = if root.0.is_null() { candidate } else { root };
        if check == hwnd {
            return true;
        }
        if invoker_dock_hwnd != 0 && (check.0 as isize as i64) == invoker_dock_hwnd {
            return true;
        }
        let mut cls_buf = [0u16; 128];
        let n = unsafe { GetClassNameW(check, &mut cls_buf) };
        if n <= 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&cls_buf[..n as usize]);
        matches!(
            cls.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "XamlExplorerHostIslandWindow"
                | "TrayNotifyWnd"
                | "SysPager"
                | "ToolbarWindow32"
                | "Windows.UI.Core.CoreWindow"
        )
    };

    // 1. 鼠标在弹窗外按下任意键 -> 立即收起（白名单托盘区除外）
    if is_any_mouse_button_down() && is_cursor_outside_hwnd(hwnd) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            let under = unsafe { WindowFromPoint(pt) };
            if !is_exempt_hwnd(under) {
                return true;
            }
        }
    }

    // 2. 前台焦点切到其他非白名单应用窗口 -> 立即收起
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() && fg != hwnd && !is_exempt_hwnd(fg) {
        // 同一 GPUI 进程的其他非本弹窗窗口获焦时（如从托盘打开设置/秒搜/待办），同样收起托盘
        return true;
    }
    false
}

/// 纯函数：将标准窗口逻辑宽高按当前 UI 缩放倍率同比放大，并严格经当前显示器工作区安全钳制（绝不越屏）
pub fn compute_scaled_window_size_dip(
    base_w: f32,
    base_h: f32,
    min_w: f32,
    min_h: f32,
    work_w_dip: f32,
    work_h_dip: f32,
    ui_scale: f32,
) -> (f32, f32) {
    let s = clamp_user_scale(ui_scale);
    let safe_max_w = (work_w_dip - 32.0).max(320.0);
    let safe_max_h = (work_h_dip - 32.0).max(240.0);
    let eff_min_w = min_w.min(safe_max_w);
    let eff_min_h = min_h.min(safe_max_h);
    let w = (base_w * s).round().clamp(eff_min_w, safe_max_w);
    let h = (base_h * s).round().clamp(eff_min_h, safe_max_h);
    (w, h)
}

/// 构造支持原生 Windows 8 向缩放 + Aero Snap + 自定义沉浸式 TitleBar 的标准应用窗选项
pub fn build_app_window_options(
    title: &str,
    width_px: f32,
    height_px: f32,
    min_width_px: f32,
    min_height_px: f32,
    cx: &App,
) -> WindowOptions {
    let (eff_w, eff_h) = unsafe {
        use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let ui_scale = sync_ui_scale_for_hmonitor(hmon);
        let (_dev, rc_work, scale) = query_monitor_work_and_scale(hmon);
        let eff_scale = scale.clamp(1.0, 4.0);
        let work_w_dip = ((rc_work.right - rc_work.left).max(640) as f64 / eff_scale) as f32;
        let work_h_dip = ((rc_work.bottom - rc_work.top).max(480) as f64 / eff_scale) as f32;
        compute_scaled_window_size_dip(
            width_px,
            height_px,
            min_width_px,
            min_height_px,
            work_w_dip,
            work_h_dip,
            ui_scale,
        )
    };
    let win_size = size(px(eff_w), px(eff_h));
    let bounds = WindowBounds::Windowed(Bounds::centered(None, win_size, cx));
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(min_width_px.min(eff_w)), px(min_height_px.min(eff_h)))),
        is_resizable: true,
        is_minimizable: true,
        is_movable: true,
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        window_background: desired_gpui_background_appearance(current_surface_material()),
        ..TitleBar::window_options()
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
            let ox = (x_phys as f64 / eff_scale).round() as f32;
            let oy = (y_phys as f64 / eff_scale).round() as f32;
            let ow = (phys_w as f64 / eff_scale).round() as f32;
            let oh = (phys_h as f64 / eff_scale).round() as f32;
            WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), size(px(ow), px(oh))))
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

// ─────────────────────────────────────────────────────────────────────────────
// 搜索窗口多显示器 / 混合 DPI / 多虚拟桌面世界级位置与尺寸记忆引擎
//
// 核心策略（对标 Raycast / PowerToys Run / Everything）：
//   1. 落盘 `%LOCALAPPDATA%\Tools3000\search_window_placement.json`：
//      同时记录逻辑宽高 (DIP)、原显示器物理坐标、显示器设备名、工作区相对锚点 (rel_x, rel_y) 与最大化态；
//   2. 呼出锚定当前鼠标所在显示器（Cursor Monitor）+ 当前活动虚拟桌面（IVirtualDesktopManager）：
//      - 若窗口此前停留在其他虚拟桌面：先 SW_HIDE 再迁入当前桌面显现，绝不把用户强拉回旧桌面；
//      - 若鼠标仍在同一显示器：1:1 像素还原上次位置与尺寸（并安全夹紧在当前工作区内）；
//      - 若鼠标切到了另一台不同分辨率/不同 DPI 显示器（或外接屏已拔出）：按目标屏 DPI 等比缩放逻辑宽高，
//        并按保存的相对比例 (rel_x, rel_y) 精准落位在目标屏工作区内，永不越界、永不丢失！
// ─────────────────────────────────────────────────────────────────────────────

const SEARCH_PLACEMENT_FILE_NAME: &str = "search_window_placement.json";
const SETTINGS_PLACEMENT_FILE_NAME: &str = "settings_window_placement.json";
const DEFAULT_SEARCH_WIDTH_DIP: f32 = 980.0;
const DEFAULT_SEARCH_HEIGHT_DIP: f32 = 640.0;
pub const DEFAULT_SETTINGS_WIDTH_DIP: f32 = 1120.0;
pub const DEFAULT_SETTINGS_HEIGHT_DIP: f32 = 820.0;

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
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(
            std::path::PathBuf::from(base)
                .join("Tools3000")
                .join(file_name),
        )
    }

    pub fn storage_path() -> Option<std::path::PathBuf> {
        Self::storage_path_for(SEARCH_PLACEMENT_FILE_NAME)
    }

    pub fn load_from_file(file_name: &str, default_w: f32, default_h: f32, min_w: f32, min_h: f32) -> Option<Self> {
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

/// 纯函数：计算设置中心目标物理矩形（支持同屏 1:1 复原、跨屏按比例落位、首次按 UI 缩放同比放大并严格工作区安全钳制居中）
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
    let saved = SearchWindowPlacement::load_from_file(
        SETTINGS_PLACEMENT_FILE_NAME,
        default_w,
        default_h,
        min_w,
        min_h,
    );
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
            let ox = (x_phys as f64 / eff_scale).round() as f32;
            let oy = (y_phys as f64 / eff_scale).round() as f32;
            let ow = (phys_w as f64 / eff_scale).round() as f32;
            let oh = (phys_h as f64 / eff_scale).round() as f32;
            WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), size(px(ow), px(oh))))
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

/// 持久化设置中心窗口的位置、尺寸、所属显示器与相对比例（独立落盘 settings_window_placement.json）
pub fn save_settings_window_placement(expected_title: &str) {
    save_named_window_placement(expected_title, SETTINGS_PLACEMENT_FILE_NAME, 820.0, 580.0);
}

/// 在隐藏态精准落位设置中心窗口至目标显示器（支持 1:1 原坐标复原与跨屏 DPI 缩放），
/// 返回 `(restored, want_maximized)`，避免在隐藏态提前调用 `ShowWindow(SW_SHOWMAXIMIZED)` 引发二次跳动。
pub fn restore_settings_window_placement_and_check_maximized(expected_title: &str) -> (bool, bool) {
    let saved = SearchWindowPlacement::load_from_file(
        SETTINGS_PLACEMENT_FILE_NAME,
        DEFAULT_SETTINGS_WIDTH_DIP,
        DEFAULT_SETTINGS_HEIGHT_DIP,
        820.0,
        580.0,
    );
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, SW_RESTORE};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return (false, false);
    };
    let want_maximized = unsafe {
        if !IsWindow(hwnd).as_bool() {
            return (false, false);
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
            DEFAULT_SETTINGS_WIDTH_DIP,
            DEFAULT_SETTINGS_HEIGHT_DIP,
            820.0,
            580.0,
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

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(
        hmonitor: *mut core::ffi::c_void,
        dpi_type: u32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;
}

/// 通过 Windows 10/11 官方 `IVirtualDesktopManager` COM 接口检测窗口是否位于当前活动虚拟桌面
pub fn is_hwnd_on_current_virtual_desktop(hwnd: HWND) -> bool {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

    let Ok(vdm) = (unsafe {
        CoCreateInstance::<_, IVirtualDesktopManager>(
            &VirtualDesktopManager,
            None,
            CLSCTX_INPROC_SERVER,
        )
    }) else {
        return true;
    };
    match unsafe { vdm.IsWindowOnCurrentVirtualDesktop(hwnd) } {
        Ok(on_current) => on_current.as_bool(),
        Err(_) => true,
    }
}

fn query_monitor_work_and_scale(
    hmon: windows::Win32::Graphics::Gdi::HMONITOR,
) -> (String, RECT, f64) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW};
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe {
        GetMonitorInfoW(
            hmon,
            &mut mi as *mut MONITORINFOEXW as *mut windows::Win32::Graphics::Gdi::MONITORINFO,
        )
        .as_bool()
    };
    let device = if ok {
        let end = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
        String::from_utf16_lossy(&mi.szDevice[..end])
    } else {
        String::new()
    };
    let rc_work = if ok {
        mi.monitorInfo.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };
    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let hr = unsafe { GetDpiForMonitor(hmon.0, 0, &mut dpi_x, &mut dpi_y) };
    let scale = if hr == 0 && dpi_x >= 96 {
        (dpi_x as f64) / 96.0
    } else {
        1.0
    };
    (device, rc_work, scale)
}

/// 查询指定 `HMONITOR` 的真实物理像素宽高与 DPI 缩放倍率（免疫 DPI 逻辑虚拟化，供高分屏自动缩放使用）
fn query_monitor_physical_resolution_and_dpi(
    hmon: windows::Win32::Graphics::Gdi::HMONITOR,
) -> (i32, i32, f32) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS, MONITORINFO,
        MONITORINFOEXW,
    };
    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let hr = unsafe { GetDpiForMonitor(hmon.0, 0, &mut dpi_x, &mut dpi_y) };
    let dpi_scale = if hr == 0 && dpi_x >= 96 {
        (dpi_x as f32 / 96.0).clamp(1.0, 4.0)
    } else {
        1.0
    };

    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe {
        GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool()
    };
    if ok {
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let got_dev = unsafe {
            EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm)
                .as_bool()
        };
        if got_dev && dm.dmPelsWidth > 0 && dm.dmPelsHeight > 0 {
            return (dm.dmPelsWidth as i32, dm.dmPelsHeight as i32, dpi_scale);
        }
        let rw = (mi.monitorInfo.rcMonitor.right - mi.monitorInfo.rcMonitor.left).max(0);
        let rh = (mi.monitorInfo.rcMonitor.bottom - mi.monitorInfo.rcMonitor.top).max(0);
        if rw > 0 && rh > 0 {
            return (rw, rh, dpi_scale);
        }
    }
    (1920, 1080, dpi_scale)
}

/// 按指定 `HMONITOR` 同步全局 UI 缩放倍率并返回当前生效倍率 (`0.85..=1.50`)
pub fn sync_ui_scale_for_hmonitor(hmon: windows::Win32::Graphics::Gdi::HMONITOR) -> f32 {
    if hmon.0.is_null() {
        return current_ui_scale_factor();
    }
    let (phys_w, phys_h, dpi_scale) = query_monitor_physical_resolution_and_dpi(hmon);
    sync_ui_scale_for_monitor(phys_w, phys_h, dpi_scale)
}

/// 按当前鼠标光标所在显示器同步全局 UI 缩放倍率并返回最新倍率 (`0.85..=1.50`)
pub fn sync_ui_scale_for_cursor_monitor() -> f32 {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        sync_ui_scale_for_hmonitor(hmon)
    }
}

/// 按自有窗口标题所在显示器同步全局 UI 缩放倍率；若倍率发生变化返回 `true`（供跨屏拖动即时热刷新）
pub fn sync_ui_scale_for_window_title(expected_title: &str) -> bool {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let prev_bits = current_ui_scale_factor().to_bits();
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let next_factor = sync_ui_scale_for_hmonitor(hmon);
    next_factor.to_bits() != prev_bits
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
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindowAsync(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED,
                );
            }
        }
    }
    ok
}

/// 切换自有窗口最大化 / 还原状态（支持 F11）：
/// 必须使用 `ShowWindowAsync` 而非同步 `ShowWindow`，严防在 GPUI 事件回调持有 `AppCell`
/// 可变借用期间同步重入 `WndProc(WM_SIZE)` 导致 D3D11 SwapChain 未同步缩放、画面缩在左上角变形或右侧按钮裁切！
pub fn toggle_own_window_maximized(expected_title: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, ShowWindowAsync, SW_MAXIMIZE, SW_RESTORE};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return false;
        }
        let next_max = !IsZoomed(hwnd).as_bool();
        let _ = ShowWindowAsync(hwnd, if next_max { SW_MAXIMIZE } else { SW_RESTORE });
        next_max
    }
}

/// 判断自有窗口当前是否处于最大化态
pub fn is_own_window_maximized(expected_title: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsZoomed;
    find_own_window_by_title(expected_title)
        .map(|h| unsafe { IsWindow(h).as_bool() && IsZoomed(h).as_bool() })
        .unwrap_or(false)
}

/// 获取自有窗口当前逻辑尺寸 (DIP)
pub fn get_own_window_dip_size(expected_title: &str) -> Option<(f32, f32)> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = find_own_window_by_title(expected_title)?;
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let scale = (window_dpi_scale(hwnd) as f64).max(1.0);
        Some((
            ((rc.right - rc.left) as f64 / scale).round() as f32,
            ((rc.bottom - rc.top) as f64 / scale).round() as f32,
        ))
    }
}

/// 清除记忆的搜索窗位置并居中复原至当前鼠标所在显示器
pub fn reset_search_window_placement(expected_title: &str) -> bool {
    SearchWindowPlacement::clear_default_path();
    restore_search_window_placement_on_cursor_monitor(expected_title)
}

/// 判断搜索窗口当前是否在「当前活动虚拟桌面」可见且位于前台（或当前焦点正位于 QuickLook 预览窗）
pub fn is_search_window_foreground_on_current_desktop(expected_title: &str) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if !is_hwnd_on_current_virtual_desktop(hwnd) {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return true;
        }
        // 若 QuickLook 预览窗正处于前台，也允许再次按搜索热键由搜索视图同步切换预览
        if !fg.0.is_null() {
            let mut cls_buf = [0u16; 128];
            let cls_len = GetClassNameW(fg, &mut cls_buf);
            if cls_len > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
                if cls.contains("QuickLook") || cls.contains("Tools3000_QuickLook") {
                    return true;
                }
            }
        }
        false
    }
}

/// 判断当前前台窗口是否应豁免搜索窗的「失焦自动隐藏」：
/// - 本进程其他同源窗口（如 GPUI QuickLook 快速预览窗、设置弹窗）处于前台；
/// - 历史/独立 QuickLook 预览窗处于前台；
/// - Windows 原生右键菜单 (`#32768`) 或系统文件属性框 (`#32770`) 处于前台。
pub fn is_foreground_exempt_from_search_blur() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindow(fg).as_bool() {
            return false;
        }
        let mut fg_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid != 0 && fg_pid == GetCurrentProcessId() {
            return true;
        }
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(fg, &mut cls_buf);
        if cls_len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
            if cls == "#32768"
                || cls == "#32770"
                || cls.contains("QuickLook")
                || cls.contains("Tools3000_QuickLook")
            {
                return true;
            }
        }
        false
    }
}

/// 探测主显示器真实物理像素分辨率（如 `3456×2160`、`2560×1440`、`3440×1440`、`1080×1920`），
/// 优先使用 `EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS)` 免疫高分屏 DPI 逻辑缩放，
/// 用于按键回显、屏幕触发角等页面的虚拟显示器按真实物理纵横比渲染。
pub fn primary_monitor_physical_resolution() -> (u32, u32) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, DEVMODEW, ENUM_CURRENT_SETTINGS,
        MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
    };
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if !hmon.0.is_null() {
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
                let mut dm = DEVMODEW {
                    dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                if EnumDisplaySettingsW(
                    PCWSTR(mi.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut dm,
                )
                .as_bool()
                    && dm.dmPelsWidth > 0
                    && dm.dmPelsHeight > 0
                {
                    return (dm.dmPelsWidth, dm.dmPelsHeight);
                }
                let rw = (mi.monitorInfo.rcMonitor.right - mi.monitorInfo.rcMonitor.left).max(0) as u32;
                let rh = (mi.monitorInfo.rcMonitor.bottom - mi.monitorInfo.rcMonitor.top).max(0) as u32;
                if rw > 0 && rh > 0 {
                    return (rw, rh);
                }
            }
        }
        let sw = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN).max(0) as u32;
        let sh = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN).max(0) as u32;
        if sw > 0 && sh > 0 {
            (sw, sh)
        } else {
            (1920, 1080)
        }
    }
}

/// 构造无边框置顶悬浮弹窗选项（绑定锚点所在目标显示器 `display_id` 与同一显示器 `ui_scale`）：
/// 强制以 `show: false` + 预计算目标锚点坐标隐藏创建，由落位函数在精准坐标处一次性原地显现，
/// 同时确保 GPUI `check_given_bounds` 在高分屏/副屏负坐标下 100% 校验通过、绝不回退巨型默认窗口。
pub fn build_floating_popup_options_for_anchor(
    title: &str,
    width_px: f32,
    height_px: f32,
    anchor_x: i32,
    anchor_y: i32,
    initial_origin_dip: Option<(f32, f32)>,
    cx: &App,
) -> WindowOptions {
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    let (ax, ay) = resolve_popup_anchor_point(anchor_x, anchor_y);
    let hmon = unsafe { MonitorFromPoint(POINT { x: ax, y: ay }, MONITOR_DEFAULTTONEAREST) };
    let ui_scale = sync_ui_scale_for_hmonitor(hmon);
    let display_id = if hmon.0.is_null() {
        None
    } else {
        Some(gpui_kit::DisplayId::new(hmon.0 as u64))
    };
    let eff_w = (width_px * ui_scale).round().max(180.0);
    let eff_h = (height_px * ui_scale).round().max(120.0);
    let win_size = size(px(eff_w), px(eff_h));
    let bounds = if let Some((ox, oy)) = initial_origin_dip {
        WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), win_size))
    } else {
        WindowBounds::Windowed(Bounds::centered(display_id, win_size, cx))
    };
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        display_id,
        is_resizable: false,
        is_minimizable: false,
        is_movable: false,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

/// 构造无边框置顶悬浮弹窗选项（托盘右键菜单 / 上下文超级面板 / 提醒卡）：
/// 强制以 `show: false` + 预计算目标锚点坐标隐藏创建，由落位函数在精准坐标处一次性原地显现，
/// 彻底消灭「先在屏幕正中央闪现、再瞬间跳去托盘旁」的视觉割裂！
pub fn build_floating_popup_options_at(
    title: &str,
    width_px: f32,
    height_px: f32,
    initial_origin_dip: Option<(f32, f32)>,
    cx: &App,
) -> WindowOptions {
    build_floating_popup_options_for_anchor(title, width_px, height_px, 0, 0, initial_origin_dip, cx)
}

pub fn build_floating_popup_options(
    title: &str,
    width_px: f32,
    height_px: f32,
    cx: &App,
) -> WindowOptions {
    build_floating_popup_options_at(title, width_px, height_px, None, cx)
}

/// 构造支持 Win11 硬件 5 档表面材质且严格绑定锚点所在目标显示器的悬浮 PopUp 配置
pub fn build_material_popup_options_for_anchor(
    title: &str,
    width_px: f32,
    height_px: f32,
    anchor_x: i32,
    anchor_y: i32,
    initial_origin_dip: Option<(f32, f32)>,
    cx: &App,
) -> WindowOptions {
    let mut opts = build_floating_popup_options_for_anchor(
        title,
        width_px,
        height_px,
        anchor_x,
        anchor_y,
        initial_origin_dip,
        cx,
    );
    opts.window_background = desired_gpui_popup_background_appearance();
    opts
}

/// 探测当前进程是否以 Windows 管理员提权运行（用于识别 UIPI 跨权限拖放隔离）
pub fn is_current_process_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::OpenProcessToken;

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

/// 为处于管理员提权状态的 GPUI 窗口挂载 UIPI 穿透文件拖放桥（WM_DROPFILES）：
/// - 非管理员态：100% 保留 GPUI 原生 OLE `.on_drop::<ExternalPaths>` 零干扰；
/// - 管理员提权态：Windows UIPI 默认拦截普通桌面/资源管理器向高权限窗发起的 OLE Drag&Drop；
///   此处自动撤销高权限 OLE IDropTarget (`RevokeDragDrop`)，显式放行 `WM_DROPFILES` /
///   `WM_COPYDATA` / `WM_COPYGLOBALDATA(0x0049)` 并挂载 `DragAcceptFiles` + 子类化接收器，
///   保障从桌面/资源管理器直接拖入 `.exe` / `.lnk` / 文件夹 100% 穿透生效且原样保留 `.lnk`。
pub fn install_elevated_uipi_drop_bridge<F>(expected_title: &str, on_drop: F) -> bool
where
    F: Fn(Vec<std::path::PathBuf>) + Send + Sync + 'static,
{
    if !is_current_process_elevated() {
        return false;
    }
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::core::PCSTR;
    use windows::Win32::Foundation::{LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::Win32::UI::Shell::{
        DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, RemoveWindowSubclass,
        SetWindowSubclass, HDROP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CHANGEFILTERSTRUCT, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES,
        WM_NCDESTROY,
    };

    const ELEVATED_DROP_SUBCLASS_ID: usize = 0x5433_4B44;
    const WM_COPYGLOBALDATA_CODE: u32 = 0x0049;

    type DropCb = Arc<dyn Fn(Vec<std::path::PathBuf>) + Send + Sync + 'static>;
    static CALLBACKS: OnceLock<Mutex<HashMap<isize, DropCb>>> = OnceLock::new();

    unsafe extern "system" fn elevated_drop_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid: usize,
        _ref_data: usize,
    ) -> LRESULT {
        let raw = hwnd.0 as isize;
        if msg == WM_DROPFILES {
            let hdrop = HDROP(wparam.0 as *mut std::ffi::c_void);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = DragQueryFileW(hdrop, i, Some(&mut buf));
                if copied > 0 {
                    let s = String::from_utf16_lossy(&buf[..copied as usize]);
                    if !s.trim().is_empty() {
                        paths.push(std::path::PathBuf::from(s));
                    }
                }
            }
            DragFinish(hdrop);
            if !paths.is_empty() {
                if let Some(cb) = CALLBACKS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|g| g.get(&raw).cloned())
                {
                    cb(paths);
                }
            }
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY {
            if let Some(m) = CALLBACKS.get() {
                if let Ok(mut g) = m.lock() {
                    g.remove(&raw);
                }
            }
            let _ = RemoveWindowSubclass(
                hwnd,
                Some(elevated_drop_subclass_proc),
                ELEVATED_DROP_SUBCLASS_ID,
            );
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }

    let raw = hwnd.0 as isize;
    let map = CALLBACKS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut g) = map.lock() {
        g.insert(raw, Arc::new(on_drop));
    }

    unsafe {
        // 撤销 GPUI 原生注册的高权限 OLE IDropTarget，确保系统切换至已放行 UIPI 的 WM_DROPFILES 通道
        if let Ok(ole32) = GetModuleHandleA(PCSTR(b"ole32.dll\0".as_ptr())) {
            if let Some(proc_fn) = GetProcAddress(ole32, PCSTR(b"RevokeDragDrop\0".as_ptr())) {
                let revoke: unsafe extern "system" fn(HWND) -> i32 = std::mem::transmute(proc_fn);
                let _ = revoke(hwnd);
            }
        }
        let mut cfs = CHANGEFILTERSTRUCT {
            cbSize: std::mem::size_of::<CHANGEFILTERSTRUCT>() as u32,
            ..Default::default()
        };
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, Some(&mut cfs));
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, Some(&mut cfs));
        let _ = ChangeWindowMessageFilterEx(
            hwnd,
            WM_COPYGLOBALDATA_CODE,
            MSGFLT_ALLOW,
            Some(&mut cfs),
        );
        DragAcceptFiles(hwnd, true);
        SetWindowSubclass(
            hwnd,
            Some(elevated_drop_subclass_proc),
            ELEVATED_DROP_SUBCLASS_ID,
            0,
        )
        .as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_popup_anchor_rect_clamps_tray_at_150_dpi_without_center_jump() {
        // 模拟 2560x1440 @ 150% DPI 右下角系统托盘右键 (anchor=2420, 1410; workArea=0..2560 x 0..1368)
        let (x, y, w, h) = compute_popup_anchor_rect_phys(
            2420, 1410, 0, 0, 2560, 1368, 286.0, 420.0, 1.5, true,
        );
        assert_eq!(w, 429);
        assert_eq!(h, 630);
        // 必须紧贴右下角工作区内（绝不会跑到屏幕中央 1065）
        assert!(x >= 2100 && x + w <= 2560 - 12);
        assert!(y >= 700 && y + h <= 1368 - 12);
    }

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
    fn superpanel_origin_dip_stays_within_bounds_at_150_dpi_and_negative_secondary_monitor() {
        // 1. 复现并断言根治：3456x2160 @ 150% DPI（工作区高 2088px），光标在右下角 (3100, 1800)
        //    使用真实 scale=1.5 计算时，逻辑矩形中心点乘回 1.5 严格落在工作区内（绝不触发 GPUI default_bounds 巨窗）
        let (ox, oy) = compute_popup_origin_dip_with_scale(
            3100, 1800, 0, 0, 3456, 2088, 392.0, 430.0, 1.5, 1.0, false,
        );
        let center_phys_x = ((ox + 392.0 / 2.0) * 1.5) as i32;
        let center_phys_y = ((oy + 430.0 / 2.0) * 1.5) as i32;
        assert!(
            (0..3456).contains(&center_phys_x),
            "超级面板中心 X={center_phys_x} 越界 (ox={ox})"
        );
        assert!(
            (0..2088).contains(&center_phys_y),
            "超级面板中心 Y={center_phys_y} 越界 (oy={oy})"
        );
        // 且整窗物理边界完全钳制在工作区内
        assert!(ox >= 0.0 && (ox + 392.0) * 1.5 <= 3456.0);
        assert!(oy >= 0.0 && (oy + 430.0) * 1.5 <= 2088.0);

        // 对照验证旧 Bug：若错误硬编码 scale=1.0，乘回真实 DPI 1.5 后必定越出 3456x2088 屏幕
        let (bad_ox, bad_oy) = compute_popup_origin_dip_with_scale(
            3100, 1800, 0, 0, 3456, 2088, 392.0, 430.0, 1.0, 1.0, false,
        );
        assert!(((bad_ox + 392.0 / 2.0) * 1.5) as i32 >= 3456);
        assert!(bad_oy >= 0.0);

        // 2. 多屏负坐标副屏：(-1920, 0, 0, 1040) @ 100% DPI，光标 (-100, 950)
        let (sx, sy) = compute_popup_origin_dip_with_scale(
            -100, 950, -1920, 0, 0, 1040, 392.0, 430.0, 1.0, 1.0, false,
        );
        assert!(sx >= -1920.0 && sx + 392.0 <= 0.0);
        assert!(sy >= 0.0 && sy + 430.0 <= 1040.0);

        // 3. 无效 scale（0.0 / 负数 / NaN）兜底不崩溃、不产生 NaN/Inf
        for bad_scale in [0.0_f64, -1.5_f64, f64::NAN] {
            let (fx, fy) = compute_popup_origin_dip_with_scale(
                1000, 600, 0, 0, 1920, 1040, 392.0, 430.0, bad_scale, 1.0, false,
            );
            assert!(fx.is_finite() && fy.is_finite());
        }
    }
}
