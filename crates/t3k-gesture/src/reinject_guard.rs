//! 右键重放防自环守卫、左键态自愈 (`#332`) 与 SendInput 拦截熔断器 (`#331`)。
//!
//! 严格对照原 C++ `src/gesture/GestureReinjectGuard.h`：
//! - 内部重放事件携带签名 `SELF_REINJECT_MOUSE_EXTRA_INFO (0x54334B52)`，钩子检测到后 0ms 放行防自环；
//! - `#332` 左键过期锚点自愈与摇杆未消费输入守恒；
//! - `#331` 同一触发键在 15s 滑窗内连续补发失败 >= 2 次时自动置位该键熔断掩码 + 60s Toast 防刷屏冷却。

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::constants::{
    REINJECT_FAILURE_WINDOW_MS, REINJECT_TOAST_COOLDOWN_MS, REINJECT_TRIP_THRESHOLD,
    SELF_REINJECT_MOUSE_EXTRA_INFO,
};

/// 底层鼠标钩子事件类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseEventType {
    #[default]
    Move,
    LeftDown,
    LeftUp,
    RightDown,
    RightUp,
    MiddleDown,
    MiddleUp,
    X1Down,
    X1Up,
    X2Down,
    X2Up,
    WheelUp,
    WheelDown,
}

/// 屏幕边缘区域。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenEdgeZone {
    #[default]
    None,
    Top,
    Bottom,
    Left,
    Right,
}

/// 顶层主触发模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMode {
    #[default]
    RightOnly,
    MiddleOnly,
    Both,
    All,
    X1Only,
    X2Only,
}

/// 触发器位掩码常量。
pub struct GestureTriggerMask;

impl GestureTriggerMask {
    pub const NONE: u32 = 0;
    pub const RIGHT: u32 = 1 << 0;
    pub const MIDDLE: u32 = 1 << 1;
    pub const X1: u32 = 1 << 2;
    pub const X2: u32 = 1 << 3;
    pub const LEFT: u32 = 1 << 4;
    pub const EDGE_TOP_SLIDE: u32 = 1 << 5;
    pub const EDGE_BOTTOM_SLIDE: u32 = 1 << 6;
    pub const EDGE_LEFT_SLIDE: u32 = 1 << 7;
    pub const EDGE_RIGHT_SLIDE: u32 = 1 << 8;
    pub const EDGE_TOP_LEFT: u32 = 1 << 9;
    pub const EDGE_TOP_RIGHT: u32 = 1 << 10;
    pub const EDGE_TOP_MIDDLE: u32 = 1 << 11;
    pub const EDGE_TOP_WHEEL: u32 = 1 << 12;
    pub const EDGE_BOTTOM_WHEEL: u32 = 1 << 13;
    pub const EDGE_LEFT_WHEEL: u32 = 1 << 14;
    pub const EDGE_RIGHT_WHEEL: u32 = 1 << 15;
    pub const EDGE_TOP_MIDDLE_CLICK: u32 = 1 << 16;
    pub const EDGE_BOTTOM_MIDDLE_CLICK: u32 = 1 << 17;
    pub const EDGE_LEFT_MIDDLE_CLICK: u32 = 1 << 18;
    pub const EDGE_RIGHT_MIDDLE_CLICK: u32 = 1 << 19;
    pub const ANY_EDGE_SLIDE: u32 =
        Self::EDGE_TOP_SLIDE | Self::EDGE_BOTTOM_SLIDE | Self::EDGE_LEFT_SLIDE | Self::EDGE_RIGHT_SLIDE;
    pub const ANY_EDGE_WHEEL: u32 =
        Self::EDGE_TOP_WHEEL | Self::EDGE_BOTTOM_WHEEL | Self::EDGE_LEFT_WHEEL | Self::EDGE_RIGHT_WHEEL;
    pub const ANY_EDGE_MIDDLE_CLICK: u32 = Self::EDGE_TOP_MIDDLE_CLICK
        | Self::EDGE_BOTTOM_MIDDLE_CLICK
        | Self::EDGE_LEFT_MIDDLE_CLICK
        | Self::EDGE_RIGHT_MIDDLE_CLICK;
    pub const ANY_EDGE: u32 = Self::ANY_EDGE_SLIDE
        | Self::ANY_EDGE_WHEEL
        | Self::ANY_EDGE_MIDDLE_CLICK
        | Self::EDGE_TOP_RIGHT
        | Self::EDGE_TOP_MIDDLE
        | Self::EDGE_TOP_LEFT;
    pub const ALL_TRIGGERS: u32 = 0xFFFF_FFFF;
}

/// 判定鼠标事件的 `dwExtraInfo` 是否属于 Tools3000 内部重放签名（防自环递归）。
#[inline]
pub const fn is_self_reinject_extra_info(extra_info: usize) -> bool {
    extra_info == SELF_REINJECT_MOUSE_EXTRA_INFO
}

/// 将手势触发按下事件映射为对应的 `GestureTriggerMask` 单键位。
#[inline]
pub const fn trigger_mask_bit_for_event(event: MouseEventType) -> u32 {
    match event {
        MouseEventType::RightDown => GestureTriggerMask::RIGHT,
        MouseEventType::MiddleDown => GestureTriggerMask::MIDDLE,
        MouseEventType::X1Down => GestureTriggerMask::X1,
        MouseEventType::X2Down => GestureTriggerMask::X2,
        _ => GestureTriggerMask::NONE,
    }
}

/// `#332` 纯策略判定：当引擎侧仍认为左键按住但钩子权威快照表明左键已抬起时立即清理过期锚点。
#[inline]
pub const fn should_clear_stale_left_hold(
    engine_left_hold_active: bool,
    has_left_hold_truth: bool,
    left_hold_truth: bool,
) -> bool {
    engine_left_hold_active && has_left_hold_truth && !left_hold_truth
}

/// `#332` 输入守恒兜底：若按键按下已被吞没但摇杆未消费，必须补发原生点击绝不丢失按键。
#[inline]
pub const fn should_reinject_suppressed_rocker_miss(
    down_was_suppressed: bool,
    rocker_consumed: bool,
) -> bool {
    down_was_suppressed && !rocker_consumed
}

/// SendInput 补发失败记录结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReinjectFailureOutcome {
    pub consecutive_failures: u32,
    pub tripped_now: bool,
    pub should_notify_toast: bool,
    pub tripped_mask: u32,
}

#[derive(Debug, Clone, Copy, Default)]
struct ButtonFailureState {
    consecutive_failures: u32,
    last_failure_tick_ms: u64,
}

#[derive(Debug, Default)]
struct ReinjectGuardInner {
    slots: [ButtonFailureState; 4],
    tripped_mask: u32,
    last_toast_tick_ms: u64,
    has_notified_toast: bool,
}

/// `#331` 线程安全 SendInput 补发拦截熔断守卫。
#[derive(Debug, Default)]
pub struct ReinjectFailureGuard {
    inner: Mutex<ReinjectGuardInner>,
}

impl ReinjectFailureGuard {
    pub fn new() -> Self {
        Self::default()
    }

    const fn slot_index(trigger: MouseEventType) -> Option<usize> {
        match trigger {
            MouseEventType::RightDown => Some(0),
            MouseEventType::MiddleDown => Some(1),
            MouseEventType::X1Down => Some(2),
            MouseEventType::X2Down => Some(3),
            _ => None,
        }
    }

    pub fn record_success(&self, trigger: MouseEventType) {
        let Some(idx) = Self::slot_index(trigger) else {
            return;
        };
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.slots[idx] = ButtonFailureState::default();
    }

    pub fn record_failure(&self, trigger: MouseEventType, now_ms: u64) -> ReinjectFailureOutcome {
        let mut out = ReinjectFailureOutcome::default();
        let bit = trigger_mask_bit_for_event(trigger);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = Self::slot_index(trigger) else {
            out.tripped_mask = guard.tripped_mask;
            return out;
        };
        if bit == GestureTriggerMask::NONE {
            out.tripped_mask = guard.tripped_mask;
            return out;
        }

        let slot = &mut guard.slots[idx];
        let within_window = slot.consecutive_failures > 0
            && now_ms >= slot.last_failure_tick_ms
            && (now_ms - slot.last_failure_tick_ms) <= REINJECT_FAILURE_WINDOW_MS;
        slot.consecutive_failures = if within_window {
            slot.consecutive_failures + 1
        } else {
            1
        };
        slot.last_failure_tick_ms = now_ms;
        out.consecutive_failures = slot.consecutive_failures;

        if slot.consecutive_failures >= REINJECT_TRIP_THRESHOLD {
            let was_tripped = (guard.tripped_mask & bit) != 0;
            guard.tripped_mask |= bit;
            out.tripped_now = !was_tripped;
            if out.tripped_now {
                let cooldown_elapsed = !guard.has_notified_toast
                    || now_ms < guard.last_toast_tick_ms
                    || (now_ms - guard.last_toast_tick_ms) >= REINJECT_TOAST_COOLDOWN_MS;
                if cooldown_elapsed {
                    out.should_notify_toast = true;
                    guard.has_notified_toast = true;
                    guard.last_toast_tick_ms = now_ms;
                }
            }
        }
        out.tripped_mask = guard.tripped_mask;
        out
    }

    pub fn clear_all(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.slots = [ButtonFailureState::default(); 4];
        guard.tripped_mask = 0;
    }

    pub fn tripped_button_mask(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tripped_mask
    }

    pub fn is_button_tripped(&self, trigger: MouseEventType) -> bool {
        let bit = trigger_mask_bit_for_event(trigger);
        bit != GestureTriggerMask::NONE && (self.tripped_button_mask() & bit) != 0
    }
}

/// 重放鼠标点击事件载荷描述符（携带防自环签名 `SELF_REINJECT_MOUSE_EXTRA_INFO`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReinjectMouseSpec {
    pub down_event: MouseEventType,
    pub up_event: MouseEventType,
    pub extra_info: usize,
    pub label_zh: &'static str,
}

/// 构造补发原生点击的成对事件描述符。
pub const fn build_reinject_mouse_spec(trigger: MouseEventType) -> Option<ReinjectMouseSpec> {
    match trigger {
        MouseEventType::RightDown => Some(ReinjectMouseSpec {
            down_event: MouseEventType::RightDown,
            up_event: MouseEventType::RightUp,
            extra_info: SELF_REINJECT_MOUSE_EXTRA_INFO,
            label_zh: "右键",
        }),
        MouseEventType::MiddleDown => Some(ReinjectMouseSpec {
            down_event: MouseEventType::MiddleDown,
            up_event: MouseEventType::MiddleUp,
            extra_info: SELF_REINJECT_MOUSE_EXTRA_INFO,
            label_zh: "中键",
        }),
        MouseEventType::X1Down => Some(ReinjectMouseSpec {
            down_event: MouseEventType::X1Down,
            up_event: MouseEventType::X1Up,
            extra_info: SELF_REINJECT_MOUSE_EXTRA_INFO,
            label_zh: "侧键1",
        }),
        MouseEventType::X2Down => Some(ReinjectMouseSpec {
            down_event: MouseEventType::X2Down,
            up_event: MouseEventType::X2Up,
            extra_info: SELF_REINJECT_MOUSE_EXTRA_INFO,
            label_zh: "侧键2",
        }),
        _ => None,
    }
}

/// 特殊系统目标（任务栏/桌面）0ms 直通状态快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpecialTargetBypassState {
    pub right: bool,
    pub middle: bool,
    pub all: bool,
}

impl SpecialTargetBypassState {
    #[inline]
    pub const fn encoded(self) -> u8 {
        (if self.right { 1 } else { 0 })
            | (if self.middle { 2 } else { 0 })
            | (if self.all { 4 } else { 0 })
    }
}

/// 将任意 UTF-8 标识清洗为单行纯 ASCII 诊断片段（零 Emoji、零控制字符）。
pub fn sanitize_ascii_diag_token(raw: &str, max_len: usize) -> String {
    if raw.is_empty() {
        return "none".to_string();
    }
    let mut out = String::with_capacity(raw.len().min(max_len));
    for b in raw.bytes() {
        if out.len() >= max_len {
            break;
        }
        if (0x21..=0x7E).contains(&b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('_');
        } else {
            out.push('?');
        }
    }
    if out.is_empty() {
        "none".to_string()
    } else {
        out
    }
}
