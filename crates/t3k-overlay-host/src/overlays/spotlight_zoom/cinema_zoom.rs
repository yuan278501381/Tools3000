//! 电影级平滑交互放大引擎 (`spotlight_zoom/cinema_zoom.rs`)。
//!
//! 职责边界（1:1 对照 `CinemaZoomEngine.cpp` & `CinemaZoomInputPolicy.h`）：
//! - 纯按需惰性加载 `Magnification.dll`（委托 `t3k_overlays::MagnificationApi::load_lazy`，绝对 0 静态导入）；
//! - 退场（含 `Esc` / `WM_CLOSE` / `Drop`）100% 确定性恢复 `MagShowSystemCursor(TRUE)`、
//!   归零 `MagSetFullscreenTransform(1.0, 0, 0)`、输出 `[CinemaZoom] Session ended and reset to 1.0x cleanly`；
//! - 若环境不支持系统放大（如无头/RDP），输出 `[CinemaZoom] MagInitialize failed` 并无缝切换软件桌面采样放大路径；
//! - 桌面底图采样强制执行 `WDA_EXCLUDEFROMCAPTURE` + 抓图前隐藏自身覆盖窗，保证 0 递归自拍；
//! - 导出纯函数 `render_cinemazoom_scene_d2d` & `render_cinemazoom_badge_d2d` 供实机与 `--snapshot-phase4` 共享。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use t3k_graphics::{
    FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_overlays::{
    CinemaZoomConfig, CinemaZoomEngine, CinemaZoomInputPolicy, CinemaZoomInputTrack,
    CinemaZoomPhase, MagnificationApi,
};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, ID2D1Bitmap, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
    SetUnhandledExceptionFilter,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, IsWindow, IsWindowVisible, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
    SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
    SW_SHOWNOACTIVATE, ShowWindow,
};
use windows::core::BOOL;

// 进程级无锁崩溃兜底句柄（绝不在异常处理期申请锁或堆内存，防止放大态异常退出锁死桌面与隐藏光标）
static CRASH_RESET_MAG_TRANSFORM_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_ZOOM_ENGAGED: AtomicBool = AtomicBool::new(false);
static CRASH_RESET_INPUT_TRANSFORM_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_INPUT_TRANSFORM_ENGAGED: AtomicBool = AtomicBool::new(false);
static CRASH_SHOW_SYSTEM_CURSOR_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_SYSTEM_CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static CRASH_PREV_FILTER_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_GUARD_INSTALLED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn cinema_zoom_crash_reset_filter(ep: *const EXCEPTION_POINTERS) -> i32 {
    if CRASH_INPUT_TRANSFORM_ENGAGED.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_RESET_INPUT_TRANSFORM_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(BOOL, *const RECT, *const RECT) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let empty = RECT::default();
            let _ = unsafe { fn_ptr(BOOL(0), &empty, &empty) };
        }
    }
    if CRASH_SYSTEM_CURSOR_HIDDEN.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_SHOW_SYSTEM_CURSOR_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(BOOL) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let _ = unsafe { fn_ptr(BOOL(1)) };
        }
    }
    if CRASH_ZOOM_ENGAGED.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_RESET_MAG_TRANSFORM_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(f32, i32, i32) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let _ = unsafe { fn_ptr(1.0, 0, 0) };
        }
    }
    let prev_ptr = CRASH_PREV_FILTER_FN.load(Ordering::Acquire);
    if prev_ptr != 0 {
        let prev_fn: unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32 =
            unsafe { std::mem::transmute(prev_ptr) };
        return unsafe { prev_fn(ep) };
    }
    EXCEPTION_CONTINUE_SEARCH
}

fn install_cinema_zoom_crash_guard_once(api: &MagnificationApi) {
    let (tf_ptr, in_ptr, cur_ptr) = api.raw_crash_reset_ptrs();
    CRASH_RESET_MAG_TRANSFORM_FN.store(tf_ptr, Ordering::Release);
    CRASH_RESET_INPUT_TRANSFORM_FN.store(in_ptr, Ordering::Release);
    CRASH_SHOW_SYSTEM_CURSOR_FN.store(cur_ptr, Ordering::Release);
    if CRASH_GUARD_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let prev: LPTOP_LEVEL_EXCEPTION_FILTER =
            unsafe { SetUnhandledExceptionFilter(Some(cinema_zoom_crash_reset_filter)) };
        if let Some(f) = prev {
            CRASH_PREV_FILTER_FN.store(f as usize, Ordering::Release);
        }
    }
}

use crate::native_win::{
    apply_display_affinity, capture_virtual_screen_bgra, rect_f_to_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d, draw_rounded_rect,
    overlay_dpi_scaled_font_px, overlay_text_format, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// `/spotlight/doubleCtrlMode` 三态路由模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CinemaZoomMode {
    #[default]
    Spotlight,
    CinemaZoom,
    CinemaZoomRing,
}

impl CinemaZoomMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cinema_zoom" | "cinemazoom" => Self::CinemaZoom,
            "cinema_zoom_ring" | "cinemazoomring" | "ring" => Self::CinemaZoomRing,
            _ => Self::Spotlight,
        }
    }

    #[allow(dead_code)]
    pub const fn is_cinema_zoom(self) -> bool {
        matches!(self, Self::CinemaZoom | Self::CinemaZoomRing)
    }

    pub const fn is_ring_companion(self) -> bool {
        matches!(self, Self::CinemaZoomRing)
    }
}

/// 系统级 `Magnification.dll` 会话守卫（保障 `Drop` 时 100% 还原硬件系统光标与 1.0x 归零）。
pub struct MagnificationSession {
    initialized: bool,
    input_transform_active: bool,
    input_transform_denied: bool,
    system_cursor_hidden: bool,
    session_active: bool,
}

impl Default for MagnificationSession {
    fn default() -> Self {
        Self::new()
    }
}

impl MagnificationSession {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            input_transform_active: false,
            input_transform_denied: false,
            system_cursor_hidden: false,
            session_active: false,
        }
    }

    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    #[allow(dead_code)]
    pub const fn is_system_cursor_hidden(&self) -> bool {
        self.system_cursor_hidden
    }

    /// Track 2 同步虚拟光标是否激活（硬件放大已启用且系统光标已隐藏）。
    pub const fn needs_virtual_cursor(&self) -> bool {
        self.initialized && self.system_cursor_hidden
    }

    /// Track 1 原生输入变换是否激活。
    #[allow(dead_code)]
    pub const fn is_native_input_transform_active(&self) -> bool {
        self.initialized && self.input_transform_active
    }

    /// 首次实际触发时惰性初始化 `Magnification.dll`（失败时自动降级，绝不崩溃）。
    pub fn begin_session(&mut self) -> bool {
        self.session_active = true;
        if self.initialized {
            return true;
        }
        let Some(api) = MagnificationApi::load_lazy() else {
            t3k_warn!("[CinemaZoom] MagInitialize failed: Magnification.dll unavailable");
            t3k_logging::flush_global_logger();
            return false;
        };
        install_cinema_zoom_crash_guard_once(api);
        if !api.initialize() {
            t3k_warn!("[CinemaZoom] MagInitialize failed: MagInitialize() returned FALSE");
            t3k_logging::flush_global_logger();
            return false;
        }
        // 启用硬件双线性平滑滤波（1:1 对照 main:CinemaZoomEngine.cpp:458，消除放大像素锯齿）
        let _ = api.set_fullscreen_use_bitmap_smoothing(true);
        CRASH_ZOOM_ENGAGED.store(true, Ordering::Release);
        self.initialized = true;
        true
    }

    /// 将弹簧计算后的缩放与视口原点提交给系统 Magnification API。
    pub fn apply_transform(
        &mut self,
        zoom: f32,
        origin_x: i32,
        origin_y: i32,
        primary_w: i32,
        primary_h: i32,
    ) -> CinemaZoomInputTrack {
        if !self.initialized {
            return CinemaZoomInputTrack::None;
        }
        let Some(api) = MagnificationApi::load_lazy() else {
            return CinemaZoomInputTrack::None;
        };
        if !api.set_fullscreen_transform(zoom.max(1.0), origin_x, origin_y) {
            return CinemaZoomInputTrack::None;
        }

        let zoom_engaged = zoom > 1.01;
        if !zoom_engaged {
            self.disarm_input_and_cursor(api);
            return CinemaZoomInputTrack::None;
        }

        let mut native_ok = false;
        if api.has_input_transform() && !self.input_transform_denied {
            let rects = CinemaZoomInputPolicy::compute_input_transform_rects(
                origin_x, origin_y, zoom, primary_w, primary_h,
            );
            if rects.valid {
                if api.set_input_transform(true, rects.src_rect, rects.dest_rect) {
                    native_ok = true;
                    self.input_transform_active = true;
                    CRASH_INPUT_TRANSFORM_ENGAGED.store(true, Ordering::Release);
                    if self.system_cursor_hidden {
                        let _ = api.show_system_cursor(true);
                        self.system_cursor_hidden = false;
                        CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
                    }
                } else {
                    self.input_transform_active = false;
                    self.input_transform_denied = true;
                    CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
                }
            }
        }

        let decision = CinemaZoomInputPolicy::resolve_input_track_policy(
            zoom_engaged,
            api.has_input_transform(),
            self.input_transform_denied,
            native_ok,
            api.has_show_system_cursor(),
        );
        if decision.should_hide_system_cursor
            && !self.system_cursor_hidden
            && api.show_system_cursor(false)
        {
            self.system_cursor_hidden = true;
            CRASH_SYSTEM_CURSOR_HIDDEN.store(true, Ordering::Release);
        }
        decision.track
    }

    fn disarm_input_and_cursor(&mut self, api: &MagnificationApi) {
        if self.input_transform_active {
            let empty = RectI::default();
            let _ = api.set_input_transform(false, empty, empty);
            self.input_transform_active = false;
        }
        CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
        if self.system_cursor_hidden {
            let _ = api.show_system_cursor(true);
            self.system_cursor_hidden = false;
        }
        CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
    }

    /// 确定性收尾：100% 恢复 `MagShowSystemCursor(TRUE)`、重置 1.0x 变换并卸载 Magnification 上下文。
    pub fn end_session(&mut self) -> bool {
        let was_active = self.session_active || self.initialized || self.system_cursor_hidden;
        if let Some(api) = MagnificationApi::load_lazy() {
            if self.input_transform_active
                || CRASH_INPUT_TRANSFORM_ENGAGED.swap(false, Ordering::AcqRel)
            {
                let empty = RectI::default();
                let _ = api.set_input_transform(false, empty, empty);
                self.input_transform_active = false;
            }
            if self.system_cursor_hidden || CRASH_SYSTEM_CURSOR_HIDDEN.swap(false, Ordering::AcqRel)
            {
                let _ = api.show_system_cursor(true);
                self.system_cursor_hidden = false;
            }
            if self.initialized || CRASH_ZOOM_ENGAGED.swap(false, Ordering::AcqRel) {
                let _ = api.set_fullscreen_transform(1.0, 0, 0);
                if self.initialized {
                    let _ = api.uninitialize();
                }
                self.initialized = false;
            }
        } else {
            self.input_transform_active = false;
            self.system_cursor_hidden = false;
            self.initialized = false;
            CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
            CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
            CRASH_ZOOM_ENGAGED.store(false, Ordering::Release);
        }
        self.session_active = false;
        if was_active {
            t3k_info!("[CinemaZoom] Session ended and reset to 1.0x cleanly");
            t3k_logging::flush_global_logger();
        }
        was_active
    }
}

impl Drop for MagnificationSession {
    fn drop(&mut self) {
        if self.session_active || self.initialized || self.system_cursor_hidden {
            let _ = self.end_session();
        }
    }
}

/// 实时查询主屏宽高与多屏虚拟桌面包围盒（1:1 对齐 `v1.7.25:CinemaZoomEngine.cpp:getPrimaryAndVirtualBounds`）。
#[inline]
fn query_primary_and_virtual_bounds() -> (i32, i32, RectI) {
    let pw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let ph = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(pw);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(ph);
    (pw, ph, RectI::from_xywh(vx, vy, vw, vh))
}

struct CinemaZoomWorkerCtrl {
    engine: CinemaZoomEngine,
    reduced_motion: bool,
    immediate_reset: bool,
    cursor_moved_wake: bool,
}

struct CinemaZoomWorkerShared {
    ctrl: Mutex<CinemaZoomWorkerCtrl>,
    cv: Condvar,
    viewport: Mutex<Option<RectI>>,
    running: AtomicBool,
    mag_ready: AtomicBool,
    settled: AtomicBool,
    needs_virtual_cursor: AtomicBool,
    session_ended: AtomicBool,
    /// `f32::to_bits` 原子快照，主线程 1ns 无锁读取最新缩放倍率。
    visible_zoom_bits: AtomicU32,
    /// 每次 `MagSetFullscreenTransform` 或虚拟光标状态更新递增，驱动主线程按需重绘。
    transform_seq: AtomicU64,
}

/// 独立高优 VSync (`DwmFlush`) 电影运镜工作器（1:1 复刻 `v1.7.25` `CinemaZoomEngine::workerLoop`）。
///
/// 核心收益：
/// 1. 运镜物理弹簧 + `GetCursorPos` + `MagSetFullscreenTransform` 严格在独立高优线程上由
///    `DwmFlush()` 逐帧锁相（60/120/144/240Hz 零拍频微卡顿），彻底与 P3 主线程 UI 重绘解耦；
/// 2. 静止稳态自动切入 `Condvar::wait_timeout(16ms/33ms)` 极低功耗等待，光标移动/滚轮/退场 0ms 瞬醒；
/// 3. 退场与 `Drop` 100% 确定性归零 `1.0x` 并恢复硬件系统光标。
pub struct CinemaZoomWorker {
    shared: Arc<CinemaZoomWorkerShared>,
    handle: Option<JoinHandle<()>>,
}

impl Default for CinemaZoomWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl CinemaZoomWorker {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(CinemaZoomWorkerShared {
                ctrl: Mutex::new(CinemaZoomWorkerCtrl {
                    engine: CinemaZoomEngine::new(),
                    reduced_motion: false,
                    immediate_reset: false,
                    cursor_moved_wake: false,
                }),
                cv: Condvar::new(),
                viewport: Mutex::new(None),
                running: AtomicBool::new(false),
                mag_ready: AtomicBool::new(false),
                settled: AtomicBool::new(false),
                needs_virtual_cursor: AtomicBool::new(false),
                session_ended: AtomicBool::new(false),
                visible_zoom_bits: AtomicU32::new(1.0f32.to_bits()),
                transform_seq: AtomicU64::new(0),
            }),
            handle: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::Acquire)
    }

    pub fn is_hardware_ready(&self) -> bool {
        self.shared.running.load(Ordering::Acquire) && self.shared.mag_ready.load(Ordering::Acquire)
    }

    pub fn needs_virtual_cursor(&self) -> bool {
        self.shared.running.load(Ordering::Acquire)
            && self.shared.needs_virtual_cursor.load(Ordering::Acquire)
    }

    pub fn current_visible_zoom(&self) -> f32 {
        let z = f32::from_bits(self.shared.visible_zoom_bits.load(Ordering::Acquire));
        if z.is_finite() && z >= 1.0 { z } else { 1.0 }
    }

    pub fn visible_viewport(&self) -> Option<RectI> {
        *self.shared.viewport.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn transform_seq(&self) -> u64 {
        self.shared.transform_seq.load(Ordering::Acquire)
    }

    pub fn take_session_ended(&self) -> bool {
        self.shared.session_ended.swap(false, Ordering::AcqRel)
    }

    pub fn phase(&self) -> CinemaZoomPhase {
        self.shared
            .ctrl
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .engine
            .phase()
    }

    /// 启动或续用独立 VSync 运镜线程；返回 `true` 表示硬件 `Magnification` 会话初始化成功。
    pub fn start_or_activate(
        &mut self,
        anchor_pt: (i32, i32),
        config: CinemaZoomConfig,
        reduced_motion: bool,
    ) -> bool {
        if self.shared.running.load(Ordering::Acquire) {
            if let Ok(mut c) = self.shared.ctrl.lock() {
                c.reduced_motion = reduced_motion;
                c.immediate_reset = false;
                c.cursor_moved_wake = true;
                c.engine.activate(anchor_pt, config);
            }
            self.shared.session_ended.store(false, Ordering::Release);
            self.shared.cv.notify_all();
            return self.shared.mag_ready.load(Ordering::Acquire);
        }

        // 先回收可能已自然结束但尚未 join 的旧线程句柄
        if let Some(old) = self.handle.take() {
            let _ = old.join();
        }

        {
            let mut c = self.shared.ctrl.lock().unwrap_or_else(|p| p.into_inner());
            c.engine = CinemaZoomEngine::new();
            c.engine.activate(anchor_pt, config);
            c.reduced_motion = reduced_motion;
            c.immediate_reset = false;
            c.cursor_moved_wake = true;
        }
        *self.shared.viewport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.shared.mag_ready.store(false, Ordering::Release);
        self.shared.settled.store(false, Ordering::Release);
        self.shared.needs_virtual_cursor.store(false, Ordering::Release);
        self.shared.session_ended.store(false, Ordering::Release);
        self.shared.visible_zoom_bits.store(1.0f32.to_bits(), Ordering::Release);
        self.shared.running.store(true, Ordering::Release);

        let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<bool>(1);
        let shared = Arc::clone(&self.shared);
        let Ok(handle) = thread::Builder::new()
            .name("t3k-cinema-zoom-vsync".to_string())
            .spawn(move || Self::worker_loop(shared, anchor_pt, init_tx))
        else {
            self.shared.running.store(false, Ordering::Release);
            return false;
        };
        self.handle = Some(handle);

        let mag_ok = init_rx
            .recv_timeout(Duration::from_millis(1200))
            .unwrap_or(false);
        if !mag_ok {
            self.stop_immediate();
        }
        mag_ok
    }

    pub fn request_zoom_out(&self) {
        if !self.shared.running.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut c) = self.shared.ctrl.lock() {
            c.engine.dismiss(false);
        }
        self.shared.cv.notify_all();
    }

    pub fn adjust_zoom_by_wheel(&self, wheel_delta: i32) -> f32 {
        let mut next = 2.0;
        if let Ok(mut c) = self.shared.ctrl.lock() {
            c.engine.adjust_zoom_by_wheel(wheel_delta);
            next = c.engine.current_target_zoom();
        }
        self.shared.cv.notify_all();
        next
    }

    pub fn reset_zoom_to_configured(&self) -> f32 {
        let mut next = 2.0;
        if let Ok(mut c) = self.shared.ctrl.lock() {
            c.engine.reset_zoom_to_configured();
            next = c.engine.configured_target_zoom();
        }
        self.shared.cv.notify_all();
        next
    }

    pub fn update_config(&self, config: CinemaZoomConfig, reduced_motion: bool) {
        if let Ok(mut c) = self.shared.ctrl.lock() {
            c.reduced_motion = reduced_motion;
            c.engine.update_config(config);
        }
        self.shared.cv.notify_all();
    }

    pub fn set_follow_cursor_paused(&self, paused: bool) {
        if let Ok(mut c) = self.shared.ctrl.lock() {
            let prev = c.engine.is_follow_cursor_paused();
            c.engine.set_follow_cursor_paused(paused);
            if prev && !paused {
                c.cursor_moved_wake = true;
            }
        }
        if !paused {
            self.shared.cv.notify_all();
        }
    }

    pub fn notify_cursor_moved(&self) {
        if !self.shared.running.load(Ordering::Relaxed) {
            return;
        }
        if self.shared.settled.load(Ordering::Acquire) {
            if let Ok(mut c) = self.shared.ctrl.try_lock() {
                if !c.engine.is_follow_cursor_paused() {
                    c.cursor_moved_wake = true;
                    self.shared.cv.notify_one();
                }
            } else {
                self.shared.cv.notify_one();
            }
        }
    }

    /// 立即中止运镜线程并同步等待 `Magnification` 复位 1.0x 与硬件光标恢复。
    pub fn stop_immediate(&mut self) {
        if let Ok(mut c) = self.shared.ctrl.lock() {
            c.immediate_reset = true;
            c.engine.dismiss(true);
        }
        self.shared.cv.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.shared.running.store(false, Ordering::Release);
        self.shared.mag_ready.store(false, Ordering::Release);
        self.shared.settled.store(false, Ordering::Release);
        self.shared.needs_virtual_cursor.store(false, Ordering::Release);
        self.shared.visible_zoom_bits.store(1.0f32.to_bits(), Ordering::Release);
        *self.shared.viewport.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    fn worker_loop(
        shared: Arc<CinemaZoomWorkerShared>,
        anchor_pt: (i32, i32),
        init_tx: std::sync::mpsc::SyncSender<bool>,
    ) {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
        let mut mag = MagnificationSession::new();
        let mag_ok = mag.begin_session();
        shared.mag_ready.store(mag_ok, Ordering::Release);
        let _ = init_tx.send(mag_ok);
        if !mag_ok {
            shared.running.store(false, Ordering::Release);
            shared.session_ended.store(true, Ordering::Release);
            crate::ipc_dispatch::wake_main_ui_thread();
            return;
        }

        let mut last_applied_zoom: f32 = 1.0;
        let mut last_applied_x: i32 = i32::MIN;
        let mut last_applied_y: i32 = i32::MIN;
        let mut last_cursor_pt = anchor_pt;
        let mut last_frame = Instant::now();

        loop {
            let now = Instant::now();
            let raw_dt = now.duration_since(last_frame).as_secs_f64();
            last_frame = now;
            let dt_sec = if raw_dt.is_finite() && raw_dt > 0.0 {
                raw_dt
            } else {
                1.0 / 60.0
            };

            let (pw, ph, virt_bounds) = query_primary_and_virtual_bounds();
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                last_cursor_pt = (pt.x, pt.y);
            }

            let (step_out, is_settled, follow_cursor, immediate) = {
                let mut c = shared.ctrl.lock().unwrap_or_else(|p| p.into_inner());
                if c.immediate_reset {
                    (None, false, false, true)
                } else {
                    let rm = c.reduced_motion;
                    let step = c
                        .engine
                        .step_frame(dt_sec, last_cursor_pt, pw, ph, virt_bounds, rm);
                    let settled = c.engine.is_settled();
                    let paused = c.engine.is_follow_cursor_paused();
                    (step, settled, !paused, false)
                }
            };

            if immediate {
                break;
            }
            let Some((origin, cur_z)) = step_out else {
                // ZoomingOut 平滑归零 1.0x
                break;
            };

            let changed = (cur_z - last_applied_zoom).abs() >= 0.0005
                || origin.x != last_applied_x
                || origin.y != last_applied_y;
            if changed {
                let prev_vc = mag.needs_virtual_cursor();
                let track = mag.apply_transform(cur_z, origin.x, origin.y, pw, ph);
                last_applied_zoom = cur_z;
                last_applied_x = origin.x;
                last_applied_y = origin.y;

                shared
                    .visible_zoom_bits
                    .store(cur_z.to_bits(), Ordering::Release);
                let vp = CinemaZoomEngine::compute_zoom_visible_viewport_rect(
                    origin.x, origin.y, cur_z, pw, ph,
                );
                *shared.viewport.lock().unwrap_or_else(|p| p.into_inner()) =
                    (cur_z > 1.01).then_some(vp);
                let now_vc = mag.needs_virtual_cursor();
                shared.needs_virtual_cursor.store(now_vc, Ordering::Release);
                if let Ok(mut c) = shared.ctrl.try_lock() {
                    c.engine.update_input_track(t3k_overlays::InputTrackDecision {
                        track,
                        should_try_native_input_transform: false,
                        should_hide_system_cursor: now_vc,
                    });
                }
                if now_vc || prev_vc != now_vc {
                    shared.transform_seq.fetch_add(1, Ordering::AcqRel);
                    crate::ipc_dispatch::wake_main_ui_thread();
                }
            }

            if is_settled {
                shared.settled.store(true, Ordering::Release);
                let wait_dur = Duration::from_millis(if follow_cursor { 16 } else { 33 });
                let c = shared.ctrl.lock().unwrap_or_else(|p| p.into_inner());
                let (mut guard, _) = shared
                    .cv
                    .wait_timeout_while(c, wait_dur, |st| {
                        !st.immediate_reset
                            && !st.cursor_moved_wake
                            && st.engine.phase() == CinemaZoomPhase::Active
                    })
                    .unwrap_or_else(|p| p.into_inner());
                guard.cursor_moved_wake = false;
                drop(guard);
                shared.settled.store(false, Ordering::Release);
            } else {
                shared.settled.store(false, Ordering::Release);
                let flush_t0 = Instant::now();
                let hr = unsafe { DwmFlush() };
                if hr.is_err() || flush_t0.elapsed() < Duration::from_micros(2000) {
                    // RDP / Server 2016 DwmFlush 瞬时返回兜底，防空转
                    thread::sleep(Duration::from_millis(8));
                }
            }
        }

        // 铁甲收尾：先恢复硬件系统光标与 1.0x，再通知主线程清理伴随光环与激光笔
        let _ = mag.end_session();
        *shared.viewport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        shared.needs_virtual_cursor.store(false, Ordering::Release);
        shared
            .visible_zoom_bits
            .store(1.0f32.to_bits(), Ordering::Release);
        shared.settled.store(false, Ordering::Release);
        shared.mag_ready.store(false, Ordering::Release);
        shared.running.store(false, Ordering::Release);
        shared.session_ended.store(true, Ordering::Release);
        shared.transform_seq.fetch_add(1, Ordering::AcqRel);
        crate::ipc_dispatch::wake_main_ui_thread();
    }
}

impl Drop for CinemaZoomWorker {
    fn drop(&mut self) {
        if self.handle.is_some() || self.shared.running.load(Ordering::Acquire) {
            self.stop_immediate();
        }
    }
}

/// 零自拍桌面采样：抓图前对浮层窗强制置 `WDA_EXCLUDEFROMCAPTURE` 并临时隐藏，抓完即刻恢复。
pub fn capture_desktop_excluding_overlays(
    bounds: RectI,
    exclude_hwnds: &[HWND],
) -> Option<ImageBuf> {
    let mut temporarily_hidden: Vec<HWND> = Vec::new();
    for &h in exclude_hwnds {
        if !h.is_invalid() && !h.0.is_null() && unsafe { IsWindow(Some(h)).as_bool() } {
            apply_display_affinity(h, true);
            if unsafe { IsWindowVisible(h).as_bool() } {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                temporarily_hidden.push(h);
            }
        }
    }

    let captured = capture_virtual_screen_bgra(bounds);

    for h in temporarily_hidden {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    captured
}

/// 计算以平滑光标为锚点的放大源裁切窗口（严格钳位至源图像边界，0 越界）。
pub fn compute_zoom_source_rect(
    src_w: f32,
    src_h: f32,
    cursor_local_x: f32,
    cursor_local_y: f32,
    zoom_factor: f32,
) -> RectF {
    let z = zoom_factor.clamp(1.0, 6.0);
    let view_w = (src_w / z).clamp(16.0, src_w.max(16.0));
    let view_h = (src_h / z).clamp(16.0, src_h.max(16.0));
    let max_x = (src_w - view_w).max(0.0);
    let max_y = (src_h - view_h).max(0.0);
    let x = (cursor_local_x - view_w * 0.5).clamp(0.0, max_x);
    let y = (cursor_local_y - view_h * 0.5).clamp(0.0, max_y);
    RectF::from_xywh(x, y, view_w, view_h)
}

/// 纯 D2D 渲染 CinemaZoom 实时桌面放大视口（软件采样降级与快照演示共走同一双线性插值管线）。
#[allow(clippy::too_many_arguments)]
pub fn render_cinemazoom_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    desktop_bg: Option<&ImageBuf>,
    dst_rect: RectF,
    cursor_local: (f32, f32),
    zoom_factor: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let z = zoom_factor.clamp(1.0, 6.0);
    if let Some(img) = desktop_bg
        && img.width() > 0
        && img.height() > 0
        && z > 1.01
    {
        let premul: ImageBuf;
        let (bytes, stride) = match img.format() {
            PixelFormat::Bgra8Premul => (img.as_bytes(), img.stride()),
            _ => {
                premul = img.convert_to(PixelFormat::Bgra8Premul);
                (premul.as_bytes(), premul.stride())
            }
        };
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let sz = D2D_SIZE_U {
            width: img.width(),
            height: img.height(),
        };
        if let Ok(bmp) =
            unsafe { rt.CreateBitmap(sz, Some(bytes.as_ptr().cast()), stride as u32, &props) }
        {
            let src_rc = compute_zoom_source_rect(
                img.width() as f32,
                img.height() as f32,
                cursor_local.0,
                cursor_local.1,
                z,
            );
            let dst_d2d = rect_f_to_d2d(dst_rect);
            let src_d2d = rect_f_to_d2d(src_rc);
            unsafe {
                let bmp_ref: &ID2D1Bitmap = &bmp;
                rt.DrawBitmap(
                    bmp_ref,
                    Some(&dst_d2d),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src_d2d),
                );
            }
        }
    }

    // 镜框柔光边框
    draw_rounded_rect(rt, dst_rect.inset(1.0, 1.0), 12.0, 2.0, palette.accent.with_alpha(0.75));

    // 右上角微晶倍率徽章
    let badge_w = 196.0;
    let badge_h = 36.0;
    let badge_rc = RectF::from_xywh(
        (dst_rect.right - badge_w - 16.0).max(dst_rect.left + 12.0),
        dst_rect.top + 14.0,
        badge_w,
        badge_h,
    );
    render_cinemazoom_badge_d2d(
        gfx,
        rt,
        badge_rc,
        z,
        palette,
        floating_style,
        backdrop,
        i18n,
    );
}

/// 纯 D2D 渲染 CinemaZoom 微晶玻璃倍率徽章（供实时窗口与 `--snapshot-phase4` 共享）。
#[allow(clippy::too_many_arguments)]
pub fn render_cinemazoom_badge_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    zoom_factor: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if !rect.is_valid() {
        return;
    }
    let s = (rect.height() / 36.0).clamp(0.85, 3.0);
    let is_rtl = i18n.is_rtl();
    draw_glass_capsule_d2d(
        rt,
        rect,
        11.0 * s,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let icon_sz = 16.0 * s;
    let icon_rc = rtl_rect(
        rect,
        RectF::from_xywh(
            rect.left + 10.0 * s,
            rect.top + (rect.height() - icon_sz) * 0.5,
            icon_sz,
            icon_sz,
        ),
        is_rtl,
    );
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ToolMagnifier,
        icon_rc,
        palette.accent_text,
        Some((1.8 * s).max(1.5)),
    );

    let title = i18n.tr("平滑放大", "Cinema Zoom");
    let z_str = format!("{:.1}", zoom_factor.max(1.0));
    let zoom_lbl = i18n.tr_fmt("缩放 {0}x", "Zoom {0}x", &[&z_str]);

    let pill_w = 72.0 * s;
    let title_rc = rtl_rect(
        rect,
        RectF::new(
            rect.left + 32.0 * s,
            rect.top,
            rect.right - pill_w - 14.0 * s,
            rect.bottom,
        ),
        is_rtl,
    );
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(12.2, s),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &title, &fmt, title_rc, palette.primary_text);
    }

    let badge_rc = rtl_rect(
        rect,
        RectF::from_xywh(
            rect.right - pill_w - 8.0 * s,
            rect.top + 6.0 * s,
            pill_w,
            rect.height() - 12.0 * s,
        ),
        is_rtl,
    );
    draw_badge_pill_d2d(
        gfx,
        rt,
        badge_rc,
        7.0 * s,
        &zoom_lbl,
        palette.accent_soft_bg,
        Some(palette.accent_border),
        palette.accent_text,
        overlay_dpi_scaled_font_px(11.8, s),
        i18n,
    );
}

impl super::SpotlightZoomHostOverlay {
    /// `P0-A3`: 按当前配置 `/spotlight/doubleCtrlMode` 预览或平滑切换形态（绝不误 toggle 关掉预览）。
    pub fn show_by_configured_mode(&mut self, cursor_pt: (i32, i32)) -> Result<(), String> {
        self.cursor_pt = cursor_pt;
        self.smooth_cursor = (cursor_pt.0 as f32, cursor_pt.1 as f32);
        match self.mode {
            CinemaZoomMode::Spotlight => {
                if self.cinema_zoom_active {
                    self.zoom_worker.stop_immediate();
                    let _ = self.mag_session.end_session();
                    self.cinema_zoom.dismiss(true);
                    self.cinema_zoom_active = false;
                    self.zoom_factor = 1.0;
                    self.desktop_snapshot = None;
                    crate::native_win::hide_native_window("cinema_zoom_overlay", self.zoom_hwnd_raw);
                    self.spotlight.set_cinema_zoom_active(false);
                }
                if self.spotlight.is_spotlight_showing() {
                    self.spotlight.set_target_pos(cursor_pt);
                    self.render_spotlight()?;
                    self.notify_state_changed();
                    Ok(())
                } else {
                    self.trigger_spotlight(cursor_pt, true);
                    Ok(())
                }
            }
            CinemaZoomMode::CinemaZoom | CinemaZoomMode::CinemaZoomRing => {
                let ts = crate::native_win::now_epoch_ms();
                self.spotlight.enter_cinema_zoom_companion(
                    cursor_pt,
                    self.mode.is_ring_companion(),
                    ts,
                );
                if self.cinema_zoom_active {
                    self.spotlight.set_cinema_zoom_active(true);
                    let _ = self.render_spotlight();
                    let _ = self.render_cinema_zoom_frame();
                    self.notify_state_changed();
                    Ok(())
                } else {
                    let target = self.target_zoom_factor.clamp(1.2, 8.0);
                    self.trigger_cinema_zoom(target)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::native_win::{destroy_native_window, lock_test_ui};
    use crate::overlays::spotlight_zoom::{CinemaZoomMode, SpotlightZoomHostOverlay};

    #[test]
    fn spotlight_show_switches_smoothly_across_modes_without_toggling_off() {
        let _ui_guard = lock_test_ui();
        let mut ov = SpotlightZoomHostOverlay::default();
        ov.mode = CinemaZoomMode::CinemaZoom;
        ov.target_zoom_factor = 1.8;
        let _ = ov.show_by_configured_mode((320, 240));
        assert!(ov.cinema_zoom_active, "CinemaZoom mode should activate cinema_zoom_active");

        // Switch smoothly to CinemaZoomRing without toggling off
        ov.mode = CinemaZoomMode::CinemaZoomRing;
        let _ = ov.show_by_configured_mode((340, 260));
        assert!(ov.cinema_zoom_active, "Switching CinemaZoom -> CinemaZoomRing must stay active");

        // Switch smoothly to Spotlight
        ov.mode = CinemaZoomMode::Spotlight;
        let _ = ov.show_by_configured_mode((360, 280));
        assert!(!ov.cinema_zoom_active);
        assert!(ov.spotlight.is_spotlight_showing(), "Switching to Spotlight must show spotlight");

        ov.dismiss_spotlight();
        destroy_native_window("spotlight_overlay", &mut ov.hwnd_raw);
        destroy_native_window("cinema_zoom_overlay", &mut ov.zoom_hwnd_raw);
    }
}


