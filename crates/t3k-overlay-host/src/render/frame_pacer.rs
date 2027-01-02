//! 通用原生交互窗口帧步调、1000Hz 鼠标合批与 DirectComposition 硬件样式助手 (`render/frame_pacer.rs`)。
//!
//! 定位：纯通用基础设施层（零业务反向依赖），供拼图工作台 (`collage_editor`)、
//! 长图精修工作台 (`editor_overlay`)、录屏演播室 (`studio_preview`)、OCR 工作台 (`ocr_result`)
//! 等所有原生 Direct2D 交互式窗口统一复用：
//! 1. `with_dcomp_noredir_if_preferred`：在支持 DirectComposition 的硬件环境下自动附加
//!    `WS_EX_NOREDIRECTIONBITMAP`，让 `HwndRenderSurface` 走异步 Flip-Model 交换链（`Present(0, 0)`），
//!    彻底告别 `ID2D1HwndRenderTarget` 同步阻塞 VSync 饿死鼠标输入泵；
//! 2. `coalesce_pending_mouse_moves`：通过 `PeekMessageW` 合并队列中连续同按键状态的 `WM_MOUSEMOVE`
//!    （最多 32 条），防止 500~1000Hz 高回报率鼠标打爆主消息循环；
//! 3. `InteractiveFramePacer`：按窗口所在显示器真实物理刷新率（55% 周期窗口：`1.5..=12.0ms`）
//!    进行 QPC 亚微秒级帧步调，超窗口立即重绘、窗口内挂接尾帧定时器，停手后 100% 落盘最后位置。

use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, MSG, PM_NOREMOVE, PM_REMOVE, PeekMessageW, SetTimer, WINDOW_EX_STYLE,
    WM_MOUSEMOVE, WS_EX_NOREDIRECTIONBITMAP,
};
use windows::core::PCWSTR;

/// 默认显示器刷新率回退值（Hz）。
pub const DEFAULT_REFRESH_HZ: u32 = 60;
/// 允许的刷新率下限（Hz）。
pub const MIN_REFRESH_HZ: u32 = 30;
/// 允许的刷新率上限（Hz）。
pub const MAX_REFRESH_HZ: u32 = 360;
/// 单次 `WM_MOUSEMOVE` 队列最大合批条数（与截屏主覆盖层一致）。
pub const DEFAULT_MAX_MOUSEMOVE_COALESCE: usize = 32;

/// 判定当前运行环境是否应为无 GDI 子控件的原生编辑器窗口启用 DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`)。
#[inline]
pub fn should_use_dcomp_noredir() -> bool {
    !cfg!(test) && crate::dcomp_presenter::DCompPresenter::should_prefer_dcomp()
}

/// 若当前环境支持 DirectComposition，自动附加 `WS_EX_NOREDIRECTIONBITMAP` 启用异步硬件 Flip-Model 合成。
///
/// 注意：严禁对承载原生 Win32 `WS_CHILD` 控件（如 `EDIT`）的窗口附加该标志。
#[inline]
pub fn with_dcomp_noredir_if_preferred(ex_style: WINDOW_EX_STYLE) -> WINDOW_EX_STYLE {
    if should_use_dcomp_noredir() {
        WINDOW_EX_STYLE(ex_style.0 | WS_EX_NOREDIRECTIONBITMAP.0)
    } else {
        ex_style
    }
}

/// 合并消息队列中连续同按键位 (`wparam`) 的 `WM_MOUSEMOVE`，返回最新 `(wparam, lparam)`。
/// 遇到按键位变化或非鼠标移动消息立即停手，绝不吞掉按下/抬起过渡状态。
pub fn coalesce_pending_mouse_moves(
    hwnd: HWND,
    initial_wparam: WPARAM,
    initial_lparam: LPARAM,
    max_batch: usize,
) -> (WPARAM, LPARAM) {
    if hwnd.is_invalid() || max_batch == 0 {
        return (initial_wparam, initial_lparam);
    }
    let mut latest_w = initial_wparam;
    let mut latest_l = initial_lparam;
    let mut peek = MSG::default();
    for _ in 0..max_batch {
        let has_next = unsafe {
            PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_NOREMOVE).as_bool()
        };
        if !has_next || peek.wParam != latest_w {
            break;
        }
        if !unsafe {
            PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE).as_bool()
        } {
            break;
        }
        latest_w = peek.wParam;
        latest_l = peek.lParam;
    }
    (latest_w, latest_l)
}

/// 纯函数：根据显示器物理刷新率计算 55% 周期步调合并窗口（毫秒）。
/// 60Hz ≈ 9.17ms / 120Hz ≈ 4.58ms / 144Hz ≈ 3.82ms / 240Hz ≈ 2.29ms。
#[inline]
pub fn compute_pacing_interval_ms(display_refresh_hz: u32) -> f64 {
    let clamped = if display_refresh_hz == 0 {
        DEFAULT_REFRESH_HZ
    } else {
        display_refresh_hz
    }
    .clamp(MIN_REFRESH_HZ, MAX_REFRESH_HZ);
    ((1000.0 / f64::from(clamped)) * 0.55).clamp(1.5, 12.0)
}

/// 纯函数：基于距上次渲染开始已流逝毫秒与步调窗口，决策立即呈帧 (`None`) 或尾帧延时毫秒 (`Some(ms)`)。
#[inline]
pub fn decide_pacing_delay_ms(
    elapsed_since_render_start_ms: f64,
    pacing_interval_ms: f64,
    urgent: bool,
) -> Option<u32> {
    if urgent || pacing_interval_ms <= 0.0 {
        return None;
    }
    if elapsed_since_render_start_ms >= 0.0 && elapsed_since_render_start_ms < pacing_interval_ms {
        let rem = (pacing_interval_ms - elapsed_since_render_start_ms)
            .clamp(1.0, pacing_interval_ms.max(1.0));
        Some((rem.ceil() as u32).max(1))
    } else {
        None
    }
}

fn query_monitor_refresh_hz_for_hwnd(hwnd: HWND) -> u32 {
    if hwnd.is_invalid() {
        return DEFAULT_REFRESH_HZ;
    }
    let hmon: HMONITOR = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.0.is_null() {
        return DEFAULT_REFRESH_HZ;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _ as *mut _) }.as_bool() {
        return DEFAULT_REFRESH_HZ;
    }
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    if unsafe {
        EnumDisplaySettingsW(
            PCWSTR(mi.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
    }
    .as_bool()
        && dm.dmDisplayFrequency >= MIN_REFRESH_HZ
    {
        dm.dmDisplayFrequency.clamp(MIN_REFRESH_HZ, MAX_REFRESH_HZ)
    } else {
        DEFAULT_REFRESH_HZ
    }
}

/// 面向任意原生 `WM_PAINT` 窗口的通用 QPC 刷新率自适应帧步调器。
pub struct InteractiveFramePacer {
    last_render_start: Option<Instant>,
    cached_hz: u32,
    cached_hwnd_raw: isize,
    last_hz_probe: Option<Instant>,
    tail_timer_armed: bool,
}

impl Default for InteractiveFramePacer {
    fn default() -> Self {
        Self {
            last_render_start: None,
            cached_hz: DEFAULT_REFRESH_HZ,
            cached_hwnd_raw: 0,
            last_hz_probe: None,
            tail_timer_armed: false,
        }
    }
}

impl InteractiveFramePacer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 重置全部状态（窗口关闭/销毁时调用，同步清理尾帧定时器）。
    pub fn reset(&mut self, hwnd: HWND, tail_timer_id: usize) {
        if self.tail_timer_armed && !hwnd.is_invalid() {
            unsafe {
                let _ = KillTimer(Some(hwnd), tail_timer_id);
            }
        }
        self.last_render_start = None;
        self.cached_hwnd_raw = 0;
        self.last_hz_probe = None;
        self.tail_timer_armed = false;
    }

    /// 在 `WM_PAINT` 真正开始绘制前打点（绝不把单帧 GPU 渲染耗时计入下帧冷却期）。
    pub fn on_paint_started(&mut self, hwnd: HWND, tail_timer_id: usize) {
        self.last_render_start = Some(Instant::now());
        if self.tail_timer_armed && !hwnd.is_invalid() {
            unsafe {
                let _ = KillTimer(Some(hwnd), tail_timer_id);
            }
            self.tail_timer_armed = false;
        }
    }

    /// 响应尾帧保底 `WM_TIMER`：停表并立即触发最终一帧重绘，保证停手后 100% 对齐最新坐标。
    pub fn on_tail_timer(&mut self, hwnd: HWND, tail_timer_id: usize) {
        self.tail_timer_armed = false;
        if !hwnd.is_invalid() {
            unsafe {
                let _ = KillTimer(Some(hwnd), tail_timer_id);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    /// 发起步调化 `InvalidateRect`：
    /// - 超过刷新率步调窗口（或 `urgent == true`）：立即 `InvalidateRect` 并取消冗余尾帧定时器；
    /// - 尚在合并窗口内：挂接精确剩余毫秒的尾帧保底定时器，避免 1000Hz 鼠标疯狂触发无谓重绘。
    pub fn request_invalidate(&mut self, hwnd: HWND, tail_timer_id: usize, urgent: bool) {
        if hwnd.is_invalid() {
            return;
        }
        let hwnd_raw = hwnd.0 as isize;
        let stale_hz = self.cached_hwnd_raw != hwnd_raw
            || self
                .last_hz_probe
                .is_none_or(|t| t.elapsed().as_millis() >= 500);
        if stale_hz {
            self.cached_hz = query_monitor_refresh_hz_for_hwnd(hwnd);
            self.cached_hwnd_raw = hwnd_raw;
            self.last_hz_probe = Some(Instant::now());
        }
        let elapsed_ms = self
            .last_render_start
            .map_or(1_000_000.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        let interval_ms = compute_pacing_interval_ms(self.cached_hz);
        match decide_pacing_delay_ms(elapsed_ms, interval_ms, urgent) {
            None => {
                if self.tail_timer_armed {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), tail_timer_id);
                    }
                    self.tail_timer_armed = false;
                }
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            Some(delay_ms) => {
                if !self.tail_timer_armed {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), tail_timer_id, delay_ms.max(1), None);
                    }
                    self.tail_timer_armed = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_pacing_interval_scales_smoothly_across_refresh_rates() {
        assert!((compute_pacing_interval_ms(60) - 9.166).abs() < 0.05);
        assert!((compute_pacing_interval_ms(120) - 4.583).abs() < 0.05);
        assert!((compute_pacing_interval_ms(144) - 3.819).abs() < 0.05);
        assert!((compute_pacing_interval_ms(240) - 2.291).abs() < 0.05);
        assert_eq!(compute_pacing_interval_ms(0), compute_pacing_interval_ms(60));
    }

    #[test]
    fn decide_pacing_delay_defers_within_window_and_flushes_on_expiry_or_urgent() {
        let interval = compute_pacing_interval_ms(120); // ~4.58ms
        assert_eq!(decide_pacing_delay_ms(1.0, interval, false), Some(4));
        assert_eq!(decide_pacing_delay_ms(interval + 0.1, interval, false), None);
        assert_eq!(decide_pacing_delay_ms(0.2, interval, true), None);
    }
}
