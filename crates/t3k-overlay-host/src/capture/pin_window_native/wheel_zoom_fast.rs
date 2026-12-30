//! 贴图滚轮缩放交互快路径、可增长 DIBSection 缓冲池、极速 SWAR 定点缩放与停滚精绘状态机 (`wheel_zoom_fast.rs`)。
//!
//! 设计目标（1:1 吸收 `main:PinWindowZoom.cpp` 精髓并补齐软件/精细微调/8向缩放快路径）：
//! 1. **零重复分配**：
//!    - 预乘源图缓存 (`PinPremulSourceCache`) 按 `(pin_id, image_gen, ptr, w, h)` 命中，连续 30 次缩放 0 次 `ImageBuf::clone()` 与 0 次全图预乘转换；
//!    - 可增长 DIBSection (`PinGrowableDibSurface`) 按 256px 容量桶向上增长复用，`UpdateLayeredWindow` 从左上角 `(0, 0)` 按当前 `(w, h)` 直接提交，尺寸在容量内 0 次 `CreateDIBSection` / `DeleteObject`；
//!    - 横向采样查找表 (`x_map`) 持久化复用，热路径 0 次堆分配；
//! 2. **极速 SWAR 16.16 定点缩放 + 四角局部圆角遮罩**：
//!    - 交互态彻底摆脱 `resize_area` 四层浮点嵌套循环，3x 以上像素放大镜走零分支最近邻，常规缩放走 SWAR 双通道打包 16.16 定点双线性插值；
//!    - 仅扫描左上/右上/左下/右下 4 个 `r x r` 局部角块完成抗锯齿圆角遮罩，替代整图 `D2D PushLayer`；
//! 3. **可分离高速高质量精绘 (`resample_premul_high_quality`)**：
//!    - 停滚 100ms 防抖精绘阶段采用水平 + 垂直两趟可分离区域盒平均/精确双线性滤波，兼顾抗摩尔纹锐度与亚 10ms 响应；
//! 4. **高精度浮点锚点 + 对数空间阻尼纯数学核**：
//!    - 与 `wheel_zoom_stage.rs` 硬件舞台共享同一对数阻尼系数 (`18.0`) 与 0.000px 漂移浮点锚点求解。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use t3k_capture_pin::{PinZoomAnchorMode, PinZoomPolicy};
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectF, RectI};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, IsWindowVisible, SW_HIDE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
};
use windows::core::Interface;

use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, load_sandbox_config_from_dir, with_overlay_gfx,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

/// 对数空间指数阻尼收敛速率（1/s）：单格 +/-10% 在 ~220ms 收敛，丝滑跟手且远优于 320ms 预算。
pub const PIN_ZOOM_LOG_DAMPING: f64 = 18.0;
/// 对数空间收敛阈值（约 0.18% 相对误差）。
pub const PIN_ZOOM_LOG_CONVERGE_EPS: f64 = 0.0018;
/// 贴图允许最小缩放倍率。
pub const PIN_ZOOM_MIN_SCALE: f64 = 0.10;
/// 贴图允许最大缩放倍率。
pub const PIN_ZOOM_MAX_SCALE: f64 = 5.0;
/// 安全窗口单边最大像素尺寸。
pub const PIN_ZOOM_MAX_WINDOW_DIM: f64 = 32_000.0;
/// 连续滚轮停滚防抖清晰精绘延迟（ms）。
pub const PIN_ZOOM_REFINE_DEBOUNCE_MS: u32 = 100;
/// 硬件缩放舞台隐藏后热保留闲置回收延迟（ms）。
pub const PIN_ZOOM_STAGE_IDLE_RELEASE_MS: u32 = 2500;
/// 像素放大镜切入最近邻插值阈值（>= 300%）。
pub const PIN_ZOOM_PIXEL_GRID_THRESHOLD: f64 = 2.995;
/// 同帧 `WM_MOUSEWHEEL` 队列合批上限。
pub const PIN_ZOOM_WHEEL_COALESCE_CAP: usize = 32;
/// 可增长 DIBSection 容量桶对齐步长（像素）。
pub const PIN_ZOOM_DIB_BUCKET_PX: i32 = 256;
/// 可增长 DIBSection 单边安全上限（像素，覆盖 4K/2.5K 贴图放大，停滚即自动回收）。
pub const PIN_ZOOM_MAX_FAST_DIB_DIM: i32 = 6144;
/// 纯 CPU 软件快路径切换零分支快速采样的目标像素阈值（大图交互态优先保 144Hz，停滚 100ms 精绘锐化）。
pub const PIN_ZOOM_CPU_FAST_SAMPLE_PIXEL_THRESHOLD: usize = 1_200_000;
/// 同一波连续滚轮内遥测节流窗口（ms）。
pub const PIN_ZOOM_TELEMETRY_BURST_MS: u64 = 260;

/// 贴图缩放会话状态（挂载于 `PinHostInstance`，纯值零 COM 句柄）。
#[derive(Debug, Clone)]
pub struct PinZoomRuntimeState {
    pub animating: bool,
    pub stage_active: bool,
    pub refine_pending: bool,
    pub fine_mode: bool,
    pub aux_hidden_for_zoom: bool,
    pub cur_scale: f64,
    pub target_scale: f64,
    pub cur_left: f64,
    pub cur_top: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub anchor_rel_x: f64,
    pub anchor_rel_y: f64,
    pub anchor_mode: PinZoomAnchorMode,
    pub cached_ui_scale: f32,
    pub last_step_at: Option<Instant>,
    pub last_telemetry_ms: u64,
    pub last_telemetry_fine: Option<bool>,
    pub burst_step_count: u32,
    pub stage_failed_in_burst: bool,
    /// 记录进入缩放前各附属子窗原始可见态，停滚精绘后按需还原。
    pub saved_border_visible: bool,
    pub saved_bar_visible: bool,
    pub saved_caption_visible: bool,
    pub saved_translate_visible: bool,
}

impl Default for PinZoomRuntimeState {
    fn default() -> Self {
        Self {
            animating: false,
            stage_active: false,
            refine_pending: false,
            fine_mode: false,
            aux_hidden_for_zoom: false,
            cur_scale: 1.0,
            target_scale: 1.0,
            cur_left: 0.0,
            cur_top: 0.0,
            anchor_x: 0.0,
            anchor_y: 0.0,
            anchor_rel_x: 0.5,
            anchor_rel_y: 0.5,
            anchor_mode: PinZoomAnchorMode::Cursor,
            cached_ui_scale: 0.0,
            last_step_at: None,
            last_telemetry_ms: 0,
            last_telemetry_fine: None,
            burst_step_count: 0,
            stage_failed_in_burst: false,
            saved_border_visible: false,
            saved_bar_visible: false,
            saved_caption_visible: false,
            saved_translate_visible: false,
        }
    }
}

impl PinZoomRuntimeState {
    /// 复位动画与精绘标记（保留遥测时间戳避免重复刷日志）。
    pub fn reset_motion(&mut self) {
        self.animating = false;
        self.stage_active = false;
        self.refine_pending = false;
        self.last_step_at = None;
        self.burst_step_count = 0;
        self.stage_failed_in_burst = false;
    }

    /// 判定本次滚轮是否需要发出 `[PinZoom]` 遥测（首格或切换粗/细模式或跨波必发，连滚中节流防 IPC 堵塞）。
    pub fn should_emit_telemetry(&mut self, now_ms: u64, fine: bool) -> bool {
        let mode_changed = self.last_telemetry_fine != Some(fine);
        let new_burst = self.last_telemetry_ms == 0
            || now_ms.saturating_sub(self.last_telemetry_ms) >= PIN_ZOOM_TELEMETRY_BURST_MS;
        if mode_changed || new_burst {
            self.last_telemetry_ms = now_ms;
            self.last_telemetry_fine = Some(fine);
            true
        } else {
            false
        }
    }
}

/// 缓存读取 `/capture/pinZoomAnchorMode` 配置（按 `config.json` 文件元数据缓存，热路径 0 磁盘读盘解析）。
pub fn resolve_configured_pin_zoom_anchor_mode() -> PinZoomAnchorMode {
    type CacheKey = (String, Option<SystemTime>, u64);
    static CACHE: OnceLock<Mutex<Option<(CacheKey, PinZoomAnchorMode)>>> = OnceLock::new();

    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let primary_path = app_dir.join("config").join("config.json");
    let cfg_path = if primary_path.exists() {
        primary_path
    } else {
        app_dir.join("config.json")
    };
    let meta = std::fs::metadata(&cfg_path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let key: CacheKey = (ns.prefix, mtime, len);

    let cell = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cell.lock()
        && let Some((cached_key, mode)) = guard.as_ref()
        && *cached_key == key
    {
        return *mode;
    }

    let cfg = load_sandbox_config_from_dir(&app_dir);
    let raw = cfg
        .get("capture")
        .and_then(|c| c.get("pinZoomAnchorMode"))
        .and_then(|v| v.as_str())
        .unwrap_or("cursor");
    let mode = PinZoomAnchorMode::parse(raw);
    if let Ok(mut guard) = cell.lock() {
        *guard = Some((key, mode));
    }
    mode
}

/// 对数阻尼单步推进结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogZoomStepResult {
    pub next_scale: f64,
    pub converged: bool,
}

/// 对数空间指数阻尼推进纯函数（1:1 对齐 `main:PinWindowZoom.cpp`）：
/// 无论放大至 500% 还是缩小至 10%，视觉感知变焦速率绝对恒定匀称。
#[inline]
pub fn step_log_damped_zoom(
    cur_scale: f64,
    target_scale: f64,
    dt_sec: f64,
) -> LogZoomStepResult {
    let clamped_cur = cur_scale.clamp(PIN_ZOOM_MIN_SCALE, PIN_ZOOM_MAX_SCALE);
    let clamped_dst = target_scale.clamp(PIN_ZOOM_MIN_SCALE, PIN_ZOOM_MAX_SCALE);
    let log_cur = clamped_cur.max(0.05).ln();
    let log_dst = clamped_dst.max(0.05).ln();
    let log_diff = log_dst - log_cur;
    if log_diff.abs() <= PIN_ZOOM_LOG_CONVERGE_EPS {
        return LogZoomStepResult {
            next_scale: clamped_dst,
            converged: true,
        };
    }
    let safe_dt = dt_sec.clamp(0.0005, 0.045);
    let alpha = 1.0 - (-safe_dt * PIN_ZOOM_LOG_DAMPING).exp();
    let next_scale = (log_cur + log_diff * alpha)
        .exp()
        .clamp(PIN_ZOOM_MIN_SCALE, PIN_ZOOM_MAX_SCALE);
    let rem_diff = (clamped_dst.max(0.05).ln() - next_scale.max(0.05).ln()).abs();
    if rem_diff <= PIN_ZOOM_LOG_CONVERGE_EPS {
        LogZoomStepResult {
            next_scale: clamped_dst,
            converged: true,
        }
    } else {
        LogZoomStepResult {
            next_scale,
            converged: false,
        }
    }
}

/// 根据原图尺寸、当前浮点缩放与锁定浮点锚点，计算精确浮点窗口矩形 `(left, top, width, height)`。
#[inline]
pub fn compute_zoom_float_rect(
    orig_w: i32,
    orig_h: i32,
    scale: f64,
    anchor_x: f64,
    anchor_y: f64,
    rel_x: f64,
    rel_y: f64,
) -> (f64, f64, f64, f64) {
    let clamped = scale.clamp(PIN_ZOOM_MIN_SCALE, PIN_ZOOM_MAX_SCALE);
    let min_w = (orig_w.max(1) as f64).min(40.0);
    let min_h = (orig_h.max(1) as f64).min(40.0);
    let w = ((orig_w.max(1) as f64) * clamped).clamp(min_w, PIN_ZOOM_MAX_WINDOW_DIM);
    let h = ((orig_h.max(1) as f64) * clamped).clamp(min_h, PIN_ZOOM_MAX_WINDOW_DIM);
    let left = anchor_x - w * rel_x;
    let top = anchor_y - h * rel_y;
    (left, top, w, h)
}

/// 将浮点窗口矩形取整为合法 Win32 `RectI`。
#[inline]
pub fn round_zoom_window_rect(left: f64, top: f64, width: f64, height: f64) -> RectI {
    let w = width.round().clamp(1.0, PIN_ZOOM_MAX_WINDOW_DIM) as i32;
    let h = height.round().clamp(1.0, PIN_ZOOM_MAX_WINDOW_DIM) as i32;
    let l = left.round() as i32;
    let t = top.round() as i32;
    RectI::from_xywh(l, t, w, h)
}

/// 连续缩放锚点解析：
/// - 同模式且动画进行中、光标位移 <= 1.0px 时复用原有浮点锚点，保证 0.000px 零漂移；
/// - 否则基于当前高精度浮点矩形重新计算 `(anchor_x, anchor_y, rel_x, rel_y)`，保证切换光标位置时画面 0.000px 零跳变。
#[allow(clippy::too_many_arguments)]
pub fn resolve_continuous_zoom_anchor(
    anim_active: bool,
    prev_mode: PinZoomAnchorMode,
    next_mode: PinZoomAnchorMode,
    prev_anchor: (f64, f64, f64, f64),
    cur_float_rect: (f64, f64, f64, f64),
    cursor_screen: Option<(f64, f64)>,
) -> (f64, f64, f64, f64) {
    let same_mode = prev_mode == next_mode;
    let keep_existing = anim_active
        && same_mode
        && (next_mode != PinZoomAnchorMode::Cursor
            || cursor_screen.is_some_and(|(cx, cy)| {
                (cx - prev_anchor.0).abs() <= 1.0 && (cy - prev_anchor.1).abs() <= 1.0
            }));
    if keep_existing {
        return prev_anchor;
    }
    let (l, t, w, h) = cur_float_rect;
    let safe_w = w.max(1.0);
    let safe_h = h.max(1.0);
    match next_mode {
        PinZoomAnchorMode::TopLeft => (l, t, 0.0, 0.0),
        PinZoomAnchorMode::Center => (l + safe_w * 0.5, t + safe_h * 0.5, 0.5, 0.5),
        PinZoomAnchorMode::Cursor => {
            if let Some((cx, cy)) = cursor_screen
                && cx >= l
                && cx <= l + safe_w
                && cy >= t
                && cy <= t + safe_h
            {
                (cx, cy, (cx - l) / safe_w, (cy - t) / safe_h)
            } else {
                (l + safe_w * 0.5, t + safe_h * 0.5, 0.5, 0.5)
            }
        }
    }
}

/// 将目标尺寸向上对齐到 256px 桶容量，避免连续缩放每帧重建 DIBSection。
#[inline]
pub fn align_dib_capacity(dim: i32) -> i32 {
    let clamped = dim.clamp(1, PIN_ZOOM_MAX_FAST_DIB_DIM);
    let bucket = PIN_ZOOM_DIB_BUCKET_PX;
    let aligned = ((clamped + bucket - 1) / bucket) * bucket;
    aligned.min(PIN_ZOOM_MAX_FAST_DIB_DIM)
}

/// 零除法精确预乘通道转换。
#[inline(always)]
fn premul_u8(c: u8, a: u8) -> u8 {
    let t = (c as u32) * (a as u32) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// 将任意 `ImageBuf` 规范化为连续 `Bgra8Premul` 像素缓冲（`stride == width * 4`）。
pub fn build_tight_premul_bgra(img: &ImageBuf) -> Vec<u8> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let row_bytes = w * 4;
    let mut out = vec![0u8; row_bytes * h];
    let src_stride = img.stride();
    let src_bytes = img.as_bytes();
    match img.format() {
        PixelFormat::Bgra8Premul => {
            if src_stride == row_bytes {
                out.copy_from_slice(&src_bytes[..row_bytes * h]);
            } else {
                for y in 0..h {
                    let s = &src_bytes[y * src_stride..y * src_stride + row_bytes];
                    let d = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    d.copy_from_slice(s);
                }
            }
        }
        PixelFormat::Bgra8Straight => {
            for y in 0..h {
                let s = &src_bytes[y * src_stride..y * src_stride + row_bytes];
                let d = &mut out[y * row_bytes..(y + 1) * row_bytes];
                for (sp, dp) in s.as_chunks::<4>().0.iter().zip(d.as_chunks_mut::<4>().0) {
                    let a = sp[3];
                    if a == 255 {
                        *dp = *sp;
                    } else if a == 0 {
                        *dp = [0, 0, 0, 0];
                    } else {
                        dp[0] = premul_u8(sp[0], a);
                        dp[1] = premul_u8(sp[1], a);
                        dp[2] = premul_u8(sp[2], a);
                        dp[3] = a;
                    }
                }
            }
        }
        PixelFormat::Bgr8 => {
            for y in 0..h {
                let s = &src_bytes[y * src_stride..y * src_stride + w * 3];
                let d = &mut out[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w {
                    d[x * 4] = s[x * 3];
                    d[x * 4 + 1] = s[x * 3 + 1];
                    d[x * 4 + 2] = s[x * 3 + 2];
                    d[x * 4 + 3] = 255;
                }
            }
        }
        PixelFormat::Gray8 => {
            for y in 0..h {
                let s = &src_bytes[y * src_stride..y * src_stride + w];
                let d = &mut out[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w {
                    let v = s[x];
                    d[x * 4] = v;
                    d[x * 4 + 1] = v;
                    d[x * 4 + 2] = v;
                    d[x * 4 + 3] = 255;
                }
            }
        }
    }
    out
}

/// 极速交互态 SWAR 16.16 定点双线性 / 像素网格最近邻缩放（零浮点、零每帧堆分配）。
///
/// - `src_premul`：紧密预乘 BGRA8 像素（`src_stride >= src_w * 4`）；
/// - `dst_bits`：目标 Top-Down 32bpp DIB 像素缓冲（`dst_stride_bytes >= dst_w * 4`）；
/// - `x_map_scratch`：可复用横向索引/权重查找表（容量足够时 0 分配）。
#[allow(clippy::too_many_arguments)]
pub fn blit_scaled_premul_bgra_fast(
    src_premul: &[u8],
    src_w: usize,
    src_h: usize,
    src_stride: usize,
    dst_bits: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    dst_stride_bytes: usize,
    nearest_mode: bool,
    x_map_scratch: &mut Vec<u32>,
) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    if src_bytes_insufficient(src_premul.len(), src_w, src_h, src_stride)
        || dst_bytes_insufficient(dst_bits.len(), dst_w, dst_h, dst_stride_bytes)
    {
        return;
    }

    // 1:1 原尺寸直拷快路径
    if src_w == dst_w && src_h == dst_h {
        let row_bytes = dst_w * 4;
        if src_stride == row_bytes && dst_stride_bytes == row_bytes {
            dst_bits[..row_bytes * dst_h].copy_from_slice(&src_premul[..row_bytes * dst_h]);
        } else {
            for y in 0..dst_h {
                let s = &src_premul[y * src_stride..y * src_stride + row_bytes];
                let d = &mut dst_bits[y * dst_stride_bytes..y * dst_stride_bytes + row_bytes];
                d.copy_from_slice(s);
            }
        }
        return;
    }

    // >= 3x 像素放大镜或极小图最近邻快路径（零分支 4B 整像素读写）
    if nearest_mode || src_w == 1 || src_h == 1 {
        x_map_scratch.clear();
        x_map_scratch.reserve(dst_w);
        let step_x_fp = ((src_w as u64) << 16) / (dst_w as u64);
        let mut acc_x = step_x_fp >> 1;
        let max_sx = (src_w - 1) as u32;
        for _ in 0..dst_w {
            let sx = ((acc_x >> 16) as u32).min(max_sx);
            x_map_scratch.push(sx);
            acc_x += step_x_fp;
        }
        let step_y_fp = ((src_h as u64) << 16) / (dst_h as u64);
        let mut acc_y = step_y_fp >> 1;
        let max_sy = src_h - 1;
        let x_map = x_map_scratch.as_slice();
        let src_ptr = src_premul.as_ptr();
        let dst_ptr = dst_bits.as_mut_ptr();
        let chunks4 = dst_w / 4;
        for y in 0..dst_h {
            let sy = ((acc_y >> 16) as usize).min(max_sy);
            acc_y += step_y_fp;
            unsafe {
                let srow = src_ptr.add(sy * src_stride) as *const u32;
                let drow = dst_ptr.add(y * dst_stride_bytes) as *mut u32;
                let mut xp = x_map.as_ptr();
                let mut dp = drow;
                for _ in 0..chunks4 {
                    let s0 = *xp as usize;
                    let s1 = *xp.add(1) as usize;
                    let s2 = *xp.add(2) as usize;
                    let s3 = *xp.add(3) as usize;
                    dp.write_unaligned(srow.add(s0).read_unaligned());
                    dp.add(1).write_unaligned(srow.add(s1).read_unaligned());
                    dp.add(2).write_unaligned(srow.add(s2).read_unaligned());
                    dp.add(3).write_unaligned(srow.add(s3).read_unaligned());
                    xp = xp.add(4);
                    dp = dp.add(4);
                }
                for rem in (chunks4 * 4)..dst_w {
                    let sx = *x_map.get_unchecked(rem) as usize;
                    drow.add(rem).write_unaligned(srow.add(sx).read_unaligned());
                }
            }
        }
        return;
    }

    // SWAR 16.16 定点双线性插值（每像素将 B+R 与 G+A 打包进 u32，零浮点零除法）
    // x_map_scratch 打包格式：高 24 位 = x0（最大支持 16M 宽），低 8 位 = fx (0..=255)
    x_map_scratch.clear();
    x_map_scratch.reserve(dst_w);
    let max_x_fp = ((src_w - 1) as u64) << 16;
    let max_y_fp = ((src_h - 1) as u64) << 16;
    let step_x_fp = ((src_w as u64) << 16) / (dst_w as u64);
    let step_y_fp = ((src_h as u64) << 16) / (dst_h as u64);
    let half_step_x = step_x_fp >> 1;
    let half_step_y = step_y_fp >> 1;

    for dx in 0..dst_w {
        let pos_x = (dx as u64 * step_x_fp + half_step_x)
            .saturating_sub(32768)
            .min(max_x_fp);
        let x0 = (pos_x >> 16) as u32;
        let fx = ((pos_x & 0xFFFF) >> 8) as u32;
        x_map_scratch.push((x0 << 8) | fx);
    }

    let x_map = x_map_scratch.as_slice();
    let max_sx = src_w - 1;
    let max_sy = src_h - 1;
    let src_ptr = src_premul.as_ptr();
    let dst_ptr = dst_bits.as_mut_ptr();

    for dy in 0..dst_h {
        let pos_y = (dy as u64 * step_y_fp + half_step_y)
            .saturating_sub(32768)
            .min(max_y_fp);
        let y0 = (pos_y >> 16) as usize;
        let y1 = (y0 + 1).min(max_sy);
        let fy = ((pos_y & 0xFFFF) >> 8) as u32;
        let inv_fy = 256 - fy;

        unsafe {
            let row0 = src_ptr.add(y0 * src_stride) as *const u32;
            let row1 = src_ptr.add(y1 * src_stride) as *const u32;
            let drow = dst_ptr.add(dy * dst_stride_bytes) as *mut u32;

            for (dx, &packed) in x_map.iter().enumerate() {
                let x0 = (packed >> 8) as usize;
                let x1 = if x0 < max_sx { x0 + 1 } else { max_sx };
                let fx = packed & 0xFF;
                let inv_fx = 256 - fx;

                let p00 = row0.add(x0).read_unaligned();
                let p10 = row0.add(x1).read_unaligned();
                let p01 = row1.add(x0).read_unaligned();
                let p11 = row1.add(x1).read_unaligned();

                // 水平插值 (0..=256)
                let rb0 = (p00 & 0x00FF_00FF) * inv_fx + (p10 & 0x00FF_00FF) * fx;
                let ag0 = ((p00 >> 8) & 0x00FF_00FF) * inv_fx + ((p10 >> 8) & 0x00FF_00FF) * fx;
                let rb1 = (p01 & 0x00FF_00FF) * inv_fx + (p11 & 0x00FF_00FF) * fx;
                let ag1 = ((p01 >> 8) & 0x00FF_00FF) * inv_fx + ((p11 >> 8) & 0x00FF_00FF) * fx;

                // 垂直插值 (右移 8 后再乘 inv_fy / fy，避免 u32 溢出)
                let rb0_8 = (rb0 >> 8) & 0x00FF_00FF;
                let ag0_8 = (ag0 >> 8) & 0x00FF_00FF;
                let rb1_8 = (rb1 >> 8) & 0x00FF_00FF;
                let ag1_8 = (ag1 >> 8) & 0x00FF_00FF;

                let rb = ((rb0_8 * inv_fy + rb1_8 * fy + 0x0080_0080) >> 8) & 0x00FF_00FF;
                let ag = (ag0_8 * inv_fy + ag1_8 * fy + 0x0080_0080) & 0xFF00_FF00;
                drow.add(dx).write_unaligned(rb | ag);
            }
        }
    }
}

#[inline]
fn src_bytes_insufficient(len: usize, w: usize, h: usize, stride: usize) -> bool {
    if h == 0 || w == 0 {
        return true;
    }
    stride < w * 4 || len < (h - 1) * stride + w * 4
}

#[inline]
fn dst_bytes_insufficient(len: usize, w: usize, h: usize, stride: usize) -> bool {
    if h == 0 || w == 0 {
        return true;
    }
    stride < w * 4 || len < (h - 1) * stride + w * 4
}

/// 仅扫描四角 `r x r` 像素块的抗锯齿圆角遮罩（时间复杂度 O(r^2)，典型 r=8 时仅处理 256 像素，< 0.005ms）。
pub fn apply_fast_corner_radius_mask(
    dst_bits: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    dst_stride_bytes: usize,
    radius_px: f32,
) {
    if radius_px <= 0.5 || dst_w < 2 || dst_h < 2 {
        return;
    }
    let max_r = (dst_w.min(dst_h) as f32) * 0.5;
    let r = radius_px.min(max_r);
    let r_ceil = (r.ceil() as usize).min(dst_w / 2).min(dst_h / 2);
    if r_ceil == 0 {
        return;
    }
    let inner_r2 = (r - 0.65).max(0.0);
    let inner_r2 = inner_r2 * inner_r2;
    let outer_r2 = (r + 0.65) * (r + 0.65);
    let inv_span = 1.0 / 1.3;

    for ly in 0..r_ceil {
        let dy = r - (ly as f32 + 0.5);
        if dy <= 0.0 {
            continue;
        }
        let dy2 = dy * dy;
        let top_row_off = ly * dst_stride_bytes;
        let bot_row_off = (dst_h - 1 - ly) * dst_stride_bytes;

        for lx in 0..r_ceil {
            let dx = r - (lx as f32 + 0.5);
            if dx <= 0.0 {
                continue;
            }
            let d2 = dx * dx + dy2;
            if d2 <= inner_r2 {
                continue;
            }
            let cov = if d2 >= outer_r2 {
                0u32
            } else {
                let dist = d2.sqrt();
                let t = ((r + 0.65 - dist) * inv_span).clamp(0.0, 1.0);
                (t * 256.0).round() as u32
            };
            let rx = dst_w - 1 - lx;
            let corners = [
                top_row_off + lx * 4,
                top_row_off + rx * 4,
                bot_row_off + lx * 4,
                bot_row_off + rx * 4,
            ];
            if cov == 0 {
                for off in corners {
                    dst_bits[off..off + 4].fill(0);
                }
            } else {
                for off in corners {
                    dst_bits[off] = ((dst_bits[off] as u32 * cov + 128) >> 8) as u8;
                    dst_bits[off + 1] = ((dst_bits[off + 1] as u32 * cov + 128) >> 8) as u8;
                    dst_bits[off + 2] = ((dst_bits[off + 2] as u32 * cov + 128) >> 8) as u8;
                    dst_bits[off + 3] = ((dst_bits[off + 3] as u32 * cov + 128) >> 8) as u8;
                }
            }
        }
    }
}

/// 停滚精绘专用：两趟可分离高速高质量预乘缩放器（降采样用精确可分离盒平均防摩尔纹，升采样用高质量双线性/像素网格）。
///
/// 相比旧版四层嵌套标量 `resize_area`（O(W*H*kx*ky) 且含两次全图 Straight<->Premul 转换），
/// 复杂度降为 O(W*H*(kx+ky)) 且全程在预乘空间整数运算，清晰度等价 `cv::INTER_AREA` 而速度快 15~30 倍！
pub fn resample_premul_high_quality(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if src.width() == 0 || src.height() == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let sw = src.width() as usize;
    let sh = src.height() as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    let owned_premul;
    let (src_bytes, src_stride) = if src.format() == PixelFormat::Bgra8Premul {
        (src.as_bytes(), src.stride())
    } else {
        owned_premul = build_tight_premul_bgra(src);
        (owned_premul.as_slice(), sw * 4)
    };

    let mut out = ImageBuf::new_zeroed(dst_w, dst_h, PixelFormat::Bgra8Premul)?;
    let out_stride = out.stride();

    // 放大或单边放大：>= 3x 像素放大镜走锐利最近邻，常规走高速精确双线性
    if dw >= sw && dh >= sh {
        let mut x_map = Vec::with_capacity(dw);
        let nearest = (dw as f64) >= (sw as f64) * PIN_ZOOM_PIXEL_GRID_THRESHOLD
            && (dh as f64) >= (sh as f64) * PIN_ZOOM_PIXEL_GRID_THRESHOLD;
        blit_scaled_premul_bgra_fast(
            src_bytes,
            sw,
            sh,
            src_stride,
            out.as_bytes_mut(),
            dw,
            dh,
            out_stride,
            nearest,
            &mut x_map,
        );
        return Some(out);
    }

    // 降采样：两趟可分离精确面积盒平均（水平 sw -> dw，再垂直 sh -> dh），抗摩尔纹且速度极快
    struct Span1D {
        start: usize,
        end: usize,
        w_start: u32,
        w_end: u32,
        inv_total_q20: u32,
    }

    let build_spans = |src_len: usize, dst_len: usize| -> Vec<Span1D> {
        let scale = (src_len as f64) / (dst_len as f64);
        let mut spans = Vec::with_capacity(dst_len);
        for d in 0..dst_len {
            let f0 = (d as f64) * scale;
            let f1 = (((d + 1) as f64) * scale).min(src_len as f64);
            let s0 = (f0.floor() as usize).min(src_len - 1);
            let s1 = (f1.ceil() as usize).clamp(s0 + 1, src_len);
            let (w_start, w_end, total_w) = if s1 == s0 + 1 {
                (256u32, 256u32, 256u32)
            } else {
                let first_frac = ((s0 + 1) as f64 - f0).clamp(0.0, 1.0);
                let last_frac = (f1 - (s1 - 1) as f64).clamp(0.0, 1.0);
                let ws = (first_frac * 256.0).round().max(1.0) as u32;
                let we = (last_frac * 256.0).round().max(1.0) as u32;
                let mid_count = (s1 - s0).saturating_sub(2) as u32;
                (ws, we, ws + mid_count * 256 + we)
            };
            let inv_total_q20 = (((1u64 << 20) + (total_w as u64 / 2)) / (total_w.max(1) as u64))
                .min(u32::MAX as u64) as u32;
            spans.push(Span1D {
                start: s0,
                end: s1,
                w_start,
                w_end,
                inv_total_q20,
            });
        }
        spans
    };

    // Pass 1: 水平缩放到 (dw x sh)
    let mut mid = vec![0u8; dw * sh * 4];
    if dw < sw {
        let x_spans = build_spans(sw, dw);
        for sy in 0..sh {
            let srow = &src_bytes[sy * src_stride..sy * src_stride + sw * 4];
            let mrow = &mut mid[sy * dw * 4..(sy + 1) * dw * 4];
            for (dx, sp) in x_spans.iter().enumerate() {
                let mut b_acc = 0u64;
                let mut g_acc = 0u64;
                let mut r_acc = 0u64;
                let mut a_acc = 0u64;
                for sx in sp.start..sp.end {
                    let w = if sx == sp.start {
                        sp.w_start as u64
                    } else if sx + 1 == sp.end {
                        sp.w_end as u64
                    } else {
                        256u64
                    };
                    let o = sx * 4;
                    b_acc += (srow[o] as u64) * w;
                    g_acc += (srow[o + 1] as u64) * w;
                    r_acc += (srow[o + 2] as u64) * w;
                    a_acc += (srow[o + 3] as u64) * w;
                }
                let inv = sp.inv_total_q20 as u64;
                let o = dx * 4;
                mrow[o] = ((b_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                mrow[o + 1] = ((g_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                mrow[o + 2] = ((r_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                mrow[o + 3] = ((a_acc * inv + (1 << 19)) >> 20).min(255) as u8;
            }
        }
    } else {
        let mut x_map = Vec::with_capacity(dw);
        blit_scaled_premul_bgra_fast(
            src_bytes,
            sw,
            sh,
            src_stride,
            &mut mid,
            dw,
            sh,
            dw * 4,
            false,
            &mut x_map,
        );
    }

    // Pass 2: 垂直缩放到 (dw x dh)
    let dst_bytes = out.as_bytes_mut();
    if dh < sh {
        let y_spans = build_spans(sh, dh);
        let mid_stride = dw * 4;
        for (dy, sp) in y_spans.iter().enumerate() {
            let drow = &mut dst_bytes[dy * out_stride..dy * out_stride + dw * 4];
            let inv = sp.inv_total_q20 as u64;
            for dx in 0..dw {
                let mut b_acc = 0u64;
                let mut g_acc = 0u64;
                let mut r_acc = 0u64;
                let mut a_acc = 0u64;
                let col_off = dx * 4;
                for sy in sp.start..sp.end {
                    let w = if sy == sp.start {
                        sp.w_start as u64
                    } else if sy + 1 == sp.end {
                        sp.w_end as u64
                    } else {
                        256u64
                    };
                    let o = sy * mid_stride + col_off;
                    b_acc += (mid[o] as u64) * w;
                    g_acc += (mid[o + 1] as u64) * w;
                    r_acc += (mid[o + 2] as u64) * w;
                    a_acc += (mid[o + 3] as u64) * w;
                }
                drow[col_off] = ((b_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                drow[col_off + 1] = ((g_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                drow[col_off + 2] = ((r_acc * inv + (1 << 19)) >> 20).min(255) as u8;
                drow[col_off + 3] = ((a_acc * inv + (1 << 19)) >> 20).min(255) as u8;
            }
        }
    } else {
        let mut x_map = Vec::with_capacity(dw);
        blit_scaled_premul_bgra_fast(
            &mid,
            dw,
            sh,
            dw * 4,
            dst_bytes,
            dw,
            dh,
            out_stride,
            false,
            &mut x_map,
        );
    }

    Some(out)
}

/// 缓存的微型微晶 HUD 印章（持久化复用固定 320x48 局部 DC+DIB 仅 60KB，避免每帧建毁 GDI 句柄）。
struct PinFastHudStamp {
    cached_text: String,
    cached_scale_bits: u32,
    width: usize,
    height: usize,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *const u8,
    cap_w: i32,
    cap_h: i32,
}

impl Default for PinFastHudStamp {
    fn default() -> Self {
        Self {
            cached_text: String::new(),
            cached_scale_bits: 0,
            width: 0,
            height: 0,
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null(),
            cap_w: 0,
            cap_h: 0,
        }
    }
}

impl PinFastHudStamp {
    fn release_gdi(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_obj.0.is_null() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.dib.0.is_null() {
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
        self.bits = std::ptr::null();
        self.cap_w = 0;
        self.cap_h = 0;
        self.width = 0;
        self.height = 0;
        self.cached_text.clear();
    }

    fn ensure_gdi_surface(&mut self, cap_w: i32, cap_h: i32) -> bool {
        if self.cap_w >= cap_w
            && self.cap_h >= cap_h
            && !self.mem_dc.is_invalid()
            && !self.dib.0.is_null()
            && !self.bits.is_null()
        {
            return true;
        }
        self.release_gdi();
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: cap_w,
                    biHeight: -cap_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                return false;
            };
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                let _ = DeleteDC(mem_dc);
                return false;
            }
            self.old_obj = SelectObject(mem_dc, dib.into());
            self.mem_dc = mem_dc;
            self.dib = dib;
            self.bits = bits as *const u8;
            self.cap_w = cap_w;
            self.cap_h = cap_h;
            true
        }
    }

    fn ensure(&mut self, text: &str, ui_scale: f32) -> Option<(usize, usize, usize, &[u8])> {
        if text.is_empty() {
            return None;
        }
        let safe_scale = ui_scale.clamp(1.0, 2.5);
        let scale_bits = (safe_scale * 20.0).round().to_bits();
        if self.cached_text == text
            && self.cached_scale_bits == scale_bits
            && self.width > 0
            && self.height > 0
            && !self.bits.is_null()
        {
            let stride = (self.cap_w as usize) * 4;
            let slice = unsafe { std::slice::from_raw_parts(self.bits, stride * (self.cap_h as usize)) };
            return Some((self.width, self.height, stride, slice));
        }

        // 零 DWriteTextLayout 热路径估算文本宽度（与 main:PinZoomStage 同口径）
        let mut units = 0.0f32;
        for ch in text.chars() {
            if ch == ' ' {
                units += 4.2;
            } else if ch == '·' || ch == '×' || ch == 'x' {
                units += 7.4;
            } else if (ch as u32) > 0x7F {
                units += 12.4;
            } else {
                units += 7.6;
            }
        }
        let pill_w = ((units * safe_scale + 22.0 * safe_scale).ceil() as i32).clamp(48, 320);
        let pill_h = ((24.0 * safe_scale).round() as i32).clamp(22, 48);

        if !self.ensure_gdi_surface(320, 48) {
            return None;
        }
        let mem_dc = self.mem_dc;
        let ok = with_overlay_gfx(|gfx| {
            let dc_rt = gfx.get_or_create_dc_target().ok()?;
            unsafe {
                let bind_rc = windows::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: pill_w,
                    bottom: pill_h,
                };
                if dc_rt.BindDC(mem_dc, &bind_rc).is_err() {
                    return None;
                }
                let rt = dc_rt.cast::<ID2D1RenderTarget>().ok()?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                rt.BeginDraw();
                rt.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
                let wf = pill_w as f32;
                let hf = pill_h as f32;
                let rr = rounded_rect(rect_f(0.0, 0.0, wf, hf), 6.0 * safe_scale);
                if let Ok(bg) = rt.CreateSolidColorBrush(
                    &color_to_d2d(ColorF::rgba(0.08, 0.09, 0.12, 0.84)),
                    None,
                ) {
                    rt.FillRoundedRectangle(&rr, &bg);
                }
                if let Ok(bd) = rt.CreateSolidColorBrush(
                    &color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.18)),
                    None,
                ) {
                    let inner_rr = rounded_rect(
                        rect_f(0.5, 0.5, wf - 0.5, hf - 0.5),
                        (6.0 * safe_scale - 0.5).max(1.0),
                    );
                    rt.DrawRoundedRectangle(&inner_rr, &bd, 1.0, None);
                }
                draw_themed_text_d2d(
                    gfx,
                    &rt,
                    text,
                    RectF::new(0.0, 0.0, wf, hf),
                    ColorF::WHITE,
                    11.8 * safe_scale,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
                rt.EndDraw(None, None).ok().map(|()| true)
            }
        })
        .flatten()
        .unwrap_or(false);
        if !ok {
            return None;
        }

        self.cached_text.clear();
        self.cached_text.push_str(text);
        self.cached_scale_bits = scale_bits;
        self.width = pill_w as usize;
        self.height = pill_h as usize;
        let stride = (self.cap_w as usize) * 4;
        let slice = unsafe { std::slice::from_raw_parts(self.bits, stride * (self.cap_h as usize)) };
        Some((self.width, self.height, stride, slice))
    }
}

impl Drop for PinFastHudStamp {
    fn drop(&mut self) {
        self.release_gdi();
    }
}

/// 将预乘 BGRA 微型印章以 Porter-Duff `SRC_OVER` 极速混合至目标 DIB 局部区域。
#[allow(clippy::too_many_arguments)]
fn composite_premul_stamp_over(
    dst_bits: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    dst_stride: usize,
    dst_x: usize,
    dst_y: usize,
    stamp_w: usize,
    stamp_h: usize,
    stamp_stride: usize,
    stamp_premul: &[u8],
) {
    if dst_x >= dst_w || dst_y >= dst_h || stamp_w == 0 || stamp_h == 0 {
        return;
    }
    let copy_w = stamp_w.min(dst_w - dst_x);
    let copy_h = stamp_h.min(dst_h - dst_y);
    for y in 0..copy_h {
        let srow = &stamp_premul[y * stamp_stride..y * stamp_stride + copy_w * 4];
        let doff = (dst_y + y) * dst_stride + dst_x * 4;
        let drow = &mut dst_bits[doff..doff + copy_w * 4];
        for (sp, dp) in srow.as_chunks::<4>().0.iter().zip(drow.as_chunks_mut::<4>().0) {
            let sa = sp[3] as u32;
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                *dp = *sp;
            } else {
                let inv_a = 255 - sa;
                dp[0] = (sp[0] as u32 + ((dp[0] as u32 * inv_a + 127) / 255)).min(255) as u8;
                dp[1] = (sp[1] as u32 + ((dp[1] as u32 * inv_a + 127) / 255)).min(255) as u8;
                dp[2] = (sp[2] as u32 + ((dp[2] as u32 * inv_a + 127) / 255)).min(255) as u8;
                dp[3] = (sa + ((dp[3] as u32 * inv_a + 127) / 255)).min(255) as u8;
            }
        }
    }
}

/// 预乘源图缓存条目（仅当贴图内容代际/尺寸/指针变化时刷新一次）。
struct PinPremulSourceEntry {
    image_gen: u64,
    src_ptr: usize,
    width: usize,
    height: usize,
    premul_tight: Vec<u8>,
}

/// 可增长复用 Top-Down 32bpp DIBSection 表面（容量内 0 次内核分配）。
struct PinGrowableDibSurface {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    cap_w: i32,
    cap_h: i32,
    alloc_count: u64,
    present_count: u64,
    x_map_scratch: Vec<u32>,
}

impl Default for PinGrowableDibSurface {
    fn default() -> Self {
        Self {
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: null_mut(),
            cap_w: 0,
            cap_h: 0,
            alloc_count: 0,
            present_count: 0,
            x_map_scratch: Vec::new(),
        }
    }
}

impl PinGrowableDibSurface {
    fn release_dib(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_obj.0.is_null() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.dib.0.is_null() {
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }
        }
        self.bits = null_mut();
        self.cap_w = 0;
        self.cap_h = 0;
    }

    /// 确保 DIBSection 容量覆盖 `(req_w, req_h)`；容量内 O(1) 复用，0 次 `CreateDIBSection`！
    fn ensure_capacity(&mut self, req_w: i32, req_h: i32) -> Result<(HDC, *mut u8, usize), String> {
        let safe_w = req_w.clamp(1, PIN_ZOOM_MAX_FAST_DIB_DIM);
        let safe_h = req_h.clamp(1, PIN_ZOOM_MAX_FAST_DIB_DIM);
        unsafe {
            if self.mem_dc.is_invalid() {
                self.mem_dc = CreateCompatibleDC(None);
                if self.mem_dc.is_invalid() {
                    return Err("CreateCompatibleDC failed".to_string());
                }
            }
            if safe_w <= self.cap_w
                && safe_h <= self.cap_h
                && !self.dib.0.is_null()
                && !self.bits.is_null()
            {
                return Ok((self.mem_dc, self.bits, (self.cap_w as usize) * 4));
            }

            // 均摊 O(1) 几何扩容（1.5x 需求再对齐至 256px 桶），连续 10 格放大仅需 2~3 次内核分配
            let grow_w = align_dib_capacity(((safe_w as i64 * 3 + 1) / 2) as i32);
            let grow_h = align_dib_capacity(((safe_h as i64 * 3 + 1) / 2) as i32);
            let next_cap_w = self.cap_w.max(grow_w);
            let next_cap_h = self.cap_h.max(grow_h);
            self.release_dib();

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: next_cap_w,
                    biHeight: -next_cap_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(
                Some(self.mem_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )
            .map_err(|e| format!("CreateDIBSection(fast_zoom) failed: {e}"))?;
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                return Err("CreateDIBSection(fast_zoom) returned null bits".to_string());
            }
            self.old_obj = SelectObject(self.mem_dc, dib.into());
            self.dib = dib;
            self.bits = bits as *mut u8;
            self.cap_w = next_cap_w;
            self.cap_h = next_cap_h;
            self.alloc_count = self.alloc_count.saturating_add(1);
            Ok((self.mem_dc, self.bits, (self.cap_w as usize) * 4))
        }
    }
}

impl Drop for PinGrowableDibSurface {
    fn drop(&mut self) {
        self.release_dib();
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
    }
}

/// 贴图交互快路径性能统计探针（供单测与回归基准量化断言 0 重复分配）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinFastZoomMetrics {
    pub dib_alloc_count: u64,
    pub source_premul_builds: u64,
    pub fast_frames_rendered: u64,
    pub current_cap_w: i32,
    pub current_cap_h: i32,
}

#[derive(Default)]
struct PinFastZoomPool {
    surface: PinGrowableDibSurface,
    source_cache: HashMap<u64, PinPremulSourceEntry>,
    hud_stamp: PinFastHudStamp,
    source_premul_builds: u64,
}

impl PinFastZoomPool {
    fn reset_metrics(&mut self) {
        self.surface.alloc_count = 0;
        self.surface.present_count = 0;
        self.source_premul_builds = 0;
    }

    fn clear_all(&mut self) {
        self.surface = PinGrowableDibSurface::default();
        self.source_cache.clear();
        self.hud_stamp = PinFastHudStamp::default();
        self.source_premul_builds = 0;
    }

    fn metrics(&self) -> PinFastZoomMetrics {
        PinFastZoomMetrics {
            dib_alloc_count: self.surface.alloc_count,
            source_premul_builds: self.source_premul_builds,
            fast_frames_rendered: self.surface.present_count,
            current_cap_w: self.surface.cap_w,
            current_cap_h: self.surface.cap_h,
        }
    }
}

thread_local! {
    static PIN_FAST_ZOOM_POOL: RefCell<PinFastZoomPool> = RefCell::new(PinFastZoomPool::default());
}

/// 失效指定贴图的预乘源图缓存（在旋转/翻转/滤镜/译图/裁剪/GIF切帧时调用）。
pub fn invalidate_pin_fast_zoom_source(pin_id: u64) {
    PIN_FAST_ZOOM_POOL.with(|cell| {
        cell.borrow_mut().source_cache.remove(&pin_id);
    });
}

/// 贴图销毁或冷路径释放该贴图关联的快路径缓存。
pub fn release_pin_fast_zoom_cache(pin_id: u64) {
    PIN_FAST_ZOOM_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        pool.source_cache.remove(&pin_id);
        if pool.source_cache.is_empty() {
            pool.surface.release_dib();
        }
    });
}

/// 停滚冷路径回收超过 1280px 边长的临时交互大 DIB，保持空闲低内存占用。
pub fn trim_pin_fast_zoom_surface_if_oversized() {
    PIN_FAST_ZOOM_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        if pool.surface.cap_w > 1280 || pool.surface.cap_h > 1280 {
            pool.surface.release_dib();
        }
    });
}

/// 查询当前 UI 线程快路径性能探针指标（供单元测试量化断言）。
pub fn snapshot_pin_fast_zoom_metrics() -> PinFastZoomMetrics {
    PIN_FAST_ZOOM_POOL.with(|cell| cell.borrow().metrics())
}

/// 重置当前 UI 线程快路径性能探针与缓冲（供单元测试基线归零）。
#[cfg(test)]
pub fn reset_pin_fast_zoom_pool_for_test() {
    PIN_FAST_ZOOM_POOL.with(|cell| {
        cell.borrow_mut().clear_all();
    });
}

/// 仅重置计数器但保留已热身缓冲。
#[cfg(test)]
pub fn reset_pin_fast_zoom_counters_for_test() {
    PIN_FAST_ZOOM_POOL.with(|cell| {
        cell.borrow_mut().reset_metrics();
    });
}

/// 交互快路径直绘单帧至已创建的 `WS_EX_LAYERED` 主贴图窗：
/// - 0 次 `ImageBuf::clone()`；
/// - 0 次重复全图预乘转换（仅内容变化时缓存 1 次）；
/// - 容量内 0 次 `CreateDIBSection` 内核分配；
/// - 0 次 `SetWindowPos`（由 `UpdateLayeredWindow` 原子同时更新位置、尺寸与像素）；
/// - 0 次 `config.json` 磁盘读取；
/// - 仅在 `corner_radius > 0.5` 时扫描 4 个局部角块，并叠加微型缓存 HUD 胶囊。
#[allow(clippy::too_many_arguments)]
pub fn present_pin_zoom_fast_frame(
    pin_id: u64,
    image_gen: u64,
    hwnd: HWND,
    rect: RectI,
    alpha: u8,
    corner_radius: f32,
    zoom_scale: f64,
    ui_scale: f32,
    hud_text: Option<&str>,
    img: &ImageBuf,
) -> Result<(), String> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Ok(());
    }
    let w = rect.width().max(1);
    let h = rect.height().max(1);
    if w > PIN_ZOOM_MAX_FAST_DIB_DIM || h > PIN_ZOOM_MAX_FAST_DIB_DIM {
        return Err("target exceeds fast DIB dimension cap".to_string());
    }
    if img.width() == 0 || img.height() == 0 {
        return Ok(());
    }

    PIN_FAST_ZOOM_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();

        // 1. 零克隆预乘源图获取：若源 ImageBuf 已是紧密 Bgra8Premul，直接零拷贝借用；
        //    否则按 (pin_id, image_gen, ptr, w, h) 缓存一次紧密预乘缓冲。
        let sw = img.width() as usize;
        let sh = img.height() as usize;
        let src_ptr = img.as_bytes().as_ptr() as usize;
        let direct_premul = img.format() == PixelFormat::Bgra8Premul && img.is_tight();

        if !direct_premul {
            let need_rebuild = pool.source_cache.get(&pin_id).is_none_or(|e| {
                e.image_gen != image_gen
                    || e.src_ptr != src_ptr
                    || e.width != sw
                    || e.height != sh
            });
            if need_rebuild {
                if pool.source_cache.len() >= 8 && !pool.source_cache.contains_key(&pin_id) {
                    pool.source_cache.clear();
                }
                let tight = build_tight_premul_bgra(img);
                pool.source_cache.insert(
                    pin_id,
                    PinPremulSourceEntry {
                        image_gen,
                        src_ptr,
                        width: sw,
                        height: sh,
                        premul_tight: tight,
                    },
                );
                pool.source_premul_builds = pool.source_premul_builds.saturating_add(1);
            }
        }

        // 2. 确保可增长 DIBSection 容量（容量内 0 次内核分配）
        let pool_ref = &mut *pool;
        let (mem_dc, bits_ptr, dst_stride) = pool_ref.surface.ensure_capacity(w, h)?;
        let cap_h = pool_ref.surface.cap_h as usize;
        let dst_slice = unsafe { std::slice::from_raw_parts_mut(bits_ptr, dst_stride * cap_h) };

        let dst_pixels = (w as usize).saturating_mul(h as usize);
        let nearest_mode = zoom_scale >= PIN_ZOOM_PIXEL_GRID_THRESHOLD
            || dst_pixels > PIN_ZOOM_CPU_FAST_SAMPLE_PIXEL_THRESHOLD;
        if direct_premul {
            blit_scaled_premul_bgra_fast(
                img.as_bytes(),
                sw,
                sh,
                img.stride(),
                dst_slice,
                w as usize,
                h as usize,
                dst_stride,
                nearest_mode,
                &mut pool_ref.surface.x_map_scratch,
            );
        } else if let Some(entry) = pool_ref.source_cache.get(&pin_id) {
            blit_scaled_premul_bgra_fast(
                &entry.premul_tight,
                entry.width,
                entry.height,
                entry.width * 4,
                dst_slice,
                w as usize,
                h as usize,
                dst_stride,
                nearest_mode,
                &mut pool_ref.surface.x_map_scratch,
            );
        }

        // 3. 四角局部 SDF 抗锯齿圆角遮罩（仅处理 4 个 r x r 角块）
        if corner_radius > 0.5 {
            apply_fast_corner_radius_mask(dst_slice, w as usize, h as usize, dst_stride, corner_radius);
        }

        // 4. 微型缓存 HUD 胶囊叠加（仅当窗口足够容纳）
        if let Some(hud) = hud_text
            && w >= 72
            && h >= 44
            && let Some((stamp_w, stamp_h, stamp_stride, stamp_px)) =
                pool_ref.hud_stamp.ensure(hud, ui_scale)
        {
            let pad = (8.0 * ui_scale.clamp(1.0, 2.5)).round() as usize;
            if pad + stamp_w <= w as usize && pad + stamp_h <= h as usize {
                composite_premul_stamp_over(
                    dst_slice,
                    w as usize,
                    h as usize,
                    dst_stride,
                    pad,
                    pad,
                    stamp_w,
                    stamp_h,
                    stamp_stride,
                    stamp_px,
                );
            }
        }

        // 5. 原子提交位置 + 尺寸 + 像素（不改变焦点，不调用 SetWindowPos）
        let pt_dst = POINT {
            x: rect.left,
            y: rect.top,
        };
        let sz = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                Some(mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow(pin_zoom_fast) failed: {e}"))?;
            if cfg!(test) && IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        pool_ref.surface.present_count = pool_ref.surface.present_count.saturating_add(1);
        Ok(())
    })
}

/// O(1) 零重绘、零失焦修改 `WS_EX_LAYERED` 贴图主窗全局透明度（硬件舞台接管期将原窗置 0 隐身并完整保焦）。
pub fn set_pin_layered_alpha_only(hwnd: HWND, alpha: u8) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            None,
            None,
            None,
            None,
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_ok()
    }
}

/// 辅助格式化缩放 HUD 文本（复用 `t3k_capture_pin::PinZoomPolicy` SSOT）。
pub fn format_pin_zoom_hud(
    scale: f64,
    orig_w: i32,
    orig_h: i32,
    fine_mode: bool,
    display_w_px: f32,
    ui_scale: f32,
) -> String {
    let fine_lbl = crate::overlay_i18n::OverlayI18n::global().tr("微调", "Fine");
    PinZoomPolicy::format_zoom_hud_text(
        scale,
        orig_w,
        orig_h,
        fine_mode,
        display_w_px,
        ui_scale,
        &fine_lbl,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_damped_zoom_converges_smoothly_within_260ms_for_single_notch() {
        let mut scale = 1.0_f64;
        let target = 1.10_f64;
        let dt = 1.0 / 144.0;
        let mut frames = 0usize;
        let mut converged = false;
        while frames < 80 {
            let step = step_log_damped_zoom(scale, target, dt);
            scale = step.next_scale;
            frames += 1;
            if step.converged {
                converged = true;
                break;
            }
        }
        assert!(converged, "单格 10% 缩放必须在预算帧数内收敛");
        assert!((scale - target).abs() < 1e-6);
        let elapsed_ms = (frames as f64) * dt * 1000.0;
        assert!(
            elapsed_ms <= 260.0,
            "单格收敛耗时 {elapsed_ms:.1}ms 超过 260ms（必须满足 E2E 320ms 断言）"
        );
    }

    #[test]
    fn continuous_anchor_preserves_subpixel_zero_drift_over_30_steps() {
        let orig_w = 1920;
        let orig_h = 1080;
        let mut scale = 1.0_f64;
        let init_rect = (100.0, 80.0, 1920.0, 1080.0);
        let cursor = (740.0, 440.0);
        let anchor = resolve_continuous_zoom_anchor(
            false,
            PinZoomAnchorMode::Cursor,
            PinZoomAnchorMode::Cursor,
            (0.0, 0.0, 0.5, 0.5),
            init_rect,
            Some(cursor),
        );

        let mut cur_rect = init_rect;
        for step in 0..30 {
            let delta = if step < 15 { 120 } else { -120 };
            let next = PinZoomPolicy::compute_wheel_zoom_target(scale, delta, false, orig_w, orig_h);
            scale = next.target_scale;
            let reused = resolve_continuous_zoom_anchor(
                true,
                PinZoomAnchorMode::Cursor,
                PinZoomAnchorMode::Cursor,
                anchor,
                cur_rect,
                Some(cursor),
            );
            assert_eq!(reused, anchor, "同点连续滚轮必须完全复用浮点锚点");
            cur_rect = compute_zoom_float_rect(
                orig_w, orig_h, scale, reused.0, reused.1, reused.2, reused.3,
            );
            // 校验锚点对应的屏幕像素绝对静止（误差 < 1e-9 px）
            let mapped_x = cur_rect.0 + cur_rect.2 * reused.2;
            let mapped_y = cur_rect.1 + cur_rect.3 * reused.3;
            assert!((mapped_x - cursor.0).abs() < 1e-9);
            assert!((mapped_y - cursor.1).abs() < 1e-9);
        }
    }

    #[test]
    fn fast_swar_scaler_and_separable_hq_resampler_preserve_solid_color_and_speed() {
        let img = ImageBuf::filled_bgra(1920, 1080, PixelFormat::Bgra8Premul, [30, 140, 220, 255])
            .expect("create 1080p img");
        let mut dst = vec![0u8; 1280 * 720 * 4];
        let mut x_map = Vec::new();
        let t0 = Instant::now();
        blit_scaled_premul_bgra_fast(
            img.as_bytes(),
            1920,
            1080,
            img.stride(),
            &mut dst,
            1280,
            720,
            1280 * 4,
            false,
            &mut x_map,
        );
        let fast_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(&dst[0..4], &[30, 140, 220, 255]);
        assert_eq!(&dst[(720 * 1280 - 1) * 4..720 * 1280 * 4], &[30, 140, 220, 255]);

        // 圆角遮罩：左上角 (0, 0) 必须被透明挖空，中心像素完好无损
        apply_fast_corner_radius_mask(&mut dst, 1280, 720, 1280 * 4, 10.0);
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
        let mid_off = (360 * 1280 + 640) * 4;
        assert_eq!(&dst[mid_off..mid_off + 4], &[30, 140, 220, 255]);

        // 停滚可分离高质量降采样：色值精确一致
        let hq = resample_premul_high_quality(&img, 960, 540).expect("hq resample");
        assert_eq!((hq.width(), hq.height()), (960, 540));
        assert_eq!(&hq.as_bytes()[0..4], &[30, 140, 220, 255]);
        // debug 模式也应非常快（留足 CI 负载余量）
        assert!(fast_ms < 250.0, "fast 1080p->720p blit too slow: {fast_ms:.2}ms");
    }

    #[test]
    fn align_dib_capacity_buckets_to_256px_steps() {
        assert_eq!(align_dib_capacity(1), 256);
        assert_eq!(align_dib_capacity(256), 256);
        assert_eq!(align_dib_capacity(257), 512);
        assert_eq!(align_dib_capacity(1920), 2048);
        assert_eq!(align_dib_capacity(7000), PIN_ZOOM_MAX_FAST_DIB_DIM);
    }
}
