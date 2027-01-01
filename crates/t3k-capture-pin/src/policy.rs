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
use t3k_system::RectI;
#[cfg(feature = "full")]
use t3k_system::{ImageBuf, PixelFormat};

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

/// 贴图边框视觉风格（1:1 对齐 `main:PinBorderChromeWindow.h::PinBorderStyle` 四种风格）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinBorderStyle {
    /// 方案 A（推荐默认）：静止态 360° 悬浮柔影 + 1px 淡主题微光细边，聚焦/悬停点亮主题外发光
    #[default]
    SoftGlow,
    /// 高辨识度常驻外发光：静止态即呈现清晰的柔和主题/分组外发光环，聚焦进一步提亮加宽
    VividGlow,
    /// 纯立体阴影：全态严格 0px 描边、0px 外发光，仅呈现干净的 360° 悬浮光学柔影
    ShadowOnly,
    /// 纯净无边框：0px 描边、0px 外发光，适合多贴图无缝拼接与纯像素对齐 (#417)
    None,
}

impl PinBorderStyle {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vivid_glow" | "vivid" | "accent_frame" => Self::VividGlow,
            "shadow_only" | "shadow" | "crisp_hairline" => Self::ShadowOnly,
            "none" | "off" | "borderless" => Self::None,
            _ => Self::SoftGlow,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SoftGlow => "soft_glow",
            Self::VividGlow => "vivid_glow",
            Self::ShadowOnly => "shadow_only",
            Self::None => "none",
        }
    }
}

/// 单张贴图边框与阴影显示状态对（1:1 复刻 `main:PinBorderVisualFlags`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinBorderVisualFlags {
    pub show_border: bool,
    pub show_shadow: bool,
}

impl PinBorderVisualFlags {
    #[inline]
    pub const fn is_borderless_pure(self, global_style: PinBorderStyle) -> bool {
        let effective_border = self.show_border
            && !matches!(global_style, PinBorderStyle::None | PinBorderStyle::ShadowOnly);
        !effective_border && !self.show_shadow
    }
}

/// 1:1 复刻 `main:togglePinBorderlessPureState`：按 B 键一键切入/退出纯净无边框（无边无影）。
#[inline]
pub const fn toggle_pin_borderless_pure_state(
    current: PinBorderVisualFlags,
    global_style: PinBorderStyle,
    default_border: bool,
    default_shadow: bool,
) -> PinBorderVisualFlags {
    if !current.is_borderless_pure(global_style) {
        return PinBorderVisualFlags {
            show_border: false,
            show_shadow: false,
        };
    }
    let eff_def_border = default_border && !matches!(global_style, PinBorderStyle::None);
    if eff_def_border || default_shadow {
        return PinBorderVisualFlags {
            show_border: eff_def_border,
            show_shadow: default_shadow,
        };
    }
    PinBorderVisualFlags {
        show_border: !matches!(global_style, PinBorderStyle::None),
        show_shadow: true,
    }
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

    /// 按模板与当前本地时间渲染贴图导出默认文件名（1:1 对齐 `main:PinFileNamingPolicy::buildPinExportFilename`）：
    /// - 存在有效备注时优先使用 `<sanitized_note>.<ext>`；
    /// - 否则套用配置模板（支持 `{yyyy}/{MM}/{dd}/{HH}/{mm}/{ss}/{ms}/{timestamp}/{w}/{width}/{h}/{height}/{prefix}/{ext}`）；
    /// - 空模板回退默认 `{prefix}_{yyyy}{MM}{dd}_{HH}{mm}{ss}`。
    pub fn build_pin_export_filename(
        note: &str,
        template: &str,
        fallback_prefix: &str,
        ext: &str,
        width: i32,
        height: i32,
    ) -> String {
        let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        let safe_ext = if clean_ext.is_empty() {
            "png".to_string()
        } else {
            clean_ext
        };
        let safe_note = Self::sanitize_note_for_filename(note);
        if !safe_note.is_empty() {
            return format!("{safe_note}.{safe_ext}");
        }

        let (yyyy, mm, dd, hh, min, sec, ms, epoch_sec) = current_local_timestamp_parts();
        let prefix = if fallback_prefix.trim().is_empty() {
            "Tools3000"
        } else {
            fallback_prefix.trim()
        };
        let raw_tpl = template.trim();
        let tpl = if raw_tpl.is_empty() {
            "{prefix}_{yyyy}{MM}{dd}_{HH}{mm}{ss}"
        } else {
            raw_tpl
        };
        let w_str = width.max(0).to_string();
        let h_str = height.max(0).to_string();
        let rendered = tpl
            .replace("{yyyy}", &format!("{yyyy:04}"))
            .replace("{YYYY}", &format!("{yyyy:04}"))
            .replace("{MM}", &format!("{mm:02}"))
            .replace("{dd}", &format!("{dd:02}"))
            .replace("{DD}", &format!("{dd:02}"))
            .replace("{HH}", &format!("{hh:02}"))
            .replace("{mm}", &format!("{min:02}"))
            .replace("{ss}", &format!("{sec:02}"))
            .replace("{SS}", &format!("{sec:02}"))
            .replace("{ms}", &format!("{ms:03}"))
            .replace("{timestamp}", &epoch_sec.to_string())
            .replace("{width}", &w_str)
            .replace("{w}", &w_str)
            .replace("{height}", &h_str)
            .replace("{h}", &h_str)
            .replace("{prefix}", prefix)
            .replace("{ext}", &safe_ext)
            .replace("{note}", "");

        let mut stem = Self::sanitize_note_for_filename(&rendered);
        if let Some(stripped) = stem
            .strip_suffix(&format!(".{safe_ext}"))
            .or_else(|| stem.strip_suffix(&format!(".{}", safe_ext.to_ascii_uppercase())))
        {
            stem = stripped.to_string();
        }
        if stem.is_empty() {
            stem = format!("{prefix}_{yyyy:04}{mm:02}{dd:02}_{hh:02}{min:02}{sec:02}");
        }
        format!("{stem}.{safe_ext}")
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

/// 无外部依赖求解当前 UTC/近似本地日期时间分量（Windows 优先使用 `GetLocalTime` 获取精准本地时区）。
fn current_local_timestamp_parts() -> (i32, u32, u32, u32, u32, u32, u32, u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let epoch_sec = now.as_secs();
    #[cfg(windows)]
    {
        let _ = now.subsec_millis();
        #[repr(C)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin {
            year: 2026,
            month: 1,
            day_of_week: 0,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe {
            GetLocalTime(&mut st);
        }
        (
            st.year as i32,
            st.month as u32,
            st.day as u32,
            st.hour as u32,
            st.minute as u32,
            st.second as u32,
            st.milliseconds as u32,
            epoch_sec,
        )
    }
    #[cfg(not(windows))]
    {
        let days = (epoch_sec / 86_400) as i64;
        let rem = epoch_sec % 86_400;
        let hh = (rem / 3600) as u32;
        let min = ((rem % 3600) / 60) as u32;
        let sec = (rem % 60) as u32;
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        (year, m as u32, d as u32, hh, min, sec, ms, epoch_sec)
    }
}

// ── 5.5 贴图无损二次标注 1:1 坐标系与缩放/超屏往返映射 (1:1 对齐 main) ────────

/// 贴图进入非模态二次标注时的 1:1 像素画布几何映射结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinReeditCanvasGeometry {
    /// 以 1:1 干净底图原始像素尺寸建立的编辑基准矩形（居中锚定原贴图中心，彻底与 `zoom_scale` 解耦）。
    pub base_canvas_rect: RectI,
    /// 底图是否超过所在单屏工作区尺寸（`true` 时上层应切入 1:1 可滚卷长画布编辑模式）。
    pub requires_long_canvas: bool,
}

/// 1:1 复刻 `main:CaptureOverlay.cpp:865-890`：
/// 无论贴图当前处于 `0.5x` 缩小还是 `2.0x` 放大状态，二次编辑画布始终按 `clean_w x clean_h` 的 1:1 像素尺寸建区，
/// 居中锚定原贴图屏幕中心并在非超屏时安全钳位至所在显示器工作区，杜绝裁掉 75% 画面或产生透明残片。
pub fn compute_pin_reedit_canvas_geometry(
    pin_rect: RectI,
    clean_w: i32,
    clean_h: i32,
    monitor_work: RectI,
) -> PinReeditCanvasGeometry {
    let img_w = clean_w.max(1);
    let img_h = clean_h.max(1);
    let mon_w = monitor_work.width().max(1);
    let mon_h = monitor_work.height().max(1);
    let requires_long_canvas = img_w > mon_w || img_h > mon_h;

    let pin_cx = pin_rect.left + pin_rect.width() / 2;
    let pin_cy = pin_rect.top + pin_rect.height() / 2;
    let mut left = pin_cx - img_w / 2;
    let mut top = pin_cy - img_h / 2;

    if !requires_long_canvas {
        let max_left = (monitor_work.right - img_w).max(monitor_work.left);
        let max_top = (monitor_work.bottom - img_h).max(monitor_work.top);
        left = left.clamp(monitor_work.left, max_left);
        top = top.clamp(monitor_work.top, max_top);
    } else {
        if img_w <= mon_w {
            let max_left = (monitor_work.right - img_w).max(monitor_work.left);
            left = left.clamp(monitor_work.left, max_left);
        } else {
            left = monitor_work.left;
        }
        if img_h <= mon_h {
            let max_top = (monitor_work.bottom - img_h).max(monitor_work.top);
            top = top.clamp(monitor_work.top, max_top);
        } else {
            top = monitor_work.top;
        }
    }

    PinReeditCanvasGeometry {
        base_canvas_rect: RectI::from_xywh(left, top, img_w, img_h),
        requires_long_canvas,
    }
}

/// 1:1 复刻 `main:PinWindowOcr.cpp:1275-1281` & `PinWindowInlineAnnotate.cpp:58-72`：
/// 二次编辑回写时保持用户编辑前 `prev_zoom_scale` 不变，新窗口尺寸严格按 `new_clean_w/h * prev_zoom_scale` 计算，
/// 若编辑期间移动或扩画布则平滑同步中心/位移偏移量并钳回可见工作区。
pub fn compute_pin_post_reedit_rect(
    old_pin_rect: RectI,
    prev_zoom_scale: f32,
    edit_base_rect: RectI,
    final_edit_rect: Option<RectI>,
    new_clean_w: i32,
    new_clean_h: i32,
    monitor_work: RectI,
) -> (RectI, f32) {
    let keep_scale = if prev_zoom_scale.is_finite() && prev_zoom_scale > 0.0 {
        prev_zoom_scale.clamp(0.1, 16.0)
    } else {
        1.0
    };
    let target_w = ((new_clean_w.max(1) as f32) * keep_scale)
        .round()
        .max(16.0) as i32;
    let target_h = ((new_clean_h.max(1) as f32) * keep_scale)
        .round()
        .max(16.0) as i32;

    let (dx, dy) = if let Some(fin) = final_edit_rect
        && fin.is_valid()
        && edit_base_rect.is_valid()
    {
        let base_cx = edit_base_rect.left + edit_base_rect.width() / 2;
        let base_cy = edit_base_rect.top + edit_base_rect.height() / 2;
        let fin_cx = fin.left + fin.width() / 2;
        let fin_cy = fin.top + fin.height() / 2;
        (fin_cx - base_cx, fin_cy - base_cy)
    } else {
        (0, 0)
    };

    let old_cx = old_pin_rect.left + old_pin_rect.width() / 2;
    let old_cy = old_pin_rect.top + old_pin_rect.height() / 2;
    let desired_left = old_cx + dx - target_w / 2;
    let desired_top = old_cy + dy - target_h / 2;

    let (left, top) = if monitor_work.is_valid() {
        let min_l = monitor_work.left - target_w + 32.min(target_w);
        let max_l = monitor_work.right - 32.min(target_w);
        let min_t = monitor_work.top - target_h + 32.min(target_h);
        let max_t = monitor_work.bottom - 32.min(target_h);
        (
            if min_l <= max_l {
                desired_left.clamp(min_l, max_l)
            } else {
                monitor_work.left
            },
            if min_t <= max_t {
                desired_top.clamp(min_t, max_t)
            } else {
                monitor_work.top
            },
        )
    } else {
        (desired_left, desired_top)
    };

    (RectI::from_xywh(left, top, target_w, target_h), keep_scale)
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
#[cfg(feature = "full")]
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
#[cfg(feature = "full")]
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
#[cfg(feature = "full")]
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
#[cfg(feature = "full")]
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
#[cfg(feature = "full")]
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

// ── 7. 快捷键策略与悬浮条几何复用导出 (实现拆至 input_policy.rs 以控文件长度) ──

pub use crate::input_policy::{
    PinCanvasClickReleaseAction, PinCanvasClickReleaseInput, PinCursorKind,
    PinFloatingBarDockResult, PinFloatingBarDockSide, PinFloatingBarKind, PinLeftPressMode,
    PinLiveTextState, PinResizeCursorKind, PinResizeDrag, PinShortcutAction, PinShortcutDecision,
    compute_floating_bar_dock_rect, compute_pin_effective_corner_radius_px,
    compute_right_drag_out_threshold_px, has_exceeded_right_drag_out_threshold,
    hit_test_pin_resize, is_point_in_safe_hover_corridor, resolve_pin_canvas_click_release,
    resolve_pin_cursor_kind, resolve_pin_key_down, resolve_pin_left_press_mode,
};
