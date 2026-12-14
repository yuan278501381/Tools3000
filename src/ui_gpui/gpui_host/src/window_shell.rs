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
use serde::Serialize;
use tools3000_win32_shell::{
    apply_dwm_surface_backdrop, apply_window_rect_two_stage, force_foreground_window,
    force_hide_hwnd, is_any_mouse_button_down, is_cursor_outside_hwnd,
    probe_windows_gpu_environment, set_window_topmost, window_dpi_scale, GpuAdapterClass,
    GpuEnvironmentReport, RenderFallbackPolicy,
};
use crate::theme_bridge::{
    current_surface_material, desired_gpui_background_appearance, SurfaceMaterial,
};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, ShowWindow,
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

/// 一次性同步全部 3 个标准主应用窗（设置中心 / 全局秒搜 / To Do）的 Win11 DWM 表面材质；
/// 托盘与超级面板为自定义大圆角悬浮 PopUp，维持 Transparent 透明圆角壳以避免方角玻璃溢出
pub fn sync_all_app_windows_backdrop(dark: bool, material: SurfaceMaterial) {
    for title in ["Tools3000 设置中心", "Tools3000 全局秒搜", "Tools3000 To Do"] {
        let _ = sync_own_window_backdrop_by_title(title, dark, material);
    }
}

/// 强制显现并突破 Windows 前台锁置顶指定标题的自有 GPUI 窗口
pub fn reveal_and_focus_own_window(expected_title: &str) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return force_foreground_window(hwnd, false, false);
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

/// 判断自有 GPUI 窗口当前是否处于可见态
pub fn is_own_window_visible(expected_title: &str) -> bool {
    find_own_window_by_title(expected_title)
        .map(|h| unsafe { IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() })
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
    let phys_w = (width_dip as f64 * scale).round() as i32;
    let phys_h = (height_dip as f64 * scale).round() as i32;
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (wl, wt, wr, wb) = unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            )
        } else {
            (0, 0, 1920, 1040)
        }
    };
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
        // 若此前处于最大化，先恢复正常窗以便安全收缩
        if windows::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd).as_bool() {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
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
        let (wl, wt, wr, wb) = {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
            } else {
                (0, 0, 1920, 1040)
            }
        };
        let margin = (14.0 * scale).round() as i32;
        let phys_w = (compact_width_dip as f64 * scale).round() as i32;
        let phys_h = ((compact_height_dip as f64 * scale).round() as i32).min(wb - wt - margin * 2);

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
    let phys_w = (width_dip as f64 * scale).round() as i32;
    let phys_h = (height_dip as f64 * scale).round() as i32;
    let margin = (18.0 * scale).round() as i32;
    let x = (wr - phys_w - margin).max(wl + margin);
    let y = (wb - phys_h - margin).max(wt + margin);
    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, true);
    set_window_topmost(hwnd, true);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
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
    let phys_w = (width_dip as f64 * s).round() as i32;
    let phys_h = (height_dip as f64 * s).round() as i32;
    let margin = (8.0 * s).round() as i32;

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

/// 预计算悬浮弹窗在建窗瞬间的逻辑 DIP 初始坐标 `(origin_x_dip, origin_y_dip)`，避免先居中再搬家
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
    let (mut ax, mut ay) = (anchor_x, anchor_y);
    if ax == 0 && ay == 0 {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            ax = pt.x;
            ay = pt.y;
        }
    }
    let (wl, wt, wr, wb) = if work_right > work_left && work_bottom > work_top {
        (work_left, work_top, work_right, work_bottom)
    } else {
        let mut rc = RECT::default();
        if unsafe {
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
            return None;
        }
    };
    let s = scale.max(1.0);
    let (px_x, px_y, _, _) = compute_popup_anchor_rect_phys(
        ax, ay, wl, wt, wr, wb, width_dip, height_dip, s, prefer_above,
    );
    Some(((px_x as f64 / s) as f32, (px_y as f64 / s) as f32))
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
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let (mut anchor_x, mut anchor_y) = (anchor_x, anchor_y);
    if anchor_x == 0 && anchor_y == 0 {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            anchor_x = pt.x;
            anchor_y = pt.y;
        }
    }
    let (work_left, work_top, work_right, work_bottom) = if work_right > work_left && work_bottom > work_top {
        (work_left, work_top, work_right, work_bottom)
    } else {
        let mut rc = RECT::default();
        if unsafe {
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
        }
    };

    let live_dpi_scale = window_dpi_scale(hwnd) as f64;
    let s = scale.max(live_dpi_scale).max(1.0);
    let (x, y, phys_w, phys_h) = compute_popup_anchor_rect_phys(
        anchor_x,
        anchor_y,
        work_left,
        work_top,
        work_right,
        work_bottom,
        width_dip,
        height_dip,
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
        let (wl, wt, wr, wb) = {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                (
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                )
            } else {
                (0, 0, 1920, 1040)
            }
        };

        let margin = (8.0 * scale).round() as i32;
        let max_h = (wb - wt - margin * 2).max(260);
        let target_w = (width_dip as f64 * scale).round() as i32;
        let target_h = ((height_dip as f64 * scale).round() as i32).clamp(240, max_h);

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

/// 构造支持原生 Windows 8 向缩放 + Aero Snap + 自定义沉浸式 TitleBar 的标准应用窗选项
pub fn build_app_window_options(
    title: &str,
    width_px: f32,
    height_px: f32,
    min_width_px: f32,
    min_height_px: f32,
    cx: &App,
) -> WindowOptions {
    let win_size = size(px(width_px), px(height_px));
    let bounds = WindowBounds::Windowed(Bounds::centered(None, win_size, cx));
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(min_width_px), px(min_height_px))),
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

/// 构造轻量悬浮搜索窗选项（支持 8 向调整尺寸 + 置顶聚焦 + 无原生绿标题栏 + 5 档材质透底）
pub fn build_search_window_options(title: &str, width_px: f32, height_px: f32, cx: &App) -> WindowOptions {
    let win_size = size(px(width_px), px(height_px));
    let bounds = WindowBounds::Windowed(Bounds::centered(None, win_size, cx));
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
        show: true,
        kind: WindowKind::Normal,
        window_background: desired_gpui_background_appearance(current_surface_material()),
        ..TitleBar::window_options()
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
    let win_size = size(px(width_px), px(height_px));
    let bounds = if let Some((ox, oy)) = initial_origin_dip {
        WindowBounds::Windowed(Bounds::new(point(px(ox), px(oy)), win_size))
    } else {
        WindowBounds::Windowed(Bounds::centered(None, win_size, cx))
    };
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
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

pub fn build_floating_popup_options(
    title: &str,
    width_px: f32,
    height_px: f32,
    cx: &App,
) -> WindowOptions {
    build_floating_popup_options_at(title, width_px, height_px, None, cx)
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
}
