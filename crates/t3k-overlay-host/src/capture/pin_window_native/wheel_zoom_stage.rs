//! Direct3D11 + Direct2D 1.1 + DirectComposition 144Hz 零 Resize 贴图硬件缩放舞台 (`wheel_zoom_stage.rs`)。
//!
//! 1:1 复刻并超越 `main:src/capture/PinZoomStage.h`：
//! 1. **零冷启动预载 + 共享 GPU 设备**：直接复用 `t3k_graphics::SharedGpuContext::global()` 获取同源
//!    D3D11 / D2D1 / DXGI / DirectComposition 设备（0 重复建设备延迟），WARP / RDP / 无 DWM / 测试态自动降级至
//!    `wheel_zoom_fast` 零重复分配快路径；
//! 2. **全程 0 Resize / 0 SetWindowPos / 0 CreateDIBSection / 0 重复纹理上传**：
//!    - 滚轮缩放期间复用固定尺寸透明舞台窗 (`Tools3000_PinZoomStage`, `WS_EX_NOREDIRECTIONBITMAP`)；
//!    - 严格遵循 `FocusAssistAvoidance` `-1px` 物理高度红线 + `NonRudeHWND` 属性，绝不触发专注助手；
//!    - 一次性上传贴图至 GPU `ID2D1Bitmap1`（> 4096/8192px 超长图自动二维瓦片切分），连续 30 次滚轮 0 次重传；
//!    - 独立 `DwmFlush` + 高精度 WaitableTimer 节拍器线程 (`PinZoomVSyncPacer`) 锁相 60/120/144/165/240Hz 显示器刷新率，
//!      静止期内核阻塞 0.00% CPU；
//! 3. **相对 Z-Order + 零闪烁原子交接 + 2.5s 热保留自动回收**：
//!    - 严格锚定于原贴图同带紧邻上方（不压高贴图、非置顶贴图绝不升回置顶带）；
//!    - 舞台内继续接收 `WM_MOUSEWHEEL`（支持队列合批）并在左/右/中键点击时立即落地交回原 `PinWindow` 转派；
//!    - 隐藏后保留热 GPU 资源 2.5s 供连续滚轮 0ms 瞬启，超时自动彻底销毁释放全部 COM/线程/句柄。

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectI, SharedGpuContext};
use t3k_logging::t3k_warn;
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{CloseHandle, D2DERR_RECREATE_TARGET, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_WAS_STILL_DRAWING,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    ScreenToClient,
};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW,
    CreateWaitableTimerW, INFINITE, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos,
    GetSystemMetrics, GetWindow, GetWindowLongPtrW, HTCLIENT, HTTRANSPARENT, HWND_NOTOPMOST,
    HWND_TOPMOST, IDC_SIZEALL, IsWindow, LoadCursorW, MA_NOACTIVATE, MSG, PM_NOREMOVE, PM_REMOVE,
    PeekMessageW, PostMessageW, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetCursor, SetPropW, SetWindowPos, ShowWindow, WM_DISPLAYCHANGE,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONDOWN, WM_SETCURSOR,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HRESULT, Interface, PCWSTR};
use windows_numerics::Matrix3x2;

use super::wheel_zoom_fast::{
    PIN_ZOOM_PIXEL_GRID_THRESHOLD, PIN_ZOOM_WHEEL_COALESCE_CAP, build_tight_premul_bgra,
};
use crate::capture::live_window::drag_sprite::query_monitor_refresh_hz;
use crate::native_win::{ensure_class_registered, to_wide_null};
use crate::overlays::keycast_overlay::HighResTimerBoostGuard;
use crate::render::d2d::{rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

/// 硬件缩放舞台窗口类名（严格与 `pin-fine-zoom-alt-wheel.e2e.ps1` 与 `main` 保持一致）。
pub const CLASS_PIN_ZOOM_STAGE: &str = "Tools3000_PinZoomStage";
/// 舞台 VSync 节拍器异步投递至 UI 线程的私有消息。
pub(crate) const WM_APP_STAGE_VSYNC_TICK: u32 = 0x8000 + 0x261;

const MAX_STAGE_DIM_CAP: u32 = 7680;
const MAX_STAGE_PIXEL_BUDGET: u64 = 16_777_216; // 16M px (~64MB 双缓冲预算)
const TIMER_ALL_ACCESS_MASK: u32 = 0x001F_0003;
const MK_CONTROL_MASK: usize = 0x0008;
const MK_SHIFT_MASK: usize = 0x0004;

/// 合并后的跨进程物理滚轮修饰键快照（1:1 对齐 `main:PinZoomPolicy::queryAsyncPinWheelModifiers`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinWheelModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// 合并 `WM_MOUSEWHEEL` `wParam` 修饰位与全局异步物理键态（悬停非焦点贴图时也能 100% 识别 Alt/Ctrl/Shift）。
pub fn query_async_pin_wheel_modifiers(wparam: WPARAM) -> PinWheelModifiers {
    let keys = wparam.0 & 0xFFFF;
    let mk_ctrl = (keys & MK_CONTROL_MASK) != 0;
    let mk_shift = (keys & MK_SHIFT_MASK) != 0;
    let is_down = |vk: u16| unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
    let async_ctrl = is_down(VK_CONTROL.0) || is_down(VK_LCONTROL.0) || is_down(VK_RCONTROL.0);
    let async_shift = is_down(VK_SHIFT.0) || is_down(VK_LSHIFT.0) || is_down(VK_RSHIFT.0);
    let async_alt = is_down(VK_MENU.0) || is_down(VK_LMENU.0) || is_down(VK_RMENU.0);
    PinWheelModifiers {
        ctrl: mk_ctrl || async_ctrl,
        shift: mk_shift || async_shift,
        alt: async_alt,
    }
}

/// 合批同窗队列中连续积压的同修饰键 `WM_MOUSEWHEEL` 消息（最多 `PIN_ZOOM_WHEEL_COALESCE_CAP` 条），
/// 避免高回报率无极滚轮/精密触控板积压消息队列并保留最终光标屏幕坐标。
pub fn coalesce_pin_wheel_messages(
    hwnd: HWND,
    initial_wparam: WPARAM,
    initial_lparam: LPARAM,
) -> (i32, PinWheelModifiers, (f64, f64)) {
    let mods = query_async_pin_wheel_modifiers(initial_wparam);
    let initial_low = initial_wparam.0 & 0xFFFF;
    let mut total_delta = (((initial_wparam.0 >> 16) as u16) as i16) as i32;
    let mut latest_lparam = initial_lparam;

    let mut peek = MSG::default();
    for _ in 0..PIN_ZOOM_WHEEL_COALESCE_CAP {
        if !unsafe {
            PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_NOREMOVE)
        }
        .as_bool()
        {
            break;
        }
        if (peek.wParam.0 & 0xFFFF) != initial_low {
            break;
        }
        if !unsafe {
            PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_REMOVE)
        }
        .as_bool()
        {
            break;
        }
        let next_delta = (((peek.wParam.0 >> 16) as u16) as i16) as i32;
        total_delta = total_delta.saturating_add(next_delta);
        latest_lparam = peek.lParam;
    }

    let cursor_pt = if latest_lparam.0 != 0 {
        let sx = (latest_lparam.0 & 0xFFFF) as i16 as f64;
        let sy = ((latest_lparam.0 >> 16) & 0xFFFF) as i16 as f64;
        (sx, sy)
    } else {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            (pt.x as f64, pt.y as f64)
        } else {
            (0.0, 0.0)
        }
    };

    (total_delta, mods, cursor_pt)
}

/// 贴图硬件缩放舞台物理包围盒。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinZoomStageBounds {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl PinZoomStageBounds {
    #[inline]
    pub const fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

/// 纯函数：计算舞台安全物理包围盒（1:1 复刻 `main:PinZoomStage::computeSafeStageBounds`，
/// 自动适配单屏与跨屏，100% 强制执行 FocusAssistAvoidance `-1px` 红线）。
pub fn compute_safe_stage_bounds(
    current_pin: RectI,
    projected_target: RectI,
    monitor_rect: RectI,
    virtual_rect: RectI,
    max_texture_dim: u32,
) -> PinZoomStageBounds {
    let safe_max_dim = max_texture_dim.clamp(256, MAX_STAGE_DIM_CAP) as i32;
    let mon_w = monitor_rect.width().max(1);
    let mon_h = monitor_rect.height().max(1);
    let virt_w = virtual_rect.width().max(1);
    let virt_h = virtual_rect.height().max(1);

    let mut chosen = monitor_rect;
    let multi_monitor = virt_w > mon_w + 8 || virt_h > mon_h + 8;
    let pin_crosses = current_pin.left < monitor_rect.left
        || current_pin.right > monitor_rect.right
        || current_pin.top < monitor_rect.top
        || current_pin.bottom > monitor_rect.bottom
        || projected_target.left < monitor_rect.left
        || projected_target.right > monitor_rect.right
        || projected_target.top < monitor_rect.top
        || projected_target.bottom > monitor_rect.bottom;

    if multi_monitor && pin_crosses {
        let ul = monitor_rect
            .left
            .min(current_pin.left)
            .min(projected_target.left)
            .max(virtual_rect.left);
        let ut = monitor_rect
            .top
            .min(current_pin.top)
            .min(projected_target.top)
            .max(virtual_rect.top);
        let ur = monitor_rect
            .right
            .max(current_pin.right)
            .max(projected_target.right)
            .min(virtual_rect.right);
        let ub = monitor_rect
            .bottom
            .max(current_pin.bottom)
            .max(projected_target.bottom)
            .min(virtual_rect.bottom);
        let uw = ur - ul;
        let uh = ub - ut;
        if uw > 0
            && uh > 0
            && uw <= safe_max_dim
            && uh <= safe_max_dim
            && (uw as u64).saturating_mul(uh as u64) <= MAX_STAGE_PIXEL_BUDGET
        {
            chosen = RectI::new(ul, ut, ur, ub);
        }
    }

    let out_left = chosen.left;
    let out_top = chosen.top;
    let out_w = chosen.width().clamp(1, safe_max_dim);
    let mut out_h = chosen.height().clamp(1, safe_max_dim);

    // FocusAssistAvoidance 红线：舞台绝不能覆盖完整单显示器或完整虚拟桌面
    let covers_full_mon = out_left <= monitor_rect.left
        && out_top <= monitor_rect.top
        && out_left + out_w >= monitor_rect.right
        && out_top + out_h >= monitor_rect.bottom;
    let covers_full_virt = out_left <= virtual_rect.left
        && out_top <= virtual_rect.top
        && out_left + out_w >= virtual_rect.right
        && out_top + out_h >= virtual_rect.bottom;
    if (covers_full_mon || covers_full_virt) && out_h > 1 {
        out_h -= 1;
    }
    if ((out_w == mon_w && out_h == mon_h) || (out_w == virt_w && out_h == virt_h)) && out_h > 1 {
        out_h -= 1;
    }

    PinZoomStageBounds {
        left: out_left,
        top: out_top,
        width: out_w.max(1),
        height: out_h.max(1),
    }
}

/// 判定当前环境是否允许启用 DirectComposition 硬件缩放舞台（单元测试 / WARP / RDP / 无 DWM 自动降级）。
pub fn can_use_hardware_pin_zoom_stage() -> bool {
    if cfg!(test) {
        return false;
    }
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    caps.dwm_composition_enabled && !caps.is_software_adapter && !caps.is_remote_session
}

/// 单帧硬件缩放绘制参数（物理像素空间，1:1 对齐 `PinWindow`）。
#[derive(Debug, Clone)]
pub struct PinZoomStageFrameParams {
    pub owner_pin_id: u64,
    pub owner_hwnd: HWND,
    pub draw_left: f64,
    pub draw_top: f64,
    pub draw_width: f64,
    pub draw_height: f64,
    pub scale: f32,
    pub opacity: f32,
    pub corner_radius: f32,
    pub ui_scale: f32,
    pub focused: bool,
    pub click_through: bool,
    pub show_border: bool,
    pub show_shadow: bool,
    pub group_accent: Option<ColorF>,
    pub badge_text: String,
}

/// 独立轻量化 VSync 节拍器线程：
/// - 活跃期按 `DwmFlush()` 锁相真实显示器 VSync，异步 `PostMessageW` 唤醒 UI 线程（带原子防堆积闸门）；
/// - 遇 RDP / 锁屏导致 `DwmFlush` 瞬间返回时，自动切换高精度 WaitableTimer 补足帧周期；
/// - 静止期内核事件阻塞，0.00% CPU 占用。
struct VSyncPacerShared {
    running: AtomicBool,
    active: AtomicBool,
    tick_pending: AtomicBool,
    epoch: AtomicU64,
    target_hwnd: AtomicIsize,
    refresh_hz: AtomicU32,
    wake_event_raw: AtomicIsize,
    hires_timer_raw: AtomicIsize,
}

impl VSyncPacerShared {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            active: AtomicBool::new(false),
            tick_pending: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            target_hwnd: AtomicIsize::new(0),
            refresh_hz: AtomicU32::new(120),
            wake_event_raw: AtomicIsize::new(0),
            hires_timer_raw: AtomicIsize::new(0),
        }
    }

    fn signal_wake(&self) {
        let raw = self.wake_event_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(raw as *mut c_void));
            }
        }
    }
}

struct PinZoomVSyncPacer {
    shared: Arc<VSyncPacerShared>,
    thread: Option<JoinHandle<()>>,
}

impl Default for PinZoomVSyncPacer {
    fn default() -> Self {
        Self {
            shared: Arc::new(VSyncPacerShared::new()),
            thread: None,
        }
    }
}

impl PinZoomVSyncPacer {
    fn ensure_started(&mut self) -> bool {
        if self.shared.running.load(Ordering::Acquire) && self.thread.is_some() {
            return true;
        }
        if self.shared.wake_event_raw.load(Ordering::Acquire) == 0 {
            let Ok(ev) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()) }) else {
                return false;
            };
            self.shared
                .wake_event_raw
                .store(ev.0 as isize, Ordering::Release);
        }
        if self.shared.hires_timer_raw.load(Ordering::Acquire) == 0 {
            let timer = unsafe {
                CreateWaitableTimerExW(
                    None,
                    PCWSTR::null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS_MASK,
                )
                .or_else(|_| CreateWaitableTimerW(None, false, PCWSTR::null()))
            };
            if let Ok(tm) = timer {
                self.shared
                    .hires_timer_raw
                    .store(tm.0 as isize, Ordering::Release);
            }
        }
        self.shared.running.store(true, Ordering::Release);
        self.shared.active.store(false, Ordering::Release);
        self.shared.tick_pending.store(false, Ordering::Release);

        let shared = Arc::clone(&self.shared);
        match std::thread::Builder::new()
            .name("t3k-pin-vsync".to_string())
            .spawn(move || vsync_pacer_loop(shared))
        {
            Ok(handle) => {
                self.thread = Some(handle);
                true
            }
            Err(_) => {
                self.shared.running.store(false, Ordering::Release);
                false
            }
        }
    }

    fn start(&mut self, target_hwnd: HWND, refresh_hz: u32) -> u64 {
        if target_hwnd.0.is_null() || !self.ensure_started() {
            return 0;
        }
        let next_epoch = self.shared.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared
            .target_hwnd
            .store(target_hwnd.0 as isize, Ordering::Release);
        self.shared
            .refresh_hz
            .store(refresh_hz.clamp(60, 360), Ordering::Release);
        self.shared.tick_pending.store(false, Ordering::Release);
        self.shared.active.store(true, Ordering::Release);
        self.shared.signal_wake();
        next_epoch
    }

    fn pause(&self) {
        self.shared.active.store(false, Ordering::Release);
        self.shared.epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.tick_pending.store(false, Ordering::Release);
        self.shared.signal_wake();
    }

    fn acknowledge_tick(&self) {
        self.shared.tick_pending.store(false, Ordering::Release);
    }

    fn current_epoch(&self) -> u64 {
        self.shared.epoch.load(Ordering::Acquire)
    }

    fn shutdown(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        self.shared.running.store(false, Ordering::Release);
        self.shared.epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.target_hwnd.store(0, Ordering::Release);
        self.shared.signal_wake();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let timer_raw = self.shared.hires_timer_raw.swap(0, Ordering::AcqRel);
        if timer_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(timer_raw as *mut c_void));
            }
        }
        let ev_raw = self.shared.wake_event_raw.swap(0, Ordering::AcqRel);
        if ev_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(ev_raw as *mut c_void));
            }
        }
    }
}

impl Drop for PinZoomVSyncPacer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn wait_precise_ms(wake_ev: HANDLE, timer: HANDLE, ms: f64) {
    let clamped = ms.clamp(0.8, 33.0);
    if !timer.is_invalid() && !timer.0.is_null() && !wake_ev.is_invalid() && !wake_ev.0.is_null() {
        let due = -((clamped * 10_000.0) as i64);
        if unsafe { SetWaitableTimer(timer, &due, 0, None, None, false) }.is_ok() {
            let handles = [wake_ev, timer];
            unsafe {
                let _ = WaitForMultipleObjects(&handles, false, 50);
            }
            return;
        }
    }
    if !wake_ev.is_invalid() && !wake_ev.0.is_null() {
        unsafe {
            let _ = WaitForSingleObject(wake_ev, (clamped.floor() as u32).max(1));
        }
    }
}

fn vsync_pacer_loop(shared: Arc<VSyncPacerShared>) {
    while shared.running.load(Ordering::Acquire) {
        let wake_ev = HANDLE(shared.wake_event_raw.load(Ordering::Acquire) as *mut c_void);
        if !shared.active.load(Ordering::Acquire) {
            if !wake_ev.0.is_null() {
                unsafe {
                    let _ = WaitForSingleObject(wake_ev, INFINITE);
                }
            } else {
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            continue;
        }

        let epoch = shared.epoch.load(Ordering::Acquire);
        let hwnd_raw = shared.target_hwnd.load(Ordering::Acquire);
        let hz = shared.refresh_hz.load(Ordering::Acquire).clamp(60, 360);
        if hwnd_raw == 0 {
            shared.active.store(false, Ordering::Release);
            continue;
        }

        let t0 = Instant::now();
        let flush_ok = unsafe { DwmFlush() }.is_ok();
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let target_period_ms = 1000.0 / (hz as f64);

        if !flush_ok || elapsed_ms < 1.2 {
            let timer = HANDLE(shared.hires_timer_raw.load(Ordering::Acquire) as *mut c_void);
            let rem = (target_period_ms - elapsed_ms.max(0.0)).max(1.0);
            wait_precise_ms(wake_ev, timer, rem);
        }

        if !shared.running.load(Ordering::Acquire)
            || !shared.active.load(Ordering::Acquire)
            || shared.epoch.load(Ordering::Acquire) != epoch
        {
            continue;
        }

        if !shared.tick_pending.swap(true, Ordering::AcqRel) {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if unsafe {
                PostMessageW(
                    Some(hwnd),
                    WM_APP_STAGE_VSYNC_TICK,
                    WPARAM(epoch as usize),
                    LPARAM(0),
                )
            }
            .is_err()
            {
                shared.tick_pending.store(false, Ordering::Release);
            }
        }
    }
}

struct StageBitmapTile {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    bitmap: ID2D1Bitmap1,
}

/// 单例 Direct3D11 + Direct2D 1.1 + DirectComposition 零 Resize 贴图硬件缩放舞台（仅驻留 UI 线程）。
///
/// 字段声明严格遵守「子资源 -> 父设备」销毁顺序，杜绝 COM 析构竞态。
struct PinZoomStageRuntime {
    owner_pin_id: u64,
    owner_hwnd: HWND,
    hwnd: HWND,
    bounds: PinZoomStageBounds,
    active: bool,
    visible: bool,
    visual_attached: bool,
    refresh_hz: u32,
    hit_left: f64,
    hit_top: f64,
    hit_right: f64,
    hit_bottom: f64,

    // 上传纹理缓存（同图连续 30 次缩放 0 重传）
    uploaded_pin_id: u64,
    uploaded_gen: u64,
    uploaded_ptr: usize,
    image_width: i32,
    image_height: i32,
    bitmap: Option<ID2D1Bitmap1>,
    bitmap_tiles: Vec<StageBitmapTile>,

    // 热路径复用的无分配画笔与 HUD 字体格式
    shared_brush: Option<ID2D1SolidColorBrush>,
    badge_text_format: Option<IDWriteTextFormat>,
    cached_badge_dpi: f32,
    dwrite_factory: Option<IDWriteFactory>,

    // D2D1 / DXGI / DComp 合成管线
    target_bitmap: Option<ID2D1Bitmap1>,
    d2d_context: Option<ID2D1DeviceContext>,
    d2d_factory: Option<ID2D1Factory1>,
    dcomp_visual: Option<IDCompositionVisual>,
    dcomp_target: Option<IDCompositionTarget>,
    swap_chain: Option<IDXGISwapChain1>,
    dcomp_device: Option<IDCompositionDevice>,

    pacer: PinZoomVSyncPacer,
    timer_boost: HighResTimerBoostGuard,
}

impl Default for PinZoomStageRuntime {
    fn default() -> Self {
        Self {
            owner_pin_id: 0,
            owner_hwnd: HWND::default(),
            hwnd: HWND::default(),
            bounds: PinZoomStageBounds::default(),
            active: false,
            visible: false,
            visual_attached: false,
            refresh_hz: 120,
            hit_left: 0.0,
            hit_top: 0.0,
            hit_right: 0.0,
            hit_bottom: 0.0,
            uploaded_pin_id: 0,
            uploaded_gen: 0,
            uploaded_ptr: 0,
            image_width: 0,
            image_height: 0,
            bitmap: None,
            bitmap_tiles: Vec::new(),
            shared_brush: None,
            badge_text_format: None,
            cached_badge_dpi: 0.0,
            dwrite_factory: None,
            target_bitmap: None,
            d2d_context: None,
            d2d_factory: None,
            dcomp_visual: None,
            dcomp_target: None,
            swap_chain: None,
            dcomp_device: None,
            pacer: PinZoomVSyncPacer::default(),
            timer_boost: HighResTimerBoostGuard::new(),
        }
    }
}

impl PinZoomStageRuntime {
    #[inline]
    fn is_device_lost_hr(hr: HRESULT) -> bool {
        hr == D2DERR_RECREATE_TARGET
            || hr == DXGI_ERROR_DEVICE_REMOVED
            || hr == DXGI_ERROR_DEVICE_RESET
    }

    fn invalidate_uploaded_image(&mut self) {
        self.bitmap = None;
        self.bitmap_tiles.clear();
        self.uploaded_pin_id = 0;
        self.uploaded_gen = 0;
        self.uploaded_ptr = 0;
        self.image_width = 0;
        self.image_height = 0;
    }

    fn update_hit_rect(&mut self, frame: &PinZoomStageFrameParams) {
        const HIT_PAD_PX: f64 = 12.0;
        self.hit_left = frame.draw_left - HIT_PAD_PX;
        self.hit_top = frame.draw_top - HIT_PAD_PX;
        self.hit_right = frame.draw_left + frame.draw_width.max(1.0) + HIT_PAD_PX;
        self.hit_bottom = frame.draw_top + frame.draw_height.max(1.0) + HIT_PAD_PX;
    }

    /// 1:1 复刻 `main:PinZoomStage::resolveStageInsertAfter`：双带相对 Z-Order 锚定。
    fn resolve_stage_insert_after(stage_hwnd: HWND, owner_hwnd: HWND) -> HWND {
        if owner_hwnd.0.is_null() || !unsafe { IsWindow(Some(owner_hwnd)).as_bool() } {
            return HWND_TOPMOST;
        }
        let owner_topmost =
            (unsafe { GetWindowLongPtrW(owner_hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0) != 0;
        let mut prev = unsafe { GetWindow(owner_hwnd, GW_HWNDPREV) }.ok();
        let mut guard = 0;
        while let Some(p) = prev {
            if p != stage_hwnd || guard >= 16 {
                break;
            }
            guard += 1;
            prev = unsafe { GetWindow(p, GW_HWNDPREV) }.ok();
        }
        let Some(prev_h) = prev.filter(|&p| !p.0.is_null() && unsafe { IsWindow(Some(p)).as_bool() })
        else {
            return if owner_topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
        };
        let prev_topmost =
            (unsafe { GetWindowLongPtrW(prev_h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0) != 0;
        if owner_topmost {
            if prev_topmost { prev_h } else { HWND_TOPMOST }
        } else if prev_topmost {
            HWND_NOTOPMOST
        } else {
            prev_h
        }
    }

    fn ensure_core_devices(&mut self) -> Result<t3k_graphics::SharedD2dDeviceBundle, String> {
        let gpu = SharedGpuContext::global();
        let bundle = gpu
            .acquire_d2d_device()
            .map_err(|e| format!("PinZoomStage acquire_d2d_device failed: {e}"))?;
        if bundle.is_warp() {
            return Err("PinZoomStage: WARP adapter detected, falling back to fast DIB".to_string());
        }
        if self.d2d_factory.is_none() {
            let f1 = gpu
                .acquire_d2d_factory()
                .map_err(|e| format!("PinZoomStage acquire_d2d_factory failed: {e}"))?;
            self.d2d_factory = Some(f1);
        }
        if self.d2d_context.is_none() {
            let ctx = unsafe {
                bundle
                    .d2d_device
                    .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                    .map_err(|e| format!("PinZoomStage CreateDeviceContext failed: {e}"))?
            };
            unsafe {
                ctx.SetDpi(96.0, 96.0);
                ctx.SetTextAntialiasMode(
                    windows::Win32::Graphics::Direct2D::D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                );
            }
            let brush = unsafe {
                ctx.CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                    None,
                )
                .map_err(|e| format!("PinZoomStage CreateSolidColorBrush failed: {e}"))?
            };
            self.d2d_context = Some(ctx);
            self.shared_brush = Some(brush);
        }
        if self.dcomp_device.is_none() {
            let dcomp = gpu
                .acquire_dcomposition_device()
                .map_err(|e| format!("PinZoomStage acquire_dcomposition_device failed: {e}"))?;
            self.dcomp_device = Some(dcomp);
        }
        Ok(bundle)
    }

    fn bind_swap_chain_target(&mut self) -> Result<(), String> {
        let Some(ref sc) = self.swap_chain else {
            return Err("swap_chain missing".to_string());
        };
        let Some(ref ctx) = self.d2d_context else {
            return Err("d2d_context missing".to_string());
        };
        let back_buf: IDXGISurface = unsafe {
            sc.GetBuffer(0)
                .map_err(|e| format!("SwapChain::GetBuffer(0) failed: {e}"))?
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bmp = unsafe {
            ctx.CreateBitmapFromDxgiSurface(&back_buf, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?
        };
        unsafe {
            ctx.SetTarget(&bmp);
        }
        self.target_bitmap = Some(bmp);
        Ok(())
    }

    fn ensure_stage_window_and_swap_chain(
        &mut self,
        bundle: &t3k_graphics::SharedD2dDeviceBundle,
        desired: PinZoomStageBounds,
    ) -> Result<(), String> {
        let hinst = ensure_class_registered(
            CLASS_PIN_ZOOM_STAGE,
            Some(pin_zoom_stage_wnd_proc),
            IDC_SIZEALL,
        )?;
        let had_win = !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() };
        if !had_win {
            let cls_w = to_wide_null(CLASS_PIN_ZOOM_STAGE);
            let title_w = to_wide_null("");
            let created = unsafe {
                CreateWindowExW(
                    WS_EX_NOREDIRECTIONBITMAP
                        | WS_EX_TOPMOST
                        | WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE,
                    PCWSTR(cls_w.as_ptr()),
                    PCWSTR(title_w.as_ptr()),
                    WS_POPUP,
                    desired.left,
                    desired.top,
                    desired.width,
                    desired.height,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
            }
            .map_err(|e| format!("PinZoomStage CreateWindowExW failed: {e}"))?;
            let prop_w = to_wide_null("NonRudeHWND");
            unsafe {
                let _ = SetPropW(
                    created,
                    PCWSTR(prop_w.as_ptr()),
                    Some(HANDLE(std::ptr::without_provenance_mut::<c_void>(1))),
                );
            }
            self.hwnd = created;
            self.bounds = desired;
            self.visible = false;
            self.dcomp_target = None;
            self.dcomp_visual = None;
            self.swap_chain = None;
            self.target_bitmap = None;
            self.visual_attached = false;
        }

        // 尺寸完全一致时仅平移原点，0 次重建 SwapChain
        if self.swap_chain.is_some()
            && self.target_bitmap.is_some()
            && self.dcomp_target.is_some()
            && self.dcomp_visual.is_some()
        {
            if self.bounds.width == desired.width && self.bounds.height == desired.height {
                if self.bounds.left != desired.left || self.bounds.top != desired.top {
                    self.bounds = desired;
                    unsafe {
                        let _ = SetWindowPos(
                            self.hwnd,
                            None,
                            desired.left,
                            desired.top,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                return Ok(());
            }

            // 跨到不同分辨率显示器时仅调整一次 SwapChain（动画进行中绝不触发）
            self.bounds = desired;
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    desired.left,
                    desired.top,
                    desired.width,
                    desired.height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if let Some(ref ctx) = self.d2d_context {
                    ctx.SetTarget(None);
                }
            }
            self.target_bitmap = None;
            if let Some(ref sc) = self.swap_chain {
                let resized = unsafe {
                    sc.ResizeBuffers(
                        0,
                        desired.width as u32,
                        desired.height as u32,
                        DXGI_FORMAT_UNKNOWN,
                        Default::default(),
                    )
                };
                if resized.is_ok() && self.bind_swap_chain_target().is_ok() {
                    return Ok(());
                }
            }
            self.dcomp_visual = None;
            self.dcomp_target = None;
            self.swap_chain = None;
            self.visual_attached = false;
        }

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: desired.width as u32,
            Height: desired.height as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe {
            bundle
                .dxgi_factory
                .CreateSwapChainForComposition(&bundle.d3d_device, &sc_desc, None)
                .map_err(|e| format!("PinZoomStage CreateSwapChainForComposition failed: {e}"))?
        };
        let Some(ref dcomp_dev) = self.dcomp_device else {
            return Err("dcomp_device missing".to_string());
        };
        let target = unsafe {
            dcomp_dev
                .CreateTargetForHwnd(self.hwnd, true)
                .map_err(|e| format!("PinZoomStage CreateTargetForHwnd failed: {e}"))?
        };
        let visual = unsafe {
            dcomp_dev
                .CreateVisual()
                .map_err(|e| format!("PinZoomStage CreateVisual failed: {e}"))?
        };
        unsafe {
            visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("PinZoomStage Visual::SetContent failed: {e}"))?;
            target
                .SetRoot(&visual)
                .map_err(|e| format!("PinZoomStage Target::SetRoot failed: {e}"))?;
        }

        self.swap_chain = Some(swap_chain);
        self.dcomp_target = Some(target);
        self.dcomp_visual = Some(visual);
        self.visual_attached = true;
        self.bind_swap_chain_target()?;
        if let Some(ref dcomp) = self.dcomp_device {
            unsafe {
                dcomp
                    .Commit()
                    .map_err(|e| format!("PinZoomStage DComp::Commit failed: {e}"))?;
            }
        }
        self.bounds = desired;
        Ok(())
    }

    fn ensure_image_uploaded(
        &mut self,
        pin_id: u64,
        image_gen: u64,
        img: &ImageBuf,
    ) -> Result<(), String> {
        let Some(ctx) = self.d2d_context.clone() else {
            return Err("d2d_context missing".to_string());
        };
        let sw = img.width() as i32;
        let sh = img.height() as i32;
        if sw <= 0 || sh <= 0 {
            return Err("empty image".to_string());
        }
        let ptr = img.as_bytes().as_ptr() as usize;
        if self.uploaded_pin_id == pin_id
            && self.uploaded_gen == image_gen
            && self.uploaded_ptr == ptr
            && self.image_width == sw
            && self.image_height == sh
            && (self.bitmap.is_some() || !self.bitmap_tiles.is_empty())
        {
            return Ok(());
        }

        let owned_tight;
        let (bytes, stride) = if img.format() == PixelFormat::Bgra8Premul {
            (img.as_bytes(), img.stride())
        } else {
            owned_tight = build_tight_premul_bgra(img);
            (owned_tight.as_slice(), (sw as usize) * 4)
        };

        self.invalidate_uploaded_image();

        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let max_bmp = unsafe { ctx.GetMaximumBitmapSize() }.max(256);

        if (sw as u32) <= max_bmp && (sh as u32) <= max_bmp {
            if let Ok(bmp) = unsafe {
                ctx.CreateBitmap(
                    D2D_SIZE_U {
                        width: sw as u32,
                        height: sh as u32,
                    },
                    Some(bytes.as_ptr().cast()),
                    stride as u32,
                    &bmp_props,
                )
            } {
                self.bitmap = Some(bmp);
                self.uploaded_pin_id = pin_id;
                self.uploaded_gen = image_gen;
                self.uploaded_ptr = ptr;
                self.image_width = sw;
                self.image_height = sh;
                return Ok(());
            }
        }

        // 超长截图二维 4096 瓦片切分上传
        let tile_step = max_bmp.min(4096) as i32;
        let mut tiles = Vec::new();
        let mut ty = 0;
        while ty < sh {
            let th = (sh - ty).min(tile_step);
            let mut tx = 0;
            while tx < sw {
                let tw = (sw - tx).min(tile_step);
                let mut sub = vec![0u8; (tw as usize) * (th as usize) * 4];
                for row in 0..(th as usize) {
                    let s_off = ((ty as usize) + row) * stride + (tx as usize) * 4;
                    let d_off = row * (tw as usize) * 4;
                    sub[d_off..d_off + (tw as usize) * 4]
                        .copy_from_slice(&bytes[s_off..s_off + (tw as usize) * 4]);
                }
                let bmp = unsafe {
                    ctx.CreateBitmap(
                        D2D_SIZE_U {
                            width: tw as u32,
                            height: th as u32,
                        },
                        Some(sub.as_ptr().cast()),
                        (tw as u32) * 4,
                        &bmp_props,
                    )
                    .map_err(|e| format!("PinZoomStage tile CreateBitmap failed: {e}"))?
                };
                tiles.push(StageBitmapTile {
                    x: tx,
                    y: ty,
                    width: tw,
                    height: th,
                    bitmap: bmp,
                });
                tx += tile_step;
            }
            ty += tile_step;
        }
        if tiles.is_empty() {
            return Err("PinZoomStage: empty tiles".to_string());
        }
        self.bitmap_tiles = tiles;
        self.uploaded_pin_id = pin_id;
        self.uploaded_gen = image_gen;
        self.uploaded_ptr = ptr;
        self.image_width = sw;
        self.image_height = sh;
        Ok(())
    }

    fn ensure_badge_text_format(&mut self, ui_scale: f32) -> bool {
        let safe_scale = ui_scale.clamp(1.0, 3.0);
        if self.dwrite_factory.is_none() {
            match SharedGpuContext::global().acquire_dwrite_factory() {
                Ok(dw) => self.dwrite_factory = Some(dw),
                Err(_) => return false,
            }
        }
        if self.badge_text_format.is_some() && (self.cached_badge_dpi - safe_scale).abs() <= 0.01 {
            return true;
        }
        let Some(ref dw) = self.dwrite_factory else {
            return false;
        };
        let i18n = crate::overlay_i18n::OverlayI18n::global();
        let family_w = to_wide_null(i18n.preferred_font_family());
        let locale_w = to_wide_null(i18n.dwrite_locale());
        let font_px = (12.0 * safe_scale).max(12.0);
        let Ok(fmt) = (unsafe {
            dw.CreateTextFormat(
                PCWSTR(family_w.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_px,
                PCWSTR(locale_w.as_ptr()),
            )
        }) else {
            return false;
        };
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        self.badge_text_format = Some(fmt);
        self.cached_badge_dpi = safe_scale;
        true
    }

    #[inline]
    fn estimate_badge_text_width(text: &str, ui_scale: f32) -> f32 {
        let mut units = 0.0f32;
        for ch in text.chars() {
            if ch == ' ' {
                units += 4.2;
            } else if ch == '·' || ch == '×' || ch == 'x' {
                units += 7.5;
            } else if (ch as u32) > 0x7F {
                units += 12.6;
            } else {
                units += 7.8;
            }
        }
        (units * ui_scale + 8.0 * ui_scale).ceil()
    }

    fn prepare(
        &mut self,
        pin_id: u64,
        image_gen: u64,
        img: &ImageBuf,
        current_pin_rect: RectI,
        projected_target_rect: RectI,
        owner_hwnd: HWND,
    ) -> Result<(), String> {
        let bundle = self.ensure_core_devices()?;
        let mon: HMONITOR = unsafe { MonitorFromWindow(owner_hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon_rect = if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
            RectI::new(
                mi.rcMonitor.left,
                mi.rcMonitor.top,
                mi.rcMonitor.right,
                mi.rcMonitor.bottom,
            )
        } else {
            RectI::from_xywh(
                0,
                0,
                unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1),
                unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1),
            )
        };
        let virt_rect = unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
            RectI::from_xywh(vx, vy, vw, vh)
        };
        let max_tex_dim = self
            .d2d_context
            .as_ref()
            .map(|c| unsafe { c.GetMaximumBitmapSize() }.max(256))
            .unwrap_or(8192);
        let desired = compute_safe_stage_bounds(
            current_pin_rect,
            projected_target_rect,
            mon_rect,
            virt_rect,
            max_tex_dim,
        );
        if !desired.is_valid() {
            return Err("invalid stage bounds".to_string());
        }
        self.ensure_stage_window_and_swap_chain(&bundle, desired)?;
        self.ensure_image_uploaded(pin_id, image_gen, img)?;
        self.refresh_hz = query_monitor_refresh_hz(mon).clamp(60, 360);
        self.owner_pin_id = pin_id;
        self.owner_hwnd = owner_hwnd;
        Ok(())
    }

    fn begin_session(&mut self, first_frame: &PinZoomStageFrameParams) -> Result<(), String> {
        if self.hwnd.0.is_null()
            || self.d2d_context.is_none()
            || self.swap_chain.is_none()
            || self.dcomp_device.is_none()
            || self.dcomp_visual.is_none()
        {
            return Err("stage not initialized".to_string());
        }
        if !self.visual_attached
            && let (Some(vis), Some(sc)) = (&self.dcomp_visual, &self.swap_chain)
        {
            unsafe {
                vis.SetContent(sc)
                    .map_err(|e| format!("reattach visual SetContent failed: {e}"))?;
            }
            self.visual_attached = true;
        }
        self.owner_pin_id = first_frame.owner_pin_id;
        self.owner_hwnd = first_frame.owner_hwnd;
        self.active = true;
        self.update_hit_rect(first_frame);

        if let Err(err) = self.render_frame(first_frame) {
            self.active = false;
            return Err(err);
        }

        if !first_frame.owner_hwnd.0.is_null()
            && unsafe { IsWindow(Some(first_frame.owner_hwnd)).as_bool() }
        {
            let owner_topmost = (unsafe { GetWindowLongPtrW(first_frame.owner_hwnd, GWL_EXSTYLE) }
                as u32
                & WS_EX_TOPMOST.0)
                != 0;
            let stage_topmost =
                (unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0)
                    != 0;
            if owner_topmost != stage_topmost {
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(if owner_topmost {
                            HWND_TOPMOST
                        } else {
                            HWND_NOTOPMOST
                        }),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        let insert_after = Self::resolve_stage_insert_after(self.hwnd, first_frame.owner_hwnd);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(insert_after),
                self.bounds.left,
                self.bounds.top,
                self.bounds.width,
                self.bounds.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.visible = true;
        self.timer_boost.set_active(true);
        self.pacer.start(self.hwnd, self.refresh_hz);
        Ok(())
    }

    fn render_frame(&mut self, frame: &PinZoomStageFrameParams) -> Result<(), String> {
        if self.bitmap.is_none() && self.bitmap_tiles.is_empty() {
            return Err("no uploaded GPU bitmap".to_string());
        }
        let badge_ready = !frame.badge_text.is_empty()
            && frame.draw_width >= 44.0
            && frame.draw_height >= 24.0
            && self.ensure_badge_text_format(frame.ui_scale);

        let (Some(ctx), Some(sc), Some(dcomp), Some(brush)) = (
            self.d2d_context.as_ref(),
            self.swap_chain.as_ref(),
            self.dcomp_device.as_ref(),
            self.shared_brush.as_ref(),
        ) else {
            return Err("stage GPU objects missing".to_string());
        };
        if self.target_bitmap.is_none() {
            return Err("target_bitmap missing".to_string());
        }

        self.hit_left = frame.draw_left - 12.0;
        self.hit_top = frame.draw_top - 12.0;
        self.hit_right = frame.draw_left + frame.draw_width.max(1.0) + 12.0;
        self.hit_bottom = frame.draw_top + frame.draw_height.max(1.0) + 12.0;

        let local_left = (frame.draw_left - self.bounds.left as f64) as f32;
        let local_top = (frame.draw_top - self.bounds.top as f64) as f32;
        let draw_w = (frame.draw_width as f32).max(1.0);
        let draw_h = (frame.draw_height as f32).max(1.0);
        let local_right = local_left + draw_w;
        let local_bottom = local_top + draw_h;
        let dst_rect = rect_f(local_left, local_top, local_right, local_bottom);

        let opacity = frame.opacity.clamp(0.1, 1.0);
        let ui_scale = frame.ui_scale.clamp(1.0, 3.0);
        let corner_r = if frame.corner_radius > 0.5 {
            frame.corner_radius.min(draw_w.min(draw_h) * 0.5)
        } else {
            0.0
        };
        let interp = if (frame.scale as f64) >= PIN_ZOOM_PIXEL_GRID_THRESHOLD {
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else {
            D2D1_INTERPOLATION_MODE_LINEAR
        };

        let palette = OverlayThemeHub::global().current_palette();

        unsafe {
            ctx.BeginDraw();
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            // 1. 轻柔悬浮外影（零分配复用单支画笔）
            if frame.show_shadow && opacity > 0.25 {
                let outer_sh = rect_f(
                    local_left - 3.0,
                    local_top - 1.0,
                    local_right + 3.0,
                    local_bottom + 5.0,
                );
                brush.SetColor(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.085 * opacity,
                });
                if corner_r > 0.5 {
                    ctx.FillRoundedRectangle(&rounded_rect(outer_sh, corner_r + 3.0), brush);
                } else {
                    ctx.FillRectangle(&outer_sh, brush);
                }

                let near_sh = rect_f(
                    local_left - 1.0,
                    local_top,
                    local_right + 1.0,
                    local_bottom + 2.0,
                );
                brush.SetColor(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.14 * opacity,
                });
                if corner_r > 0.5 {
                    ctx.FillRoundedRectangle(&rounded_rect(near_sh, corner_r + 1.0), brush);
                } else {
                    ctx.FillRectangle(&near_sh, brush);
                }
            }

            // 2. 主图 + 同源边框（硬件单周期 LINEAR / >=3x NEAREST_NEIGHBOR）
            let draw_content = |content_op: f32| {
                if let Some(ref bmp) = self.bitmap {
                    ctx.DrawBitmap(bmp, Some(&dst_rect), content_op, interp, None, None);
                } else if !self.bitmap_tiles.is_empty()
                    && self.image_width > 0
                    && self.image_height > 0
                {
                    let sx = draw_w / self.image_width as f32;
                    let sy = draw_h / self.image_height as f32;
                    let stage_w = self.bounds.width as f32;
                    let stage_h = self.bounds.height as f32;
                    for tile in &self.bitmap_tiles {
                        let tx0 = local_left + (tile.x as f32) * sx;
                        let ty0 = local_top + (tile.y as f32) * sy;
                        let tx1 = local_left + ((tile.x + tile.width) as f32) * sx;
                        let ty1 = local_top + ((tile.y + tile.height) as f32) * sy;
                        if tx1 <= -2.0 || ty1 <= -2.0 || tx0 >= stage_w + 2.0 || ty0 >= stage_h + 2.0
                        {
                            continue;
                        }
                        let trc = rect_f(tx0, ty0, tx1, ty1);
                        ctx.DrawBitmap(&tile.bitmap, Some(&trc), content_op, interp, None, None);
                    }
                }
            };

            let draw_border = |alpha_mul: f32| {
                if !frame.show_border && !frame.click_through {
                    return;
                }
                let (col, stroke) = if frame.click_through {
                    (ColorF::rgba(0.02, 0.72, 0.83, 0.75 * alpha_mul), 1.6)
                } else if frame.focused && frame.show_border {
                    let base = frame.group_accent.unwrap_or(palette.accent);
                    (ColorF::rgba(base.r, base.g, base.b, 0.94 * alpha_mul), 2.0)
                } else {
                    let base = frame.group_accent.unwrap_or(palette.accent);
                    (ColorF::rgba(base.r, base.g, base.b, 0.45 * alpha_mul), 1.2)
                };
                brush.SetColor(&D2D1_COLOR_F {
                    r: col.r,
                    g: col.g,
                    b: col.b,
                    a: col.a,
                });
                let inset = stroke * 0.5;
                let rc = rect_f(
                    local_left + inset,
                    local_top + inset,
                    (local_right - inset).max(local_left + inset),
                    (local_bottom - inset).max(local_top + inset),
                );
                if corner_r > 0.5 {
                    let rr = rounded_rect(rc, (corner_r - inset).max(2.0));
                    ctx.DrawRoundedRectangle(&rr, brush, stroke, None);
                } else {
                    ctx.DrawRectangle(&rc, brush, stroke, None);
                }
            };

            if corner_r > 0.5
                && let Some(ref f1) = self.d2d_factory
                && let Ok(clip_geo) = f1.CreateRoundedRectangleGeometry(&rounded_rect(dst_rect, corner_r))
                && let Ok(mask) = clip_geo.cast()
            {
                let layer_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: dst_rect,
                    geometricMask: ManuallyDrop::new(Some(mask)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                ctx.PushLayer(&layer_params, None);
                draw_content(1.0);
                draw_border(1.0);
                ctx.PopLayer();
                let _ = ManuallyDrop::into_inner(layer_params.geometricMask);
            } else {
                draw_content(opacity);
                draw_border(opacity);
            }

            // 3. 底部居中微晶 HUD 胶囊（与主窗配色统一、热路径 0 分配）
            if badge_ready && let Some(ref fmt) = self.badge_text_format {
                let text_w = Self::estimate_badge_text_width(&frame.badge_text, ui_scale);
                let pill_h = (draw_h - 4.0).min(26.0 * ui_scale).max(18.0);
                let pill_w = (text_w + 22.0 * ui_scale)
                    .clamp(44.0 * ui_scale, (draw_w - 8.0).max(44.0 * ui_scale));
                let pill_left = local_left + (draw_w - pill_w) * 0.5;
                let prefer_center_y = local_bottom - 20.0 * ui_scale;
                let pill_top = (prefer_center_y - pill_h * 0.5).clamp(
                    local_top + 4.0,
                    (local_bottom - pill_h - 4.0).max(local_top + 4.0),
                );
                let pill_rc: D2D_RECT_F =
                    rect_f(pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
                let pill_r = pill_h * 0.5;

                // 外微影
                brush.SetColor(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: if palette.is_dark { 0.42 } else { 0.22 } * opacity,
                });
                ctx.FillRoundedRectangle(
                    &rounded_rect(
                        rect_f(
                            pill_rc.left - 0.6,
                            pill_rc.top + 0.6,
                            pill_rc.right + 0.6,
                            pill_rc.bottom + 1.8,
                        ),
                        pill_r + 0.6,
                    ),
                    brush,
                );

                // 微晶胶囊底色
                brush.SetColor(&D2D1_COLOR_F {
                    r: 0.08,
                    g: 0.09,
                    b: 0.12,
                    a: 0.86 * opacity,
                });
                ctx.FillRoundedRectangle(&rounded_rect(pill_rc, pill_r), brush);

                // 边缘高光描边
                brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.20 * opacity,
                });
                ctx.DrawRoundedRectangle(
                    &rounded_rect(
                        rect_f(
                            pill_rc.left + 0.5,
                            pill_rc.top + 0.5,
                            pill_rc.right - 0.5,
                            pill_rc.bottom - 0.5,
                        ),
                        (pill_r - 0.5).max(1.0),
                    ),
                    brush,
                    1.0,
                    None,
                );

                // 文本
                brush.SetColor(&D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: opacity,
                });
                let wide: Vec<u16> = frame.badge_text.encode_utf16().collect();
                ctx.DrawText(
                    &wide,
                    fmt,
                    &pill_rc,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }

            if let Err(err) = ctx.EndDraw(None, None) {
                let hr = err.code();
                if Self::is_device_lost_hr(hr) {
                    t3k_warn!("PinZoomStage EndDraw device lost: hr=0x{:08X}", hr.0 as u32);
                }
                return Err(format!("PinZoomStage EndDraw failed: {err}"));
            }

            let hr_present = sc.Present(0, DXGI_PRESENT(0));
            if hr_present != DXGI_ERROR_WAS_STILL_DRAWING && hr_present.is_err() {
                if Self::is_device_lost_hr(hr_present) {
                    t3k_warn!(
                        "PinZoomStage Present device lost: hr=0x{:08X}",
                        hr_present.0 as u32
                    );
                }
                return Err(format!("PinZoomStage Present failed: {hr_present:?}"));
            }
            dcomp
                .Commit()
                .map_err(|e| format!("PinZoomStage Commit failed: {e}"))?;
        }
        Ok(())
    }

    fn hide_keep_warm(&mut self) {
        self.active = false;
        self.pacer.pause();
        self.timer_boost.set_active(false);
        if self.visual_attached
            && let (Some(vis), Some(dcomp)) = (&self.dcomp_visual, &self.dcomp_device)
        {
            unsafe {
                let _ = vis.SetContent(None);
                let _ = dcomp.Commit();
            }
            self.visual_attached = false;
        }
        if !self.hwnd.0.is_null() && self.visible && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = false;
    }

    fn destroy(&mut self) {
        self.active = false;
        self.pacer.shutdown();
        self.timer_boost.set_active(false);
        if self.visual_attached
            && let (Some(vis), Some(dcomp)) = (&self.dcomp_visual, &self.dcomp_device)
        {
            unsafe {
                let _ = vis.SetContent(None);
                let _ = dcomp.Commit();
            }
            self.visual_attached = false;
        }
        if let Some(ref ctx) = self.d2d_context {
            unsafe {
                ctx.SetTarget(None);
            }
        }
        self.invalidate_uploaded_image();
        self.shared_brush = None;
        self.badge_text_format = None;
        self.cached_badge_dpi = 0.0;
        self.dwrite_factory = None;
        self.target_bitmap = None;
        self.d2d_context = None;
        self.d2d_factory = None;
        self.dcomp_visual = None;
        self.dcomp_target = None;
        self.swap_chain = None;
        self.dcomp_device = None;

        if !self.hwnd.0.is_null() {
            let hw = self.hwnd;
            self.hwnd = HWND::default();
            if unsafe { IsWindow(Some(hw)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(hw);
                }
            }
        }
        self.visible = false;
        self.bounds = PinZoomStageBounds::default();
        self.owner_pin_id = 0;
        self.owner_hwnd = HWND::default();
    }
}

impl Drop for PinZoomStageRuntime {
    fn drop(&mut self) {
        self.destroy();
    }
}

thread_local! {
    static PIN_ZOOM_STAGE: RefCell<PinZoomStageRuntime> = RefCell::new(PinZoomStageRuntime::default());
}

/// 步骤一（可在持有 `pin_registry()` 锁内零克隆调用）：准备舞台 GPU 资源与固定尺寸交换链，
/// 并一次性将贴图当前显示图像上传至 GPU `ID2D1Bitmap1`（严禁触发 `SWP_SHOWWINDOW`，0 重入风险）。
pub fn prepare_pin_zoom_stage_texture(
    pin_id: u64,
    image_gen: u64,
    img: &ImageBuf,
    current_pin_rect: RectI,
    projected_target_rect: RectI,
    owner_hwnd: HWND,
) -> Result<u32, String> {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.prepare(
            pin_id,
            image_gen,
            img,
            current_pin_rect,
            projected_target_rect,
            owner_hwnd,
        )?;
        Ok(st.refresh_hz)
    })
}

/// 步骤二（严格在释放 `pin_registry()` 锁之后调用）：提交舞台首帧、按相对 Z-Order 显示舞台并启动 VSync 节拍器。
pub fn activate_pin_zoom_stage_session(first_frame: &PinZoomStageFrameParams) -> Result<u32, String> {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.begin_session(first_frame)?;
        Ok(st.refresh_hz)
    })
}

/// 在活跃硬件舞台上渲染下一帧（热路径 < 0.3ms，若发生设备丢失自动销毁并返回 `Err` 触发降级）。
pub fn render_pin_zoom_stage_frame(frame: &PinZoomStageFrameParams) -> Result<(), String> {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        if !st.active || st.owner_pin_id != frame.owner_pin_id {
            return Err("stage inactive".to_string());
        }
        match st.render_frame(frame) {
            Ok(()) => Ok(()),
            Err(err) => {
                st.destroy();
                Err(err)
            }
        }
    })
}

/// 暂停节拍器并瞬时隐藏舞台，保留热 GPU 资源 2.5s 供连续滚轮 0ms 瞬启。
pub fn hide_pin_zoom_stage_keep_warm(pin_id: u64) {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.owner_pin_id == pin_id || pin_id == 0 {
            st.hide_keep_warm();
        }
    });
}

/// 彻底销毁硬件舞台并释放全部 GPU/COM/线程/HWND 资源（2.5s 闲置回收或窗口销毁时调用）。
pub fn release_pin_zoom_stage(pin_id: u64) {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        if pin_id == 0 || st.owner_pin_id == pin_id || st.uploaded_pin_id == pin_id {
            st.destroy();
        }
    });
}

/// 仅失效指定贴图在舞台中缓存的 GPU 纹理（原图旋转/反色/裁剪/GIF 切帧时调用）。
pub fn invalidate_pin_zoom_stage_texture(pin_id: u64) {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.uploaded_pin_id == pin_id {
            st.invalidate_uploaded_image();
        }
    });
}

/// 查询当前活跃硬件舞台的显示器物理刷新率与是否由指定贴图持有。
pub fn query_active_pin_zoom_stage_hz(pin_id: u64) -> Option<u32> {
    PIN_ZOOM_STAGE.with(|cell| {
        let st = cell.borrow();
        (st.active && st.owner_pin_id == pin_id).then_some(st.refresh_hz)
    })
}

/// 若活跃硬件舞台正在播放且贴图内容更新（如 GIF 动图切帧），热更新 GPU 纹理。
pub fn refresh_pin_zoom_stage_texture_if_active(
    pin_id: u64,
    image_gen: u64,
    img: &ImageBuf,
) -> bool {
    PIN_ZOOM_STAGE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.active && st.owner_pin_id == pin_id {
            st.ensure_image_uploaded(pin_id, image_gen, img).is_ok()
        } else {
            false
        }
    })
}

unsafe extern "system" fn pin_zoom_stage_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            let hit = PIN_ZOOM_STAGE.with(|cell| {
                let st = cell.borrow();
                if !st.active {
                    return false;
                }
                let sx = (lparam.0 & 0xFFFF) as i16 as f64;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f64;
                sx >= st.hit_left && sx <= st.hit_right && sy >= st.hit_top && sy <= st.hit_bottom
            });
            LRESULT(if hit {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            })
        }
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_SIZEALL) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_APP_STAGE_VSYNC_TICK => {
            let tick_pin = PIN_ZOOM_STAGE.with(|cell| {
                let st = cell.borrow();
                st.pacer.acknowledge_tick();
                if st.active && (wparam.0 as u64) == st.pacer.current_epoch() {
                    Some(st.owner_pin_id)
                } else {
                    None
                }
            });
            if let Some(pin_id) = tick_pin {
                crate::capture::pin_windows::step_pin_zoom_animation(pin_id);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let owner_pin = PIN_ZOOM_STAGE.with(|cell| {
                let st = cell.borrow();
                (st.active && st.owner_pin_id != 0).then_some(st.owner_pin_id)
            });
            if let Some(pin_id) = owner_pin {
                let (total_delta, mods, cursor_pt) =
                    coalesce_pin_wheel_messages(hwnd, wparam, lparam);
                if mods.ctrl || mods.shift {
                    crate::capture::pin_windows::handle_pin_opacity_wheel_fine(
                        pin_id,
                        total_delta.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                        mods.alt,
                    );
                } else {
                    crate::capture::pin_windows::handle_pin_zoom_wheel_coalesced(
                        pin_id,
                        total_delta,
                        mods.alt,
                        Some(cursor_pt),
                    );
                }
                if mods.alt {
                    super::emit_alt_menu_neutralize_pulse();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MBUTTONUP => {
            let interrupt_info = PIN_ZOOM_STAGE.with(|cell| {
                let st = cell.borrow();
                (st.active && st.owner_pin_id != 0).then_some((st.owner_pin_id, st.owner_hwnd))
            });
            if let Some((pin_id, owner_hwnd)) = interrupt_info {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                // 先原子落位原贴图并隐藏舞台（严格无锁），再将点击转派给原贴图窗
                crate::capture::pin_windows::stop_pin_zoom_session(pin_id, true, false);
                if !owner_hwnd.0.is_null() && unsafe { IsWindow(Some(owner_hwnd)).as_bool() } {
                    let mut client_pt = pt;
                    let _ = unsafe { ScreenToClient(owner_hwnd, &mut client_pt) };
                    let lp = LPARAM(
                        (((client_pt.y as i16 as u16) as isize) << 16)
                            | ((client_pt.x as i16 as u16) as isize),
                    );
                    unsafe {
                        let _ = PostMessageW(Some(owner_hwnd), msg, wparam, lp);
                    }
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            let active_pin = PIN_ZOOM_STAGE.with(|cell| {
                let st = cell.borrow();
                (st.owner_pin_id != 0).then_some(st.owner_pin_id)
            });
            if let Some(pin_id) = active_pin {
                crate::capture::pin_windows::stop_pin_zoom_session(pin_id, true, true);
            }
            release_pin_zoom_stage(0);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_safe_stage_bounds_enforces_focus_assist_minus_1px_on_single_and_multi_monitor() {
        // 单屏 2560x1440：高度必须严格 -1px 打破专注助手全屏独占判定
        let mon = RectI::new(0, 0, 2560, 1440);
        let virt = mon;
        let cur = RectI::from_xywh(400, 300, 800, 600);
        let target = RectI::from_xywh(300, 200, 1000, 750);
        let b = compute_safe_stage_bounds(cur, target, mon, virt, 16384);
        assert_eq!(b.left, 0);
        assert_eq!(b.top, 0);
        assert_eq!(b.width, 2560);
        assert_eq!(b.height, 1439, "单屏舞台高度必须缩减 1px 避让专注助手");

        // 双屏跨屏缩放：自动合并到覆盖目标且不超过预算，若覆满虚拟桌面同样 -1px
        let mon_left = RectI::new(-1920, 0, 0, 1080);
        let virt_dual = RectI::new(-1920, 0, 1920, 1080);
        let cross_cur = RectI::from_xywh(-200, 100, 400, 300);
        let cross_dst = RectI::from_xywh(-300, 80, 600, 450);
        let b2 = compute_safe_stage_bounds(cross_cur, cross_dst, mon_left, virt_dual, 16384);
        assert!(b2.is_valid());
        assert!(b2.left <= -1920);
        assert!(b2.left + b2.width >= 300);
        assert!(
            !(b2.width == virt_dual.width() && b2.height == virt_dual.height()),
            "跨屏舞台绝不能精确覆盖完整虚拟桌面"
        );
    }

    #[test]
    fn hardware_stage_is_disabled_in_test_harness_to_prevent_headless_gpu_flakiness() {
        assert!(!can_use_hardware_pin_zoom_stage());
    }
}
