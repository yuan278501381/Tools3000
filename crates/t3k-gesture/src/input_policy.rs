//! 手势输入策略、追踪态摇杆/滚轮/后缀路由与 `#524` 休眠/电源恢复残留触发态刷清门控。
//!
//! 严格对照原 C++ `src/gesture/GestureInputPolicy.h` 与 `t3k_system::power_policy`：
//! - 触发键合法性、编码格式化、跨键不串台回退策略与轨迹末端 7 种后缀解析；
//! - HUD 胶囊位置夹紧（支持负坐标多屏与混合 DPI）、任务栏/托盘/自身浮层白名单豁免；
//! - **`#524` 休眠/电源恢复门控**：直接联动 `t3k_system::power_policy::handle_power_changed_isolation`，
//!   电池遥测 0 刷清、休眠无条件刷清、唤醒恢复仅当存在残留触发态或活跃手势时才刷清修饰键！

use serde::{Deserialize, Serialize};
use t3k_system::power_policy::{
    InputIsolationOutcome, handle_power_changed_isolation, handle_session_changed_isolation,
};

use crate::constants::{MOUSE_MOD_ALT, MOUSE_MOD_CTRL, MOUSE_MOD_SHIFT};
use crate::geometry::{ScreenRect, TrackPoint};
use crate::reinject_guard::{GestureTriggerMask, MouseEventType, ScreenEdgeZone, TriggerMode};

/// 轨迹末端修饰键后缀位掩码（Issue #272）。
pub struct StrokeSuffixMask;

impl StrokeSuffixMask {
    pub const NONE: u32 = 0;
    pub const LCLICK: u32 = 1 << 0;
    pub const MCLICK: u32 = 1 << 1;
    pub const RCLICK: u32 = 1 << 2;
    pub const WHEEL_UP: u32 = 1 << 3;
    pub const WHEEL_DOWN: u32 = 1 << 4;
    pub const X1CLICK: u32 = 1 << 5;
    pub const X2CLICK: u32 = 1 << 6;
    pub const ANY_CLICK: u32 = Self::LCLICK | Self::MCLICK | Self::RCLICK | Self::X1CLICK | Self::X2CLICK;
    pub const ANY_WHEEL: u32 = Self::WHEEL_UP | Self::WHEEL_DOWN;
    pub const ALL: u32 = Self::ANY_CLICK | Self::ANY_WHEEL;
}

/// 追踪态下非主触发按键按下的策略裁决（Issue #570）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackingSecondaryButtonDecision {
    CancelAndPassThrough,
    StrokeSuffix,
    RightHoldRocker,
    SwallowInPlaceCombo,
}

/// 追踪态下滚轮事件的策略裁决（Issue #570）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackingWheelDecision {
    PassThrough,
    StrokeSuffixOnly,
    TryStrokeSuffixFirst,
    InPlaceWheel,
}

/// 轨迹 HUD 提示胶囊显示位置。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GestureHudPosition {
    #[default]
    Bottom,
    Center,
    Cursor,
}

impl GestureHudPosition {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "center" => Self::Center,
            "cursor" => Self::Cursor,
            _ => Self::Bottom,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Center => "center",
            Self::Cursor => "cursor",
        }
    }
}

/// 临时绕行修饰键（按住该键时手势钩子 0ms 原生放行，优先于一切手势与摇杆）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum GestureBypassModifier {
    #[default]
    None = 0,
    Ctrl = 1,
    Alt = 2,
    Shift = 3,
    Win = 4,
}

impl GestureBypassModifier {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Self::Ctrl,
            "alt" | "menu" => Self::Alt,
            "shift" => Self::Shift,
            "win" | "meta" | "super" => Self::Win,
            _ => Self::None,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ctrl,
            2 => Self::Alt,
            3 => Self::Shift,
            4 => Self::Win,
            _ => Self::None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::Win => "win",
        }
    }

    pub const fn is_active_in_mask(self, mods: u8) -> bool {
        match self {
            Self::Ctrl => (mods & MOUSE_MOD_CTRL) != 0,
            Self::Alt => (mods & MOUSE_MOD_ALT) != 0,
            Self::Shift => (mods & MOUSE_MOD_SHIFT) != 0,
            Self::None | Self::Win => false,
        }
    }
}

/// 手势作用目标窗口策略（默认 `UnderPointer`，1:1 对齐原版）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GestureTargetMode {
    #[default]
    UnderPointer,
    Foreground,
    EndPointer,
}

impl GestureTargetMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "foreground" => Self::Foreground,
            "endpointer" | "end_pointer" => Self::EndPointer,
            _ => Self::UnderPointer,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnderPointer => "underPointer",
            Self::Foreground => "foreground",
            Self::EndPointer => "endPointer",
        }
    }
}

/// 无标签窗口收到 `Ctrl+W` 时的降级策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseTabFallbackPolicy {
    #[default]
    Passthrough,
    SmartClose,
}

impl CloseTabFallbackPolicy {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "smartclose" | "smart_close" | "closewindow" | "close_window" => Self::SmartClose,
            _ => Self::Passthrough,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::SmartClose => "smartClose",
        }
    }
}

/// 摇杆双键固定编码常量（SSOT）。
pub const ROCKER_CODE_RIGHT_LEFT: &str = "RButton+LClick";
pub const ROCKER_CODE_LEFT_RIGHT: &str = "LButton+RClick";
pub const ROCKER_CODE_RIGHT_MIDDLE: &str = "RButton+MClick";
pub const ROCKER_CODE_LEFT_MIDDLE: &str = "LButton+MClick";

/// 左键起手摇杆最大允许位移（6px 护栏，超过即判为框选/拖拽，绝不误触发摇杆）。
pub const ROCKER_LEFT_MAX_MOVE_PX: i64 = 6;
/// 停顿取消默认时长与抗抖半径平方。
pub const MIN_PAUSE_CANCEL_MS: i32 = 400;
pub const MAX_PAUSE_CANCEL_MS: i32 = 2000;
pub const DEFAULT_PAUSE_CANCEL_MS: i32 = 700;
pub const PAUSE_CANCEL_JITTER_RADIUS_SQ: i64 = 36;
/// 看门狗超时看护阈值（与原版 `GestureInputPolicy.h` 1:1 对齐，绝不提前误杀 8 秒无语彩蛋）。
pub const WATCHDOG_MAX_TRACKING_MS: i64 = 30_000;
pub const WATCHDOG_IDLE_ABORT_MS: i64 = 10_000;
/// 连续乱画 8 秒拟人「无语红底三白点」彩蛋阈值（ms）与淡出节奏。
pub const GESTURE_SPEECHLESS_THRESHOLD_MS: i64 = 8_000;
pub const GESTURE_SPEECHLESS_MARKER: &str = "\u{2022}\u{2022}\u{2022}";
pub const SPEECHLESS_FADE_HOLD_MS: u32 = 680;
pub const SPEECHLESS_FADE_OUT_MS: u32 = 260;
/// 实时命中防抖保持窗口（ms）：避免拐点瞬间闪灰灭卡。
pub const LIVE_GESTURE_MATCH_HOLD_MS: u64 = 120;
/// 原版 `v1.7.25` 轨迹默认几何与淡出节奏常量。
pub const DEFAULT_TRAIL_WIDTH_DIP: f32 = 2.5;
pub const DEFAULT_TRAIL_OUTLINE_WIDTH_DIP: f32 = 1.5;
pub const DEFAULT_TRAIL_FADE_HOLD_MS: u32 = 150;
pub const DEFAULT_TRAIL_FADE_OUT_MS: u32 = 180;
pub const DEFAULT_PULSE_HOLD_MS: u32 = 110;
pub const DEFAULT_PULSE_FADE_MS: u32 = 80;
/// 原版局部滞回 DirectComposition 视口规划常量。
pub const LOCAL_TRAIL_DEFAULT_SPAN: i32 = 1024;
pub const LOCAL_TRAIL_GROWTH_PAD: i32 = 192;
pub const LOCAL_TRAIL_GROWTH_QUANT: i32 = 512;
pub const LOCAL_TRAIL_MAX_REUSABLE_SPAN: i32 = 1280;

/// 判定给定动作文本是否为 8 秒乱画「无语红底三白点」彩蛋标记（兼容 UTF-8 三圆点与旧 `__SPEECHLESS__`）。
#[inline]
pub fn is_gesture_speechless_marker(text: &str) -> bool {
    let t = text.trim();
    t == GESTURE_SPEECHLESS_MARKER || t == "__SPEECHLESS__"
}

/// 实时命中保持纯策略（原版 `keepLiveGestureMatch`）：刚命中过的动作在 `hold_ms` 内不因拐点闪灰。
#[inline]
pub const fn keep_live_gesture_match(
    has_new_match: bool,
    had_match: bool,
    unmatched_elapsed_ms: u64,
    hold_ms: u64,
) -> bool {
    if has_new_match {
        return true;
    }
    if !had_match {
        return false;
    }
    unmatched_elapsed_ms < hold_ms
}

/// 提示框显示门控（原版 `shouldShowGestureResultToast`）：未命中动作时不乱弹占位框。
#[inline]
pub const fn should_show_gesture_result_toast(
    recognized: bool,
    has_result_text: bool,
    excessive: bool,
) -> bool {
    excessive || (recognized && has_result_text)
}

#[inline]
pub fn clamp_trail_width(width: f32) -> f32 {
    if !width.is_finite() {
        DEFAULT_TRAIL_WIDTH_DIP
    } else {
        width.clamp(1.0, 24.0)
    }
}

#[inline]
pub fn clamp_trail_outline_width(width: f32) -> f32 {
    if !width.is_finite() || width <= 0.0 {
        0.0
    } else {
        width.min(8.0)
    }
}

/// 白色描边作为最外圈：核心宽度 + 两侧描边。
#[inline]
pub fn trail_outline_widen_width(core_width: f32, outline_width: f32) -> f32 {
    if core_width <= 0.0 || outline_width <= 0.0 {
        0.0
    } else {
        core_width + outline_width * 2.0
    }
}

/// 淡出结束判定：仅在首帧真实呈屏 (`clock_started == true`) 后计入停留与渐隐时长。
#[inline]
pub const fn gesture_fade_should_finish(
    clock_started: bool,
    elapsed_ms: u32,
    fade_hold_ms: u32,
    fade_out_ms: u32,
) -> bool {
    if !clock_started {
        return false;
    }
    elapsed_ms >= fade_hold_ms.saturating_add(fade_out_ms)
}

/// 原版平滑二次缓出淡出透明度 (`(1 - progress)^2`)。
#[inline]
pub fn gesture_fade_alpha(
    clock_started: bool,
    elapsed_ms: u32,
    fade_hold_ms: u32,
    fade_out_ms: u32,
) -> f32 {
    if !clock_started || elapsed_ms <= fade_hold_ms {
        return 1.0;
    }
    if fade_out_ms == 0 {
        return 0.0;
    }
    let progress = ((elapsed_ms - fade_hold_ms) as f32 / (fade_out_ms as f32)).clamp(0.0, 1.0);
    let ease = 1.0 - progress;
    ease * ease
}

/// 松手命中成功高光脉冲强度 (`0.0..=1.0`，前 `110ms` 满额高光 + 后 `80ms` 二次衰减)。
#[inline]
pub fn gesture_success_pulse_intensity(
    is_fading: bool,
    is_success: bool,
    clock_started: bool,
    elapsed_ms: u32,
    pulse_hold_ms: u32,
    pulse_fade_ms: u32,
) -> f32 {
    if !is_fading || !is_success {
        return 0.0;
    }
    if !clock_started || elapsed_ms <= pulse_hold_ms {
        return 1.0;
    }
    if pulse_fade_ms == 0 || elapsed_ms >= pulse_hold_ms.saturating_add(pulse_fade_ms) {
        return 0.0;
    }
    let progress = ((elapsed_ms - pulse_hold_ms) as f32 / (pulse_fade_ms as f32)).clamp(0.0, 1.0);
    let ease = 1.0 - progress;
    ease * ease
}

/// 高光脉冲背景 RGB（向纯白适度提亮 25%）。
#[inline]
pub fn compute_success_pulse_bg_rgb(base: (f32, f32, f32), pulse_intensity: f32) -> (f32, f32, f32) {
    let p = pulse_intensity.clamp(0.0, 1.0);
    (
        (base.0 + (1.0 - base.0) * 0.25 * p).min(1.0),
        (base.1 + (1.0 - base.1) * 0.25 * p).min(1.0),
        (base.2 + (1.0 - base.2) * 0.25 * p).min(1.0),
    )
}

/// 高光脉冲纯白微晶呼吸冲刷透明度（峰值 `0.38`）。
#[inline]
pub fn compute_success_pulse_flash_alpha(pulse_intensity: f32, fade_alpha: f32) -> f32 {
    0.38 * pulse_intensity.clamp(0.0, 1.0) * fade_alpha.clamp(0.0, 1.0)
}

/// 高光脉冲微晶边框宽度（基线 + `0.8 * pulse` 膨胀并随 DPI 缩放）。
#[inline]
pub fn compute_success_pulse_border_width(base_width: f32, pulse_intensity: f32, scale: f32) -> f32 {
    (base_width + 0.8 * pulse_intensity.clamp(0.0, 1.0)) * scale
}

/// 物理光标尖端原子同步插值策略（抹平跨进程与 DWM 合成相位差，CPU 满载时保持 100% 跟手）。
#[inline]
pub fn gesture_should_interpolate_cursor_tip(
    is_fading: bool,
    has_points: bool,
    cursor_x: f32,
    cursor_y: f32,
    last_x: f32,
    last_y: f32,
    min_distance_sq: f32,
) -> bool {
    if is_fading || !has_points {
        return false;
    }
    let dx = cursor_x - last_x;
    let dy = cursor_y - last_y;
    dx * dx + dy * dy >= min_distance_sq
}

/// 解析 `#RRGGBB` 十六进制颜色字符串为 `(r, g, b)` (`0.0..=1.0`)。
pub fn parse_hex_rgb_f32(raw: &str) -> Option<(f32, f32, f32)> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0))
}

/// 原版 DirectComposition 局部滞回视口原子规划结果 (`planLocalTrailViewport`)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalTrailViewportPlan {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub requires_surface_replace: bool,
    pub requires_offset_or_bind_commit: bool,
}

/// 1:1 复刻原版 `planLocalTrailViewport`：
/// 1024px 起步、192px 前瞻裕量、512px 越界量化、1280px 可复用上限、零原地 `ResizeBuffers` 闪烁。
#[allow(clippy::too_many_arguments)]
pub fn plan_local_trail_viewport(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    cur_x: i32,
    cur_y: i32,
    cur_w: i32,
    cur_h: i32,
    has_surface: bool,
    content_bound: bool,
    live_stroke: bool,
    virtual_x: i32,
    virtual_y: i32,
    virtual_w: i32,
    virtual_h: i32,
    max_texture_dim: i32,
) -> LocalTrailViewportPlan {
    let safe_vw = virtual_w.max(64);
    let safe_vh = virtual_h.max(64);
    let safe_max = max_texture_dim.max(64);
    let max_w = safe_vw.min(safe_max).max(64);
    let max_h = safe_vh.min(safe_max).max(64);
    let v_right = virtual_x.saturating_add(safe_vw);
    let v_bottom = virtual_y.saturating_add(safe_vh);

    let clamped_l = left.clamp(virtual_x, v_right - 1);
    let clamped_t = top.clamp(virtual_y, v_bottom - 1);
    let clamped_r = right.clamp(clamped_l + 1, v_right);
    let clamped_b = bottom.clamp(clamped_t + 1, v_bottom);

    // 1. 稳态命中：当前局部视口完全容纳本帧包围盒，直接零重建复用
    if has_surface
        && cur_w > 0
        && cur_h > 0
        && clamped_l >= cur_x
        && clamped_t >= cur_y
        && clamped_r <= cur_x.saturating_add(cur_w)
        && clamped_b <= cur_y.saturating_add(cur_h)
        && (live_stroke
            || (cur_w <= LOCAL_TRAIL_MAX_REUSABLE_SPAN && cur_h <= LOCAL_TRAIL_MAX_REUSABLE_SPAN))
    {
        return LocalTrailViewportPlan {
            x: cur_x,
            y: cur_y,
            width: cur_w,
            height: cur_h,
            requires_surface_replace: false,
            requires_offset_or_bind_commit: !content_bound,
        };
    }

    // 2. 新笔划起步 (!live_stroke)：以起点居中构建 1024x1024 局部视口，已解绑同尺轻量表零重建瞬移
    if !live_stroke {
        let needed_w = (clamped_r - clamped_l).saturating_add(LOCAL_TRAIL_GROWTH_PAD * 2);
        let needed_h = (clamped_b - clamped_t).saturating_add(LOCAL_TRAIL_GROWTH_PAD * 2);
        let mut want_w = max_w.min(LOCAL_TRAIL_DEFAULT_SPAN.max(((needed_w + 255) / 256) * 256));
        let mut want_h = max_h.min(LOCAL_TRAIL_DEFAULT_SPAN.max(((needed_h + 255) / 256) * 256));

        if has_surface
            && cur_w >= want_w
            && cur_h >= want_h
            && cur_w <= LOCAL_TRAIL_MAX_REUSABLE_SPAN
            && cur_h <= LOCAL_TRAIL_MAX_REUSABLE_SPAN
        {
            want_w = cur_w;
            want_h = cur_h;
        }

        let cx = (clamped_l + clamped_r) / 2;
        let cy = (clamped_t + clamped_b) / 2;
        let max_vx = virtual_x.max(v_right - want_w);
        let max_vy = virtual_y.max(v_bottom - want_h);
        let mut vx = (cx - want_w / 2).clamp(virtual_x, max_vx);
        let mut vy = (cy - want_h / 2).clamp(virtual_y, max_vy);
        if clamped_l < vx {
            vx = clamped_l.clamp(virtual_x, max_vx);
        }
        if clamped_r > vx + want_w {
            vx = (clamped_r - want_w).clamp(virtual_x, max_vx);
        }
        if clamped_t < vy {
            vy = clamped_t.clamp(virtual_y, max_vy);
        }
        if clamped_b > vy + want_h {
            vy = (clamped_b - want_h).clamp(virtual_y, max_vy);
        }

        let same_size = has_surface && cur_w == want_w && cur_h == want_h;
        let origin_changed = !has_surface || vx != cur_x || vy != cur_y;
        let must_replace = !same_size || (content_bound && origin_changed);

        return LocalTrailViewportPlan {
            x: vx,
            y: vy,
            width: want_w,
            height: want_h,
            requires_surface_replace: must_replace,
            requires_offset_or_bind_commit: must_replace || !content_bound || origin_changed,
        };
    }

    // 3. 活态划动越界扩容：旧视口与新包围盒求并集，512px 大步进量化，离屏原子替换
    let mut target_l = clamped_l.saturating_sub(LOCAL_TRAIL_GROWTH_PAD);
    let mut target_t = clamped_t.saturating_sub(LOCAL_TRAIL_GROWTH_PAD);
    let mut target_r = clamped_r.saturating_add(LOCAL_TRAIL_GROWTH_PAD);
    let mut target_b = clamped_b.saturating_add(LOCAL_TRAIL_GROWTH_PAD);
    if has_surface && cur_w > 0 && cur_h > 0 {
        target_l = target_l.min(cur_x);
        target_t = target_t.min(cur_y);
        target_r = target_r.max(cur_x.saturating_add(cur_w));
        target_b = target_b.max(cur_y.saturating_add(cur_h));
    }

    let raw_w = (target_r - target_l).max(1);
    let raw_h = (target_b - target_t).max(1);
    let mut new_w = max_w.min(
        ((raw_w + LOCAL_TRAIL_GROWTH_QUANT - 1) / LOCAL_TRAIL_GROWTH_QUANT)
            * LOCAL_TRAIL_GROWTH_QUANT,
    );
    let mut new_h = max_h.min(
        ((raw_h + LOCAL_TRAIL_GROWTH_QUANT - 1) / LOCAL_TRAIL_GROWTH_QUANT)
            * LOCAL_TRAIL_GROWTH_QUANT,
    );
    new_w = new_w.max(max_w.min(LOCAL_TRAIL_DEFAULT_SPAN));
    new_h = new_h.max(max_h.min(LOCAL_TRAIL_DEFAULT_SPAN));
    if has_surface {
        new_w = max_w.min(new_w.max(cur_w));
        new_h = max_h.min(new_h.max(cur_h));
    }

    let max_vx = virtual_x.max(v_right - new_w);
    let max_vy = virtual_y.max(v_bottom - new_h);
    let mut vx = target_l.clamp(virtual_x, max_vx);
    let mut vy = target_t.clamp(virtual_y, max_vy);
    if clamped_l < vx {
        vx = clamped_l.clamp(virtual_x, max_vx);
    }
    if clamped_r > vx + new_w {
        vx = (clamped_r - new_w).clamp(virtual_x, max_vx);
    }
    if clamped_t < vy {
        vy = clamped_t.clamp(virtual_y, max_vy);
    }
    if clamped_b > vy + new_h {
        vy = (clamped_b - new_h).clamp(virtual_y, max_vy);
    }

    let same_size = has_surface && cur_w == new_w && cur_h == new_h;
    let origin_changed = !has_surface || vx != cur_x || vy != cur_y;
    let must_replace = !same_size || (content_bound && origin_changed);

    LocalTrailViewportPlan {
        x: vx,
        y: vy,
        width: new_w,
        height: new_h,
        requires_surface_replace: must_replace,
        requires_offset_or_bind_commit: must_replace || !content_bound || origin_changed,
    }
}

#[inline]
pub const fn is_within_rocker_left_move_limit(start: TrackPoint, cur: TrackPoint) -> bool {
    let dx = (cur.x as i64) - (start.x as i64);
    let dy = (cur.y as i64) - (start.y as i64);
    dx * dx + dy * dy < ROCKER_LEFT_MAX_MOVE_PX * ROCKER_LEFT_MAX_MOVE_PX
}

#[inline]
pub const fn can_trigger_right_left_rocker(
    rocker_enabled: bool,
    rl_bound: bool,
    right_tracking: bool,
    moved_beyond: bool,
    already_blocked: bool,
) -> bool {
    rocker_enabled && rl_bound && right_tracking && !moved_beyond && !already_blocked
}

#[inline]
pub const fn can_trigger_right_middle_rocker(
    rocker_enabled: bool,
    rm_bound: bool,
    right_tracking: bool,
    moved_beyond: bool,
    already_blocked: bool,
) -> bool {
    rocker_enabled && rm_bound && right_tracking && !moved_beyond && !already_blocked
}

#[inline]
pub const fn can_trigger_left_right_rocker(
    rocker_enabled: bool,
    lr_bound: bool,
    left_held: bool,
    within_limit: bool,
    already_blocked: bool,
) -> bool {
    rocker_enabled && lr_bound && left_held && within_limit && !already_blocked
}

#[inline]
pub const fn can_trigger_left_middle_rocker(
    rocker_enabled: bool,
    lm_bound: bool,
    left_held: bool,
    within_limit: bool,
    already_blocked: bool,
) -> bool {
    rocker_enabled && lm_bound && left_held && within_limit && !already_blocked
}

#[inline]
pub const fn stroke_suffix_code_for_event(ev: MouseEventType) -> Option<&'static str> {
    match ev {
        MouseEventType::LeftDown => Some("LClick"),
        MouseEventType::MiddleDown => Some("MClick"),
        MouseEventType::RightDown => Some("RClick"),
        MouseEventType::X1Down => Some("X1Click"),
        MouseEventType::X2Down => Some("X2Click"),
        MouseEventType::WheelUp => Some("WheelUp"),
        MouseEventType::WheelDown => Some("WheelDown"),
        _ => None,
    }
}

#[inline]
pub fn stroke_suffix_mask_bit_for_name(name: &str) -> u32 {
    match name.trim().to_ascii_lowercase().as_str() {
        "lclick" => StrokeSuffixMask::LCLICK,
        "mclick" => StrokeSuffixMask::MCLICK,
        "rclick" => StrokeSuffixMask::RCLICK,
        "wheelup" => StrokeSuffixMask::WHEEL_UP,
        "wheeldown" => StrokeSuffixMask::WHEEL_DOWN,
        "x1click" => StrokeSuffixMask::X1CLICK,
        "x2click" => StrokeSuffixMask::X2CLICK,
        _ => StrokeSuffixMask::NONE,
    }
}

#[inline]
pub const fn stroke_suffix_mask_bit_for_event(ev: MouseEventType) -> u32 {
    match ev {
        MouseEventType::LeftDown => StrokeSuffixMask::LCLICK,
        MouseEventType::MiddleDown => StrokeSuffixMask::MCLICK,
        MouseEventType::RightDown => StrokeSuffixMask::RCLICK,
        MouseEventType::WheelUp => StrokeSuffixMask::WHEEL_UP,
        MouseEventType::WheelDown => StrokeSuffixMask::WHEEL_DOWN,
        MouseEventType::X1Down => StrokeSuffixMask::X1CLICK,
        MouseEventType::X2Down => StrokeSuffixMask::X2CLICK,
        _ => StrokeSuffixMask::NONE,
    }
}

#[inline]
pub const fn can_trigger_stroke_suffix(
    bound_suffix_mask: u32,
    active_trigger: MouseEventType,
    secondary_down: MouseEventType,
    moved_beyond_stroke: bool,
    in_screen_record: bool,
) -> bool {
    if !moved_beyond_stroke || matches!(active_trigger, MouseEventType::Move) {
        return false;
    }
    let bit = stroke_suffix_mask_bit_for_event(secondary_down);
    if bit == StrokeSuffixMask::NONE {
        return false;
    }
    in_screen_record || (bound_suffix_mask & bit) != 0
}

#[inline]
pub const fn edge_middle_click_mask_for_zone(edge: ScreenEdgeZone) -> u32 {
    match edge {
        ScreenEdgeZone::Top => GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK,
        ScreenEdgeZone::Bottom => GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK,
        ScreenEdgeZone::Left => GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK,
        ScreenEdgeZone::Right => GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK,
        ScreenEdgeZone::None => GestureTriggerMask::NONE,
    }
}

#[inline]
pub const fn edge_slide_mask_for_zone(edge: ScreenEdgeZone) -> u32 {
    match edge {
        ScreenEdgeZone::Top => GestureTriggerMask::EDGE_TOP_SLIDE,
        ScreenEdgeZone::Bottom => GestureTriggerMask::EDGE_BOTTOM_SLIDE,
        ScreenEdgeZone::Left => GestureTriggerMask::EDGE_LEFT_SLIDE,
        ScreenEdgeZone::Right => GestureTriggerMask::EDGE_RIGHT_SLIDE,
        ScreenEdgeZone::None => GestureTriggerMask::NONE,
    }
}

#[inline]
pub const fn edge_wheel_mask_for_zone(edge: ScreenEdgeZone) -> u32 {
    match edge {
        ScreenEdgeZone::Top => GestureTriggerMask::EDGE_TOP_WHEEL,
        ScreenEdgeZone::Bottom => GestureTriggerMask::EDGE_BOTTOM_WHEEL,
        ScreenEdgeZone::Left => GestureTriggerMask::EDGE_LEFT_WHEEL,
        ScreenEdgeZone::Right => GestureTriggerMask::EDGE_RIGHT_WHEEL,
        ScreenEdgeZone::None => GestureTriggerMask::NONE,
    }
}

#[inline]
pub const fn is_edge_middle_slide_allowed(trigger_mask: u32, edge: ScreenEdgeZone) -> bool {
    match edge {
        ScreenEdgeZone::Top => {
            (trigger_mask
                & (GestureTriggerMask::EDGE_TOP_SLIDE | GestureTriggerMask::EDGE_TOP_MIDDLE))
                != 0
        }
        ScreenEdgeZone::Bottom | ScreenEdgeZone::Left | ScreenEdgeZone::Right => {
            (trigger_mask & edge_slide_mask_for_zone(edge)) != 0
        }
        ScreenEdgeZone::None => false,
    }
}

#[inline]
pub const fn is_desktop_switch_throttled(elapsed_ms: i64, min_interval_ms: i64) -> bool {
    elapsed_ms >= 0 && elapsed_ms < min_interval_ms
}

#[inline]
pub const fn should_trigger_initial_timeout(
    moved_beyond_threshold: bool,
    has_directions: bool,
    elapsed_ms: i64,
    initial_timeout_ms: i32,
) -> bool {
    initial_timeout_ms > 0
        && !moved_beyond_threshold
        && !has_directions
        && elapsed_ms >= initial_timeout_ms as i64
}

#[inline]
pub const fn should_trigger_pause_cancel(
    pause_cancel_enabled: bool,
    moved_beyond_threshold: bool,
    instant_executed: bool,
    non_stroke_executed: bool,
    already_pause_canceled: bool,
    paused_elapsed_ms: i64,
    pause_cancel_ms: i32,
) -> bool {
    pause_cancel_enabled
        && pause_cancel_ms > 0
        && moved_beyond_threshold
        && !instant_executed
        && !non_stroke_executed
        && !already_pause_canceled
        && paused_elapsed_ms >= pause_cancel_ms as i64
}

#[inline]
pub const fn has_moved_beyond_pause_anchor(
    cur_x: i32,
    cur_y: i32,
    anchor_x: i32,
    anchor_y: i32,
    jitter_radius_sq: i64,
) -> bool {
    let dx = (cur_x as i64) - (anchor_x as i64);
    let dy = (cur_y as i64) - (anchor_y as i64);
    dx * dx + dy * dy > jitter_radius_sq
}

#[inline]
pub const fn should_ignore_tracking_move(
    instant_executed: bool,
    pause_canceled: bool,
    wheel_executed: bool,
    rocker_executed: bool,
    suffix_executed: bool,
) -> bool {
    instant_executed || pause_canceled || wheel_executed || rocker_executed || suffix_executed
}

#[inline]
pub const fn should_watchdog_abort_gesture(elapsed_ms: i64, idle_since_last_event_ms: i64) -> bool {
    elapsed_ms >= WATCHDOG_MAX_TRACKING_MS || idle_since_last_event_ms >= WATCHDOG_IDLE_ABORT_MS
}

/// 识别 Windows 主/副屏任务栏主体宿主及子控件类名。
pub fn is_taskbar_host_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "TrayNotifyWnd"
            | "MSTaskListWClass"
            | "MSTaskSwWClass"
            | "TrayClockWClass"
    )
}

/// 识别 Tools3000 透明穿透覆盖层类名（钩子命中检测须穿透它们找到下方真实窗口）。
pub fn is_gesture_pass_through_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "Tools3000_GestureOverlay"
            | "Tools3000_GestureTrailOverlay"
            | "Tools3000_ToastOverlay"
            | "Tools3000_ShortcutHintOverlay"
            | "Tools3000_KeycastOverlay"
            | "Tools3000_HotZoneIndicator"
    )
}

/// 识别常见生产力工具包顶层类名（全屏/无边框最大化时不应被当成全屏游戏误伤免打扰）。
pub fn is_productivity_toolkit_class_name(cls: &str) -> bool {
    cls.starts_with("Chrome_WidgetWin")
        || cls.starts_with("MozillaWindowClass")
        || cls.starts_with("Qt")
        || cls.starts_with("HwndWrapper[")
        || cls.starts_with("SunAwtFrame")
        || cls.starts_with("CASCADIA_HOSTING_WINDOW_CLASS")
        || cls.starts_with("CabinetWClass")
        || cls.starts_with("ApplicationFrameWindow")
        || cls.starts_with("Tools3000_")
}

/// 纯策略判定：在 `WH_MOUSE_LL` 按下/滚轮瞬间是否应当 0ms 原生放行该事件。
#[allow(clippy::too_many_arguments)]
pub const fn should_bypass_hook_for_target_window(
    is_exempt_overlay: bool,
    is_transient_shell_menu: bool,
    is_taskbar_host: bool,
    msg: u32,
    bypass_taskbar_right: bool,
    bypass_taskbar_middle: bool,
    bypass_taskbar_all: bool,
    is_desktop_host: bool,
    bypass_desktop_right: bool,
    bypass_desktop_middle: bool,
    bypass_desktop_all: bool,
    is_recent_bypassed_game: bool,
) -> bool {
    if is_exempt_overlay || is_recent_bypassed_game {
        return true;
    }
    if is_transient_shell_menu {
        return matches!(msg, 0x0204 | 0x0207 | 0x020B | 0x0201);
    }
    if is_taskbar_host {
        if bypass_taskbar_all {
            return true;
        }
        if msg == 0x0204 && bypass_taskbar_right {
            return true;
        }
        if msg == 0x0207 && bypass_taskbar_middle {
            return true;
        }
    }
    if is_desktop_host {
        if bypass_desktop_all {
            return true;
        }
        if msg == 0x0204 && bypass_desktop_right {
            return true;
        }
        if msg == 0x0207 && bypass_desktop_middle {
            return true;
        }
    }
    false
}

/// 纯策略判定：在 `WH_MOUSE_LL` 入口结合全量绕行与按位绕行掩码（支持多屏窗口矩形限定）。
pub const fn should_bypass_foreground_event_mask(
    bypass_all: bool,
    bypass_button_mask: u32,
    restrict_to_rect: bool,
    pt: TrackPoint,
    rect: ScreenRect,
    msg: u32,
    mouse_data: u32,
) -> bool {
    let in_region = !restrict_to_rect
        || (pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom);
    if !in_region {
        return false;
    }
    if bypass_all {
        return true;
    }
    if bypass_button_mask == 0 {
        return false;
    }
    if (msg == 0x0204 || msg == 0x0205) && (bypass_button_mask & GestureTriggerMask::RIGHT) != 0 {
        return true;
    }
    if (msg == 0x0207 || msg == 0x0208) && (bypass_button_mask & GestureTriggerMask::MIDDLE) != 0 {
        return true;
    }
    if msg == 0x020B || msg == 0x020C {
        let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
        let bit = if xbtn == 2 {
            GestureTriggerMask::X2
        } else {
            GestureTriggerMask::X1
        };
        if (bypass_button_mask & bit) != 0 {
            return true;
        }
    }
    (msg == 0x0201 || msg == 0x0202) && (bypass_button_mask & GestureTriggerMask::LEFT) != 0
}

/// 专业右键密集软件内置避让清单（CAD / UG / EDA / 3D 建模单一事实源，与原版 1:1 对齐）。
pub const PRO_RIGHT_CLICK_APP_PROCESSES: &[&str] = &[
    "acad.exe",
    "zwcad.exe",
    "gcad.exe",
    "caxa*.exe",
    "ugraf.exe",
    "sldworks.exe",
    "cnext.exe",
    "xtop.exe",
    "inventor.exe",
    "fusion360.exe",
    "rhino.exe",
    "revit.exe",
    "sketchup.exe",
    "microstation.exe",
    "mastercam.exe",
    "x2.exe",
    "lceda-pro.exe",
    "pcbnew.exe",
    "eeschema.exe",
    "kicad.exe",
    "allegro.exe",
    "powerpcb.exe",
    "blender.exe",
    "maya.exe",
    "3dsmax.exe",
    "cinema 4d.exe",
    "houdini.exe",
    "houdinifx.exe",
    "zbrush.exe",
    "unrealeditor.exe",
    "ue4editor.exe",
    "unity.exe",
    "adobe substance 3d painter.exe",
];

/// 判断进程名是否命中专业右键/中键密集软件清单（支持单 `*` 通配符如 `caxa*.exe`）。
pub fn is_professional_right_click_app_process(exe_name: &str) -> bool {
    let base = exe_name
        .rsplit_once(['\\', '/'])
        .map_or(exe_name, |(_, f)| f)
        .trim();
    if base.is_empty() {
        return false;
    }
    let lower = base.to_ascii_lowercase();
    for &pat in PRO_RIGHT_CLICK_APP_PROCESSES {
        if let Some((pre, suf)) = pat.split_once('*') {
            if lower.len() >= pre.len() + suf.len()
                && lower.starts_with(pre)
                && lower.ends_with(suf)
            {
                return true;
            }
        } else if lower == pat {
            return true;
        }
    }
    false
}

/// 识别远程桌面 / 虚拟机客户端窗口进程名（默认 0ms 直通普通右键，保留边缘滚轮逃生切回宿主机）。
pub fn is_remote_or_vm_client_process(exe_name: &str) -> bool {
    let base = exe_name
        .rsplit_once(['\\', '/'])
        .map_or(exe_name, |(_, f)| f)
        .trim()
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "mstsc.exe"
            | "msrdc.exe"
            | "vmware.exe"
            | "vmware-vmx.exe"
            | "vmplayer.exe"
            | "virtualboxvm.exe"
            | "vmconnect.exe"
            | "todesk.exe"
            | "sunloginclient.exe"
            | "anydesk.exe"
            | "teamviewer.exe"
            | "parsecd.exe"
            | "moonlight.exe"
            | "rustdesk.exe"
            | "vncviewer.exe"
    )
}

/// 从已大写化手势编码推导所需屏幕边缘触发键名（与前端同构 SSOT）。
pub fn required_edge_trigger_key_for_upper_code(upper: &str) -> Option<&'static str> {
    let (edge, mut rest) = if let Some(r) = upper.strip_prefix("TOPEDGE+") {
        (ScreenEdgeZone::Top, r)
    } else if let Some(r) = upper.strip_prefix("BOTTOMEDGE+") {
        (ScreenEdgeZone::Bottom, r)
    } else if let Some(r) = upper.strip_prefix("LEFTEDGE+") {
        (ScreenEdgeZone::Left, r)
    } else {
        let r = upper.strip_prefix("RIGHTEDGE+")?;
        (ScreenEdgeZone::Right, r)
    };

    let mut is_middle = false;
    loop {
        if let Some(r) = rest.strip_prefix("CTRL+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("ALT+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("SHIFT+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("MIDDLE+") {
            is_middle = true;
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("LEFT+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("RIGHT+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("X1+") {
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("X2+") {
            rest = r;
            continue;
        }
        break;
    }

    let is_wheel = rest == "WHEELUP" || rest == "WHEELDOWN";
    let is_mclick = is_middle && rest == "CLICK";
    Some(match edge {
        ScreenEdgeZone::Top => {
            if is_wheel {
                "edge_top_wheel"
            } else if is_mclick {
                "edge_top_middle_click"
            } else {
                "edge_top_slide"
            }
        }
        ScreenEdgeZone::Bottom => {
            if is_wheel {
                "edge_bottom_wheel"
            } else if is_mclick {
                "edge_bottom_middle_click"
            } else {
                "edge_bottom_slide"
            }
        }
        ScreenEdgeZone::Left => {
            if is_wheel {
                "edge_left_wheel"
            } else if is_mclick {
                "edge_left_middle_click"
            } else {
                "edge_left_slide"
            }
        }
        ScreenEdgeZone::Right => {
            if is_wheel {
                "edge_right_wheel"
            } else if is_mclick {
                "edge_right_middle_click"
            } else {
                "edge_right_slide"
            }
        }
        ScreenEdgeZone::None => return None,
    })
}

/// 识别 Windows 桌面、任务栏、托盘、系统弹出菜单等壳层窗口类名（所有模式下严禁关窗）。
pub fn is_system_desktop_or_shell_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "TrayNotifyWnd"
            | "MSTaskListWClass"
            | "MSTaskSwWClass"
            | "TrayClockWClass"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "TaskListThumbnailWnd"
            | "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "SysListView32"
            | "ReBarWindow32"
            | "#32768"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "DV2ControlHost"
    )
}

/// 识别已知多标签应用（对齐 `t3k_actions::is_known_multi_tab_window` 白名单，防止 SmartClose 误杀 Electron/浏览器/IDE 窗口）。
pub fn is_known_multi_tab_window_for_close_tab(target_class: &str, target_exe: &str) -> bool {
    if matches!(
        target_class,
        "MozillaWindowClass"
            | "CabinetWClass"
            | "Notepad"
            | "PX_WINDOW_CLASS"
            | "SUMATRA_PDF_FRAME"
            | "AcrobatSDIWindow"
            | "Notepad++"
            | "CASCADIA_HOSTING_WINDOW_CLASS"
            | "SunAwtFrame"
            | "classFoxitReader"
            | "classFoxitPhantom"
            | "OpusApp"
            | "XLMAIN"
            | "PPTFrameClass"
            | "TTOTAL_CMD"
            | "dopus.lister"
    ) {
        return true;
    }
    if target_exe.is_empty() {
        return target_class.starts_with("Chrome_WidgetWin");
    }
    let leaf = target_exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(target_exe)
        .to_ascii_lowercase();
    matches!(
        leaf.as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "opera_gx.exe"
            | "arc.exe"
            | "waterfox.exe"
            | "librewolf.exe"
            | "zen.exe"
            | "360chrome.exe"
            | "360chromex.exe"
            | "360se.exe"
            | "qqbrowser.exe"
            | "sogouexplorer.exe"
            | "centbrowser.exe"
            | "thorium.exe"
            | "floorp.exe"
            | "quark.exe"
            | "yandex.exe"
            | "chromium.exe"
            | "maxthon.exe"
            | "dopus.exe"
            | "totalcmd.exe"
            | "totalcmd64.exe"
            | "onecommander.exe"
            | "files.exe"
            | "rustyfiles.exe"
            | "xyplorer.exe"
            | "q-dir.exe"
            | "doublecmd.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "antigravity.exe"
            | "zed.exe"
            | "sublime_text.exe"
            | "notepad++.exe"
            | "windowsterminal.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
            | "tabby.exe"
            | "mobaxterm.exe"
            | "xshell.exe"
            | "finalshell.exe"
            | "sumatrapdf.exe"
            | "acrobat.exe"
            | "acrord32.exe"
            | "foxitpdfreader.exe"
            | "foxitpdfeditor.exe"
            | "wps.exe"
            | "et.exe"
            | "wpp.exe"
            | "winword.exe"
            | "excel.exe"
            | "powerpnt.exe"
            | "obsidian.exe"
            | "idea64.exe"
            | "pycharm64.exe"
            | "clion64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rider64.exe"
            | "datagrip64.exe"
            | "phpstorm64.exe"
            | "studio64.exe"
            | "devenv.exe"
            | "notepad.exe"
            | "typora.exe"
            | "figma.exe"
            | "photoshop.exe"
    )
}

/// 判断组合键在给定目标窗（类名 + 进程名）下是否应升格为关闭窗口（对齐 `#435` 与 `docs/gesture-input.md`）。
pub fn key_stroke_should_close_window_with_exe(
    modifiers: u8,
    virtual_key: u16,
    target_class: &str,
    target_exe: &str,
    policy: CloseTabFallbackPolicy,
) -> bool {
    const VK_F4: u16 = 0x73;
    const VK_W: u16 = b'W' as u16;
    if is_system_desktop_or_shell_class_name(target_class) {
        return false;
    }
    if (modifiers & MOUSE_MOD_ALT) != 0 && virtual_key == VK_F4 {
        return true;
    }
    if modifiers == MOUSE_MOD_CTRL && virtual_key == VK_W {
        if target_class == "OrpheusBrowserHost"
            || target_class == "WeChatMainWndForPC"
            || target_class.starts_with("Tools3000_")
        {
            return true;
        }
        if policy == CloseTabFallbackPolicy::SmartClose {
            if target_class.is_empty() && target_exe.is_empty() {
                return false;
            }
            return !is_known_multi_tab_window_for_close_tab(target_class, target_exe);
        }
    }
    false
}

/// 判断无标签宿主收到 `Ctrl+W` 时是否应升格为关闭窗口（兼容无 `target_exe` 的旧调用方）。
pub fn key_stroke_should_close_window(
    modifiers: u8,
    virtual_key: u16,
    target_class: &str,
    policy: CloseTabFallbackPolicy,
) -> bool {
    if modifiers == MOUSE_MOD_CTRL && virtual_key == b'W' as u16 && target_class.starts_with("Qt") {
        return true;
    }
    key_stroke_should_close_window_with_exe(modifiers, virtual_key, target_class, "", policy)
}

#[inline]
const fn snap_down(val: i32, grid: i32) -> i32 {
    if grid <= 0 {
        return val;
    }
    if val >= 0 {
        (val / grid) * grid
    } else {
        -(((-val + grid - 1) / grid) * grid)
    }
}

#[inline]
const fn snap_up(val: i32, grid: i32) -> i32 {
    if grid <= 0 {
        return val;
    }
    if val >= 0 {
        ((val + grid - 1) / grid) * grid
    } else {
        -((-val / grid) * grid)
    }
}

/// 原版 1024×1024 阶梯预分配 + 绘制态死锁原点防抽搐包围盒计算（兼顾 1px Focus Assist 全屏避让）。
///
/// 彻底消除“每移动几像素就 `SetWindowPos` 挪窗口原点并重建全窗位图”的卡顿与闪烁！
pub fn compute_stepped_trail_surface_bounds(
    points_rect: ScreenRect,
    current_surface: Option<ScreenRect>,
    is_live: bool,
    virtual_screen: ScreenRect,
    monitors: &[ScreenRect],
) -> ScreenRect {
    const PAD: i32 = 128;
    const MIN_SPAN: i32 = 1024;
    const STEP: i32 = 512;

    let max_vw = if virtual_screen.width() > 1 {
        virtual_screen.width() - 1
    } else {
        1
    };
    let max_vh = if virtual_screen.height() > 1 {
        virtual_screen.height() - 1
    } else {
        1
    };
    let clamp_right_limit = virtual_screen.left + max_vw;
    let clamp_bottom_limit = virtual_screen.top + max_vh;

    let (exp_l, exp_t, mut exp_r, mut exp_b) = match current_surface {
        Some(cur) if is_live && cur.is_valid() => {
            let mut l = cur.left;
            let mut t = cur.top;
            let mut r = cur.right;
            let mut b = cur.bottom;
            if points_rect.left - PAD < l {
                l = snap_down(points_rect.left - PAD, STEP).max(virtual_screen.left);
            }
            if points_rect.top - PAD < t {
                t = snap_down(points_rect.top - PAD, STEP).max(virtual_screen.top);
            }
            if points_rect.right + PAD > r {
                r = snap_up(points_rect.right + PAD, STEP).min(clamp_right_limit);
            }
            if points_rect.bottom + PAD > b {
                b = snap_up(points_rect.bottom + PAD, STEP).min(clamp_bottom_limit);
            }
            (l, t, r, b)
        }
        _ => {
            let cx = (points_rect.left + points_rect.right) / 2;
            let cy = (points_rect.top + points_rect.bottom) / 2;
            let span_w = MIN_SPAN.min(max_vw).max(256.min(max_vw));
            let span_h = MIN_SPAN.min(max_vh).max(256.min(max_vh));
            let mut l = cx - span_w / 2;
            let mut t = cy - span_h / 2;
            let mut r = l + span_w;
            let mut b = t + span_h;
            if l < virtual_screen.left {
                let d = virtual_screen.left - l;
                l = virtual_screen.left;
                r = (r + d).min(clamp_right_limit);
            }
            if r > clamp_right_limit {
                let d = r - clamp_right_limit;
                r = clamp_right_limit;
                l = (l - d).max(virtual_screen.left);
            }
            if t < virtual_screen.top {
                let d = virtual_screen.top - t;
                t = virtual_screen.top;
                b = (b + d).min(clamp_bottom_limit);
            }
            if b > clamp_bottom_limit {
                let d = b - clamp_bottom_limit;
                b = clamp_bottom_limit;
                t = (t - d).max(virtual_screen.top);
            }
            (l, t, r, b)
        }
    };

    // 专注助手与任务栏 Z 序保护：绝不严格覆盖任意单块物理显示器
    for mon in monitors {
        if !mon.is_valid() {
            continue;
        }
        if exp_l <= mon.left
            && exp_t <= mon.top
            && exp_r >= mon.right
            && exp_b >= mon.bottom
            && (exp_r - exp_l) == mon.width()
            && (exp_b - exp_t) == mon.height()
        {
            if exp_r - exp_l > 1 {
                exp_r -= 1;
            }
            if exp_b - exp_t > 1 {
                exp_b -= 1;
            }
        }
    }

    ScreenRect::new(
        exp_l.clamp(virtual_screen.left, clamp_right_limit - 1),
        exp_t.clamp(virtual_screen.top, clamp_bottom_limit - 1),
        exp_r.clamp(exp_l + 1, clamp_right_limit),
        exp_b.clamp(exp_t + 1, clamp_bottom_limit),
    )
}

/// 左键手势触发合法性校验。
#[inline]
pub const fn is_left_button_gesture_allowed(
    active_edge: ScreenEdgeZone,
    trigger_mask: u32,
) -> bool {
    match active_edge {
        ScreenEdgeZone::Left => {
            (trigger_mask & (GestureTriggerMask::EDGE_LEFT_SLIDE | GestureTriggerMask::LEFT)) != 0
        }
        ScreenEdgeZone::Right => {
            (trigger_mask & (GestureTriggerMask::EDGE_RIGHT_SLIDE | GestureTriggerMask::LEFT)) != 0
        }
        ScreenEdgeZone::Bottom => {
            (trigger_mask & (GestureTriggerMask::EDGE_BOTTOM_SLIDE | GestureTriggerMask::LEFT)) != 0
        }
        ScreenEdgeZone::Top => {
            (trigger_mask
                & (GestureTriggerMask::EDGE_TOP_SLIDE
                    | GestureTriggerMask::EDGE_TOP_LEFT
                    | GestureTriggerMask::LEFT))
                != 0
        }
        ScreenEdgeZone::None => (trigger_mask & GestureTriggerMask::LEFT) != 0,
    }
}

/// 生成符合规范的完整手势编码：`[EdgePrefix+][ModPrefix+][TriggerPrefix+]bareCode`。
pub fn format_full_gesture_code(
    edge: ScreenEdgeZone,
    modifiers: u8,
    trigger_down: MouseEventType,
    bare_code: &str,
) -> String {
    let mut code = String::with_capacity(32 + bare_code.len());
    match edge {
        ScreenEdgeZone::Top => code.push_str("TopEdge+"),
        ScreenEdgeZone::Bottom => code.push_str("BottomEdge+"),
        ScreenEdgeZone::Left => code.push_str("LeftEdge+"),
        ScreenEdgeZone::Right => code.push_str("RightEdge+"),
        ScreenEdgeZone::None => {}
    }
    if (modifiers & MOUSE_MOD_CTRL) != 0 {
        code.push_str("Ctrl+");
    }
    if (modifiers & MOUSE_MOD_ALT) != 0 {
        code.push_str("Alt+");
    }
    if (modifiers & MOUSE_MOD_SHIFT) != 0 {
        code.push_str("Shift+");
    }
    match trigger_down {
        MouseEventType::MiddleDown => code.push_str("Middle+"),
        MouseEventType::X1Down => code.push_str("X1+"),
        MouseEventType::X2Down => code.push_str("X2+"),
        MouseEventType::LeftDown => code.push_str("Left+"),
        _ => {}
    }
    code.push_str(bare_code);
    code
}

/// 跨键不串台回退策略：仅旧版单键替代模式允许对应唯一主按键消费裸编码。
#[inline]
pub fn allows_bare_right_code_fallback(
    required_prefix: &str,
    configured_trigger_mode: TriggerMode,
    right_trigger_enabled: bool,
) -> bool {
    if required_prefix.is_empty() || right_trigger_enabled {
        return false;
    }
    match configured_trigger_mode {
        TriggerMode::MiddleOnly => required_prefix == "Middle+",
        TriggerMode::X1Only => required_prefix == "X1+",
        TriggerMode::X2Only => required_prefix == "X2+",
        _ => false,
    }
}

/// 与按下事件配对的抬起事件。
#[inline]
pub const fn trigger_up_for(down_event: MouseEventType) -> MouseEventType {
    match down_event {
        MouseEventType::MiddleDown => MouseEventType::MiddleUp,
        MouseEventType::X1Down => MouseEventType::X1Up,
        MouseEventType::X2Down => MouseEventType::X2Up,
        MouseEventType::LeftDown => MouseEventType::LeftUp,
        _ => MouseEventType::RightUp,
    }
}

/// 追踪态下是否因另一鼠标键按下而取消追踪。
#[inline]
pub const fn cancels_gesture_tracking(
    incoming: MouseEventType,
    active_trigger_down: MouseEventType,
) -> bool {
    match incoming {
        MouseEventType::LeftDown | MouseEventType::LeftUp => {
            !matches!(active_trigger_down, MouseEventType::LeftDown)
        }
        MouseEventType::RightDown => !matches!(active_trigger_down, MouseEventType::RightDown),
        MouseEventType::MiddleDown => !matches!(active_trigger_down, MouseEventType::MiddleDown),
        MouseEventType::X1Down => !matches!(active_trigger_down, MouseEventType::X1Down),
        MouseEventType::X2Down => !matches!(active_trigger_down, MouseEventType::X2Down),
        _ => false,
    }
}

/// 判定某边缘是否开启了中键单击触发位。
#[inline]
pub const fn is_edge_middle_click_allowed(trigger_mask: u32, edge: ScreenEdgeZone) -> bool {
    let bit = match edge {
        ScreenEdgeZone::Top => GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK,
        ScreenEdgeZone::Bottom => GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK,
        ScreenEdgeZone::Left => GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK,
        ScreenEdgeZone::Right => GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK,
        ScreenEdgeZone::None => GestureTriggerMask::NONE,
    };
    bit != GestureTriggerMask::NONE && (trigger_mask & bit) != 0
}

/// 当前触发模式与触发掩码下，按下事件是否应当开启一笔手势。
pub const fn is_gesture_trigger_down(
    event: MouseEventType,
    mode: TriggerMode,
    trigger_mask: u32,
    edge: ScreenEdgeZone,
) -> bool {
    match event {
        MouseEventType::RightDown => {
            let allowed_by_mask = trigger_mask == GestureTriggerMask::ALL_TRIGGERS
                || (trigger_mask & GestureTriggerMask::RIGHT) != 0;
            allowed_by_mask
                && matches!(
                    mode,
                    TriggerMode::RightOnly | TriggerMode::Both | TriggerMode::All
                )
        }
        MouseEventType::MiddleDown => {
            if is_edge_middle_click_allowed(trigger_mask, edge) {
                return true;
            }
            let allowed_by_mask = trigger_mask == GestureTriggerMask::ALL_TRIGGERS
                || (trigger_mask & GestureTriggerMask::MIDDLE) != 0;
            allowed_by_mask
                && matches!(
                    mode,
                    TriggerMode::MiddleOnly | TriggerMode::Both | TriggerMode::All
                )
        }
        MouseEventType::X1Down => {
            let allowed_by_mask = trigger_mask == GestureTriggerMask::ALL_TRIGGERS
                || (trigger_mask & GestureTriggerMask::X1) != 0;
            allowed_by_mask
                && matches!(
                    mode,
                    TriggerMode::Both | TriggerMode::All | TriggerMode::X1Only
                )
        }
        MouseEventType::X2Down => {
            let allowed_by_mask = trigger_mask == GestureTriggerMask::ALL_TRIGGERS
                || (trigger_mask & GestureTriggerMask::X2) != 0;
            allowed_by_mask
                && matches!(
                    mode,
                    TriggerMode::Both | TriggerMode::All | TriggerMode::X2Only
                )
        }
        MouseEventType::LeftDown => is_left_button_gesture_allowed(edge, trigger_mask),
        _ => false,
    }
}

/// 追踪态原地滚轮/摇杆连招激活判定（Issue #570）。
#[inline]
pub const fn is_in_place_wheel_rocker_combo_active(
    wheel_executed: bool,
    rocker_executed: bool,
    suffix_executed: bool,
    instant_executed: bool,
    pause_canceled: bool,
    speechless_shown: bool,
) -> bool {
    (wheel_executed || rocker_executed)
        && !suffix_executed
        && !instant_executed
        && !pause_canceled
        && !speechless_shown
}

/// 追踪态次按键路由裁决（Issue #570）。
#[allow(clippy::too_many_arguments)]
pub const fn decide_tracking_secondary_button_down(
    active_trigger_down: MouseEventType,
    incoming_button_down: MouseEventType,
    moved_beyond_threshold: bool,
    rocker_enabled: bool,
    wheel_executed: bool,
    rocker_executed: bool,
    suffix_executed: bool,
    instant_executed: bool,
    pause_canceled: bool,
    speechless_shown: bool,
) -> TrackingSecondaryButtonDecision {
    if instant_executed || pause_canceled || speechless_shown {
        return TrackingSecondaryButtonDecision::CancelAndPassThrough;
    }
    let in_place = is_in_place_wheel_rocker_combo_active(
        wheel_executed,
        rocker_executed,
        suffix_executed,
        instant_executed,
        pause_canceled,
        speechless_shown,
    );
    if in_place {
        if matches!(active_trigger_down, MouseEventType::RightDown)
            && rocker_enabled
            && matches!(
                incoming_button_down,
                MouseEventType::LeftDown | MouseEventType::MiddleDown
            )
        {
            return TrackingSecondaryButtonDecision::RightHoldRocker;
        }
        return TrackingSecondaryButtonDecision::SwallowInPlaceCombo;
    }
    if moved_beyond_threshold {
        return TrackingSecondaryButtonDecision::StrokeSuffix;
    }
    if matches!(active_trigger_down, MouseEventType::RightDown)
        && rocker_enabled
        && !suffix_executed
        && matches!(
            incoming_button_down,
            MouseEventType::LeftDown | MouseEventType::MiddleDown
        )
    {
        return TrackingSecondaryButtonDecision::RightHoldRocker;
    }
    TrackingSecondaryButtonDecision::CancelAndPassThrough
}

/// 追踪态滚轮路由裁决（Issue #570）。
#[allow(clippy::too_many_arguments)]
pub const fn decide_tracking_wheel_event(
    moved_beyond_threshold: bool,
    wheel_executed: bool,
    rocker_executed: bool,
    suffix_executed: bool,
    instant_executed: bool,
    pause_canceled: bool,
    speechless_shown: bool,
) -> TrackingWheelDecision {
    if instant_executed || pause_canceled || speechless_shown {
        return TrackingWheelDecision::PassThrough;
    }
    if suffix_executed {
        return TrackingWheelDecision::StrokeSuffixOnly;
    }
    if is_in_place_wheel_rocker_combo_active(
        wheel_executed,
        rocker_executed,
        suffix_executed,
        instant_executed,
        pause_canceled,
        speechless_shown,
    ) {
        return TrackingWheelDecision::InPlaceWheel;
    }
    if moved_beyond_threshold {
        TrackingWheelDecision::TryStrokeSuffixFirst
    } else {
        TrackingWheelDecision::InPlaceWheel
    }
}

/// 规范化 7 种轨迹末端后缀字面量。
pub fn canonical_stroke_suffix_code(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "lclick" => Some("LClick"),
        "mclick" => Some("MClick"),
        "rclick" => Some("RClick"),
        "wheelup" => Some("WheelUp"),
        "wheeldown" => Some("WheelDown"),
        "x1click" => Some("X1Click"),
        "x2click" => Some("X2Click"),
        _ => None,
    }
}

/// 判定给定段是否为合法方向轨迹段（由 `-` 连接的 1+ 个 8 方向令牌）。
pub fn is_direction_track_segment(seg: &str) -> bool {
    if seg.is_empty() || seg.ends_with('-') {
        return false;
    }
    let mut count = 0usize;
    for tok in seg.split('-') {
        let up = tok.to_ascii_uppercase();
        if !matches!(
            up.as_str(),
            "U" | "D" | "L" | "R" | "UL" | "UR" | "DL" | "DR"
        ) {
            return false;
        }
        count += 1;
    }
    count > 0
}

/// 提取轨迹末端修饰后缀并返回 `(剥离后缀后的编码, 规范后缀)`；严格区分纯摇杆与纯滚轮。
pub fn extract_stroke_suffix_from_code(code: &str) -> Option<(&str, &'static str)> {
    let (head, tail) = code.rsplit_once('+')?;
    if head.is_empty() || tail.is_empty() {
        return None;
    }
    let canon_suffix = canonical_stroke_suffix_code(tail)?;
    let track_seg = head.rsplit_once('+').map_or(head, |(_, s)| s);
    if !is_direction_track_segment(track_seg) {
        return None;
    }
    Some((head, canon_suffix))
}

/// 识别 Windows 任务栏与系统瞬态右键/托盘弹出菜单类名（右键必须 0ms 原生直通）。
pub fn is_system_transient_shell_menu_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "TaskListThumbnailWnd"
            | "XamlExplorerHostIslandWindow"
            | "#32768"
    )
}

/// 识别 Tools3000 自身交互浮层类名白名单（必须 100% 放行物理右键与滚轮）。
pub fn is_gesture_exempt_interactive_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "Tools3000_CaptureOverlay"
            | "Tools3000_ScrollCaptureOverlay"
            | "Tools3000_ScrollCaptureControlBar"
            | "Tools3000_ScrollCaptureDock"
            | "Tools3000_PinWindow"
            | "Tools3000_PinBorderChromeWindow"
            | "Tools3000_PinFloatingBarWindow"
            | "Tools3000_PinContextMenu"
            | "Tools3000_PinContextSubmenu"
            | "Tools3000_PinContextMenuRoot"
            | "Tools3000_PinContextMenuSub"
            | "Tools3000_PinGroupBarOverlay"
            | "Tools3000_PinGroupInlineEditPopup"
            | "Tools3000_PinFoldPeekWindow"
            | "Tools3000_PinNoteCaptionWindow"
            | "Tools3000_PinNotePopup"
            | "Tools3000_PinTranslateBarWindow"
            | "Tools3000_PinTextReplaceEditPopup"
            | "Tools3000_OcrResult"
            | "Tools3000_OcrResultWindow"
            | "Tools3000_QuickTranslatePopup"
            | "Tools3000_DialogRibbon"
            | "Tools3000_DialogRibbonOverlay"
            | "Tools3000_ScreenAnnotatorCanvas"
            | "Tools3000_ScreenAnnotatorOverlay"
            | "Tools3000_ScreenAnnotatorToolbar"
            | "Tools3000_ScreenWindowPicker"
            | "Tools3000_QuickLookNativeHost"
            | "Tools3000_QuickLookVideoHost"
            | "Tools3000_QuickLookPreviewHost"
            | "Tools3000_PinAnnotationToolbar"
            | "Tools3000_CollageEditorWindow"
    )
}

/// 计算 HUD 提示胶囊中心坐标并严格钳位在工作区边界内（兼容负坐标多屏与混合 DPI）。
pub fn compute_gesture_hud_center(
    position: GestureHudPosition,
    work_area: ScreenRect,
    cursor_pt: TrackPoint,
    box_w: i32,
    box_h: i32,
    dpi_scale: f32,
) -> TrackPoint {
    let safe_scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let work_h = work_area.height().max(1);
    let safe_w = box_w.max(1);
    let safe_h = box_h.max(1);
    let margin = ((16.0 * safe_scale).round() as i32).max(8);

    let (mut cx, mut cy) = match position {
        GestureHudPosition::Bottom => (
            (work_area.left + work_area.right) / 2,
            work_area.top + (work_h as f32 * 0.82) as i32,
        ),
        GestureHudPosition::Center => (
            (work_area.left + work_area.right) / 2,
            (work_area.top + work_area.bottom) / 2,
        ),
        GestureHudPosition::Cursor => {
            let ox = (24.0 * safe_scale).round() as i32;
            let oy = (28.0 * safe_scale).round() as i32;
            let mut x = cursor_pt.x + ox + safe_w / 2;
            let mut y = cursor_pt.y + oy + safe_h / 2;
            if x + safe_w / 2 > work_area.right - margin {
                x = cursor_pt.x - ox - safe_w / 2;
            }
            if y + safe_h / 2 > work_area.bottom - margin {
                y = cursor_pt.y - oy - safe_h / 2;
            }
            (x, y)
        }
    };

    let min_cx = work_area.left + margin + safe_w / 2;
    let max_cx = work_area.right - margin - safe_w / 2;
    let min_cy = work_area.top + margin + safe_h / 2;
    let max_cy = work_area.bottom - margin - safe_h / 2;

    cx = if min_cx <= max_cx {
        cx.clamp(min_cx, max_cx)
    } else {
        (work_area.left + work_area.right) / 2
    };
    cy = if min_cy <= max_cy {
        cy.clamp(min_cy, max_cy)
    } else {
        (work_area.top + work_area.bottom) / 2
    };
    TrackPoint::new(cx, cy)
}

// ── `#524` 休眠/电源恢复与会话变更残留触发态刷清门控 ─────────────────────────

/// 手势引擎电源/会话输入隔离状态机（严格遵守 Issue `#524` 不变量）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GesturePowerIsolationState {
    pub has_pending_hook_trigger: bool,
    pub screen_recording_active: bool,
    pub gesture_tracking_active: bool,
}

impl GesturePowerIsolationState {
    pub const fn has_residual_trigger_state(&self) -> bool {
        self.has_pending_hook_trigger || self.screen_recording_active || self.gesture_tracking_active
    }

    /// 处理 `WM_POWERBROADCAST` 跃迁：
    /// - `PBT_APM_POWER_STATUS_CHANGE`（电池/插拔电遥测）：静默忽略，绝不切断修饰键；
    /// - `PBT_APM_SUSPEND`：重置状态并无条件刷清；
    /// - `PBT_APM_RESUME*`：**仅当存在残留触发态/活跃手势/录制态时**才触发紧急刷清（`#524`）。
    pub fn on_power_broadcast<F>(&mut self, power_event: u32, emergency_flush: F) -> InputIsolationOutcome
    where
        F: FnMut(),
    {
        handle_power_changed_isolation(
            power_event,
            || {
                let had_residual = self.has_residual_trigger_state();
                self.has_pending_hook_trigger = false;
                self.screen_recording_active = false;
                self.gesture_tracking_active = false;
                had_residual
            },
            emergency_flush,
        )
    }

    /// 处理 `WM_WTSSESSION_CHANGE` 跃迁：仅锁屏/注销/断开退场事件刷清。
    pub fn on_session_change<F>(&mut self, session_event: u32, emergency_flush: F) -> InputIsolationOutcome
    where
        F: FnMut(),
    {
        handle_session_changed_isolation(
            session_event,
            || {
                let had_residual = self.has_residual_trigger_state();
                self.has_pending_hook_trigger = false;
                self.screen_recording_active = false;
                self.gesture_tracking_active = false;
                had_residual
            },
            emergency_flush,
        )
    }
}

#[cfg(test)]
mod pin_whitelist_tests {
    use super::is_gesture_exempt_interactive_class_name;

    #[test]
    fn all_rust_pin_family_window_classes_are_0ms_gesture_exempt() {
        let pin_classes = [
            "Tools3000_PinWindow",
            "Tools3000_PinBorderChromeWindow",
            "Tools3000_PinFloatingBarWindow",
            "Tools3000_PinContextMenu",
            "Tools3000_PinContextSubmenu",
            "Tools3000_PinGroupBarOverlay",
            "Tools3000_PinGroupInlineEditPopup",
            "Tools3000_PinFoldPeekWindow",
            "Tools3000_PinNoteCaptionWindow",
            "Tools3000_PinNotePopup",
            "Tools3000_PinTranslateBarWindow",
            "Tools3000_PinTextReplaceEditPopup",
        ];
        for cls in pin_classes {
            assert!(
                is_gesture_exempt_interactive_class_name(cls),
                "pin family window class {cls} must bypass gesture hook at 0ms"
            );
        }
        assert!(!is_gesture_exempt_interactive_class_name("Notepad"));
    }
}
