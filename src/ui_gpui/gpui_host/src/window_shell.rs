// ─────────────────────────────────────────────────────────────────────────────
// window_shell.rs — GPUI 窗口 Win32 底层增强（8 向缩放校验 + 内存/GPU 诊断 + 前景破锁）
//
// 复用 tools3000_win32_shell，对 GPUI 窗口执行：
//   - 硬件/虚拟机/RDP/WARP 渲染策略诊断；
//   - 真实物理工作集内存 (MB) 精确采样；
//   - 居中窗口 Bounds 计算（自动适配主屏尺寸与 DPI）；
//   - 跨进程前台激活破锁（防止窗口停在任务栏闪烁）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::TitleBar;
use gpui_kit::{px, size, App, Bounds, WindowBounds, WindowKind, WindowOptions};
use serde::Serialize;
use tools3000_win32_shell::{
    force_foreground_window, probe_windows_gpu_environment, GpuEnvironmentReport,
    RenderFallbackPolicy,
};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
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

/// 启动前根据本机显卡/虚拟机/RDP 环境判断是否需要激活 WARP 软渲染回退保护
pub fn configure_gpu_fallback_before_app_start() -> (GpuEnvironmentReport, bool) {
    let report = probe_windows_gpu_environment();
    let mut applied = false;
    if matches!(report.recommended_policy, RenderFallbackPolicy::SoftwareWarp) {
        // GPUI DirectX 11 后端检测到 SOFTWARE/WARP 时可无缝回退软渲染，记录策略供诊断与日志透明展示
        if std::env::var("GPUI_WINDOWS_USE_WARP").is_err() {
            std::env::set_var("GPUI_WINDOWS_USE_WARP", "1");
            applied = true;
        }
    }
    (report, applied)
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

/// 强制显现并突破 Windows 前台锁置顶指定标题的自有 GPUI 窗口
///
/// 解决 gpui-pre-windows::activate() 对非最小化隐藏窗口 (Vis=False) 不调用 SW_SHOW 的缺陷，
/// 确保任务栏单实例激活、托盘菜单点击与全局热键 100% 毫秒弹到最前景。
pub fn reveal_and_focus_own_window(expected_title: &str) -> bool {
    if let Some(hwnd) = find_own_window_by_title(expected_title) {
        return force_foreground_window(hwnd, false, false);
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
        ..TitleBar::window_options()
    }
}

/// 构造轻量悬浮搜索窗选项（支持 8 向调整尺寸 + 置顶聚焦 + 无原生绿标题栏）
pub fn build_search_window_options(title: &str, width_px: f32, height_px: f32, cx: &App) -> WindowOptions {
    let win_size = size(px(width_px), px(height_px));
    let bounds = WindowBounds::Windowed(Bounds::centered(None, win_size, cx));
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(title.to_string().into());
    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(620.0), px(420.0))),
        is_resizable: true,
        is_minimizable: true,
        is_movable: true,
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        ..TitleBar::window_options()
    }
}
