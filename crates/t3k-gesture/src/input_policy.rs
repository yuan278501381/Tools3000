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
            | "Tools3000_PinContextMenuRoot"
            | "Tools3000_PinContextMenuSub"
            | "Tools3000_PinGroupBarOverlay"
            | "Tools3000_PinGroupInlineEditPopup"
            | "Tools3000_OcrResult"
            | "Tools3000_OcrResultWindow"
            | "Tools3000_QuickTranslatePopup"
            | "Tools3000_DialogRibbon"
            | "Tools3000_DialogRibbonOverlay"
            | "Tools3000_ScreenAnnotatorCanvas"
            | "Tools3000_ScreenAnnotatorToolbar"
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
