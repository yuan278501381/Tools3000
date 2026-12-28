//! 桌面贴图核心纯策略集合 (SSOT)：
//! - `PinZoomPolicy`：10% 几何缩放 + 100% 磁吸、`Alt` ±1% 精细缩放、亚刻度累积器、三锚点模式与防漂移会话、透明度调节与 HUD 格式化；
//! - `PinAutoFitPolicy`：`#493` 超工作区 85% 外部贴图自动等比适配，原地区域截图严守 1:1，单张边框覆写；
//! - `PinSnapPolicy`：`#517` 多屏/负坐标边缘与邻近贴图最近边优先磁吸；
//! - `PinSpawnCalculator`：原位还原 + 美化 padding 逆向对齐 + 便签垂直堆叠 + `#472` 历史剪贴板 `hideOnPin=false` 连续贴图 6 步 `28 * dpi_scale` 对角避让级联；
//! - `PinFileNamingPolicy`：备注归一化、Windows 保留设备名清洗与防覆写顺延命名；
//! - 焦点安全与交互策略（`#472`/`#473`/`#493`）：悬停切焦严格校验 `fg_tid == self_tid` 绝不跨进程抢焦；`Click` 模式常规浮条不拦 `Esc` 1 下直关；双击/中键关闭与快捷键表驱动分发。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use t3k_capture_markup::PointI;
use t3k_graphics::{ImageBuf, PixelFormat, RectI};

use crate::constants::{
    PIN_AUTO_FIT_FITTED_THRESHOLD, PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION,
    PIN_AUTO_FIT_MIN_READABLE_DIP, PIN_AUTO_FIT_MIN_VIEWPORT_PX, PIN_CASCADE_AVOID_GAP_DIP,
    PIN_CASCADE_CYCLE_LENGTH, PIN_CASCADE_RESET_IDLE_MS, PIN_CASCADE_STEP_DIP,
    PIN_DEFAULT_EDGE_SNAP_DIP, PIN_DIRECT_ANCHOR_MOVE_TOLERANCE_PX, PIN_DIRECT_ANCHOR_SESSION_MS,
    PIN_DRAG_START_THRESHOLD_DIP, PIN_FINE_OPACITY_STEP, PIN_FINE_SUB_NOTCH_THRESHOLD,
    PIN_FINE_ZOOM_STEP_PERCENT, PIN_MAX_CONFIGURABLE_SNAP_DIP, PIN_MAX_DEFAULT_EDGE_SNAP_PX,
    PIN_MAX_OPACITY, PIN_MAX_PHYSICAL_SNAP_PX, PIN_MAX_SCALE, PIN_MIN_DEFAULT_EDGE_SNAP_PX,
    PIN_MIN_OPACITY, PIN_MIN_SCALE, PIN_NORMAL_OPACITY_STEP, PIN_NORMAL_WHEEL_STEP_BASE,
    PIN_SNAP_TO_100_THRESHOLD, PIN_STANDARD_WHEEL_DELTA, PIN_WHEEL_ACCUM_RESET_MS,
};

// ── 1. PinZoomPolicy：缩放、100% 磁吸、锚点、透明度与 HUD 格式化 ───────────────

/// 贴图缩放与折叠收起锚点模式（配置键 `/capture/pinZoomAnchorMode`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinZoomAnchorMode {
    #[default]
    Cursor,
    Center,
    TopLeft,
}

impl PinZoomAnchorMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "center" => Self::Center,
            "top_left" => Self::TopLeft,
            _ => Self::Cursor,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::Center => "center",
            Self::TopLeft => "top_left",
        }
    }
}

/// 贴图缩放计算结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinZoomStepResult {
    pub target_scale: f64,
    pub snapped_to_100: bool,
    pub fine_mode: bool,
}

/// 滚轮亚刻度累积器（兼容机械滚轮满格 ±120 与精密触控板亚刻度）。
#[derive(Debug, Clone, Copy, Default)]
pub struct PinWheelAccumulator {
    pending_delta: i32,
    last_tick_ms: u64,
    last_fine_mode: bool,
}

impl PinWheelAccumulator {
    pub fn reset(&mut self) {
        self.pending_delta = 0;
        self.last_tick_ms = 0;
    }

    pub fn consume(&mut self, raw_delta: i32, now_tick_ms: u64, fine_mode: bool) -> i32 {
        if raw_delta == 0 {
            return 0;
        }
        let timed_out = self.last_tick_ms != 0
            && now_tick_ms >= self.last_tick_ms
            && (now_tick_ms - self.last_tick_ms) > PIN_WHEEL_ACCUM_RESET_MS;
        let mode_changed = self.pending_delta != 0 && fine_mode != self.last_fine_mode;
        let reversed = self.pending_delta != 0 && ((self.pending_delta > 0) != (raw_delta > 0));
        if timed_out || mode_changed || reversed {
            self.pending_delta = 0;
        }
        self.last_tick_ms = now_tick_ms;
        self.last_fine_mode = fine_mode;

        if raw_delta.abs() >= PIN_STANDARD_WHEEL_DELTA || !fine_mode {
            self.pending_delta = 0;
            return raw_delta;
        }

        self.pending_delta += raw_delta;
        let steps = self.pending_delta / PIN_FINE_SUB_NOTCH_THRESHOLD;
        if steps == 0 {
            return 0;
        }
        self.pending_delta -= steps * PIN_FINE_SUB_NOTCH_THRESHOLD;
        steps * PIN_STANDARD_WHEEL_DELTA
    }
}

/// 解析后的浮点缩放锚点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinResolvedAnchor {
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub rel_x: f64,
    pub rel_y: f64,
    pub reused_session: bool,
}

/// 连续精细缩放防浮点取整漂移的锚点会话。
#[derive(Debug, Clone, Copy, Default)]
pub struct PinZoomAnchorSession {
    active: bool,
    last_tick_ms: u64,
    last_mode: PinZoomAnchorMode,
    anchor_x: f64,
    anchor_y: f64,
    rel_x: f64,
    rel_y: f64,
    last_applied_rect: Option<RectI>,
}

impl PinZoomAnchorSession {
    pub fn reset(&mut self) {
        self.active = false;
        self.last_tick_ms = 0;
        self.last_applied_rect = None;
    }

    pub fn resolve(
        &mut self,
        current_rect: RectI,
        cursor: Option<(f64, f64)>,
        now_tick_ms: u64,
        mode: PinZoomAnchorMode,
    ) -> PinResolvedAnchor {
        let within_time = self.active
            && self.last_mode == mode
            && now_tick_ms >= self.last_tick_ms
            && (now_tick_ms - self.last_tick_ms) <= PIN_DIRECT_ANCHOR_SESSION_MS;
        let rect_unchanged = self
            .last_applied_rect
            .map(|r| r == current_rect)
            .unwrap_or(true);
        let cursor_stable = mode != PinZoomAnchorMode::Cursor
            || cursor
                .map(|(cx, cy)| {
                    (cx - self.anchor_x).abs() <= PIN_DIRECT_ANCHOR_MOVE_TOLERANCE_PX
                        && (cy - self.anchor_y).abs() <= PIN_DIRECT_ANCHOR_MOVE_TOLERANCE_PX
                })
                .unwrap_or(true);

        if within_time && rect_unchanged && cursor_stable {
            self.last_tick_ms = now_tick_ms;
            return PinResolvedAnchor {
                anchor_x: self.anchor_x,
                anchor_y: self.anchor_y,
                rel_x: self.rel_x,
                rel_y: self.rel_y,
                reused_session: true,
            };
        }

        let fresh = PinZoomPolicy::compute_zoom_anchor_for_mode(mode, current_rect, cursor);
        self.anchor_x = fresh.anchor_x;
        self.anchor_y = fresh.anchor_y;
        self.rel_x = fresh.rel_x;
        self.rel_y = fresh.rel_y;
        self.last_mode = mode;
        self.active = true;
        self.last_tick_ms = now_tick_ms;
        self.last_applied_rect = None;
        fresh
    }

    pub fn record_applied_rect(&mut self, rect: RectI) {
        self.last_applied_rect = Some(rect);
    }
}

/// 贴图缩放与透明度核心策略命名空间。
pub struct PinZoomPolicy;

impl PinZoomPolicy {
    /// 计算滚轮缩放目标倍率（普通 10% 几何步进 + 100% 双向磁吸；`Alt` ±1% 线性精细步进）。
    pub fn compute_wheel_zoom_target(
        current_scale: f64,
        wheel_delta: i32,
        fine_alt_mode: bool,
        orig_w: i32,
        orig_h: i32,
    ) -> PinZoomStepResult {
        let safe_cur = if current_scale.is_finite() {
            current_scale
        } else {
            1.0
        };
        let clamped_cur = safe_cur.clamp(PIN_MIN_SCALE, PIN_MAX_SCALE);
        if wheel_delta == 0 {
            return PinZoomStepResult {
                target_scale: clamped_cur,
                snapped_to_100: false,
                fine_mode: fine_alt_mode,
            };
        }
        let notches = wheel_delta as f64 / PIN_STANDARD_WHEEL_DELTA as f64;
        let mut raw_target = if fine_alt_mode {
            let max_dim = orig_w.max(orig_h);
            let min_pixel_step = if max_dim > 0 { 1.0 / max_dim as f64 } else { 0.0 };
            let using_one_pct = min_pixel_step <= PIN_FINE_ZOOM_STEP_PERCENT + 1e-9;
            let rounded_notches = notches.round();
            let is_int_notches =
                notches.abs() >= 1.0 - 1e-6 && (notches - rounded_notches).abs() <= 1e-6;
            if using_one_pct && is_int_notches {
                const FLOAT_PCT_EPS: f64 = 1e-3;
                let step_count = rounded_notches as i32;
                let next_pct = if step_count > 0 {
                    (clamped_cur * 100.0 + FLOAT_PCT_EPS).floor() as i32 + step_count
                } else {
                    (clamped_cur * 100.0 - FLOAT_PCT_EPS).ceil() as i32 + step_count
                };
                next_pct as f64 / 100.0
            } else {
                let eff_step = PIN_FINE_ZOOM_STEP_PERCENT.max(min_pixel_step);
                clamped_cur + eff_step * notches
            }
        } else {
            clamped_cur * PIN_NORMAL_WHEEL_STEP_BASE.powf(notches)
        };

        let mut snapped = false;
        if !fine_alt_mode {
            let crossed_up =
                clamped_cur < 1.0 - PIN_SNAP_TO_100_THRESHOLD && raw_target >= 1.0 - 1e-6;
            let crossed_down =
                clamped_cur > 1.0 + PIN_SNAP_TO_100_THRESHOLD && raw_target <= 1.0 + 1e-6;
            if crossed_up || crossed_down {
                raw_target = 1.0;
                snapped = true;
            }
        }

        PinZoomStepResult {
            target_scale: raw_target.clamp(PIN_MIN_SCALE, PIN_MAX_SCALE),
            snapped_to_100: snapped,
            fine_mode: fine_alt_mode,
        }
    }

    /// 计算滚轮透明度调节目标（普通 ±5%，叠加 `Alt` ±1%）。
    pub fn compute_wheel_opacity_target(
        current_opacity: f32,
        wheel_delta: i32,
        fine_alt_mode: bool,
    ) -> f32 {
        let safe_op = if current_opacity.is_finite() {
            current_opacity
        } else {
            1.0
        };
        let cur = safe_op.clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY);
        if wheel_delta == 0 {
            return cur;
        }
        let notches = wheel_delta as f64 / PIN_STANDARD_WHEEL_DELTA as f64;
        let rounded = notches.round();
        let is_int = notches.abs() >= 1.0 - 1e-6 && (notches - rounded).abs() <= 1e-6;
        let raw = if is_int {
            let step_pct = if fine_alt_mode { 1 } else { 5 };
            let cur_pct = (cur as f64 * 100.0).round() as i32;
            (cur_pct + (rounded as i32) * step_pct) as f64 / 100.0
        } else {
            let step = if fine_alt_mode {
                PIN_FINE_OPACITY_STEP as f64
            } else {
                PIN_NORMAL_OPACITY_STEP as f64
            };
            cur as f64 + step * notches
        };
        (raw as f32).clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY)
    }

    /// 按锚点模式求解缩放锚点。
    pub fn compute_zoom_anchor_for_mode(
        mode: PinZoomAnchorMode,
        current_rect: RectI,
        cursor: Option<(f64, f64)>,
    ) -> PinResolvedAnchor {
        let l = current_rect.left as f64;
        let t = current_rect.top as f64;
        let w = (current_rect.width() as f64).max(1.0);
        let h = (current_rect.height() as f64).max(1.0);
        match mode {
            PinZoomAnchorMode::TopLeft => PinResolvedAnchor {
                anchor_x: l,
                anchor_y: t,
                rel_x: 0.0,
                rel_y: 0.0,
                reused_session: false,
            },
            PinZoomAnchorMode::Center => PinResolvedAnchor {
                anchor_x: l + w * 0.5,
                anchor_y: t + h * 0.5,
                rel_x: 0.5,
                rel_y: 0.5,
                reused_session: false,
            },
            PinZoomAnchorMode::Cursor => {
                if let Some((cx, cy)) = cursor
                    && cx >= l
                    && cx <= l + w
                    && cy >= t
                    && cy <= t + h
                {
                    return PinResolvedAnchor {
                        anchor_x: cx,
                        anchor_y: cy,
                        rel_x: (cx - l) / w,
                        rel_y: (cy - t) / h,
                        reused_session: false,
                    };
                }
                PinResolvedAnchor {
                    anchor_x: l + w * 0.5,
                    anchor_y: t + h * 0.5,
                    rel_x: 0.5,
                    rel_y: 0.5,
                    reused_session: false,
                }
            }
        }
    }

    /// 格式化缩放 HUD 文本（大贴图显示 `百分比 x 尺寸`，窄贴图自适应防溢出）。
    pub fn format_zoom_hud_text(
        scale: f64,
        orig_w: i32,
        orig_h: i32,
        fine_mode: bool,
        display_w_px: f32,
        dpi_scale: f32,
        fine_prefix: &str,
    ) -> String {
        let safe_scale = scale.clamp(PIN_MIN_SCALE, PIN_MAX_SCALE);
        let safe_dpi = dpi_scale.max(0.5);
        let pct = (safe_scale * 100.0).round() as i32;
        let show_full = orig_w > 0
            && orig_h > 0
            && (display_w_px <= 0.0 || display_w_px >= 188.0 * safe_dpi);
        let show_prefix = fine_mode
            && !fine_prefix.is_empty()
            && (display_w_px <= 0.0 || display_w_px >= 96.0 * safe_dpi);

        if show_full {
            let cur_w = ((orig_w as f64) * safe_scale).round().max(1.0) as i32;
            let cur_h = ((orig_h as f64) * safe_scale).round().max(1.0) as i32;
            if show_prefix {
                format!("{fine_prefix} {pct}% · {cur_w}x{cur_h}")
            } else {
                format!("{pct}% · {cur_w}x{cur_h}")
            }
        } else if show_prefix {
            format!("{fine_prefix} {pct}%")
        } else {
            format!("{pct}%")
        }
    }
}

// ── 2. PinAutoFitPolicy：85% 工作区自动等比适配与单张边框覆写 (#493) ────────────

/// 贴图生成来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinSpawnOrigin {
    /// 原地区域截图：严守 1:1 像素对齐，绝不自动缩小。
    RegionCaptureInPlace,
    ClipboardImage,
    ImageFile,
    CaptureHistory,
    LongCapture,
    Collage,
    TextCard,
    SessionRestore,
    GifAnimation,
}

/// 贴图边框视觉风格。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinBorderStyle {
    None,
    #[default]
    SoftGlow,
    CrispHairline,
    AccentFrame,
}

/// 自动适配计算结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinAutoFitResult {
    pub scale: f32,
    pub fitted: bool,
    pub target_width: i32,
    pub target_height: i32,
}

/// 超大外部贴图自动适配策略。
pub struct PinAutoFitPolicy;

impl PinAutoFitPolicy {
    /// 计算新建贴图的初始缩放与目标尺寸：
    /// - `RegionCaptureInPlace` 或关闭 `auto_fit_enabled` 时严格 1:1；
    /// - 外部超大贴图超过工作区 85% 时等比适配，极端长/宽图保证短边不低于 `360 * dpi_scale`。
    pub fn compute_initial_scale(
        img_w: i32,
        img_h: i32,
        work_w: i32,
        work_h: i32,
        dpi_scale: f32,
        origin: PinSpawnOrigin,
        auto_fit_enabled: bool,
    ) -> PinAutoFitResult {
        if !auto_fit_enabled
            || origin == PinSpawnOrigin::RegionCaptureInPlace
            || img_w <= 0
            || img_h <= 0
            || work_w <= 0
            || work_h <= 0
        {
            return PinAutoFitResult {
                scale: 1.0,
                fitted: false,
                target_width: img_w,
                target_height: img_h,
            };
        }

        let max_w = ((work_w as f64) * PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION as f64)
            .round()
            .max(PIN_AUTO_FIT_MIN_VIEWPORT_PX as f64) as i32;
        let max_h = ((work_h as f64) * PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION as f64)
            .round()
            .max(PIN_AUTO_FIT_MIN_VIEWPORT_PX as f64) as i32;

        if img_w <= max_w && img_h <= max_h {
            return PinAutoFitResult {
                scale: 1.0,
                fitted: false,
                target_width: img_w,
                target_height: img_h,
            };
        }

        let scale_x = max_w as f32 / img_w as f32;
        let scale_y = max_h as f32 / img_h as f32;
        let mut scale = scale_x.min(scale_y);

        let safe_dpi = if dpi_scale.is_finite() {
            dpi_scale.clamp(1.0, 3.5)
        } else {
            1.0
        };
        let min_readable_px = (PIN_AUTO_FIT_MIN_READABLE_DIP * safe_dpi).round() as i32;

        if img_h > max_h
            && scale_y < scale_x
            && (img_w as f32) * scale < min_readable_px as f32
            && img_w > min_readable_px
        {
            scale = 1.0f32.min(scale_x.min(min_readable_px as f32 / img_w as f32));
        } else if img_w > max_w
            && scale_x < scale_y
            && (img_h as f32) * scale < min_readable_px as f32
            && img_h > min_readable_px
        {
            scale = 1.0f32.min(scale_y.min(min_readable_px as f32 / img_h as f32));
        }

        scale = scale.clamp(PIN_MIN_SCALE as f32, 1.0);
        let fitted = scale < PIN_AUTO_FIT_FITTED_THRESHOLD;
        let target_width = ((img_w as f64) * scale as f64).round().max(1.0) as i32;
        let target_height = ((img_h as f64) * scale as f64).round().max(1.0) as i32;
        PinAutoFitResult {
            scale,
            fitted,
            target_width,
            target_height,
        }
    }

    /// 右键「适配屏幕」目标倍率（85% 工作区上限，绝不放大超 1:1）。
    pub fn compute_fit_to_work_area_scale(img_w: i32, img_h: i32, work_w: i32, work_h: i32) -> f32 {
        if img_w <= 0 || img_h <= 0 || work_w <= 0 || work_h <= 0 {
            return 1.0;
        }
        let max_w = ((work_w as f64) * PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION as f64)
            .round()
            .max(PIN_AUTO_FIT_MIN_VIEWPORT_PX as f64) as i32;
        let max_h = ((work_h as f64) * PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION as f64)
            .round()
            .max(PIN_AUTO_FIT_MIN_VIEWPORT_PX as f64) as i32;
        (max_w as f32 / img_w as f32)
            .min(max_h as f32 / img_h as f32)
            .clamp(PIN_MIN_SCALE as f32, 1.0)
    }

    /// 解析单张贴图的实际边框风格（全局 `None` 下右键强开单张边框时局部提升为 `SoftGlow`）。
    #[inline]
    pub const fn resolve_effective_border_style(
        global_style: PinBorderStyle,
        show_border: bool,
        force_override: bool,
    ) -> PinBorderStyle {
        if matches!(global_style, PinBorderStyle::None) && force_override && show_border {
            PinBorderStyle::SoftGlow
        } else {
            global_style
        }
    }
}

// ── 3. PinSnapPolicy：多屏/负坐标边缘磁吸 (#517) ───────────────────────────────

/// 贴图拖拽磁性吸附策略。
pub struct PinSnapPolicy;

impl PinSnapPolicy {
    /// 计算有效物理磁吸半径：默认 6 DIP 钳制在 `[5, 10]` px，按住 `Alt` 或配置 `<= 0` 时禁用。
    pub fn compute_magnetic_snap_distance_px(
        configured_dip: i32,
        dpi_scale: f32,
        alt_held: bool,
    ) -> i32 {
        if alt_held || configured_dip <= 0 {
            return 0;
        }
        let clamped_dip = configured_dip.clamp(1, PIN_MAX_CONFIGURABLE_SNAP_DIP);
        let safe_scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let scaled = ((clamped_dip as f64) * (safe_scale as f64)).round() as i32;
        if clamped_dip == PIN_DEFAULT_EDGE_SNAP_DIP {
            scaled.clamp(PIN_MIN_DEFAULT_EDGE_SNAP_PX, PIN_MAX_DEFAULT_EDGE_SNAP_PX)
        } else {
            let cap = PIN_MAX_PHYSICAL_SNAP_PX.min(PIN_MAX_DEFAULT_EDGE_SNAP_PX.max(clamped_dip * 2));
            scaled.clamp(1, cap)
        }
    }

    /// 最近边优先磁吸（原生支持多屏负坐标，X/Y 两轴独立决策，同距优先工作区边缘）。
    pub fn apply_magnetic_snap(
        target_pos: PointI,
        cur_w: i32,
        cur_h: i32,
        work_area: RectI,
        other_pins: &[RectI],
        snap_dist_px: i32,
    ) -> PointI {
        if snap_dist_px <= 0 || cur_w <= 0 || cur_h <= 0 {
            return target_pos;
        }
        let mut best_x = target_pos.x;
        let mut best_dx = snap_dist_px + 1;
        let mut best_y = target_pos.y;
        let mut best_dy = snap_dist_px + 1;

        let mut consider_x = |cand: i32| {
            let d = (target_pos.x - cand).abs();
            if d <= snap_dist_px && d < best_dx {
                best_dx = d;
                best_x = cand;
            }
        };
        let mut consider_y = |cand: i32| {
            let d = (target_pos.y - cand).abs();
            if d <= snap_dist_px && d < best_dy {
                best_dy = d;
                best_y = cand;
            }
        };

        if work_area.is_valid() {
            consider_x(work_area.left);
            consider_x(work_area.right - cur_w);
            consider_y(work_area.top);
            consider_y(work_area.bottom - cur_h);
        }
        for other in other_pins {
            if !other.is_valid() {
                continue;
            }
            consider_x(other.left);
            consider_x(other.right - cur_w);
            consider_x(other.right);
            consider_x(other.left - cur_w);

            consider_y(other.top);
            consider_y(other.bottom - cur_h);
            consider_y(other.bottom);
            consider_y(other.top - cur_h);
        }
        PointI::new(best_x, best_y)
    }
}

// ── 4. PinSpawnCalculator 与 #472 6 步 28*dpi_scale 对角避让级联 ────────────────

/// 历史截图选区快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinHistorySnapshot {
    pub image_width: i32,
    pub image_height: i32,
    pub region: RectI,
}

/// 贴图弹出坐标求解输入。
#[derive(Debug, Clone)]
pub struct PinSpawnInput {
    pub image_width: i32,
    pub image_height: i32,
    pub pad_x: i32,
    pub pad_y: i32,
    pub cursor: PointI,
    pub work_area: RectI,
    pub virtual_screen: RectI,
    pub preferred_region: Option<RectI>,
    pub last_history: Option<PinHistorySnapshot>,
    pub existing_pins: Vec<RectI>,
    pub cascade_offset: i32,
    pub stack_vertically_on_intersect: bool,
    pub stack_gap: i32,
}

impl Default for PinSpawnInput {
    fn default() -> Self {
        Self {
            image_width: 100,
            image_height: 100,
            pad_x: 0,
            pad_y: 0,
            cursor: PointI::new(500, 400),
            work_area: RectI::new(0, 0, 1920, 1040),
            virtual_screen: RectI::new(0, 0, 1920, 1080),
            preferred_region: None,
            last_history: None,
            existing_pins: Vec::new(),
            cascade_offset: 24,
            stack_vertically_on_intersect: false,
            stack_gap: 8,
        }
    }
}

/// `#472` 连续剪贴板贴图单调 6 步级联序号状态机（空闲 > 4s 自动归零）。
#[derive(Debug, Clone, Copy, Default)]
pub struct PinCascadeTracker {
    last_tick_ms: u64,
    next_index: i32,
}

impl PinCascadeTracker {
    pub fn next_slot(&mut self, now_tick_ms: u64) -> i32 {
        if self.last_tick_ms != 0
            && now_tick_ms >= self.last_tick_ms
            && (now_tick_ms - self.last_tick_ms) <= PIN_CASCADE_RESET_IDLE_MS
        {
            let slot = self.next_index;
            self.next_index = (self.next_index + 1) % PIN_CASCADE_CYCLE_LENGTH;
            self.last_tick_ms = now_tick_ms;
            return slot;
        }
        self.last_tick_ms = now_tick_ms;
        self.next_index = 1 % PIN_CASCADE_CYCLE_LENGTH;
        0
    }

    pub fn reset(&mut self) {
        self.last_tick_ms = 0;
        self.next_index = 0;
    }
}

/// 贴图智能弹出坐标与连续避让级联计算器。
pub struct PinSpawnCalculator;

impl PinSpawnCalculator {
    /// `#472` 历史剪贴板 `hideOnPin=false` 连续贴图 6 步 `28 * dpi_scale` 对角避让级联原点计算。
    ///
    /// - 当 `avoid_rect`（如保持展开的剪贴板窗口）与工作区相交时，优先落位到水平净空更大的一侧
    ///   （右侧 `+16 * dpi` 或左侧 `-16 * dpi`）；
    /// - 6 步循环对角偏移（步长 `round(28 * dpi_scale)`，左侧向 `(-dx, +dy)` 展开，右侧/居中向 `(+dx, +dy)` 展开）；
    /// - 严格钳制在工作区边界且绝不反推覆盖 `avoid_rect`，原生兼容多屏负坐标。
    pub fn compute_cascaded_origin(
        pin_w: i32,
        pin_h: i32,
        work_area: RectI,
        avoid_rect: Option<RectI>,
        cascade_index: i32,
        dpi_scale: f32,
    ) -> PointI {
        let safe_dpi = if dpi_scale.is_finite() {
            dpi_scale.clamp(1.0, 3.5)
        } else {
            1.0
        };
        let work_w = work_area.width().max(1);
        let work_h = work_area.height().max(1);
        let safe_w = pin_w.max(1);
        let safe_h = pin_h.max(1);
        let gap_px = ((PIN_CASCADE_AVOID_GAP_DIP as f64) * safe_dpi as f64).round() as i32;
        let step_px = ((PIN_CASCADE_STEP_DIP as f64) * safe_dpi as f64).round() as i32;
        let slot = if cascade_index <= 0 {
            0
        } else {
            cascade_index % PIN_CASCADE_CYCLE_LENGTH
        };

        let min_work_x = work_area.left;
        let max_work_x = if safe_w >= work_w {
            min_work_x
        } else {
            work_area.right - safe_w
        };
        let min_work_y = work_area.top;
        let max_work_y = if safe_h >= work_h {
            min_work_y
        } else {
            work_area.bottom - safe_h
        };

        let mut base_x = if safe_w >= work_w {
            min_work_x
        } else {
            min_work_x + (work_w - safe_w) / 2
        };
        let mut base_y = if safe_h >= work_h {
            min_work_y
        } else {
            min_work_y + (work_h - safe_h) / 2
        };
        let mut clamp_min_x = min_work_x;
        let mut clamp_max_x = max_work_x;
        let mut cascade_dir_x = 1;

        if let Some(avoid) = avoid_rect
            && avoid.is_valid()
            && avoid.intersects(work_area)
        {
            let avoid_l = avoid.left.clamp(work_area.left, work_area.right);
            let avoid_r = avoid.right.clamp(work_area.left, work_area.right);
            let free_left = (avoid_l - min_work_x) - gap_px;
            let free_right = (work_area.right - avoid_r) - gap_px;

            if free_right >= free_left && free_right >= safe_w {
                base_x = avoid_r + gap_px;
                base_y = avoid.top.clamp(min_work_y, max_work_y);
                clamp_min_x = base_x;
                clamp_max_x = max_work_x.max(clamp_min_x);
                cascade_dir_x = 1;
            } else if free_left >= safe_w {
                base_x = avoid_l - gap_px - safe_w;
                base_y = avoid.top.clamp(min_work_y, max_work_y);
                clamp_min_x = min_work_x;
                clamp_max_x = base_x.max(clamp_min_x);
                cascade_dir_x = -1;
            }
        }

        let raw_x = base_x + cascade_dir_x * slot * step_px;
        let raw_y = base_y + slot * step_px;
        PointI::new(
            raw_x.clamp(clamp_min_x, clamp_max_x),
            raw_y.clamp(min_work_y, max_work_y),
        )
    }

    /// 通用贴图弹出坐标计算（原位还原 / 美化 padding 逆向对齐 / 外部光标居中 / 便签垂直堆叠）。
    pub fn calculate(input: &PinSpawnInput) -> PointI {
        let w = input.image_width.max(1);
        let h = input.image_height.max(1);

        let matched = if let Some(r) = input.preferred_region
            && r.is_valid()
        {
            Some(r)
        } else if !input.stack_vertically_on_intersect
            && let Some(hist) = input.last_history
            && hist.image_width == input.image_width
            && hist.image_height == input.image_height
            && hist.region.is_valid()
        {
            Some(hist.region)
        } else {
            None
        };

        if let Some(region) = matched {
            let pad_x = if input.pad_x > 0 {
                input.pad_x
            } else if input.image_width > region.width() {
                (input.image_width - region.width()) / 2
            } else {
                0
            };
            let pad_y = if input.pad_y > 0 {
                input.pad_y
            } else if input.image_height > region.height() {
                (input.image_height - region.height()) / 2
            } else {
                0
            };

            let mut tx = region.left - pad_x;
            let mut ty = region.top - pad_y;
            for _ in 0..10 {
                if input
                    .existing_pins
                    .iter()
                    .any(|p| (p.left - tx).abs() < 6 && (p.top - ty).abs() < 6)
                {
                    tx += input.cascade_offset;
                    ty += input.cascade_offset;
                } else {
                    break;
                }
            }
            if input.virtual_screen.is_valid() {
                let min_x = input.virtual_screen.left - pad_x;
                let max_x = input.virtual_screen.right - w + pad_x;
                let min_y = input.virtual_screen.top - pad_y;
                let max_y = input.virtual_screen.bottom - h + pad_y;
                if max_x >= min_x {
                    tx = tx.clamp(min_x, max_x);
                }
                if max_y >= min_y {
                    ty = ty.clamp(min_y, max_y);
                }
            }
            return PointI::new(tx, ty);
        }

        let mut tx = input.cursor.x - w / 2;
        let mut ty = input.cursor.y - h / 2;
        let wa = input.work_area;
        if wa.is_valid() {
            let clamp_x = |x: i32| {
                if wa.right - w >= wa.left {
                    x.clamp(wa.left, wa.right - w)
                } else {
                    wa.left
                }
            };
            let clamp_y = |y: i32| {
                if wa.bottom - h >= wa.top {
                    y.clamp(wa.top, wa.bottom - h)
                } else {
                    wa.top
                }
            };
            tx = clamp_x(tx);
            ty = clamp_y(ty);

            if input.stack_vertically_on_intersect && !input.existing_pins.is_empty() {
                let gap = input.stack_gap.max(4);
                let mut col_top = ty;
                for step in 0..16 {
                    let cand = RectI::from_xywh(tx, ty, w, h);
                    let blocker = input.existing_pins.iter().find(|p| {
                        let il = cand.left.max(p.left);
                        let it = cand.top.max(p.top);
                        let ir = cand.right.min(p.right);
                        let ib = cand.bottom.min(p.bottom);
                        (ir - il) > 4 && (ib - it) > 4
                    });
                    let Some(b) = blocker else { break };
                    if step == 0 {
                        col_top = clamp_y(b.top);
                    }
                    let below_y = b.bottom + gap;
                    if below_y + h <= wa.bottom {
                        tx = clamp_x(b.left);
                        ty = below_y;
                    } else if b.right + gap + 4 + w <= wa.right {
                        tx = b.right + gap + 4;
                        ty = col_top;
                    } else {
                        tx = clamp_x(tx + input.cascade_offset);
                        ty = clamp_y(ty + input.cascade_offset);
                    }
                }
            } else {
                for _ in 0..10 {
                    if input
                        .existing_pins
                        .iter()
                        .any(|p| (p.left - tx).abs() < 6 && (p.top - ty).abs() < 6)
                    {
                        tx = clamp_x(tx + input.cascade_offset);
                        ty = clamp_y(ty + input.cascade_offset);
                    } else {
                        break;
                    }
                }
            }
        }
        PointI::new(tx, ty)
    }
}

// ── 5. PinFileNamingPolicy：备注归一化与安全文件名防覆写 ───────────────────────

/// 贴图导出文件命名策略。
pub struct PinFileNamingPolicy;

impl PinFileNamingPolicy {
    pub const MAX_NOTE_CODEPOINTS: usize = 120;
    pub const MAX_FILENAME_CODEPOINTS: usize = 80;

    /// 归一化单行备注：折叠空白与换行、过滤控制字符、按 Unicode 码点安全截断。
    pub fn normalize_pin_note(raw: &str) -> String {
        let mut out = String::new();
        let mut prev_space = true;
        for ch in raw.chars() {
            if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
            } else if (ch as u32) < 0x20 || ch == '\x7F' {
                continue;
            } else {
                out.push(ch);
                prev_space = false;
            }
        }
        let trimmed = out.trim_end_matches(' ');
        trimmed
            .chars()
            .take(Self::MAX_NOTE_CODEPOINTS)
            .collect()
    }

    /// 判定是否为 Windows 保留设备名 (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`)。
    pub fn is_windows_reserved_device_name(stem: &str) -> bool {
        const RESERVED: &[&str] = &[
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ];
        RESERVED.iter().any(|r| stem.eq_ignore_ascii_case(r))
    }

    /// 清洗备注为 Windows 安全文件主名（不含扩展名）。
    pub fn sanitize_note_for_filename(note: &str) -> String {
        let norm = Self::normalize_pin_note(note);
        if norm.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        let mut prev_underscore = false;
        for ch in norm.chars() {
            let illegal = matches!(
                ch,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            );
            if illegal {
                if !prev_underscore && !out.is_empty() {
                    out.push('_');
                    prev_underscore = true;
                }
            } else {
                out.push(ch);
                prev_underscore = ch == '_';
            }
        }
        let mut trimmed: String = out
            .trim_matches(|c| matches!(c, ' ' | '.' | '_'))
            .chars()
            .take(Self::MAX_FILENAME_CODEPOINTS)
            .collect();
        trimmed = trimmed
            .trim_matches(|c| matches!(c, ' ' | '.' | '_'))
            .to_string();
        if trimmed.is_empty() {
            return String::new();
        }
        if Self::is_windows_reserved_device_name(&trimmed) {
            trimmed.push('_');
        }
        trimmed
    }

    /// 构造目录内防覆写唯一文件路径（重名自动顺延 `stem (2).ext`）。
    pub fn build_unique_path_in_dir(dir: &Path, stem: &str, ext: &str) -> PathBuf {
        let clean_ext = ext.trim_start_matches('.');
        let safe_ext = if clean_ext.is_empty() { "png" } else { clean_ext };
        let first = dir.join(format!("{stem}.{safe_ext}"));
        if !first.exists() {
            return first;
        }
        for n in 2..=9999 {
            let cand = dir.join(format!("{stem} ({n}).{safe_ext}"));
            if !cand.exists() {
                return cand;
            }
        }
        dir.join(format!("{stem}_export.{safe_ext}"))
    }
}

// ── 6. 焦点安全与交互策略 (#472 / #473 / #493) ─────────────────────────────────

/// 贴图外置常规工具栏触发模式（`/capture/pinToolbarTriggerMode`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinToolbarTriggerMode {
    #[default]
    Hover,
    Click,
    Never,
}

impl PinToolbarTriggerMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "click" => Self::Click,
            "never" => Self::Never,
            _ => Self::Hover,
        }
    }
}

/// 贴图 `Esc` 分层退出动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinEscapeAction {
    ClearTextSelection,
    ExitTextSelectionMode,
    ClosePin,
}

/// 贴图双击画布可配置动作。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinDoubleClickAction {
    #[default]
    Close,
    Fold,
    Copy,
    EditMarkup,
    ResetScale,
}

impl PinDoubleClickAction {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "edit" | "edit_markup" => Self::EditMarkup,
            "fold" => Self::Fold,
            "copy" => Self::Copy,
            "reset_scale" => Self::ResetScale,
            "close" => Self::Close,
            _ => Self::EditMarkup,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Fold => "fold",
            Self::Copy => "copy",
            Self::EditMarkup => "edit",
            Self::ResetScale => "reset_scale",
        }
    }
}

/// 贴图中键点击可配置动作。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinMiddleClickAction {
    #[default]
    Close,
    ResetScale,
    Fold,
}

impl PinMiddleClickAction {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "close" => Self::Close,
            "fold" => Self::Fold,
            "reset_scale" | "reset" => Self::ResetScale,
            _ => Self::ResetScale,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::ResetScale => "reset_scale",
            Self::Fold => "fold",
        }
    }
}

/// 悬停自动获焦判定输入（`#472`/`#473`/`#493` 核心焦点安全护栏）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinHoverFocusInput {
    pub is_window_focused: bool,
    pub is_click_through: bool,
    pub is_overlay_visible: bool,
    pub is_transient_popup_open: bool,
    /// 当前系统前景窗口所属线程 ID（`GetWindowThreadProcessId(GetForegroundWindow(), ...)`）。
    pub fg_tid: u32,
    /// 本贴图线程 ID（`GetCurrentThreadId()`）。
    pub self_tid: u32,
}

/// 严守 `#472`/`#473`/`#493` 焦点安全红线：
/// 悬停切焦**仅当 `fg_tid == self_tid` 放行，绝不跨进程抢焦**！
/// 同时在已获焦、点击穿透、截屏遮罩活跃或右键/分组弹出菜单打开时一律禁止。
#[inline]
pub const fn should_auto_focus_on_hover(input: &PinHoverFocusInput) -> bool {
    if input.is_window_focused
        || input.is_click_through
        || input.is_overlay_visible
        || input.is_transient_popup_open
    {
        return false;
    }
    input.fg_tid != 0 && input.fg_tid == input.self_tid
}

/// 贴图 `Esc` 分层退出决策（`#473`）：
/// - 只有真正的模态子状态（OCR 选中文字 / 选字模式）才消耗第 1 下 `Esc`；
/// - **`Click` 模式下单击弹出的常规浮条绝不劫持 `Esc`，无模态子状态时 1 下 `Esc` 直关贴图**！
#[inline]
pub const fn resolve_pin_escape_action(
    has_selected_text: bool,
    is_text_selection_mode: bool,
    _is_click_toolbar_pinned: bool,
) -> PinEscapeAction {
    if has_selected_text {
        PinEscapeAction::ClearTextSelection
    } else if is_text_selection_mode {
        PinEscapeAction::ExitTextSelectionMode
    } else {
        PinEscapeAction::ClosePin
    }
}

/// 判断拖拽位移是否越过 `4.0 * dpi_scale` 起始缓冲阈值。
#[inline]
pub fn has_exceeded_pin_drag_threshold(press: PointI, current: PointI, dpi_scale: f32) -> bool {
    let safe_dpi = if dpi_scale > 0.0 { dpi_scale } else { 1.0 };
    let dx = (current.x - press.x) as f32;
    let dy = (current.y - press.y) as f32;
    let th = PIN_DRAG_START_THRESHOLD_DIP * safe_dpi;
    dx * dx + dy * dy >= th * th
}

/// 判断贴图窗口拖拽是否需要先越过 4 DIP 阈值（折叠态全模式 + 展开态 Click 模式）。
#[inline]
pub const fn requires_pin_drag_start_threshold(
    trigger_mode: PinToolbarTriggerMode,
    is_folded: bool,
) -> bool {
    is_folded || matches!(trigger_mode, PinToolbarTriggerMode::Click)
}

/// 贴图正交 90/180/270 度无损像素旋转（100% 零 OpenCV）。
pub fn rotate_image_orthogonal(src: &ImageBuf, angle_deg: i32) -> Option<ImageBuf> {
    let norm = angle_deg.rem_euclid(360);
    if norm == 0 {
        return Some(src.to_tight());
    }
    let bgra = src.convert_to(PixelFormat::Bgra8Straight);
    let sw = bgra.width();
    let sh = bgra.height();
    let (dw, dh) = match norm {
        90 | 270 => (sh, sw),
        180 => (sw, sh),
        _ => return None,
    };
    let mut dst = ImageBuf::new_zeroed(dw, dh, PixelFormat::Bgra8Straight)?;
    for y in 0..sh {
        let srow = bgra.row(y);
        for x in 0..sw {
            let so = (x as usize) * 4;
            let (dx, dy) = match norm {
                90 => (sh - 1 - y, x),
                180 => (sw - 1 - x, sh - 1 - y),
                270 => (y, sw - 1 - x),
                _ => unreachable!(),
            };
            let doff = (dx as usize) * 4;
            dst.row_mut(dy)[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
        }
    }
    Some(dst)
}

/// 贴图水平或垂直镜像翻转（100% 零 OpenCV）。
pub fn flip_image_axis(src: &ImageBuf, horizontal: bool) -> Option<ImageBuf> {
    let bgra = src.convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width();
    let h = bgra.height();
    let mut dst = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    for y in 0..h {
        let sy = if horizontal { y } else { h - 1 - y };
        let srow = bgra.row(sy);
        let drow = dst.row_mut(y);
        if horizontal {
            for x in 0..w {
                let so = ((w - 1 - x) as usize) * 4;
                let doff = (x as usize) * 4;
                drow[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
            }
        } else {
            drow.copy_from_slice(srow);
        }
    }
    Some(dst)
}

/// 贴图灰度黑白滤镜（BT.601 亮度，完整保留 Alpha 通道，100% 零 OpenCV）。
pub fn apply_grayscale_bgra(src: &ImageBuf) -> Option<ImageBuf> {
    let mut dst = src.convert_to(PixelFormat::Bgra8Straight);
    let w = dst.width() as usize;
    for y in 0..dst.height() {
        let row = dst.row_mut(y);
        for x in 0..w {
            let o = x * 4;
            let b = row[o] as u32;
            let g = row[o + 1] as u32;
            let r = row[o + 2] as u32;
            let y_val = ((r * 77 + g * 150 + b * 29 + 128) >> 8).min(255) as u8;
            row[o] = y_val;
            row[o + 1] = y_val;
            row[o + 2] = y_val;
        }
    }
    Some(dst)
}

/// 贴图反色（负片）滤镜（完整保留 Alpha 通道，100% 零 OpenCV）。
pub fn apply_invert_bgra(src: &ImageBuf) -> Option<ImageBuf> {
    let mut dst = src.convert_to(PixelFormat::Bgra8Straight);
    let w = dst.width() as usize;
    for y in 0..dst.height() {
        let row = dst.row_mut(y);
        for x in 0..w {
            let o = x * 4;
            row[o] = 255 - row[o];
            row[o + 1] = 255 - row[o + 1];
            row[o + 2] = 255 - row[o + 2];
        }
    }
    Some(dst)
}

/// 按变换状态（正交旋转 -> 水平/垂直翻转 -> 灰度 -> 反色）单遍无损派生贴图显示像素（0 中间缓冲）。
pub fn apply_image_transforms_bgra(
    src: &ImageBuf,
    rotation_deg: i32,
    flip_h: bool,
    flip_v: bool,
    grayscale: bool,
    inverted: bool,
) -> Option<ImageBuf> {
    let norm_rot = rotation_deg.rem_euclid(360);
    if norm_rot == 0 && !flip_h && !flip_v && !grayscale && !inverted {
        return Some(src.clone());
    }
    let sw = src.width() as usize;
    let sh = src.height() as usize;
    if sw == 0 || sh == 0 {
        return None;
    }
    let (dw, dh) = match norm_rot {
        90 | 270 => (sh, sw),
        180 | 0 => (sw, sh),
        _ => return None,
    };

    let src_fmt = src.format();
    let keep_premul = !grayscale && !inverted && src_fmt == PixelFormat::Bgra8Premul;
    let dst_fmt = if keep_premul {
        PixelFormat::Bgra8Premul
    } else {
        PixelFormat::Bgra8Straight
    };

    let need_unpremul = !keep_premul && src_fmt == PixelFormat::Bgra8Premul;
    let mut dst = ImageBuf::new_zeroed(dw as u32, dh as u32, dst_fmt)?;
    let s_stride = src.stride();
    let d_stride = dst.stride();
    let s_bytes = src.as_bytes();
    let d_bytes = dst.as_bytes_mut();

    let need_4byte_src =
        src_fmt == PixelFormat::Bgra8Straight || src_fmt == PixelFormat::Bgra8Premul;
    if !need_4byte_src {
        let straight = src.convert_to(PixelFormat::Bgra8Straight);
        return apply_image_transforms_bgra(
            &straight,
            norm_rot,
            flip_h,
            flip_v,
            grayscale,
            inverted,
        );
    }

    for dy in 0..dh {
        let y2 = if flip_v { dh - 1 - dy } else { dy };
        let d_row = &mut d_bytes[dy * d_stride..dy * d_stride + dw * 4];
        if norm_rot == 0 && !flip_h {
            let s_row = &s_bytes[y2 * s_stride..y2 * s_stride + sw * 4];
            if !grayscale && !inverted && !need_unpremul {
                d_row.copy_from_slice(s_row);
                continue;
            }
            for x in 0..dw {
                let o = x * 4;
                let mut b = s_row[o];
                let mut g = s_row[o + 1];
                let mut r = s_row[o + 2];
                let a = s_row[o + 3];
                if need_unpremul && a > 0 && a < 255 {
                    b = (((b as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
                    g = (((g as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
                    r = (((r as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
                } else if need_unpremul && a == 0 {
                    b = 0;
                    g = 0;
                    r = 0;
                }
                if grayscale {
                    let y_val =
                        (((r as u32) * 77 + (g as u32) * 150 + (b as u32) * 29 + 128) >> 8)
                            .min(255) as u8;
                    b = y_val;
                    g = y_val;
                    r = y_val;
                }
                if inverted {
                    b = 255 - b;
                    g = 255 - g;
                    r = 255 - r;
                }
                d_row[o] = b;
                d_row[o + 1] = g;
                d_row[o + 2] = r;
                d_row[o + 3] = a;
            }
            continue;
        }

        for dx in 0..dw {
            let x1 = if flip_h { dw - 1 - dx } else { dx };
            let (sx, sy) = match norm_rot {
                0 => (x1, y2),
                90 => (y2, sh - 1 - x1),
                180 => (sw - 1 - x1, sh - 1 - y2),
                270 => (sw - 1 - y2, x1),
                _ => unreachable!(),
            };
            let so = sy * s_stride + sx * 4;
            let doff = dx * 4;
            let mut b = s_bytes[so];
            let mut g = s_bytes[so + 1];
            let mut r = s_bytes[so + 2];
            let a = s_bytes[so + 3];
            if need_unpremul && a > 0 && a < 255 {
                b = (((b as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
                g = (((g as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
                r = (((r as u16) * 255 + (a as u16 / 2)) / (a as u16)).min(255) as u8;
            } else if need_unpremul && a == 0 {
                b = 0;
                g = 0;
                r = 0;
            }
            if grayscale {
                let y_val = (((r as u32) * 77 + (g as u32) * 150 + (b as u32) * 29 + 128) >> 8)
                    .min(255) as u8;
                b = y_val;
                g = y_val;
                r = y_val;
            }
            if inverted {
                b = 255 - b;
                g = 255 - g;
                r = 255 - r;
            }
            d_row[doff] = b;
            d_row[doff + 1] = g;
            d_row[doff + 2] = r;
            d_row[doff + 3] = a;
        }
    }
    Some(dst)
}

// ── 7. 贴图家族窗口纯几何智能布局与避让计算 (SSOT) ────────────────────────────

/// 折叠悬停偷窥窗停靠方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinFoldPeekSide {
    Right,
    Left,
    Bottom,
    Top,
}

/// 折叠悬停偷窥窗安全落位结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinFoldPeekPlacement {
    pub card_rect: RectI,
    pub image_draw_w: i32,
    pub image_draw_h: i32,
    pub frame_pad_px: i32,
    pub side: PinFoldPeekSide,
}

/// 1:1 复刻 `PinFoldPeekWindow::computePlacement`：右 -> 左 -> 下 -> 上安全弹出高清局部偷窥窗。
pub fn compute_fold_peek_placement(
    thumb_rect: RectI,
    work_area: RectI,
    img_w: i32,
    img_h: i32,
    dpi_scale: f32,
) -> PinFoldPeekPlacement {
    let s = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let safe_w = img_w.max(1);
    let safe_h = img_h.max(1);
    let frame_pad = ((8.0 * s).round() as i32).max(6);
    let gap = ((10.0 * s).round() as i32).max(6);
    let edge_pad = ((8.0 * s).round() as i32).max(6);

    let wa_l = work_area.left + edge_pad;
    let wa_t = work_area.top + edge_pad;
    let wa_r = (wa_l + 64).max(work_area.right - edge_pad);
    let wa_b = (wa_t + 64).max(work_area.bottom - edge_pad);
    let avail_w = (wa_r - wa_l).max(64);
    let avail_h = (wa_b - wa_t).max(64);

    let max_long_px = ((280.0 * s).round() as i32).max(80);
    let raw_long = safe_w.max(safe_h);
    let max_upscale = s.clamp(1.0, 2.0);
    let mut draw_scale = (max_long_px as f32 / raw_long as f32).min(max_upscale);
    let max_img_w = (avail_w - frame_pad * 2).max(16);
    let max_img_h = (avail_h - frame_pad * 2).max(16);
    if (safe_w as f32) * draw_scale > max_img_w as f32 {
        draw_scale = draw_scale.min(max_img_w as f32 / safe_w as f32);
    }
    if (safe_h as f32) * draw_scale > max_img_h as f32 {
        draw_scale = draw_scale.min(max_img_h as f32 / safe_h as f32);
    }

    let draw_w = ((safe_w as f32 * draw_scale).round() as i32).clamp(16, max_img_w);
    let draw_h = ((safe_h as f32 * draw_scale).round() as i32).clamp(16, max_img_h);
    let card_w = draw_w + frame_pad * 2;
    let card_h = draw_h + frame_pad * 2;

    let thumb_cx = (thumb_rect.left + thumb_rect.right) / 2;
    let thumb_cy = (thumb_rect.top + thumb_rect.bottom) / 2;

    let try_side = |side: PinFoldPeekSide, w: i32, h: i32| -> Option<RectI> {
        let (x, y) = match side {
            PinFoldPeekSide::Right => (
                thumb_rect.right + gap,
                (thumb_cy - h / 2).clamp(wa_t, (wa_b - h).max(wa_t)),
            ),
            PinFoldPeekSide::Left => (
                thumb_rect.left - gap - w,
                (thumb_cy - h / 2).clamp(wa_t, (wa_b - h).max(wa_t)),
            ),
            PinFoldPeekSide::Bottom => (
                (thumb_cx - w / 2).clamp(wa_l, (wa_r - w).max(wa_l)),
                thumb_rect.bottom + gap,
            ),
            PinFoldPeekSide::Top => (
                (thumb_cx - w / 2).clamp(wa_l, (wa_r - w).max(wa_l)),
                thumb_rect.top - gap - h,
            ),
        };
        let rc = RectI::from_xywh(x, y, w, h);
        if rc.left >= wa_l
            && rc.top >= wa_t
            && rc.right <= wa_r
            && rc.bottom <= wa_b
            && !rc.intersects(thumb_rect)
        {
            Some(rc)
        } else {
            None
        }
    };

    for side in [
        PinFoldPeekSide::Right,
        PinFoldPeekSide::Left,
        PinFoldPeekSide::Bottom,
        PinFoldPeekSide::Top,
    ] {
        if let Some(rc) = try_side(side, card_w, card_h) {
            return PinFoldPeekPlacement {
                card_rect: rc,
                image_draw_w: draw_w,
                image_draw_h: draw_h,
                frame_pad_px: frame_pad,
                side,
            };
        }
    }

    // 极端窄屏兜底：夹紧于工作区右/下方
    let fx = (thumb_rect.right + gap).clamp(wa_l, (wa_r - card_w).max(wa_l));
    let fy = (thumb_cy - card_h / 2).clamp(wa_t, (wa_b - card_h).max(wa_t));
    PinFoldPeekPlacement {
        card_rect: RectI::from_xywh(fx, fy, card_w, card_h),
        image_draw_w: draw_w,
        image_draw_h: draw_h,
        frame_pad_px: frame_pad,
        side: PinFoldPeekSide::Right,
    }
}

/// 1:1 复刻 `PinNotePopup::computeSmartPlacement`：5 级智能避让（上方 -> 下方 -> 右侧 -> 左侧 -> 内部顶部）。
pub fn compute_note_popup_smart_placement(
    anchor_rect: RectI,
    work_area: RectI,
    avoid_rect: Option<RectI>,
    pop_w: i32,
    pop_h: i32,
    gap: i32,
) -> RectI {
    let safe_w = pop_w.max(120);
    let safe_h = pop_h.max(48);
    let safe_gap = gap.max(4);
    let edge_pad = 8;

    let wa_l = work_area.left + edge_pad;
    let wa_t = work_area.top + edge_pad;
    let wa_r = (wa_l + safe_w).max(work_area.right - edge_pad);
    let wa_b = (wa_t + safe_h).max(work_area.bottom - edge_pad);

    let clamp_x = |raw_x: i32| raw_x.clamp(wa_l, (wa_r - safe_w).max(wa_l));
    let clamp_y = |raw_y: i32| raw_y.clamp(wa_t, (wa_b - safe_h).max(wa_t));
    let fits = |r: RectI| r.left >= wa_l && r.top >= wa_t && r.right <= wa_r && r.bottom <= wa_b;
    let valid_avoid = avoid_rect.filter(|r| r.is_valid());

    let anchor_cx = (anchor_rect.left + anchor_rect.right) / 2;
    let centered_x = clamp_x(anchor_cx - safe_w / 2);

    let candidates = [
        // 1. 正上方
        RectI::from_xywh(centered_x, anchor_rect.top - safe_h - safe_gap, safe_w, safe_h),
        // 2. 正下方
        RectI::from_xywh(centered_x, anchor_rect.bottom + safe_gap, safe_w, safe_h),
        // 3. 右外侧
        RectI::from_xywh(anchor_rect.right + safe_gap, clamp_y(anchor_rect.top), safe_w, safe_h),
        // 4. 左外侧
        RectI::from_xywh(anchor_rect.left - safe_w - safe_gap, clamp_y(anchor_rect.top), safe_w, safe_h),
        // 5. 满屏贴图兜底：贴顶内嵌
        RectI::from_xywh(centered_x, clamp_y(anchor_rect.top + safe_gap), safe_w, safe_h),
    ];

    for c in &candidates[..4] {
        if fits(*c) && !c.intersects(anchor_rect) && valid_avoid.is_none_or(|av| !c.intersects(av)) {
            return *c;
        }
    }
    for c in &candidates[..4] {
        if fits(*c) && !c.intersects(anchor_rect) {
            return *c;
        }
    }
    candidates[4]
}

/// 计算贴图正下方独立备注字幕条 (`Tools3000_PinNoteCaptionWindow`) 安全落位。
pub fn compute_note_caption_placement(
    pin_rect: RectI,
    work_area: RectI,
    avoid_rect: Option<RectI>,
    cap_w: i32,
    cap_h: i32,
    gap: i32,
) -> RectI {
    let w = cap_w.max(80);
    let h = cap_h.max(24);
    let safe_gap = gap.max(4);
    let edge_pad = 6;
    let wa_l = work_area.left + edge_pad;
    let wa_t = work_area.top + edge_pad;
    let wa_r = (wa_l + w).max(work_area.right - edge_pad);
    let wa_b = (wa_t + h).max(work_area.bottom - edge_pad);

    let x = (pin_rect.left + (pin_rect.width() - w) / 2).clamp(wa_l, (wa_r - w).max(wa_l));
    let mut y = pin_rect.bottom + safe_gap;
    if let Some(av) = avoid_rect.filter(|r| r.is_valid()) {
        let cand = RectI::from_xywh(x, y, w, h);
        if cand.intersects(av) {
            y = av.bottom + safe_gap;
        }
    }
    if y + h > wa_b {
        y = (pin_rect.bottom + safe_gap).min(wa_b - h).max(wa_t);
    }
    RectI::from_xywh(x, y, w, h)
}

/// 1:1 复刻 `PinContextMenuLayoutEngine::placeRootWindow`：多屏工作区边缘自动翻转。
pub fn compute_pin_context_menu_root_pos(
    cursor_x: i32,
    cursor_y: i32,
    win_w: i32,
    win_h: i32,
    work_area: RectI,
    shadow_margin_px: i32,
) -> PointI {
    let mut x = cursor_x - shadow_margin_px;
    let mut y = cursor_y - shadow_margin_px;
    if x + win_w - shadow_margin_px > work_area.right - 4 {
        x = cursor_x - win_w + shadow_margin_px;
    }
    if y + win_h - shadow_margin_px > work_area.bottom - 4 {
        y = cursor_y - win_h + shadow_margin_px;
    }
    let min_x = work_area.left - shadow_margin_px + 4;
    let max_x = (work_area.right - win_w + shadow_margin_px - 4).max(min_x);
    let min_y = work_area.top - shadow_margin_px + 4;
    let max_y = (work_area.bottom - win_h + shadow_margin_px - 4).max(min_y);
    PointI::new(x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// 1:1 复刻 `PinContextMenuLayoutEngine::placeSubmenuWindow`：支持 RTL 优先左侧展开及多屏工作区边缘自动翻转。
pub fn compute_pin_context_menu_submenu_pos(
    parent_panel_rect: RectI,
    anchor_top_y: i32,
    sub_w: i32,
    sub_h: i32,
    work_area: RectI,
    shadow_margin_px: i32,
    overlap_px: i32,
) -> PointI {
    compute_pin_context_menu_submenu_pos_dir(
        parent_panel_rect,
        anchor_top_y,
        sub_w,
        sub_h,
        work_area,
        shadow_margin_px,
        overlap_px,
        false,
    )
}

/// 带方向偏好的子菜单落位求解：`prefer_left == true`（RTL）优先向父面板左侧展开，不足再翻转至右侧。
#[allow(clippy::too_many_arguments)]
pub fn compute_pin_context_menu_submenu_pos_dir(
    parent_panel_rect: RectI,
    anchor_top_y: i32,
    sub_w: i32,
    sub_h: i32,
    work_area: RectI,
    shadow_margin_px: i32,
    overlap_px: i32,
    prefer_left: bool,
) -> PointI {
    let panel_w = sub_w - shadow_margin_px * 2;
    let right_cand = parent_panel_rect.right - overlap_px;
    let left_cand = parent_panel_rect.left - panel_w + overlap_px;
    let panel_x = if prefer_left {
        if left_cand >= work_area.left + 4 {
            left_cand
        } else if right_cand + panel_w <= work_area.right - 4 {
            right_cand
        } else {
            (work_area.left + 4).min((work_area.right - panel_w - 4).max(work_area.left + 4))
        }
    } else if right_cand + panel_w > work_area.right - 4 {
        if left_cand >= work_area.left + 4 {
            left_cand
        } else {
            (work_area.right - panel_w - 4).max(work_area.left + 4)
        }
    } else {
        right_cand
    };
    let panel_h = sub_h - shadow_margin_px * 2;
    let min_py = work_area.top + 4;
    let max_py = (work_area.bottom - panel_h - 4).max(min_py);
    let panel_y = anchor_top_y.clamp(min_py, max_py);
    PointI::new(panel_x - shadow_margin_px, panel_y - shadow_margin_px)
}

/// 不透明度滑块 X -> `[0.10, 1.00]`（支持 `50%` / `75%` / `100%` 轻磁吸）。
#[inline]
pub fn opacity_from_slider_x(client_x: f32, track_left: f32, track_right: f32) -> f32 {
    let span = (track_right - track_left).max(1.0);
    let t = ((client_x - track_left) / span).clamp(0.0, 1.0);
    let mut val = 0.10 + t * 0.90;
    for snap in [0.50f32, 0.75, 1.00] {
        if (val - snap).abs() <= 0.018 {
            val = snap;
            break;
        }
    }
    val.clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY)
}

/// `[0.10, 1.00]` -> 不透明度滑块圆钮中心 X。
#[inline]
pub fn slider_x_from_opacity(opacity: f32, track_left: f32, track_right: f32) -> f32 {
    let span = (track_right - track_left).max(1.0);
    let t = ((opacity.clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY) - 0.10) / 0.90).clamp(0.0, 1.0);
    track_left + t * span
}

// ── 7. PinInputController::resolve_pin_key_down (1:1 对齐 main) ───────────────

/// 贴图窗口键盘快捷键语义动作（1:1 对齐 `main:PinInputController.h::PinShortcutAction`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinShortcutAction {
    None,
    EscapeOrClose,
    ClosePin,
    EditMarkup,
    UndoPinMarkup,
    RedoPinMarkup,
    InvertColors,
    ToggleGrayscale,
    ToggleFold,
    ToggleClickThrough,
    ToggleAlwaysOnTop,
    ToggleBorderlessPure,
    RotateClockwise90,
    RotateCounterClockwise90,
    FlipHorizontal,
    FlipVertical,
    SetOpacity,
    AdjustOpacity,
    ResetScaleAndOpacity,
    ZoomIn,
    ZoomOut,
    Nudge,
    CopySelectedOrImage,
    CopyAllText,
    SelectAllText,
    PasteHistoryOrClipboard,
    HistoryPrev,
    HistoryNext,
    ExtractText,
    TranslateInPlace,
    ToggleTranslationOverlay,
    AnnotateSelectedHighlight,
    AnnotateSelectedWavy,
    AnnotateSelectedUnderline,
    SaveImage,
    AssignOrToggleGroup,
    RemoveFromGroup,
    AutoGroupUngrouped,
    FilterByGroup,
    ShowAllGroups,
}

/// 贴图键盘快捷键求解结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinShortcutDecision {
    pub action: PinShortcutAction,
    pub rotate_degrees: i32,
    pub opacity_value: f32,
    pub opacity_delta: f32,
    pub scale_factor: f32,
    pub fine_zoom: bool,
    pub nudge_dx: i32,
    pub nudge_dy: i32,
    pub group_index: i32,
}

impl Default for PinShortcutDecision {
    fn default() -> Self {
        Self {
            action: PinShortcutAction::None,
            rotate_degrees: 0,
            opacity_value: 1.0,
            opacity_delta: 0.0,
            scale_factor: 1.0,
            fine_zoom: false,
            nudge_dx: 0,
            nudge_dy: 0,
            group_index: 0,
        }
    }
}

/// 1:1 对齐 `main:PinInputController::resolveKeyDown` 求解贴图快捷键。
pub fn resolve_pin_key_down(
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    has_active_text_context: bool,
) -> PinShortcutDecision {
    const VK_TAB: u16 = 0x09;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_DELETE: u16 = 0x2E;
    const VK_NUMPAD0: u16 = 0x60;
    const VK_NUMPAD1: u16 = 0x61;
    const VK_NUMPAD2: u16 = 0x62;
    const VK_NUMPAD3: u16 = 0x63;
    const VK_NUMPAD4: u16 = 0x64;
    const VK_NUMPAD5: u16 = 0x65;
    const VK_NUMPAD9: u16 = 0x69;
    const VK_ADD: u16 = 0x6B;
    const VK_SUBTRACT: u16 = 0x6D;
    const VK_F4: u16 = 0x73;
    const VK_OEM_PLUS: u16 = 0xBB;
    const VK_OEM_COMMA: u16 = 0xBC;
    const VK_OEM_MINUS: u16 = 0xBD;
    const VK_OEM_PERIOD: u16 = 0xBE;
    const VK_OEM_4: u16 = 0xDB; // '['
    const VK_OEM_6: u16 = 0xDD; // ']'

    let mut d = PinShortcutDecision::default();

    // 1. Ctrl/Alt + Left/Right -> 逆时针 / 顺时针 90°
    if (ctrl || alt) && vk == VK_LEFT {
        d.action = PinShortcutAction::RotateCounterClockwise90;
        d.rotate_degrees = -90;
        return d;
    }
    if (ctrl || alt) && vk == VK_RIGHT {
        d.action = PinShortcutAction::RotateClockwise90;
        d.rotate_degrees = 90;
        return d;
    }
    if alt && vk == VK_F4 {
        d.action = PinShortcutAction::ClosePin;
        return d;
    }

    // 1.1 Alt 组合：精细缩放 & 分组过滤
    if alt {
        if !ctrl {
            if vk == VK_OEM_PLUS || vk == VK_ADD || vk == b'=' as u16 {
                d.action = PinShortcutAction::ZoomIn;
                d.scale_factor = 1.01;
                d.fine_zoom = true;
                return d;
            }
            if vk == VK_OEM_MINUS || vk == VK_SUBTRACT || vk == b'-' as u16 {
                d.action = PinShortcutAction::ZoomOut;
                d.scale_factor = 0.99;
                d.fine_zoom = true;
                return d;
            }
        }
        if !ctrl && !shift {
            if vk == b'0' as u16 || vk == VK_NUMPAD0 {
                d.action = PinShortcutAction::ShowAllGroups;
                d.group_index = -1;
                return d;
            }
            if (b'1' as u16..=b'9' as u16).contains(&vk)
                || (VK_NUMPAD1..=VK_NUMPAD9).contains(&vk)
            {
                d.action = PinShortcutAction::FilterByGroup;
                d.group_index = if vk >= VK_NUMPAD1 {
                    (vk - VK_NUMPAD0) as i32
                } else {
                    (vk - b'0' as u16) as i32
                };
                return d;
            }
        }
        return d;
    }

    // 1.2 Ctrl 分组与批注撤销重做快捷键：Ctrl+Z/Y, Ctrl+1..9 归组, Ctrl+0 移出, Ctrl+Shift+G 一键编组
    if ctrl && !alt {
        if !shift && vk == b'Z' as u16 {
            d.action = PinShortcutAction::UndoPinMarkup;
            return d;
        }
        if (shift && vk == b'Z' as u16) || (!shift && vk == b'Y' as u16) {
            d.action = PinShortcutAction::RedoPinMarkup;
            return d;
        }
        if shift && vk == b'G' as u16 {
            d.action = PinShortcutAction::AutoGroupUngrouped;
            return d;
        }
        if !shift && (vk == b'0' as u16 || vk == VK_NUMPAD0) {
            d.action = PinShortcutAction::RemoveFromGroup;
            d.group_index = 0;
            return d;
        }
        if !shift
            && ((b'1' as u16..=b'9' as u16).contains(&vk)
                || (VK_NUMPAD1..=VK_NUMPAD9).contains(&vk))
        {
            d.action = PinShortcutAction::AssignOrToggleGroup;
            d.group_index = if vk >= VK_NUMPAD1 {
                (vk - VK_NUMPAD0) as i32
            } else {
                (vk - b'0' as u16) as i32
            };
            return d;
        }
    }

    // 1.5 文字划选模式或已有选中文字块时：单键 H / W / U 施加荧光笔 / 波浪线 / 直线，并保护 B / R / L 免受误触破坏
    if has_active_text_context {
        if !ctrl && !shift && !alt {
            if vk == b'H' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedHighlight;
                return d;
            }
            if vk == b'W' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedWavy;
                return d;
            }
            if vk == b'U' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedUnderline;
                return d;
            }
            if vk == b'B' as u16 {
                return d;
            }
        }
        if vk == b'R' as u16 || (!ctrl && vk == b'L' as u16) {
            return d;
        }
    }

    // 2. R / Shift+R -> 旋转 90°
    if vk == b'R' as u16 {
        d.action = if shift {
            PinShortcutAction::RotateCounterClockwise90
        } else {
            PinShortcutAction::RotateClockwise90
        };
        d.rotate_degrees = if shift { -90 } else { 90 };
        return d;
    }

    // 3. 5~9 -> 快速设置不透明度 50%~90%
    if !ctrl
        && !shift
        && ((b'5' as u16..=b'9' as u16).contains(&vk)
            || (VK_NUMPAD5..=VK_NUMPAD9).contains(&vk))
    {
        let digit = if vk >= VK_NUMPAD5 {
            (vk - VK_NUMPAD0) as f32
        } else {
            (vk - b'0' as u16) as f32
        };
        d.action = PinShortcutAction::SetOpacity;
        d.opacity_value = (digit / 10.0).clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY);
        return d;
    }

    // 4. 方向键 / WASD -> 1px / Shift 10px 精准微调
    if !ctrl
        && (vk == VK_LEFT
            || vk == VK_RIGHT
            || vk == VK_UP
            || vk == VK_DOWN
            || vk == b'W' as u16
            || vk == b'A' as u16
            || vk == b'S' as u16
            || vk == b'D' as u16)
    {
        let step = if shift { 10 } else { 1 };
        d.action = PinShortcutAction::Nudge;
        if vk == VK_LEFT || vk == b'A' as u16 {
            d.nudge_dx = -step;
        } else if vk == VK_RIGHT || vk == b'D' as u16 {
            d.nudge_dx = step;
        } else if vk == VK_UP || vk == b'W' as u16 {
            d.nudge_dy = -step;
        } else {
            d.nudge_dy = step;
        }
        return d;
    }

    // 5. 常规命令表（1:1 对齐 kActionTable）
    if vk == VK_ESCAPE {
        d.action = PinShortcutAction::EscapeOrClose;
    } else if (ctrl && !shift && vk == b'W' as u16) || (!ctrl && !shift && vk == VK_DELETE) {
        d.action = PinShortcutAction::ClosePin;
    } else if !ctrl && vk == b'E' as u16 {
        d.action = PinShortcutAction::EditMarkup;
    } else if !ctrl && vk == b'I' as u16 {
        d.action = PinShortcutAction::InvertColors;
    } else if !ctrl && vk == b'G' as u16 {
        d.action = PinShortcutAction::ToggleGrayscale;
    } else if !ctrl && vk == b'M' as u16 {
        d.action = PinShortcutAction::ToggleFold;
    } else if (!ctrl && !shift && vk == b'T' as u16) || (!ctrl && !shift && vk == VK_F4) {
        d.action = PinShortcutAction::ToggleClickThrough;
    } else if !shift && vk == b'P' as u16 {
        d.action = PinShortcutAction::ToggleAlwaysOnTop;
    } else if !ctrl && !shift && vk == b'B' as u16 {
        d.action = PinShortcutAction::ToggleBorderlessPure;
    } else if !ctrl && (vk == b'L' as u16 || (!shift && (vk == b'1' as u16 || vk == VK_NUMPAD1))) {
        d.action = PinShortcutAction::RotateCounterClockwise90;
        d.rotate_degrees = -90;
    } else if !ctrl && !shift && (vk == b'2' as u16 || vk == VK_NUMPAD2) {
        d.action = PinShortcutAction::RotateClockwise90;
        d.rotate_degrees = 90;
    } else if !ctrl && (vk == b'H' as u16 || (!shift && (vk == b'3' as u16 || vk == VK_NUMPAD3))) {
        d.action = PinShortcutAction::FlipHorizontal;
    } else if !ctrl && (vk == b'V' as u16 || (!shift && (vk == b'4' as u16 || vk == VK_NUMPAD4))) {
        d.action = PinShortcutAction::FlipVertical;
    } else if ctrl && !shift && vk == b'V' as u16 {
        d.action = PinShortcutAction::PasteHistoryOrClipboard;
    } else if ctrl && !shift && vk == b'A' as u16 {
        d.action = PinShortcutAction::SelectAllText;
    } else if ctrl && shift && vk == b'C' as u16 {
        d.action = PinShortcutAction::CopyAllText;
    } else if ctrl && !shift && vk == b'C' as u16 {
        d.action = PinShortcutAction::CopySelectedOrImage;
    } else if ctrl && shift && vk == b'T' as u16 {
        d.action = PinShortcutAction::TranslateInPlace;
    } else if ctrl && !shift && vk == b'T' as u16 {
        d.action = PinShortcutAction::ExtractText;
    } else if !ctrl && !shift && vk == VK_TAB {
        d.action = PinShortcutAction::ToggleTranslationOverlay;
    } else if ctrl && vk == b'S' as u16 {
        d.action = PinShortcutAction::SaveImage;
    } else if vk == VK_OEM_PLUS || vk == VK_ADD || vk == b'=' as u16 {
        d.action = PinShortcutAction::ZoomIn;
        d.scale_factor = 1.1;
    } else if vk == VK_OEM_MINUS || vk == VK_SUBTRACT || vk == b'-' as u16 {
        d.action = PinShortcutAction::ZoomOut;
        d.scale_factor = 0.9;
    } else if vk == VK_OEM_4 {
        d.action = PinShortcutAction::AdjustOpacity;
        d.opacity_delta = -0.10;
    } else if vk == VK_OEM_6 {
        d.action = PinShortcutAction::AdjustOpacity;
        d.opacity_delta = 0.10;
    } else if !ctrl && (vk == b'0' as u16 || vk == VK_NUMPAD0) {
        d.action = PinShortcutAction::ResetScaleAndOpacity;
    } else if !ctrl && vk == VK_OEM_COMMA {
        d.action = PinShortcutAction::HistoryPrev;
    } else if !ctrl && vk == VK_OEM_PERIOD {
        d.action = PinShortcutAction::HistoryNext;
    }

    d
}
