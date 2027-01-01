//! 电影级平滑交互放大引擎 (`CinemaZoomEngine`) 与双轨输入对齐策略 (`CinemaZoomInputPolicy`)。
//!
//! 架构特性（对照 `CinemaZoomEngine.{h,cpp}` 与 `CinemaZoomInputPolicy.h`）：
//! 1. **零冷启预载**：`Magnification.dll` 严格在首次实际触发时经 `LoadLibraryW` + `GetProcAddress` 惰性加载；
//! 2. **3 通道解析临界阻尼物理弹簧** (`zoom`, `center_x`, `center_y`)：0 过冲不眩晕；
//! 3. **双轨输入对齐 (`#494`)**：优先 Track 1 (`MagSetInputTransform`)，无 UIAccess 时自动降级
//!    Track 2（隐藏错位硬件光标 + 0.0px 热点对齐同步虚拟光标，含黑白双底 2-Pass XOR 反色光标提取）；
//! 4. **柔光中心死区跟焦 + 画图锁镜 (`#164`) + 系统中断急停复位**。

use std::ffi::c_void;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use t3k_system::RectI;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{BOOL, PCSTR, PCWSTR};

pub const MIN_ZOOM_LEVEL: f32 = 1.25;
pub const MAX_ZOOM_LEVEL: f32 = 4.0;
pub const WHEEL_ZOOM_STEP: f32 = 0.25;
pub const WHEEL_DELTA_STANDARD: i32 = 120;
pub const ZOOM_IN_OMEGA: f64 = 20.0;
pub const ZOOM_OUT_OMEGA: f64 = 24.0;
pub const PAN_FOLLOW_OMEGA: f64 = 14.5;
pub const ZOOM_EXIT_EPSILON: f64 = 0.004;
pub const ACTIVE_ZOOM_THRESHOLD: f32 = 1.01;
pub const DEFAULT_CURSOR_DEADZONE_RATIO: f64 = 0.24;

/// 电影级平滑放大配置。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CinemaZoomConfig {
    pub target_zoom: f32,
    pub follow_cursor: bool,
    pub wheel_adjust: bool,
}

impl Default for CinemaZoomConfig {
    fn default() -> Self {
        Self {
            target_zoom: 2.0,
            follow_cursor: true,
            wheel_adjust: true,
        }
    }
}

/// 临界阻尼弹簧单通道状态。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpringState {
    pub pos: f64,
    pub vel: f64,
}

/// Magnification 全屏变换原点（像素）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewportOrigin {
    pub x: i32,
    pub y: i32,
}

/// 双轨输入对齐轨道枚举 (`#494`)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CinemaZoomInputTrack {
    #[default]
    None,
    NativeInputTransform,
    VirtualCursorOverlay,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputTrackDecision {
    pub track: CinemaZoomInputTrack,
    pub should_try_native_input_transform: bool,
    pub should_hide_system_cursor: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputTransformRects {
    pub src_rect: RectI,
    pub dest_rect: RectI,
    pub valid: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VirtualCursorDrawRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub hotspot_local_x: f32,
    pub hotspot_local_y: f32,
}

impl VirtualCursorDrawRect {
    #[inline]
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    #[inline]
    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CursorPixelExtractionResult {
    pub has_visible_pixels: bool,
    pub xor_pixel_count: usize,
    pub opaque_or_alpha_pixel_count: usize,
}

/// 双轨输入对齐与虚拟光标几何纯逻辑策略（`#494` SSOT）。
pub struct CinemaZoomInputPolicy;

impl CinemaZoomInputPolicy {
    /// 双轨切换决策：优先 Track 1 (`MagSetInputTransform`)，拒绝或不可用时无缝切入 Track 2。
    pub const fn resolve_input_track_policy(
        zoom_engaged: bool,
        has_native_input_transform_api: bool,
        native_input_transform_denied: bool,
        native_input_transform_succeeded: bool,
        has_show_system_cursor_api: bool,
    ) -> InputTrackDecision {
        if !zoom_engaged {
            return InputTrackDecision {
                track: CinemaZoomInputTrack::None,
                should_try_native_input_transform: false,
                should_hide_system_cursor: false,
            };
        }

        if has_native_input_transform_api && !native_input_transform_denied {
            if native_input_transform_succeeded {
                return InputTrackDecision {
                    track: CinemaZoomInputTrack::NativeInputTransform,
                    should_try_native_input_transform: true,
                    should_hide_system_cursor: false,
                };
            }
            return InputTrackDecision {
                track: if has_show_system_cursor_api {
                    CinemaZoomInputTrack::VirtualCursorOverlay
                } else {
                    CinemaZoomInputTrack::None
                },
                should_try_native_input_transform: true,
                should_hide_system_cursor: has_show_system_cursor_api,
            };
        }

        if has_show_system_cursor_api {
            return InputTrackDecision {
                track: CinemaZoomInputTrack::VirtualCursorOverlay,
                should_try_native_input_transform: false,
                should_hide_system_cursor: true,
            };
        }
        InputTrackDecision {
            track: CinemaZoomInputTrack::None,
            should_try_native_input_transform: false,
            should_hide_system_cursor: false,
        }
    }

    /// Track 1：计算 `MagSetInputTransform` 放大源矩形与主屏目标矩形（原生兼容负坐标副屏）。
    pub fn compute_input_transform_rects(
        origin_x: i32,
        origin_y: i32,
        zoom: f32,
        primary_w: i32,
        primary_h: i32,
    ) -> InputTransformRects {
        if !zoom.is_finite() || zoom <= ACTIVE_ZOOM_THRESHOLD || primary_w <= 0 || primary_h <= 0 {
            return InputTransformRects::default();
        }
        let safe_z = zoom as f64;
        let view_w = ((primary_w as f64) / safe_z).round().max(1.0) as i32;
        let view_h = ((primary_h as f64) / safe_z).round().max(1.0) as i32;
        let src_rect = RectI::from_xywh(origin_x, origin_y, view_w, view_h);
        let dest_rect = RectI::from_xywh(0, 0, primary_w, primary_h);
        InputTransformRects {
            src_rect,
            dest_rect,
            valid: src_rect.is_valid() && dest_rect.is_valid(),
        }
    }

    /// Track 2：计算虚拟光标局部绘制矩形（热点 0.0px 对齐且经 DWM Z 倍放大后精确还原 1:1 尺寸）。
    pub fn compute_virtual_cursor_draw_rect(
        cursor_pos: (i32, i32),
        bounds_origin: (i32, i32),
        hotspot_x: f32,
        hotspot_y: f32,
        icon_w: f32,
        icon_h: f32,
        zoom: f32,
    ) -> VirtualCursorDrawRect {
        let safe_z = if zoom.is_finite() && zoom > 1.0 { zoom } else { 1.0 };
        let safe_w = if icon_w.is_finite() && icon_w > 1.0 { icon_w } else { 1.0 };
        let safe_h = if icon_h.is_finite() && icon_h > 1.0 { icon_h } else { 1.0 };
        let clamped_hx = if hotspot_x.is_finite() {
            hotspot_x.clamp(0.0, safe_w)
        } else {
            0.0
        };
        let clamped_hy = if hotspot_y.is_finite() {
            hotspot_y.clamp(0.0, safe_h)
        } else {
            0.0
        };

        let local_hx = (cursor_pos.0 - bounds_origin.0) as f32;
        let local_hy = (cursor_pos.1 - bounds_origin.1) as f32;
        let left = local_hx - clamped_hx / safe_z;
        let top = local_hy - clamped_hy / safe_z;
        VirtualCursorDrawRect {
            left,
            top,
            right: left + safe_w / safe_z,
            bottom: top + safe_h / safe_z,
            hotspot_local_x: local_hx,
            hotspot_local_y: local_hy,
        }
    }

    /// 电影放大伴随光环反向倍率缩放系数（`1 / zoom^0.80` 钳制至 `0.25..=1.0`）。
    pub fn compute_zoom_compensated_ring_scale(zoom: f32) -> f32 {
        if !zoom.is_finite() || zoom <= 1.0 {
            return 1.0;
        }
        (1.0 / zoom.powf(0.80)).clamp(0.25, 1.0)
    }

    /// 黑白双底 2-Pass 光标预乘 BGRA 提取算法（含 XOR 反色 I-Beam / Crosshair 自动纯白高对比描边）。
    pub fn extract_premultiplied_cursor_pixels_from_black_white(
        on_black: &[u8],
        on_white: &[u8],
        width: usize,
        height: usize,
    ) -> (CursorPixelExtractionResult, Vec<u8>) {
        let pixel_count = width.saturating_mul(height);
        let needed = pixel_count.saturating_mul(4);
        if pixel_count == 0 || on_black.len() < needed || on_white.len() < needed {
            return (CursorPixelExtractionResult::default(), Vec::new());
        }

        let mut out = vec![0u8; needed];
        let mut xor_mask = vec![0u8; pixel_count];
        let mut res = CursorPixelExtractionResult::default();

        for (i, xor_slot) in xor_mask.iter_mut().enumerate().take(pixel_count) {
            let off = i * 4;
            let bb = on_black[off] as i32;
            let bg = on_black[off + 1] as i32;
            let br = on_black[off + 2] as i32;

            let wb = on_white[off] as i32;
            let wg = on_white[off + 1] as i32;
            let wr = on_white[off + 2] as i32;

            let max_inv_delta = (bb - wb).max(bg - wg).max(br - wr);
            if max_inv_delta > 16 {
                *xor_slot = 1;
                out[off] = 22;
                out[off + 1] = 18;
                out[off + 2] = 18;
                out[off + 3] = 255;
                res.xor_pixel_count += 1;
                res.has_visible_pixels = true;
                continue;
            }

            let ab = 255 - (wb - bb).clamp(0, 255);
            let ag = 255 - (wg - bg).clamp(0, 255);
            let ar = 255 - (wr - br).clamp(0, 255);
            let max_color = bb.max(bg).max(br);
            let alpha = ((ab + ag + ar + 1) / 3).max(max_color).clamp(0, 255);
            if alpha == 0 {
                continue;
            }

            out[off] = bb.min(alpha) as u8;
            out[off + 1] = bg.min(alpha) as u8;
            out[off + 2] = br.min(alpha) as u8;
            out[off + 3] = alpha as u8;
            res.opaque_or_alpha_pixel_count += 1;
            res.has_visible_pixels = true;
        }

        if res.xor_pixel_count > 0 {
            const HALO_ALPHA: u8 = 235;
            for y in 0..height {
                for x in 0..width {
                    let idx = y * width + x;
                    if xor_mask[idx] != 0 || out[idx * 4 + 3] > 16 {
                        continue;
                    }
                    let mut near_xor = false;
                    let y0 = y.saturating_sub(1);
                    let y1 = (y + 1).min(height - 1);
                    let x0 = x.saturating_sub(1);
                    let x1 = (x + 1).min(width - 1);
                    'outer: for ny in y0..=y1 {
                        for nx in x0..=x1 {
                            if xor_mask[ny * width + nx] != 0 {
                                near_xor = true;
                                break 'outer;
                            }
                        }
                    }
                    if near_xor {
                        let off = idx * 4;
                        out[off] = HALO_ALPHA;
                        out[off + 1] = HALO_ALPHA;
                        out[off + 2] = HALO_ALPHA;
                        out[off + 3] = HALO_ALPHA;
                    }
                }
            }
        }
        (res, out)
    }
}

/// 电影级平滑放大运行阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CinemaZoomPhase {
    #[default]
    Idle,
    ZoomingIn,
    Active,
    ZoomingOut,
}

type MagInitializeFn = unsafe extern "system" fn() -> BOOL;
type MagUninitializeFn = unsafe extern "system" fn() -> BOOL;
type MagSetFullscreenTransformFn = unsafe extern "system" fn(f32, i32, i32) -> BOOL;
type MagSetInputTransformFn = unsafe extern "system" fn(BOOL, *const RECT, *const RECT) -> BOOL;
type MagShowSystemCursorFn = unsafe extern "system" fn(BOOL) -> BOOL;
type MagSetFullscreenUseBitmapSmoothingFn = unsafe extern "system" fn(BOOL) -> BOOL;

/// `Magnification.dll` 惰性动态加载句柄（绝对零冷启预载）。
pub struct MagnificationApi {
    _module: HMODULE,
    mag_initialize: MagInitializeFn,
    mag_uninitialize: MagUninitializeFn,
    mag_set_fullscreen_transform: MagSetFullscreenTransformFn,
    mag_set_input_transform: Option<MagSetInputTransformFn>,
    mag_show_system_cursor: Option<MagShowSystemCursorFn>,
    mag_set_fullscreen_use_bitmap_smoothing: Option<MagSetFullscreenUseBitmapSmoothingFn>,
}

// SAFETY: `Magnification.dll` 函数指针与进程级模块句柄为全局只读不可变地址。
unsafe impl Send for MagnificationApi {}
unsafe impl Sync for MagnificationApi {}

impl MagnificationApi {
    /// 首次实际触发放大时惰性加载 `Magnification.dll`（绝不静态引入导入表）。
    pub fn load_lazy() -> Option<&'static Self> {
        static API: OnceLock<Option<MagnificationApi>> = OnceLock::new();
        API.get_or_init(|| {
            let dll_w: Vec<u16> = "Magnification.dll\0".encode_utf16().collect();
            // SAFETY: 动态加载系统 `Magnification.dll`（限制 System32）并校验必填导出函数指针。
            let module = unsafe {
                LoadLibraryExW(PCWSTR(dll_w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            }
            .ok()?;
            let load_sym = |name: &[u8]| -> Option<*const c_void> {
                // SAFETY: `module` 有效且 `name` 以 NUL 结尾。
                let proc = unsafe { GetProcAddress(module, PCSTR(name.as_ptr())) }?;
                Some(proc as *const c_void)
            };
            let init_ptr = load_sym(b"MagInitialize\0")?;
            let uninit_ptr = load_sym(b"MagUninitialize\0")?;
            let set_tf_ptr = load_sym(b"MagSetFullscreenTransform\0")?;
            let set_in_ptr = load_sym(b"MagSetInputTransform\0");
            let show_cur_ptr = load_sym(b"MagShowSystemCursor\0");
            let smoothing_ptr = load_sym(b"MagSetFullscreenUseBitmapSmoothing\0");
            // SAFETY: 符号签名与 Windows Magnification API ABI 严格一致。
            unsafe {
                Some(Self {
                    _module: module,
                    mag_initialize: std::mem::transmute::<*const c_void, MagInitializeFn>(init_ptr),
                    mag_uninitialize: std::mem::transmute::<*const c_void, MagUninitializeFn>(
                        uninit_ptr,
                    ),
                    mag_set_fullscreen_transform: std::mem::transmute::<
                        *const c_void,
                        MagSetFullscreenTransformFn,
                    >(set_tf_ptr),
                    mag_set_input_transform: set_in_ptr.map(|p| {
                        std::mem::transmute::<*const c_void, MagSetInputTransformFn>(p)
                    }),
                    mag_show_system_cursor: show_cur_ptr.map(|p| {
                        std::mem::transmute::<*const c_void, MagShowSystemCursorFn>(p)
                    }),
                    mag_set_fullscreen_use_bitmap_smoothing: smoothing_ptr.map(|p| {
                        std::mem::transmute::<*const c_void, MagSetFullscreenUseBitmapSmoothingFn>(
                            p,
                        )
                    }),
                })
            }
        })
        .as_ref()
    }

    pub fn initialize(&self) -> bool {
        // SAFETY: 经校验的 Win32 Magnification API 入口。
        unsafe { (self.mag_initialize)().as_bool() }
    }

    pub fn uninitialize(&self) -> bool {
        // SAFETY: 经校验的 Win32 Magnification API 入口。
        unsafe { (self.mag_uninitialize)().as_bool() }
    }

    pub fn set_fullscreen_transform(&self, mag_level: f32, x_offset: i32, y_offset: i32) -> bool {
        // SAFETY: 经校验的 Win32 Magnification API 入口。
        unsafe { (self.mag_set_fullscreen_transform)(mag_level, x_offset, y_offset).as_bool() }
    }

    pub fn has_input_transform(&self) -> bool {
        self.mag_set_input_transform.is_some()
    }

    pub fn set_input_transform(&self, enabled: bool, src: RectI, dest: RectI) -> bool {
        let Some(f) = self.mag_set_input_transform else {
            return false;
        };
        let src_rc = RECT {
            left: src.left,
            top: src.top,
            right: src.right,
            bottom: src.bottom,
        };
        let dst_rc = RECT {
            left: dest.left,
            top: dest.top,
            right: dest.right,
            bottom: dest.bottom,
        };
        // SAFETY: `src_rc` / `dst_rc` 均为当前栈上有效 RECT 指针。
        unsafe { f(BOOL::from(enabled), &src_rc, &dst_rc).as_bool() }
    }

    pub fn has_show_system_cursor(&self) -> bool {
        self.mag_show_system_cursor.is_some()
    }

    pub fn show_system_cursor(&self, show: bool) -> bool {
        let Some(f) = self.mag_show_system_cursor else {
            return false;
        };
        // SAFETY: 经校验的 Win32 Magnification API 入口。
        unsafe { f(BOOL::from(show)).as_bool() }
    }

    /// 启用/关闭 Magnification 全屏双线性硬件位图平滑（消除放大锯齿）。
    pub fn set_fullscreen_use_bitmap_smoothing(&self, enabled: bool) -> bool {
        let Some(f) = self.mag_set_fullscreen_use_bitmap_smoothing else {
            return false;
        };
        // SAFETY: 经校验的 Win32 Magnification API 入口。
        unsafe { f(BOOL::from(enabled)).as_bool() }
    }

    /// 返回无锁崩溃恢复守卫所需的原始导出函数指针地址。
    pub fn raw_crash_reset_ptrs(&self) -> (usize, usize, usize) {
        (
            self.mag_set_fullscreen_transform as usize,
            self.mag_set_input_transform.map_or(0, |f| f as usize),
            self.mag_show_system_cursor.map_or(0, |f| f as usize),
        )
    }
}

/// 电影级平滑交互放大状态机与弹簧积分引擎。
#[derive(Debug, Clone)]
pub struct CinemaZoomEngine {
    phase: CinemaZoomPhase,
    config: CinemaZoomConfig,
    target_zoom: f32,
    zoom_spring: SpringState,
    center_x_spring: SpringState,
    center_y_spring: SpringState,
    /// 独立于弹簧位置的稳定逻辑焦点锚点（1:1 对齐 `v1.7.25` `CinemaZoomEngine.cpp`）：
    /// 死区仅作用在 `desired_center`，彻底杜绝 `target = spring.pos` 时因 `vel != 0` 导致的过冲回摆眩晕。
    desired_center_x: f64,
    desired_center_y: f64,
    follow_cursor_paused: bool,
    visible_viewport: Option<RectI>,
    input_track: CinemaZoomInputTrack,
}

impl Default for CinemaZoomEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CinemaZoomEngine {
    pub fn new() -> Self {
        Self {
            phase: CinemaZoomPhase::Idle,
            config: CinemaZoomConfig::default(),
            target_zoom: 2.0,
            zoom_spring: SpringState { pos: 1.0, vel: 0.0 },
            center_x_spring: SpringState::default(),
            center_y_spring: SpringState::default(),
            desired_center_x: 0.0,
            desired_center_y: 0.0,
            follow_cursor_paused: false,
            visible_viewport: None,
            input_track: CinemaZoomInputTrack::None,
        }
    }

    #[inline]
    pub fn clamp_zoom_level(level: f32) -> f32 {
        if !level.is_finite() {
            return 2.0;
        }
        level.clamp(MIN_ZOOM_LEVEL, MAX_ZOOM_LEVEL)
    }

    pub fn step_zoom_wheel(current_target: f32, wheel_delta: i32) -> f32 {
        if wheel_delta == 0 {
            return Self::clamp_zoom_level(current_target);
        }
        let notches = (wheel_delta as f64) / (WHEEL_DELTA_STANDARD as f64);
        let stepped = (current_target as f64) + notches * (WHEEL_ZOOM_STEP as f64);
        let snapped = (stepped * 20.0).round() / 20.0;
        Self::clamp_zoom_level(snapped as f32)
    }

    /// 精确解析临界阻尼弹簧单步积分（0 过冲、无大步长发散）。
    pub fn step_critically_damped_spring(
        state: SpringState,
        target: f64,
        omega: f64,
        dt_sec: f64,
    ) -> SpringState {
        if !dt_sec.is_finite() || dt_sec <= 0.0 || !omega.is_finite() || omega <= 0.0 {
            return state;
        }
        let dt = dt_sec.clamp(0.001, 0.05);
        let x0 = state.pos - target;
        let v0 = state.vel;
        let e = (-omega * dt).exp();
        let c = v0 + omega * x0;
        SpringState {
            pos: target + (x0 + c * dt) * e,
            vel: (v0 - c * omega * dt) * e,
        }
    }

    pub fn compute_zoom_viewport_origin(
        focus_x: f64,
        focus_y: f64,
        zoom_level: f32,
        primary_w: i32,
        primary_h: i32,
        clamp_bounds: RectI,
    ) -> ViewportOrigin {
        let safe_z = (zoom_level as f64).max(1.0);
        let view_w = (primary_w.max(1) as f64) / safe_z;
        let view_h = (primary_h.max(1) as f64) / safe_z;
        let min_x = clamp_bounds.left as f64;
        let min_y = clamp_bounds.top as f64;
        let max_x = ((clamp_bounds.right as f64) - view_w).max(min_x);
        let max_y = ((clamp_bounds.bottom as f64) - view_h).max(min_y);
        ViewportOrigin {
            x: (focus_x - view_w * 0.5).clamp(min_x, max_x).round() as i32,
            y: (focus_y - view_h * 0.5).clamp(min_y, max_y).round() as i32,
        }
    }

    pub fn compute_zoom_visible_viewport_rect(
        origin_x: i32,
        origin_y: i32,
        zoom_level: f32,
        primary_w: i32,
        primary_h: i32,
    ) -> RectI {
        let z = (zoom_level as f64).max(1.0);
        let view_w = ((primary_w.max(1) as f64) / z).round().max(1.0) as i32;
        let view_h = ((primary_h.max(1) as f64) / z).round().max(1.0) as i32;
        RectI::from_xywh(origin_x, origin_y, view_w, view_h)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_cursor_deadzone(
        current_center_x: f64,
        current_center_y: f64,
        cursor_x: f64,
        cursor_y: f64,
        zoom_level: f32,
        primary_w: i32,
        primary_h: i32,
        clamp_bounds: RectI,
        deadzone_ratio: f64,
    ) -> (f64, f64) {
        let safe_z = (zoom_level as f64).max(1.0);
        let view_w = (primary_w.max(1) as f64) / safe_z;
        let view_h = (primary_h.max(1) as f64) / safe_z;
        let ratio = deadzone_ratio.clamp(0.0, 0.85);
        let dead_hw = (view_w * 0.5) * ratio;
        let dead_hh = (view_h * 0.5) * ratio;

        let mut tx = current_center_x;
        let mut ty = current_center_y;
        let dx = cursor_x - current_center_x;
        if dx > dead_hw {
            tx = cursor_x - dead_hw;
        } else if dx < -dead_hw {
            tx = cursor_x + dead_hw;
        }
        let dy = cursor_y - current_center_y;
        if dy > dead_hh {
            ty = cursor_y - dead_hh;
        } else if dy < -dead_hh {
            ty = cursor_y + dead_hh;
        }

        let min_cx = (clamp_bounds.left as f64) + view_w * 0.5;
        let max_cx = ((clamp_bounds.right as f64) - view_w * 0.5).max(min_cx);
        let min_cy = (clamp_bounds.top as f64) + view_h * 0.5;
        let max_cy = ((clamp_bounds.bottom as f64) - view_h * 0.5).max(min_cy);
        (tx.clamp(min_cx, max_cx), ty.clamp(min_cy, max_cy))
    }

    pub fn phase(&self) -> CinemaZoomPhase {
        self.phase
    }

    pub fn is_active(&self) -> bool {
        self.phase != CinemaZoomPhase::Idle
    }

    pub fn is_wheel_adjust_active(&self) -> bool {
        self.config.wheel_adjust
            && matches!(self.phase, CinemaZoomPhase::ZoomingIn | CinemaZoomPhase::Active)
    }

    pub fn current_visible_zoom(&self) -> f32 {
        if self.phase == CinemaZoomPhase::Idle {
            1.0
        } else {
            (self.zoom_spring.pos as f32).max(1.0)
        }
    }

    pub fn visible_viewport(&self) -> Option<RectI> {
        self.visible_viewport
    }

    pub fn input_track(&self) -> CinemaZoomInputTrack {
        self.input_track
    }

    pub fn set_follow_cursor_paused(&mut self, paused: bool) {
        self.follow_cursor_paused = paused;
    }

    pub fn is_follow_cursor_paused(&self) -> bool {
        self.follow_cursor_paused
    }

    /// 切换电影级平滑放大：闲置或拉回中立即推近；推近或激活中平滑拉回。
    pub fn toggle(&mut self, anchor_pt: (i32, i32), config: CinemaZoomConfig) -> bool {
        if matches!(self.phase, CinemaZoomPhase::ZoomingIn | CinemaZoomPhase::Active) {
            self.dismiss(false);
            return false;
        }
        self.activate(anchor_pt, config);
        true
    }

    pub fn activate(&mut self, anchor_pt: (i32, i32), config: CinemaZoomConfig) {
        self.config = config;
        self.target_zoom = Self::clamp_zoom_level(config.target_zoom);
        if self.phase == CinemaZoomPhase::Idle {
            self.zoom_spring = SpringState { pos: 1.0, vel: 0.0 };
            self.center_x_spring = SpringState {
                pos: anchor_pt.0 as f64,
                vel: 0.0,
            };
            self.center_y_spring = SpringState {
                pos: anchor_pt.1 as f64,
                vel: 0.0,
            };
            self.desired_center_x = anchor_pt.0 as f64;
            self.desired_center_y = anchor_pt.1 as f64;
        }
        self.phase = CinemaZoomPhase::ZoomingIn;
    }

    pub fn dismiss(&mut self, immediate: bool) {
        if immediate {
            self.phase = CinemaZoomPhase::Idle;
            self.zoom_spring = SpringState { pos: 1.0, vel: 0.0 };
            self.visible_viewport = None;
            self.follow_cursor_paused = false;
            self.input_track = CinemaZoomInputTrack::None;
        } else if self.phase != CinemaZoomPhase::Idle {
            self.phase = CinemaZoomPhase::ZoomingOut;
        }
    }

    pub fn adjust_zoom_by_wheel(&mut self, wheel_delta: i32) {
        if self.is_wheel_adjust_active() {
            self.target_zoom = Self::step_zoom_wheel(self.target_zoom, wheel_delta);
            self.phase = CinemaZoomPhase::ZoomingIn;
        }
    }

    pub fn adjust_zoom_by_step(&mut self, delta: f32) {
        if self.is_wheel_adjust_active() {
            self.target_zoom = Self::clamp_zoom_level(self.target_zoom + delta);
            self.phase = CinemaZoomPhase::ZoomingIn;
        }
    }

    /// 弹簧是否已完全稳定在目标倍率与目标焦点（供 VSync 线程切入静息等待）。
    pub fn is_settled(&self) -> bool {
        self.phase == CinemaZoomPhase::Active
            && (self.zoom_spring.pos - self.target_zoom as f64).abs() < 0.001
            && self.zoom_spring.vel.abs() < 0.005
            && (self.center_x_spring.pos - self.desired_center_x).abs() < 0.3
            && (self.center_y_spring.pos - self.desired_center_y).abs() < 0.3
    }

    pub fn reset_zoom_to_configured(&mut self) {
        self.target_zoom = Self::clamp_zoom_level(self.config.target_zoom);
        if self.phase == CinemaZoomPhase::Active {
            self.phase = CinemaZoomPhase::ZoomingIn;
        }
    }

    pub fn update_config(&mut self, config: CinemaZoomConfig) {
        let clamped = Self::clamp_zoom_level(config.target_zoom);
        self.config = CinemaZoomConfig {
            target_zoom: clamped,
            ..config
        };
        if matches!(self.phase, CinemaZoomPhase::ZoomingIn | CinemaZoomPhase::Active) {
            self.target_zoom = clamped;
        }
    }

    pub fn configured_target_zoom(&self) -> f32 {
        Self::clamp_zoom_level(self.config.target_zoom)
    }

    pub fn current_target_zoom(&self) -> f32 {
        self.target_zoom
    }

    /// 推进单帧弹簧并输出最新可见视口与输入轨道决策。
    pub fn step_frame(
        &mut self,
        dt_sec: f64,
        cursor_pt: (i32, i32),
        primary_w: i32,
        primary_h: i32,
        clamp_bounds: RectI,
        reduced_motion: bool,
    ) -> Option<(ViewportOrigin, f32)> {
        if self.phase == CinemaZoomPhase::Idle {
            return None;
        }
        let target_z = match self.phase {
            CinemaZoomPhase::ZoomingOut => 1.0,
            _ => self.target_zoom as f64,
        };
        let omega = match self.phase {
            CinemaZoomPhase::ZoomingOut => ZOOM_OUT_OMEGA,
            _ => ZOOM_IN_OMEGA,
        };
        if reduced_motion {
            self.zoom_spring = SpringState {
                pos: target_z,
                vel: 0.0,
            };
        } else {
            self.zoom_spring =
                Self::step_critically_damped_spring(self.zoom_spring, target_z, omega, dt_sec);
        }

        if self.phase == CinemaZoomPhase::ZoomingOut
            && (self.zoom_spring.pos - 1.0).abs() <= ZOOM_EXIT_EPSILON
        {
            self.dismiss(true);
            return None;
        }

        if self.phase == CinemaZoomPhase::ZoomingIn
            && (self.zoom_spring.pos - target_z).abs() <= ZOOM_EXIT_EPSILON
        {
            self.phase = CinemaZoomPhase::Active;
        }

        let cur_z = (self.zoom_spring.pos as f32).max(1.0);
        // 1:1 对齐 v1.7.25 CinemaZoomEngine.cpp:573-589：
        // 仅在非拉回且未锁镜时，基于稳定目标锚点 `desired_center_x/y`（绝非弹簧当前滞后位置）推进死区，
        // 随后弹簧每帧单调追踪 `desired_center_x/y`，从数学上保证 0 过冲、0 反向回摆不头晕。
        if self.phase != CinemaZoomPhase::ZoomingOut
            && self.config.follow_cursor
            && !self.follow_cursor_paused
        {
            let ref_zoom = cur_z.max(1.05);
            let (tx, ty) = Self::apply_cursor_deadzone(
                self.desired_center_x,
                self.desired_center_y,
                cursor_pt.0 as f64,
                cursor_pt.1 as f64,
                ref_zoom,
                primary_w,
                primary_h,
                clamp_bounds,
                DEFAULT_CURSOR_DEADZONE_RATIO,
            );
            self.desired_center_x = tx;
            self.desired_center_y = ty;
        }

        if reduced_motion {
            self.center_x_spring = SpringState {
                pos: self.desired_center_x,
                vel: 0.0,
            };
            self.center_y_spring = SpringState {
                pos: self.desired_center_y,
                vel: 0.0,
            };
        } else if !self.follow_cursor_paused {
            self.center_x_spring = Self::step_critically_damped_spring(
                self.center_x_spring,
                self.desired_center_x,
                PAN_FOLLOW_OMEGA,
                dt_sec,
            );
            self.center_y_spring = Self::step_critically_damped_spring(
                self.center_y_spring,
                self.desired_center_y,
                PAN_FOLLOW_OMEGA,
                dt_sec,
            );
        }

        let origin = Self::compute_zoom_viewport_origin(
            self.center_x_spring.pos,
            self.center_y_spring.pos,
            cur_z,
            primary_w,
            primary_h,
            clamp_bounds,
        );
        self.visible_viewport = Some(Self::compute_zoom_visible_viewport_rect(
            origin.x, origin.y, cur_z, primary_w, primary_h,
        ));
        Some((origin, cur_z))
    }

    pub fn update_input_track(&mut self, decision: InputTrackDecision) {
        self.input_track = decision.track;
    }

    pub fn handle_system_interruption(&mut self) {
        self.dismiss(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinema_zoom_spring_converges_without_overshoot_and_respects_deadzone() {
        let mut engine = CinemaZoomEngine::new();
        assert!(engine.toggle((960, 540), CinemaZoomConfig::default()));
        let bounds = RectI::new(0, 0, 1920, 1080);

        let mut max_seen = 1.0f32;
        for _ in 0..80 {
            let (_origin, z) = engine
                .step_frame(0.016, (965, 545), 1920, 1080, bounds, false)
                .expect("active");
            max_seen = max_seen.max(z);
        }
        assert!(max_seen <= 2.001, "critically damped spring must not overshoot");
        assert!((engine.current_visible_zoom() - 2.0).abs() < 0.01);
        assert_eq!(engine.phase(), CinemaZoomPhase::Active);

        // 锁镜期间（画图落笔）镜头保持静止
        engine.set_follow_cursor_paused(true);
        let vp_before = engine.visible_viewport().unwrap();
        let _ = engine.step_frame(0.016, (1800, 900), 1920, 1080, bounds, false);
        assert_eq!(engine.visible_viewport().unwrap(), vp_before);

        // 平滑拉回归位 1.0x
        assert!(!engine.toggle((960, 540), CinemaZoomConfig::default()));
        for _ in 0..100 {
            if engine
                .step_frame(0.016, (960, 540), 1920, 1080, bounds, false)
                .is_none()
            {
                break;
            }
        }
        assert!(!engine.is_active());
    }

    #[test]
    fn deadzone_uses_stable_desired_center_with_zero_rebound_overshoot() {
        let mut engine = CinemaZoomEngine::new();
        assert!(engine.toggle((960, 540), CinemaZoomConfig::default()));
        let bounds = RectI::new(0, 0, 1920, 1080);

        // 先收敛到 2.0x 稳态
        for _ in 0..80 {
            let _ = engine.step_frame(0.008, (960, 540), 1920, 1080, bounds, false);
        }
        assert!(engine.is_settled());

        // 快速向右甩出死区然后急停：相机中心必须单调递增收敛到目标，绝对不能过冲再反方向回摆（防头晕）
        let mut prev_x = engine.center_x_spring.pos;
        for step in 0..120 {
            let cursor_x = if step < 8 { 960 + step * 50 } else { 1360 };
            let _ = engine.step_frame(0.008, (cursor_x, 540), 1920, 1080, bounds, false);
            assert!(
                engine.center_x_spring.pos >= prev_x - 1e-6,
                "step {step}: pan spring reversed direction ({} < {}), causing motion sickness",
                engine.center_x_spring.pos,
                prev_x
            );
            assert!(
                engine.center_x_spring.pos <= engine.desired_center_x + 1e-4,
                "step {step}: pan spring overshot desired_center_x ({} > {})",
                engine.center_x_spring.pos,
                engine.desired_center_x
            );
            prev_x = engine.center_x_spring.pos;
        }
        assert!(engine.is_settled());
    }

    #[test]
    fn input_policy_dual_track_and_xor_cursor_extraction() {
        let t1 = CinemaZoomInputPolicy::resolve_input_track_policy(true, true, false, true, true);
        assert_eq!(t1.track, CinemaZoomInputTrack::NativeInputTransform);
        assert!(!t1.should_hide_system_cursor);

        let t2 = CinemaZoomInputPolicy::resolve_input_track_policy(true, true, true, false, true);
        assert_eq!(t2.track, CinemaZoomInputTrack::VirtualCursorOverlay);
        assert!(t2.should_hide_system_cursor);

        // 虚拟光标热点 0.0px 对齐与 1/Z 缩放
        let draw = CinemaZoomInputPolicy::compute_virtual_cursor_draw_rect(
            (500, 300),
            (400, 200),
            16.0,
            16.0,
            32.0,
            32.0,
            2.0,
        );
        assert!((draw.hotspot_local_x - 100.0).abs() < 1e-4);
        assert!((draw.width() - 16.0).abs() < 1e-4);

        // XOR 反色光标（3x3 中央 1px 黑底白、白底黑）-> 中心深炭黑 + 周围 8 邻域白光晕
        let mut on_black = vec![0u8; 3 * 3 * 4];
        let mut on_white = vec![255u8; 3 * 3 * 4];
        let center = 4 * 4;
        on_black[center..center + 4].copy_from_slice(&[255, 255, 255, 255]);
        on_white[center..center + 4].copy_from_slice(&[0, 0, 0, 255]);
        let (res, premul) =
            CinemaZoomInputPolicy::extract_premultiplied_cursor_pixels_from_black_white(
                &on_black, &on_white, 3, 3,
            );
        assert!(res.has_visible_pixels);
        assert_eq!(res.xor_pixel_count, 1);
        assert_eq!(premul[center + 3], 255);
        // 邻域 (0,0) 注入纯白高对比描边光晕
        assert_eq!(premul[3], 235);
    }
}
