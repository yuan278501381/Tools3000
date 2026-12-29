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

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use gpui_kit::component::TitleBar;
use gpui_kit::{
    point, px, size, App, Bounds, Window, WindowBackgroundAppearance, WindowBounds, WindowId,
    WindowKind, WindowOptions,
};
use serde::Serialize;
pub use crate::window_placement::*;
use tools3000_win32_shell::{
    apply_dwm_popup_surface_backdrop, apply_dwm_popup_surface_backdrop_force,
    apply_dwm_surface_backdrop, apply_dwm_surface_backdrop_force, apply_window_rect_two_stage,
    cleanup_dwm_backdrop_cache, force_foreground_window, force_hide_hwnd,
    install_gpui_maximize_backdrop_guard, is_any_mouse_button_down, is_cursor_outside_hwnd,
    is_hwnd_flagged_full_monitor, is_window_maximized, probe_windows_gpu_environment,
    record_external_dwm_backdrop_mode, set_window_topmost, update_window_normal_placement_silently,
    window_dpi_scale, DwmBackdropMode, GpuAdapterClass, GpuEnvironmentReport, PhysicalRect,
    RenderFallbackPolicy,
};
use crate::theme_bridge::{
    current_surface_material, desired_gpui_background_appearance,
    desired_gpui_popup_background_appearance, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{current_ui_scale_factor, sync_ui_scale_for_monitor};
use tools3000_design_tokens::ui_scale::clamp_user_scale;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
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
    if matches!(report.recommended_policy, RenderFallbackPolicy::SoftwareWarp)
        && std::env::var("GPUI_WINDOWS_USE_WARP").is_err() {
            unsafe {
                std::env::set_var("GPUI_WINDOWS_USE_WARP", "1");
            }
            applied = true;
        }
    (report, applied)
}

fn gpu_policy_cache_path() -> Option<std::path::PathBuf> {
    let root = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()?;
    Some(root.join("gpui_gpu_policy.cache"))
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
                        unsafe {
                            std::env::set_var("GPUI_WINDOWS_USE_WARP", "1");
                        }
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
        unsafe {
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

/// 全站支持 5 档 DWM 材质与最大化安全工作区守护的 5 大主应用窗口（单一事实源）
pub const MAIN_APP_WINDOW_TITLES: &[&str] = &[
    "Tools3000 设置中心",
    "Tools3000 搜索",
    "Tools3000 To Do",
    "Tools3000 QuickLook",
    "Tools3000 翻译",
];

/// 全站支持 5 档 DWM 材质与硬件圆角的 3 大悬浮弹窗（单一事实源）
pub const MATERIAL_POPUP_WINDOW_TITLES: &[&str] = &[
    "Tools3000 托盘菜单",
    "Tools3000 超级面板",
    "Tools3000 极速待办",
];

static MAIN_WINDOW_HWND_BY_ID: OnceLock<Mutex<HashMap<WindowId, isize>>> = OnceLock::new();

fn main_window_hwnd_map() -> &'static Mutex<HashMap<WindowId, isize>> {
    MAIN_WINDOW_HWND_BY_ID.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 登记主应用窗口 `WindowId -> HWND` 并幂等挂载最大化工作区与 DWM 材质守护子类（供渲染热路径 O(1) 零 syscall 查询）
pub fn register_main_window_hwnd_by_title(window_id: WindowId, expected_title: &str) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let _ = install_gpui_maximize_backdrop_guard(hwnd);
    if let Ok(mut map) = main_window_hwnd_map().lock() {
        map.insert(window_id, hwnd.0 as isize);
    }
    true
}

/// 窗口关闭时释放 `WindowId -> HWND` 映射，防止长期驻留进程累积失效条目
pub fn unregister_main_window_hwnd(window_id: WindowId) {
    if let Ok(mut map) = main_window_hwnd_map().lock() {
        map.remove(&window_id);
    }
}

/// O(1) 零 Win32 syscall 探测主窗口当前是否处于真全屏或覆盖整块显示器物理边界
#[inline]
pub fn is_main_window_covering_full_monitor_fast(window: &Window) -> bool {
    if window.is_fullscreen() {
        return true;
    }
    let wid = window.window_handle().window_id();
    let raw_hwnd = main_window_hwnd_map()
        .lock()
        .ok()
        .and_then(|map| map.get(&wid).copied())
        .unwrap_or(0);
    if raw_hwnd == 0 {
        return false;
    }
    is_hwnd_flagged_full_monitor(HWND(raw_hwnd as *mut core::ffi::c_void))
}

/// 全部 5 大 GPUI 主窗口统一的渲染期色板构建入口（零 syscall 热路径）：
/// - 正常窗口态与标准工作区最大化态完整保留 5 档硬件材质；
/// - 若窗口通过任何非常规方式进入真全屏/覆盖物理整屏（存在 DWM 撤销 Mica 暴露纯黑底色风险），
///   自动回退同明暗 100% 不透明色板，彻底杜绝“浅色黑底黑字”错觉！
#[inline]
pub fn palette_for_main_window(dark: bool, accent_id: &str, window: &Window) -> GpuiPalette {
    let mat = current_surface_material();
    let fullscreen_guard = if mat.dwm_mode() != DwmBackdropMode::None {
        is_main_window_covering_full_monitor_fast(window)
    } else {
        false
    };
    GpuiPalette::from_tokens_with_fullscreen_guard(dark, accent_id, fullscreen_guard)
}

/// 为单个主应用窗句柄应用 Win11 官方 DWM 材质与深浅色同步，并自动幂等挂载最大化安全工作区守护子类
pub fn sync_own_window_backdrop_by_title(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        let _ = poll_and_apply_runtime_env_changes(hwnd);
        let _ = install_gpui_maximize_backdrop_guard(hwnd);
        return apply_dwm_surface_backdrop(hwnd, dark, material.dwm_mode());
    }
    false
}

/// 强制为单个主应用窗句柄全量重刷 Win11 DWM 沉浸暗色与表面材质（忽略旧 HWND 缓存），并自动幂等挂载最大化守护子类
pub fn sync_own_window_backdrop_by_title_force(
    expected_title: &str,
    dark: bool,
    material: SurfaceMaterial,
) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        let _ = poll_and_apply_runtime_env_changes(hwnd);
        let _ = install_gpui_maximize_backdrop_guard(hwnd);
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

/// 为单个全窗悬浮弹窗（托盘右键菜单 / 超级面板 / 极速待办）应用 Win11 硬件圆角与官方 DWM 材质同步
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

/// 一次性同步全站全部支持硬件材质的 8 个窗口（5 大主窗 + 托盘菜单 + 超级面板 + 极速待办）的 Win11 DWM 表面材质；
/// 全站严格统一跟随用户选中的 5 档材质，确保每处视觉材质零割裂。
pub fn sync_all_app_windows_backdrop(dark: bool, material: SurfaceMaterial) {
    for &title in MAIN_APP_WINDOW_TITLES {
        let _ = sync_own_window_backdrop_by_title(title, dark, material);
    }
    for &popup_title in MATERIAL_POPUP_WINDOW_TITLES {
        let _ = sync_own_popup_backdrop_by_title(popup_title, dark, material);
    }
}

/// 当 GPUI 主窗跨「Opaque <-> Translucent」边界直接写入 Win32 `DWMWA_SYSTEMBACKDROP_TYPE` 时，
/// 同步校准全部已打开主窗的 `dwm_backdrop_cache.mode`，杜绝缓存失步引发的重复写入或材质降级覆盖。
pub fn record_main_windows_external_dwm_backdrop_mode(mode: DwmBackdropMode) {
    for &title in MAIN_APP_WINDOW_TITLES {
        if let Some(hwnd) = find_own_window_by_title(title) {
            record_external_dwm_backdrop_mode(hwnd, mode);
        }
    }
}

/// 运行期系统显示/主题/辅助功能变更代次追踪器（对齐 `win32_shell::display_or_theme_change_epoch`）
static LAST_SEEN_ENV_EPOCH: AtomicU64 = AtomicU64::new(0);
/// 最近一次已被色彩同步回调观测到的 `color_profile_revision`（防止显窗路径先消费代次后漏刷 GPUI 主题）
static LAST_NOTIFIED_COLOR_REV: AtomicU64 = AtomicU64::new(1);

fn try_consume_env_epoch(tracker: &AtomicU64, current_epoch: u64) -> bool {
    let mut seen = tracker.load(Ordering::Acquire);
    loop {
        if current_epoch == seen {
            return false;
        }
        match tracker.compare_exchange_weak(
            seen,
            current_epoch,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => seen = actual,
        }
    }
}

/// 轮询并应用运行期显示拓扑 / HDR / ICC / 高对比度 / 系统透明 / 文本缩放热变更：
/// - 常规热路径 1 条原子加载指令零系统调用返回 `false`；
/// - 当 `tools3000_win32_shell::display_or_theme_change_epoch()` 递增时，立即刷新运行期能力快照、
///   清空并针对 `hwnd` 重载显示器 ICC/HDR/ACM 色彩矩阵、并按目标显示器重同步 `typography` 缩放，返回 `true`。
pub fn poll_and_apply_runtime_env_changes(hwnd: HWND) -> bool {
    let current_epoch = tools3000_win32_shell::display_or_theme_change_epoch();
    if !try_consume_env_epoch(&LAST_SEEN_ENV_EPOCH, current_epoch) {
        return false;
    }
    let _ = tools3000_win32_shell::refresh_runtime_capabilities();
    let _ = crate::color_management::invalidate_and_resync_hwnd(hwnd);
    let hmon = unsafe {
        use windows::Win32::Graphics::Gdi::{
            MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
        };
        if hwnd.0.is_null() {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        }
    };
    let _ = sync_ui_scale_for_hmonitor(hmon);
    true
}

/// 按窗口标题单向同步显示器 ICC 色彩空间与运行期环境热变更（维护 `color_management <- window_shell` 单向 DAG，零反依赖）
pub fn sync_color_profile_for_window_title(expected_title: &str) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let env_changed = poll_and_apply_runtime_env_changes(hwnd);
    let monitor_changed = if env_changed {
        false
    } else {
        crate::color_management::sync_to_hwnd(hwnd)
    };
    let cur_rev = crate::color_management::color_profile_revision();
    let prev_notified = LAST_NOTIFIED_COLOR_REV.swap(cur_rev, Ordering::AcqRel);
    env_changed || monitor_changed || prev_notified != cur_rev
}

/// 统一响应窗口跨屏或激活事件时的广色域 ICC 与运行期环境（高对比度/文本缩放/Win10仿真）热同步：
/// 当色彩配置、运行期环境或高分屏 UI 缩放发生变化时立即重刷主题并返回 `true`，调用方只需 `cx.notify()`。
pub fn sync_window_color_and_scale_on_event(
    expected_title: &str,
    dark: bool,
    accent: &str,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let color_changed = sync_color_profile_for_window_title(expected_title);
    let scale_changed = sync_ui_scale_for_window_title(expected_title);
    if color_changed || scale_changed {
        crate::theme_bridge::apply_gpui_theme(dark, accent, Some(window), cx);
        return true;
    }
    false
}

/// 获取自有 GPUI 窗口的 HWND 整数句柄（供 C++ 1000Hz 全局钩子零锁判定前台与联动）
pub fn find_own_window_hwnd_u64(expected_title: &str) -> u64 {
    find_own_window_by_title(expected_title)
        .map(|h| h.0 as usize as u64)
        .unwrap_or(0)
}

/// 计算自有 GPUI 窗口内容舞台在桌面上的物理屏幕矩形（自动跟随显示器 DPI 与用户界面缩放）
/// 返回 `(hwnd_u64, left, top, right, bottom, is_visible_and_not_minimized)`
pub fn compute_own_window_stage_screen_rect(
    expected_title: &str,
    inset_left_dip: f32,
    inset_top_dip: f32,
    inset_right_dip: f32,
    inset_bottom_dip: f32,
) -> Option<(u64, i32, i32, i32, i32, bool)> {
    use windows::Win32::Graphics::Gdi::{ClientToScreen, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic};
    let hwnd = find_own_window_by_title(expected_title)?;
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let visible = IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool();
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let (_dev, _work, dpi_scale) = query_monitor_work_and_scale(hmon);
        let ui_scale = crate::typography::current_ui_scale_factor() as f64;
        let eff_scale = dpi_scale * ui_scale;
        let mut tl = POINT {
            x: rc.left + (inset_left_dip as f64 * eff_scale).round() as i32,
            y: rc.top + (inset_top_dip as f64 * eff_scale).round() as i32,
        };
        let mut br = POINT {
            x: rc.right - (inset_right_dip as f64 * eff_scale).round() as i32,
            y: rc.bottom - (inset_bottom_dip as f64 * eff_scale).round() as i32,
        };
        if br.x <= tl.x + 80 {
            br.x = tl.x + 80;
        }
        if br.y <= tl.y + 60 {
            br.y = tl.y + 60;
        }
        let _ = ClientToScreen(hwnd, &mut tl);
        let _ = ClientToScreen(hwnd, &mut br);
        Some((hwnd.0 as usize as u64, tl.x, tl.y, br.x, br.y, visible))
    }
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
        if !IsWindow(Some(hwnd)).as_bool() || IsZoomed(hwnd).as_bool() {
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
        if !IsWindow(Some(ql_hwnd)).as_bool() || !IsWindowVisible(ql_hwnd).as_bool() {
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
        if let Some(search_hwnd) = find_own_window_by_title(search_title)
            && eff == search_hwnd && IsWindowVisible(search_hwnd).as_bool() {
                return false;
            }
        true
    }
}

/// 强制显现并突破 Windows 前台锁置顶指定标题的自有 GPUI 窗口（自动保持最大化态）
pub fn reveal_and_focus_own_window(expected_title: &str) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        let _ = poll_and_apply_runtime_env_changes(hwnd);
        let want_max = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::IsZoomed;
            IsWindow(Some(hwnd)).as_bool() && IsZoomed(hwnd).as_bool()
        };
        return force_foreground_window(hwnd, want_max, false);
    }
    false
}

/// 强制显现并按目标最大化标志置前聚焦指定标题的自有 GPUI 窗口
pub fn reveal_and_focus_own_window_with_maximize(expected_title: &str, want_maximized: bool) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        let _ = poll_and_apply_runtime_env_changes(hwnd);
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
        .map(|h| unsafe { IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() })
        .unwrap_or(false)
}

/// 判断自有 GPUI 窗口当前是否处于可见且非最小化态（供后台轮询在隐藏/最小化时跳过磁盘探测）
pub fn is_own_window_visible_and_unminimized(expected_title: &str) -> bool {
    find_own_window_by_title(expected_title)
        .map(|h| unsafe {
            IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()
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
    if is_window_maximized(hwnd) {
        // 最大化状态下切换预设尺寸：严禁对 WS_MAXIMIZE 窗口直接 SetWindowPos 缩框，先更新还原矩形再异步 SW_RESTORE
        let normal_rect =
            PhysicalRect::new(x, y, x.saturating_add(phys_w), y.saturating_add(phys_h));
        let _ = update_window_normal_placement_silently(hwnd, normal_rect);
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindowAsync(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                );
            }
        }
    } else {
        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, false, false);
    }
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
        if !IsWindow(Some(hwnd)).as_bool() {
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

/// 将到点提醒悬浮卡精确定位在主屏幕工作区右下角（置顶、不抢占用户打字焦点，自动跨虚拟桌面迁移与热同步运行期环境）
pub fn place_bottom_right_toast_window(
    expected_title: &str,
    width_dip: f32,
    height_dip: f32,
) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let _ = poll_and_apply_runtime_env_changes(hwnd);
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
    let _ = tools3000_win32_shell::ensure_window_on_current_virtual_desktop(hwnd);
    let _ = poll_and_apply_runtime_env_changes(hwnd);
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
    }
    true
}

/// 单一事实源：按锚点、工作区、逻辑宽高与缩放比计算弹窗的物理像素落位矩形 `(x, y, phys_w, phys_h)`
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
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

/// 仅在隐藏态按锚点与工作区边界精确落位无边框悬浮弹窗（不提前显现，供调用方脱离 `AppCell` 后先完成 `WM_SIZE` 同步与首帧渲染）
#[allow(clippy::too_many_arguments)]
pub fn place_hidden_popup_window(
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
    let _ = poll_and_apply_runtime_env_changes(hwnd);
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

    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, true);
    true
}

/// 一次性原地显现并置顶激活已精确落位的无边框悬浮弹窗（托盘/超级面板）
pub fn focus_popup_window_by_title(expected_title: &str) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    force_foreground_window(hwnd, false, true)
}

/// 按锚点与工作区边界精确落位无边框悬浮弹窗（托盘/超级面板）并一次性原地显现置顶激活
#[allow(clippy::too_many_arguments)]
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
    if !place_hidden_popup_window(
        expected_title,
        anchor_x,
        anchor_y,
        work_left,
        work_top,
        work_right,
        work_bottom,
        width_dip,
        height_dip,
        scale,
        prefer_above,
    ) {
        return false;
    }
    focus_popup_window_by_title(expected_title)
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
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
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

/// 纯函数：识别托盘区及 Windows 11 TSF / 主流第三方中文输入法候选窗与状态栏类名。
/// 命中时免于触发悬浮弹窗（极速待办 / 托盘菜单 / 超级面板）的外部点击自动收起，
/// 且严格收窄匹配词边界，绝不豁免普通浏览器或编辑器主窗口！
pub fn is_popup_auto_dismiss_exempt_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    // 1. Windows 任务栏 / 系统托盘 / 溢出区 / 现代 XAML 宿主
    if matches!(
        trimmed,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "TrayNotifyWnd"
            | "SysPager"
            | "ToolbarWindow32"
            | "Windows.UI.Core.CoreWindow"
            // 2. Windows 10/11 TSF & 原生输入法宿主 / 候选窗 / 触控键盘
            | "Windows.UI.Input.InputSite.WindowClass"
            | "InputApp"
            | "MSCTFIME UI"
            | "IME"
            | "CicMarshalWndClass"
            | "CiceroUIWndFrame"
            | "TF_FloatingLangBar_WndTitle"
            | "IPTip_Main_Window"
            | "TouchKeyboard"
    ) {
        return true;
    }

    // 3. 主流第三方中文输入法候选窗/状态栏（精确 IME 厂商前缀与词边界，防误伤 Sublime/Timer/Prime 等）
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("wetype")
        || lower.contains("sogou")
        || lower.starts_with("sopy_")
        || lower.contains("baiduime")
        || lower.contains("baidu_ime")
        || lower.contains("qqpy")
        || lower.contains("qqpinyin")
        || lower.contains("weasel")
        || lower == "rime"
        || lower.starts_with("rime_")
        || lower.starts_with("rime-")
        || lower.contains("iflyime")
        || lower.contains("huayuime")
        || lower.contains("touchkeyboard")
        || lower.contains("msctfime")
        || lower.contains("msime")
        || lower.contains("microsoft.ime")
        || lower.contains("inputsite")
    {
        return true;
    }

    // 精确识别包含独立 `ime` 词元的输入法窗口类（前后须为字符串边界或非字母分隔符，
    // 例如 `IME_Candidate`、`TSF_IME_UI`、`CustomImeWindow` 不会误匹配 `Sublime` / `Timer` / `Prime`）
    has_standalone_ime_token(&lower)
}

fn has_standalone_ime_token(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"ime" {
            let prev_is_alpha = i > 0 && bytes[i - 1].is_ascii_alphabetic();
            let next_is_alpha = i + 3 < bytes.len() && bytes[i + 3].is_ascii_alphabetic();
            let next_is_ime_suffix = lower[i + 3..].starts_with("wnd")
                || lower[i + 3..].starts_with("window")
                || lower[i + 3..].starts_with("ui")
                || lower[i + 3..].starts_with("cand")
                || lower[i + 3..].starts_with("status")
                || lower[i + 3..].starts_with("comp");
            if !prev_is_alpha && (!next_is_alpha || next_is_ime_suffix) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 实时检测用户是否在弹窗外部点击鼠标，同时对任务栏/溢出区/输入法候选窗/呼出 Dock 白名单豁免
pub fn should_auto_dismiss_popup(expected_title: &str, invoker_dock_hwnd: i64) -> bool {
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    if !unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() } {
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
        is_popup_auto_dismiss_exempt_class(&cls)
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

#[link(name = "shcore")]
unsafe extern "system" {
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

pub(crate) fn query_monitor_work_and_scale(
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
    let env_changed = poll_and_apply_runtime_env_changes(hwnd);
    let next_factor = if env_changed {
        current_ui_scale_factor()
    } else {
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        sync_ui_scale_for_hmonitor(hmon)
    };
    env_changed || next_factor.to_bits() != prev_bits
}

/// 切换自有窗口最大化 / 还原状态（支持 F11）：
/// 必须使用 `ShowWindowAsync` 而非同步 `ShowWindow`，严防在 GPUI 事件回调持有 `AppCell`
/// 可变借用期间同步重入 `WndProc(WM_SIZE)` 导致 D3D11 SwapChain 未同步缩放、画面缩在左上角变形或右侧按钮裁切！
pub fn toggle_own_window_maximized(expected_title: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, ShowWindowAsync, SW_MAXIMIZE, SW_RESTORE};
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    let _ = install_gpui_maximize_backdrop_guard(hwnd);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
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
        .map(|h| unsafe { IsWindow(Some(h)).as_bool() && IsZoomed(h).as_bool() })
        .unwrap_or(false)
}

/// 获取自有窗口当前逻辑尺寸 (DIP)
pub fn get_own_window_dip_size(expected_title: &str) -> Option<(f32, f32)> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = find_own_window_by_title(expected_title)?;
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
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
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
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
        if fg.0.is_null() || !IsWindow(Some(fg)).as_bool() {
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

/// UIPI 跨完整性级别文件拖放兜底通道必须放行的 3 个 Win32 消息 ID（单一事实源）：
/// - `WM_DROPFILES` (0x0233)
/// - `WM_COPYDATA` (0x004A)
/// - `WM_COPYGLOBALDATA` (0x0049)
pub(crate) const UIPI_DROP_ALLOWED_MESSAGES: [u32; 3] = [
    windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES,
    windows::Win32::UI::WindowsAndMessaging::WM_COPYDATA,
    0x0049,
];

/// 纯策略判定：仅当 UI 宿主意外仍处于管理员提权态（例如极端无 explorer.exe 降权回退）时
/// 才启用 UIPI `WM_DROPFILES` 桥；Medium IL 常态返回 `false`，100% 保留 GPUI 原生 OLE `IDropTarget`
/// 高亮框、系统原生 `+` 光标与 `.on_drop::<ExternalPaths>`。
#[inline]
pub const fn should_install_elevated_uipi_drop_bridge(process_elevated: bool) -> bool {
    process_elevated
}

/// UIPI `WM_DROPFILES` 桥接器已挂接 HWND 幂等注册表（纯状态机，保障重复挂接仅刷新回调、销毁后自动回收）
#[derive(Default)]
pub(crate) struct UipiDropBridgeRegistry {
    installed_hwnds: std::collections::HashSet<isize>,
}

impl UipiDropBridgeRegistry {
    /// 登记一个 HWND：若首次登记返回 `true`（需要执行 `SetWindowSubclass`）；若已登记返回 `false`（仅刷新回调）。
    pub(crate) fn register_if_absent(&mut self, raw_hwnd: isize) -> bool {
        if raw_hwnd == 0 {
            return false;
        }
        self.installed_hwnds.insert(raw_hwnd)
    }

    pub(crate) fn is_installed(&self, raw_hwnd: isize) -> bool {
        raw_hwnd != 0 && self.installed_hwnds.contains(&raw_hwnd)
    }

    pub(crate) fn unregister(&mut self, raw_hwnd: isize) -> bool {
        self.installed_hwnds.remove(&raw_hwnd)
    }
}

/// 为处于管理员提权状态的 GPUI 窗口挂载 UIPI 穿透文件拖放桥（WM_DROPFILES）：
/// - 非管理员态（Medium IL 标准架构）：100% 保留 GPUI 原生 OLE `.on_drop::<ExternalPaths>` 零干扰；
/// - 管理员提权回退态：Windows UIPI 默认拦截普通桌面/资源管理器向高权限窗发起的 OLE Drag&Drop；
///   此处自动撤销高权限 OLE IDropTarget (`RevokeDragDrop`)，同时在进程级 (`ChangeWindowMessageFilter`)
///   与窗口级 (`ChangeWindowMessageFilterEx`) 显式放行 `WM_DROPFILES` / `WM_COPYDATA` /
///   `WM_COPYGLOBALDATA(0x0049)` 并挂载 `DragAcceptFiles` + 子类化接收器，
///   保障极端降权回退态下拖入 `.exe` / `.lnk` / 文件夹依然不漏消息。
/// - 幂等自检重入保护：同一 HWND 已安装时仅原子刷新回调并返回 `true`，绝不重复 `SetWindowSubclass`；
///   `WM_NCDESTROY` 时自动从注册表清理，窗口重建后可无缝重新挂接。
pub fn install_elevated_uipi_drop_bridge<F>(expected_title: &str, on_drop: F) -> bool
where
    F: Fn(Vec<std::path::PathBuf>) + Send + Sync + 'static,
{
    if !should_install_elevated_uipi_drop_bridge(is_current_process_elevated()) {
        return false;
    }
    let Some(hwnd) = find_own_window_by_title(expected_title) else {
        return false;
    };
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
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
        ChangeWindowMessageFilter, ChangeWindowMessageFilterEx, CHANGEFILTERSTRUCT, MSGFLT_ADD,
        MSGFLT_ALLOW, WM_DROPFILES, WM_NCDESTROY,
    };

    const ELEVATED_DROP_SUBCLASS_ID: usize = 0x5433_4B44;

    type DropCb = Arc<dyn Fn(Vec<std::path::PathBuf>) + Send + Sync + 'static>;
    static CALLBACKS: OnceLock<Mutex<HashMap<isize, DropCb>>> = OnceLock::new();
    static INSTALLED_HWNDS: OnceLock<Mutex<UipiDropBridgeRegistry>> = OnceLock::new();

    unsafe extern "system" fn elevated_drop_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid: usize,
        _ref_data: usize,
    ) -> LRESULT {
        unsafe {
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
                if !paths.is_empty()
                    && let Some(cb) = CALLBACKS
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|g| g.get(&raw).cloned())
                    {
                        cb(paths);
                    }
                return LRESULT(0);
            }
            if msg == WM_NCDESTROY {
                if let Some(m) = CALLBACKS.get()
                    && let Ok(mut g) = m.lock() {
                        g.remove(&raw);
                    }
                if let Some(reg) = INSTALLED_HWNDS.get()
                    && let Ok(mut g) = reg.lock() {
                        g.unregister(raw);
                    }
                let _ = RemoveWindowSubclass(
                    hwnd,
                    Some(elevated_drop_subclass_proc),
                    ELEVATED_DROP_SUBCLASS_ID,
                );
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }

    let raw = hwnd.0 as isize;
    let map = CALLBACKS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut g) = map.lock() {
        g.insert(raw, Arc::new(on_drop));
    }

    let registry = INSTALLED_HWNDS.get_or_init(|| Mutex::new(UipiDropBridgeRegistry::default()));
    if let Ok(g) = registry.lock()
        && g.is_installed(raw) {
            return true;
        }

    let subclass_ok = unsafe {
        // 撤销 GPUI 原生注册的高权限 OLE IDropTarget，确保系统切换至已放行 UIPI 的 WM_DROPFILES 通道
        if let Ok(ole32) = GetModuleHandleA(PCSTR(c"ole32.dll".as_ptr().cast()))
            && let Some(proc_fn) = GetProcAddress(ole32, PCSTR(c"RevokeDragDrop".as_ptr().cast())) {
                let revoke: unsafe extern "system" fn(HWND) -> i32 = std::mem::transmute(proc_fn);
                let _ = revoke(hwnd);
            }
        let mut cfs = CHANGEFILTERSTRUCT {
            cbSize: std::mem::size_of::<CHANGEFILTERSTRUCT>() as u32,
            ..Default::default()
        };
        // 进程级 + 窗口级双保险放行 UIPI 拖放消息，防止极端降权回退态下全局过滤漏放 WM_DROPFILES / 0x0049
        for &msg_id in &UIPI_DROP_ALLOWED_MESSAGES {
            let _ = ChangeWindowMessageFilter(msg_id, MSGFLT_ADD);
            let _ = ChangeWindowMessageFilterEx(hwnd, msg_id, MSGFLT_ALLOW, Some(&mut cfs));
        }
        DragAcceptFiles(hwnd, true);
        SetWindowSubclass(
            hwnd,
            Some(elevated_drop_subclass_proc),
            ELEVATED_DROP_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };

    if subclass_ok {
        if let Ok(mut g) = registry.lock() {
            g.register_if_absent(raw);
        }
        true
    } else {
        if let Ok(mut g) = map.lock() {
            g.remove(&raw);
        }
        false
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

    #[test]
    fn backdrop_sync_registry_covers_all_five_main_windows_and_all_material_popups() {
        for required_main in [
            "Tools3000 设置中心",
            "Tools3000 搜索",
            "Tools3000 To Do",
            "Tools3000 QuickLook",
            "Tools3000 翻译",
        ] {
            assert!(
                MAIN_APP_WINDOW_TITLES.contains(&required_main),
                "missing main window in backdrop & maximize guard registry: {required_main}"
            );
        }
        for required_popup in [
            "Tools3000 托盘菜单",
            "Tools3000 超级面板",
            "Tools3000 极速待办",
        ] {
            assert!(
                MATERIAL_POPUP_WINDOW_TITLES.contains(&required_popup),
                "missing material popup in backdrop registry: {required_popup}"
            );
        }
    }

    #[test]
    fn uipi_drop_bridge_skips_medium_il_and_allows_all_three_drop_messages_in_elevated_fallback() {
        assert!(!should_install_elevated_uipi_drop_bridge(false));
        assert!(should_install_elevated_uipi_drop_bridge(true));
        assert_eq!(UIPI_DROP_ALLOWED_MESSAGES, [0x0233, 0x004A, 0x0049]);
    }

    #[test]
    fn uipi_drop_bridge_registry_is_idempotent_and_recovers_after_destroy() {
        let mut reg = UipiDropBridgeRegistry::default();
        assert!(!reg.register_if_absent(0));
        assert!(!reg.is_installed(0));

        // 首次安装返回 true，同 HWND 重复安装返回 false（防止重复 SetWindowSubclass）
        let hwnd_a: isize = 0x001A_2B3C;
        let hwnd_b: isize = 0x004D_5E6F;
        assert!(reg.register_if_absent(hwnd_a));
        assert!(reg.is_installed(hwnd_a));
        assert!(!reg.register_if_absent(hwnd_a));

        // 独立 HWND 互不干扰
        assert!(reg.register_if_absent(hwnd_b));
        assert!(reg.is_installed(hwnd_b));

        // WM_NCDESTROY 回收后可安全重新挂接（覆盖窗口销毁重建场景）
        assert!(reg.unregister(hwnd_a));
        assert!(!reg.is_installed(hwnd_a));
        assert!(reg.is_installed(hwnd_b));
        assert!(reg.register_if_absent(hwnd_a));
        assert!(reg.is_installed(hwnd_a));
    }

    #[test]
    fn popup_auto_dismiss_whitelist_exempts_ime_candidates_without_matching_normal_apps() {
        for exempt in [
            "Shell_TrayWnd",
            "Windows.UI.Input.InputSite.WindowClass",
            "MSCTFIME UI",
            "IME",
            "CicMarshalWndClass",
            "CiceroUIWndFrame",
            "InputApp",
            "TouchKeyboard",
            "IPTip_Main_Window",
            "WeTypeCandidateWindow",
            "WeTypeStatusBar",
            "Sogou_Candidate_Window",
            "SoPY_Comp",
            "BaiduIME_Candidate",
            "QQPY_Candidate_Wnd",
            "WeaselCandidate",
            "Rime_Candidate",
            "iFlyIME_UI",
            "IME_CandidateWnd",
        ] {
            assert!(
                is_popup_auto_dismiss_exempt_class(exempt),
                "IME/tray class should be exempt: {exempt}"
            );
        }

        for normal in [
            "",
            "Chrome_WidgetWin_1",
            "MozillaWindowClass",
            "CabinetWClass",
            "Notepad",
            "ApplicationFrameWindow",
            "SublimeTextWnd",
            "TimerWindow",
            "PrimeVideoWindow",
            "AnimePlayerWnd",
            "PX_WINDOW_CLASS",
        ] {
            assert!(
                !is_popup_auto_dismiss_exempt_class(normal),
                "normal app class must NOT be exempt: {normal}"
            );
        }
    }

    #[test]
    fn runtime_env_epoch_tracker_triggers_once_per_epoch_and_null_hwnd_poll_is_idempotent() {
        let tracker = AtomicU64::new(0);
        assert!(!try_consume_env_epoch(&tracker, 0));
        assert!(try_consume_env_epoch(&tracker, 1));
        assert!(!try_consume_env_epoch(&tracker, 1));
        assert!(try_consume_env_epoch(&tracker, 2));
        assert!(!try_consume_env_epoch(&tracker, 2));

        // 连续两次传入空句柄轮询：第一次按当前系统 epoch 同步，第二次恒定零开销幂等返回 false
        let _ = poll_and_apply_runtime_env_changes(HWND(std::ptr::null_mut()));
        assert!(!poll_and_apply_runtime_env_changes(HWND(std::ptr::null_mut())));
    }
}
