//! `scroll_overlay/auto_scroll` — 长截图闭环自动滚动、热区避让、横向 `Shift+Wheel` 双通道、
//! 运动沉降帧探测、超调回滚保护、懒加载二次采样与 1D 容错重锚/视口雷达薄适配层。
//!
//! 严格对齐 `main:src/capture/{ScrollCapture.cpp,ScrollCapturePan.cpp,ScrollStitchGuards.h}`，
//! 在不越界修改 `t3k-capture-scroll` 的前提下补齐 `last_frame` 撤回恢复、手动向上回滚零误报、
//! 容错重锚状态机、`revision` 脏标缓存与实时视口雷达。

use std::collections::VecDeque;
use std::mem::size_of;
use std::time::Duration;

use t3k_capture_scroll::{
    MIN_SHORT_DUP_SEGMENT_ROWS, ManualResyncDecision, ManualResyncGuard, ManualResyncPolicy,
    STATIC_LEFT_MIN_COLS, STATIC_RIGHT_MIN_COLS, ScrollFrameTransition, SidebarSuppressionConfig,
    analyze_frame_transition, compute_absdiff_stats, compute_content_horiz_roi,
    compute_frame_texture_std, compute_row_activity, detect_static_horizontal_margins,
    evaluate_overlap_at_delta, is_duplicate_segment_in_tail, sample_dominant_region_color,
    suppress_sidebars_in_patch, verify_and_clamp_sticky_bottom_trim,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromRect,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowThreadProcessId, SetCursorPos, WindowFromPoint,
};

use crate::native_win::{crop_image_buf, query_primary_work_area};

use super::{ScrollSpeedPreset, TAG_SCROLL_CAPTURE_WHEEL};

pub const WHEEL_DELTA_UNIT: i32 = 120;
const RADAR_EDGE_FLASH_DURATION_MS: u64 = 650;
const MANUAL_MIN_SCROLL_DELTA_PX: i32 = 2;
const MOTION_SETTLE_MAD_THRESHOLD: f64 = 1.25;

/// 查询捕获选区所在真实显示器的工作区（全链路替代硬编码主屏 `query_primary_work_area()`）。
pub fn query_work_area_for_rect(rect: RectI) -> RectI {
    if cfg!(test) {
        return query_primary_work_area();
    }
    let wr = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right.max(rect.left + 1),
        bottom: rect.bottom.max(rect.top + 1),
    };
    unsafe {
        let mon = MonitorFromRect(&wr, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool()
            && mi.rcWork.right > mi.rcWork.left
            && mi.rcWork.bottom > mi.rcWork.top
        {
            return RectI::new(
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            );
        }
    }
    query_primary_work_area()
}

/// 查询屏幕坐标所在真实显示器的工作区。
pub fn query_work_area_for_point(pt: (i32, i32)) -> RectI {
    if cfg!(test) {
        return query_primary_work_area();
    }
    unsafe {
        let mon = MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool()
            && mi.rcWork.right > mi.rcWork.left
            && mi.rcWork.bottom > mi.rcWork.top
        {
            return RectI::new(
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            );
        }
    }
    query_primary_work_area()
}

/// 悬浮控制台、Dock、Popover 与 Loupe 的 UI 热区快照（用于自动滚动避让光标与滚轮防打空）。
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollUiHotZones {
    pub control_bar: RectI,
    pub dock: RectI,
    pub dock_visible: bool,
    pub popover: Option<RectI>,
    pub loupe: Option<RectI>,
    pub dpi_scale: f32,
}

fn rect_contains_padded(r: RectI, pt: (i32, i32), pad: i32) -> bool {
    r.width() > 0
        && r.height() > 0
        && pt.0 >= r.left - pad
        && pt.0 <= r.right + pad
        && pt.1 >= r.top - pad
        && pt.1 <= r.bottom + pad
}

/// 判断屏幕坐标是否落在控制栏 / Dock / Popover / Loupe 热区内（1:1 对齐 `main:ScrollCaptureOverlay::isPointInControlZone`）。
pub fn is_point_in_ui_hot_zone(zones: &ScrollUiHotZones, pt: (i32, i32)) -> bool {
    let s = zones.dpi_scale.max(1.0);
    let ctrl_pad = (24.0 * s).round() as i32;
    if rect_contains_padded(zones.control_bar, pt, ctrl_pad) {
        return true;
    }
    let dock_pad = (14.0 * s).round() as i32;
    if zones.dock_visible && rect_contains_padded(zones.dock, pt, dock_pad) {
        return true;
    }
    let small_pad = (8.0 * s).round() as i32;
    if let Some(pop) = zones.popover
        && rect_contains_padded(pop, pt, small_pad)
    {
        return true;
    }
    if let Some(lp) = zones.loupe
        && rect_contains_padded(lp, pt, small_pad)
    {
        return true;
    }
    false
}

/// 判断点是否严格位于捕获框内部安全区（含边沿内缩）。
pub fn is_point_inside_capture_rect(pt: (i32, i32), capture_rect: RectI) -> bool {
    let cap_w = capture_rect.width().max(1);
    let cap_h = capture_rect.height().max(1);
    let inset = 12.min(cap_w.min(cap_h) / 6);
    pt.0 >= capture_rect.left + inset
        && pt.0 <= capture_rect.right - inset
        && pt.1 >= capture_rect.top + inset
        && pt.1 <= capture_rect.bottom - inset
}

/// 检查屏幕坐标是否命中本进程（`Tools3000_Overlay.exe`）的非穿透浮窗（含快捷键提示条/控制栏/Dock/Popover）。
fn is_point_on_own_process_window(pt: (i32, i32)) -> bool {
    if cfg!(test) {
        return false;
    }
    unsafe {
        let hwnd = WindowFromPoint(POINT { x: pt.0, y: pt.1 });
        if hwnd.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid != 0 && pid == GetCurrentProcessId()
    }
}

/// 在捕获框内部挑选避开全部 UI 热区与本进程非穿透浮窗的安全落点，供自动滚动启动/恢复时安全移入光标。
pub fn compute_safe_cursor_point(capture_rect: RectI, zones: &ScrollUiHotZones) -> (i32, i32) {
    let cap_w = capture_rect.width().max(1);
    let cap_h = capture_rect.height().max(1);
    let inset = 12.min(cap_w.min(cap_h) / 6);
    let clamp_x = |x: i32| x.clamp(capture_rect.left + inset, (capture_rect.right - inset).max(capture_rect.left));
    let clamp_y = |y: i32| y.clamp(capture_rect.top + inset, (capture_rect.bottom - inset).max(capture_rect.top));

    let candidates = [
        (clamp_x((capture_rect.left + capture_rect.right) / 2), clamp_y(capture_rect.top + (cap_h * 42) / 100)),
        (clamp_x(capture_rect.left + (cap_w * 35) / 100), clamp_y(capture_rect.top + (cap_h * 35) / 100)),
        (clamp_x(capture_rect.left + (cap_w * 65) / 100), clamp_y(capture_rect.top + (cap_h * 62) / 100)),
        (clamp_x(capture_rect.left + (cap_w * 25) / 100), clamp_y(capture_rect.top + (cap_h * 70) / 100)),
        (clamp_x(capture_rect.left + (cap_w * 75) / 100), clamp_y(capture_rect.top + (cap_h * 25) / 100)),
        (clamp_x((capture_rect.left + capture_rect.right) / 2), clamp_y(capture_rect.top + (cap_h * 60) / 100)),
    ];
    for pt in candidates {
        if !is_point_in_ui_hot_zone(zones, pt) && !is_point_on_own_process_window(pt) {
            return pt;
        }
    }
    for pt in candidates {
        if !is_point_in_ui_hot_zone(zones, pt) {
            return pt;
        }
    }
    candidates[0]
}

/// 自动滚动发轮前的光标定位裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorPrepareOutcome {
    /// 光标已在目标选区安全位置，可立即发滚轮。
    Ready,
    /// 已通过 `SetCursorPos` 将光标移入安全区，须非阻塞等待约 45ms 让 Windows 切换窗口滚轮路由后再发滚轮。
    MovedNeedsSettle,
    /// 用户主动将光标停留在控制栏/Dock 热区上，本步温和让步绝不打空计为假触底。
    BlockedByUiHotZone,
}

/// 发送自动滚动前校验光标位置：
/// - 若 `nudge_into_rect` 为 true 且光标在捕获框外或落入 UI 热区/本进程浮窗，自动移至捕获框内部安全区并要求短暂沉降；
/// - 若光标当前悬停在控制栏/Dock/Popover/Loupe 热区内（且非刚启动强制入区），返回 `BlockedByUiHotZone` 让步防打空假触底。
pub fn prepare_cursor_for_auto_scroll(
    capture_rect: RectI,
    zones: &ScrollUiHotZones,
    nudge_into_rect: &mut bool,
) -> CursorPrepareOutcome {
    if cfg!(test) {
        *nudge_into_rect = false;
        return CursorPrepareOutcome::Ready;
    }
    let mut cur = POINT::default();
    if unsafe { GetCursorPos(&mut cur).is_err() } {
        return CursorPrepareOutcome::Ready;
    }
    let pt = (cur.x, cur.y);
    let inside = is_point_inside_capture_rect(pt, capture_rect);
    let in_hot = is_point_in_ui_hot_zone(zones, pt);
    let on_own = is_point_on_own_process_window(pt);
    if *nudge_into_rect {
        *nudge_into_rect = false;
        if !inside || in_hot || on_own {
            let safe = compute_safe_cursor_point(capture_rect, zones);
            unsafe {
                let _ = SetCursorPos(safe.0, safe.1);
            }
            return if is_point_in_ui_hot_zone(zones, safe) {
                CursorPrepareOutcome::BlockedByUiHotZone
            } else {
                CursorPrepareOutcome::MovedNeedsSettle
            };
        }
    } else if in_hot {
        // 用户主动将光标移入悬浮控制栏/Dock 上方操作按钮 -> 让步本步自动滚动，绝不打空计为触底！
        return CursorPrepareOutcome::BlockedByUiHotZone;
    } else if !inside || on_own {
        // 自动滚动中若光标仍在选区外或落在自身提示窗上，先入区等待路由生效再发滚轮
        let safe = compute_safe_cursor_point(capture_rect, zones);
        unsafe {
            let _ = SetCursorPos(safe.0, safe.1);
        }
        return if is_point_in_ui_hot_zone(zones, safe) {
            CursorPrepareOutcome::BlockedByUiHotZone
        } else {
            CursorPrepareOutcome::MovedNeedsSettle
        };
    }
    CursorPrepareOutcome::Ready
}

/// 发送垂直滚轮亚刻度单位（正=向上，负=向下；`120` = 1 格）。
pub fn send_vertical_wheel_units(signed_units: i32) -> bool {
    if cfg!(test) {
        return true;
    }
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: signed_units as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) == 1 }
}

/// 横向自动滚动通道 1：标准 `MOUSEEVENTF_HWHEEL`。
pub fn send_horizontal_wheel_units(signed_units: i32) -> bool {
    if cfg!(test) {
        return true;
    }
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: signed_units as u32,
                dwFlags: MOUSEEVENTF_HWHEEL,
                time: 0,
                dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) == 1 }
}

/// 横向自动滚动通道 2：`Shift + WM_MOUSEWHEEL` 降级输入（兼容浏览器/IDE/Electron 不响应 `HWHEEL` 场景）。
pub fn send_shift_wheel_horizontal_right(wheel_units: i32) -> bool {
    if cfg!(test) {
        return true;
    }
    let shift_already_down = unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };

    struct ShiftReleaseGuard {
        need_release: bool,
    }
    impl Drop for ShiftReleaseGuard {
        fn drop(&mut self) {
            if !self.need_release {
                return;
            }
            let up = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_SHIFT,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
                    },
                },
            };
            unsafe {
                let _ = SendInput(&[up], size_of::<INPUT>() as i32);
            }
        }
    }

    let mut guard = ShiftReleaseGuard {
        need_release: !shift_already_down,
    };

    if !shift_already_down {
        let down = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_SHIFT,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
                },
            },
        };
        let sent = unsafe { SendInput(&[down], size_of::<INPUT>() as i32) };
        if sent != 1 {
            guard.need_release = false;
            return false;
        }
        std::thread::sleep(Duration::from_millis(12));
    }

    let delta = -(wheel_units.abs());
    let wheel = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
            },
        },
    };
    let ok = unsafe { SendInput(&[wheel], size_of::<INPUT>() as i32) == 1 };
    if !shift_already_down {
        std::thread::sleep(Duration::from_millis(12));
    }
    ok
}

/// 横向自动滚动双通道控制器（通道 1 `HWHEEL` 优先，前 2 步无位移自动降级至通道 2 `Shift+Wheel`）。
#[derive(Debug, Clone, Copy, Default)]
pub struct HorizontalChannelController {
    pub use_shift_wheel_fallback: bool,
    pub channel1_ever_moved: bool,
    pub unchanged_steps: u32,
}

impl HorizontalChannelController {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn on_moved(&mut self) {
        if !self.use_shift_wheel_fallback {
            self.channel1_ever_moved = true;
        }
        self.unchanged_steps = 0;
    }

    /// 报告本步横向自动滚动未检测到位移：
    /// - 返回 `true` 表示连续 3 步触底停滞，应转 `HoldAtBottom`；
    /// - 若刚从通道 1 降级到通道 2，会重置 `unchanged_steps = 0` 并返回 `false` 继续采样。
    pub fn on_unchanged(&mut self) -> bool {
        self.unchanged_steps = self.unchanged_steps.saturating_add(1);
        if !self.use_shift_wheel_fallback && !self.channel1_ever_moved && self.unchanged_steps >= 2 {
            self.use_shift_wheel_fallback = true;
            self.unchanged_steps = 0;
            return false;
        }
        self.unchanged_steps >= 3
    }

    pub fn send_step(&self, wheel_units: i32) -> bool {
        if self.use_shift_wheel_fallback {
            send_shift_wheel_horizontal_right(wheel_units)
        } else {
            send_horizontal_wheel_units(wheel_units.abs())
        }
    }
}

/// 自动滚动速度档位参数（1:1 对齐 `main:ScrollCapture::speedProfileFor`）。
#[derive(Debug, Clone, Copy)]
pub struct ScrollSpeedProfile {
    pub delay_ms: u64,
    pub settle_step_ms: u64,
    pub max_settle_steps: u8,
    pub target_delta_frac: f64,
    pub max_wheel_notches: i32,
}

pub const fn speed_profile_for(preset: ScrollSpeedPreset) -> ScrollSpeedProfile {
    match preset {
        ScrollSpeedPreset::Slow => ScrollSpeedProfile {
            delay_ms: 340,
            settle_step_ms: 48,
            max_settle_steps: 5,
            target_delta_frac: 0.30,
            max_wheel_notches: 3,
        },
        ScrollSpeedPreset::Normal => ScrollSpeedProfile {
            delay_ms: 240,
            settle_step_ms: 38,
            max_settle_steps: 4,
            target_delta_frac: 0.38,
            max_wheel_notches: 5,
        },
        ScrollSpeedPreset::Fast => ScrollSpeedProfile {
            delay_ms: 145,
            settle_step_ms: 28,
            max_settle_steps: 3,
            target_delta_frac: 0.48,
            max_wheel_notches: 7,
        },
    }
}

/// 自动滚动双轨恢复策略（1:1 对齐 `main:ScrollStitchGuards.h:860-942`）。
#[derive(Debug, Clone, Copy)]
pub struct AutoScrollRecoveryPolicy {
    pub required_stagnant_probes: u32,
    pub lazy_load_probe_index: u32,
    pub lazy_load_wait_ms: u64,
    pub max_overshoot_backtracks: u32,
    pub max_overshoot_rounds: u32,
    pub overshoot_step_scale: f64,
}

impl AutoScrollRecoveryPolicy {
    pub const fn production() -> Self {
        Self {
            required_stagnant_probes: 3,
            lazy_load_probe_index: 2,
            lazy_load_wait_ms: 260,
            max_overshoot_backtracks: 3,
            max_overshoot_rounds: 3,
            overshoot_step_scale: 0.45,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoScrollNonMatchAction {
    Continue,
    WaitLazyLoadAndRecheck,
    StopAtBottom,
    HoldForManualOvershoot,
}

/// 分离「真正触底静止/懒加载」与「超调失配恢复」双轨状态机。
#[derive(Debug, Clone, Copy)]
pub struct AutoScrollRecoverySm {
    policy: AutoScrollRecoveryPolicy,
    stagnant_probes: u32,
    overshoot_failures: u32,
}

impl Default for AutoScrollRecoverySm {
    fn default() -> Self {
        Self::new(AutoScrollRecoveryPolicy::production())
    }
}

impl AutoScrollRecoverySm {
    pub const fn new(policy: AutoScrollRecoveryPolicy) -> Self {
        Self {
            policy,
            stagnant_probes: 0,
            overshoot_failures: 0,
        }
    }

    pub fn reset(&mut self) {
        self.stagnant_probes = 0;
        self.overshoot_failures = 0;
    }

    pub fn on_forward_success(&mut self) {
        self.stagnant_probes = 0;
        self.overshoot_failures = 0;
    }

    pub fn on_unchanged_or_rebound(&mut self, is_strictly_unchanged: bool) -> AutoScrollNonMatchAction {
        self.overshoot_failures = 0;
        self.stagnant_probes = self.stagnant_probes.saturating_add(1);
        if is_strictly_unchanged
            && self.policy.lazy_load_probe_index > 0
            && self.stagnant_probes == self.policy.lazy_load_probe_index
        {
            return AutoScrollNonMatchAction::WaitLazyLoadAndRecheck;
        }
        if self.stagnant_probes >= self.policy.required_stagnant_probes {
            return AutoScrollNonMatchAction::StopAtBottom;
        }
        AutoScrollNonMatchAction::Continue
    }

    pub fn on_overshoot_mismatch(
        &mut self,
        wheel_units: &mut i32,
        min_wheel_units: i32,
    ) -> AutoScrollNonMatchAction {
        self.stagnant_probes = 0;
        self.overshoot_failures = self.overshoot_failures.saturating_add(1);
        *wheel_units = (((*wheel_units) as f64) * self.policy.overshoot_step_scale)
            .round()
            .max(min_wheel_units as f64) as i32;
        if self.overshoot_failures >= self.policy.max_overshoot_rounds {
            return AutoScrollNonMatchAction::HoldForManualOvershoot;
        }
        AutoScrollNonMatchAction::Continue
    }

    pub const fn policy(&self) -> AutoScrollRecoveryPolicy {
        self.policy
    }

    pub const fn stagnant_probes(&self) -> u32 {
        self.stagnant_probes
    }

    pub const fn overshoot_failures(&self) -> u32 {
        self.overshoot_failures
    }
}

/// 非阻塞自动滚动步进子状态（运行在 25ms UI 定时帧内，零阻塞睡眠）。
#[derive(Debug, Clone, Default)]
pub enum AutoScrollStepPhase {
    #[default]
    ReadyToScroll,
    /// `SetCursorPos` 将光标移入目标区后短暂非阻塞等待（~45ms），确保 Windows 完成窗口滚轮路由切换。
    WaitingCursorSettle {
        ready_at_ms: u64,
    },
    WaitingScrollDelay {
        ready_at_ms: u64,
    },
    SettlingMotion {
        prev_sample: ImageBuf,
        step: u8,
        next_check_ms: u64,
        from_lazy_load: bool,
        backtrack_attempt: u32,
    },
    WaitingLazyLoad {
        ready_at_ms: u64,
    },
    WaitingBacktrack {
        ready_at_ms: u64,
        attempt: u32,
    },
}

/// 自动滚动引擎完整运行时状态（含闭环步长、亚刻度、超调回滚与双通道横向滚动）。
#[derive(Debug, Clone)]
pub struct AutoScrollRuntime {
    pub wheel_units: i32,
    pub allow_sub_detent: bool,
    pub need_cursor_nudge: bool,
    pub recovery_sm: AutoScrollRecoverySm,
    pub horiz_channel: HorizontalChannelController,
    pub phase: AutoScrollStepPhase,
}

impl Default for AutoScrollRuntime {
    fn default() -> Self {
        Self::for_capture_height(600)
    }
}

impl AutoScrollRuntime {
    pub fn for_capture_height(cap_h: i32) -> Self {
        // 保守起手步长，杜绝高 DPI 首步猛滚 3 格直接超调失配；首帧匹配成功后由闭环比例自适应加速
        let wheel_units = if cap_h < 280 {
            90
        } else if cap_h < 520 {
            WHEEL_DELTA_UNIT
        } else if cap_h < 900 {
            180
        } else {
            WHEEL_DELTA_UNIT * 2
        };
        Self {
            wheel_units,
            allow_sub_detent: true,
            need_cursor_nudge: true,
            recovery_sm: AutoScrollRecoverySm::default(),
            horiz_channel: HorizontalChannelController::default(),
            phase: AutoScrollStepPhase::ReadyToScroll,
        }
    }

    pub fn reset_for_resume(&mut self, cap_h: i32) {
        let base = Self::for_capture_height(cap_h);
        self.wheel_units = self.wheel_units.clamp(54, WHEEL_DELTA_UNIT * 5);
        if self.wheel_units <= 0 {
            self.wheel_units = base.wheel_units;
        }
        self.need_cursor_nudge = true;
        self.recovery_sm.reset();
        self.horiz_channel.reset();
        self.phase = AutoScrollStepPhase::ReadyToScroll;
    }

    pub fn adapt_wheel_units_after_forward_match(
        &mut self,
        scroll_delta: i32,
        dyn_h: i32,
        preset: ScrollSpeedPreset,
    ) {
        let sp = speed_profile_for(preset);
        let eff_dyn_h = dyn_h.max(80) as f64;
        let target_delta = eff_dyn_h * sp.target_delta_frac;
        let ratio = (target_delta / (scroll_delta.max(8) as f64)).clamp(0.55, 1.55);
        if scroll_delta > ((eff_dyn_h * 0.52) as i32) || scroll_delta < ((eff_dyn_h * 0.24) as i32) {
            let min_units = if self.allow_sub_detent { 54 } else { WHEEL_DELTA_UNIT };
            let max_units = WHEEL_DELTA_UNIT * sp.max_wheel_notches;
            let blended = (self.wheel_units as f64) * (0.35 + 0.65 * ratio);
            self.wheel_units = (blended.round() as i32).clamp(min_units, max_units);
            if !self.allow_sub_detent {
                self.wheel_units =
                    ((self.wheel_units + WHEEL_DELTA_UNIT / 2) / WHEEL_DELTA_UNIT).max(1)
                        * WHEEL_DELTA_UNIT;
            }
        }
    }
}

/// 比较两帧内容主 ROI 区域的像素平均绝对差（用于运动沉降门禁）。
pub fn compute_content_roi_mad(a: &ImageBuf, b: &ImageBuf) -> f64 {
    if a.width() != b.width() || a.height() != b.height() || a.width() == 0 || a.height() == 0 {
        return 999.0;
    }
    let (roi_x, roi_w) = compute_content_horiz_roi(a.width());
    let rect = RectI::from_xywh(roi_x as i32, 0, roi_w as i32, a.height() as i32);
    let (Some(ca), Some(cb)) = (crop_image_buf(a, rect), crop_image_buf(b, rect)) else {
        return 999.0;
    };
    compute_absdiff_stats(&ca, &cb).mean_abs_diff
}

/// 判断画面是否已在两帧之间运动沉降停稳。
pub fn is_motion_settled(prev_sample: &ImageBuf, curr_sample: &ImageBuf) -> bool {
    compute_content_roi_mad(prev_sample, curr_sample) < MOTION_SETTLE_MAD_THRESHOLD
}

/// 实时视口雷达快照（驱动 Dock 迷你地图高亮视口框与反向扩展脉冲）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollViewportRadar {
    pub canvas_w: i32,
    pub canvas_h: i32,
    pub view_x: i32,
    pub view_y: i32,
    pub view_w: i32,
    pub view_h: i32,
    pub valid: bool,
    pub extended_edge_flash: bool,
    pub edge_flash_until_ms: u64,
}

impl ScrollViewportRadar {
    pub fn is_edge_flash_active(&self, now_ms: u64) -> bool {
        self.extended_edge_flash && now_ms < self.edge_flash_until_ms
    }
}

#[derive(Debug, Clone)]
struct StitchSegmentRecord {
    /// 本段实际拼入像素（BGR8 tight）。
    segment: ImageBuf,
    /// 拼接本段时的完整原始帧（用于撤回后精确恢复 `last_frame`）。
    full_frame: ImageBuf,
    /// 拼接本段前从相邻旧段剥离的固定页眉/页脚备份（撤回时无损还原）。
    trimmed_adjacent_backup: Option<ImageBuf>,
    /// 本段推入前上一帧的完整画面（用于精确恢复 `last_frame`）。
    prev_full_frame: Option<ImageBuf>,
    /// 本段推入前的世界坐标与视口游标快照（用于撤回时精确还原双向状态）。
    prev_world_min_y: i32,
    prev_world_max_y: i32,
    prev_view_top_y: i32,
    /// 是否为向上越顶前置段（`true` = 头部前插，`false` = 尾部追加）。
    is_prepend: bool,
}

/// 1D 纵向拼接薄封装结果。
#[derive(Debug, Clone)]
pub struct VerticalPushOutcome {
    pub stitched_changed: bool,
    pub transition: ScrollFrameTransition,
    pub overlap_lost_warning: bool,
    pub resync_recovered: bool,
    pub backward_silent: bool,
    /// 若本次上滚越顶触发反向扩图，记录顶部新增像素行数（供外层同步平移无损裁切标尺）。
    pub prepended_rows: usize,
}

/// 1D 纵向长截图拼接会话（1:1 对齐 `main:src/capture/{ScrollCapture.cpp,ScrollCapturePan.cpp,ScrollStitchGuards.h}`）：
/// - 加固 2：固定底栏 `trimPrevRows` 双帧原地静止实证锁 + 会话级防光标闪烁延续；
/// - 加固 3：`24..=55px` 短段与 `>= 56px` 长段紧邻尾部防重（100% 豁免周期重复表格）；
/// - 固定左右侧边栏检测 + 保留 1~2px 竖分隔线 + 首帧 10px 柔顺过渡无痕抑制；
/// - 双向世界坐标追踪：画布内回看零重复零告警，上滚越顶无损 `prepend_frame` 反向扩图；
/// - 精准撤回：按操作栈恢复 `last_frame`、被裁固定页眉/页脚与世界坐标。
#[derive(Debug, Clone)]
pub struct VerticalStitchSession {
    width: u32,
    records: VecDeque<StitchSegmentRecord>,
    undo_stack: Vec<bool>,
    last_frame: Option<ImageBuf>,
    total_rows: usize,
    known_sticky_top: usize,
    known_sticky_top_hits: i32,
    known_sticky_bottom: usize,
    known_sticky_bottom_hits: i32,
    known_sticky_left_cols: usize,
    known_sticky_left_divider: usize,
    known_sticky_left_hits: i32,
    sticky_left_bg: Option<[u8; 3]>,
    known_sticky_right_cols: usize,
    known_sticky_right_divider: usize,
    known_sticky_right_hits: i32,
    sticky_right_bg: Option<[u8; 3]>,
    first_downward_sidebar_blended: bool,
    first_upward_sidebar_blended: bool,
    first_frame_bottom_row: Option<Vec<u8>>,
    first_frame_top_row: Option<Vec<u8>>,
    world_min_y: i32,
    world_max_y: i32,
    resync_policy: ManualResyncPolicy,
    resync_guard: ManualResyncGuard,
    resync_active: bool,
    resync_chain: Vec<ImageBuf>,
    current_view_y: i32,
    current_view_h: i32,
    revision: u64,
    radar: ScrollViewportRadar,
}

impl Default for VerticalStitchSession {
    fn default() -> Self {
        Self::new()
    }
}

impl VerticalStitchSession {
    pub fn new() -> Self {
        let policy = ManualResyncPolicy::production();
        Self {
            width: 0,
            records: VecDeque::new(),
            undo_stack: Vec::new(),
            last_frame: None,
            total_rows: 0,
            known_sticky_top: 0,
            known_sticky_top_hits: 0,
            known_sticky_bottom: 0,
            known_sticky_bottom_hits: 0,
            known_sticky_left_cols: 0,
            known_sticky_left_divider: 0,
            known_sticky_left_hits: 0,
            sticky_left_bg: None,
            known_sticky_right_cols: 0,
            known_sticky_right_divider: 0,
            known_sticky_right_hits: 0,
            sticky_right_bg: None,
            first_downward_sidebar_blended: false,
            first_upward_sidebar_blended: false,
            first_frame_bottom_row: None,
            first_frame_top_row: None,
            world_min_y: 0,
            world_max_y: 0,
            resync_policy: policy,
            resync_guard: ManualResyncGuard::new(policy),
            resync_active: false,
            resync_chain: Vec::new(),
            current_view_y: 0,
            current_view_h: 0,
            revision: 0,
            radar: ScrollViewportRadar::default(),
        }
    }

    #[cfg(test)]
    pub fn with_resync_policy(policy: ManualResyncPolicy) -> Self {
        Self {
            resync_policy: policy,
            resync_guard: ManualResyncGuard::new(policy),
            ..Self::new()
        }
    }

    pub fn reset(&mut self) {
        self.width = 0;
        self.records.clear();
        self.undo_stack.clear();
        self.last_frame = None;
        self.total_rows = 0;
        self.known_sticky_top = 0;
        self.known_sticky_top_hits = 0;
        self.known_sticky_bottom = 0;
        self.known_sticky_bottom_hits = 0;
        self.known_sticky_left_cols = 0;
        self.known_sticky_left_divider = 0;
        self.known_sticky_left_hits = 0;
        self.sticky_left_bg = None;
        self.known_sticky_right_cols = 0;
        self.known_sticky_right_divider = 0;
        self.known_sticky_right_hits = 0;
        self.sticky_right_bg = None;
        self.first_downward_sidebar_blended = false;
        self.first_upward_sidebar_blended = false;
        self.first_frame_bottom_row = None;
        self.first_frame_top_row = None;
        self.world_min_y = 0;
        self.world_max_y = 0;
        self.resync_guard.reset();
        self.resync_active = false;
        self.resync_chain.clear();
        self.current_view_y = 0;
        self.current_view_h = 0;
        self.revision = self.revision.wrapping_add(1);
        self.radar = ScrollViewportRadar::default();
    }

    pub fn segment_count(&self) -> usize {
        self.records.len()
    }

    pub fn total_rows(&self) -> usize {
        self.total_rows
    }

    pub fn sticky_top_rows(&self) -> usize {
        self.known_sticky_top
    }

    pub fn sticky_bottom_rows(&self) -> usize {
        self.known_sticky_bottom
    }

    pub fn world_bounds_y(&self) -> (i32, i32) {
        (self.world_min_y, self.world_max_y)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn last_frame(&self) -> Option<&ImageBuf> {
        self.last_frame
            .as_ref()
            .or_else(|| self.records.back().map(|r| &r.full_frame))
    }

    pub fn resync_active(&self) -> bool {
        self.resync_active
    }

    pub fn viewport_radar(&self, now_ms: u64) -> ScrollViewportRadar {
        let mut r = self.radar;
        if r.extended_edge_flash && now_ms >= r.edge_flash_until_ms {
            r.extended_edge_flash = false;
        }
        r
    }

    pub fn reset_resync(&mut self) {
        self.resync_guard.reset();
        self.resync_active = false;
        self.resync_chain.clear();
    }

    fn update_radar(&mut self, now_ms: u64, extended_flash: bool) {
        if self.width == 0 || self.total_rows == 0 || self.current_view_h <= 0 {
            self.radar = ScrollViewportRadar::default();
            return;
        }
        let max_y = (self.total_rows as i32 - self.current_view_h).max(0);
        let rel_y = (self.current_view_y - self.world_min_y).clamp(0, max_y);
        self.radar = ScrollViewportRadar {
            canvas_w: self.width as i32,
            canvas_h: self.total_rows as i32,
            view_x: 0,
            view_y: rel_y,
            view_w: self.width as i32,
            view_h: self.current_view_h.min(self.total_rows as i32),
            valid: true,
            extended_edge_flash: extended_flash
                || (self.radar.extended_edge_flash && now_ms < self.radar.edge_flash_until_ms),
            edge_flash_until_ms: if extended_flash {
                now_ms + RADAR_EDGE_FLASH_DURATION_MS
            } else {
                self.radar.edge_flash_until_ms
            },
        };
    }

    fn update_static_sidebars(
        &mut self,
        prev: &ImageBuf,
        curr: &ImageBuf,
        tr: &ScrollFrameTransition,
    ) {
        let hm = detect_static_horizontal_margins(
            prev,
            curr,
            tr.sticky_top_rows.max(0) as usize,
            tr.sticky_bottom_rows.max(0) as usize,
        );
        let ref_h = prev.height().min(curr.height()) as i32;
        let dyn_top = tr.sticky_top_rows.clamp(0, ref_h);
        let dyn_bottom = (ref_h - tr.sticky_bottom_rows.max(0)).clamp(dyn_top, ref_h);
        let dyn_h = (dyn_bottom - dyn_top).max(1);

        if hm.left_cols >= STATIC_LEFT_MIN_COLS {
            if self.known_sticky_left_cols == 0 {
                self.known_sticky_left_cols = hm.left_cols;
                self.known_sticky_left_divider = hm.left_divider_cols;
                self.known_sticky_left_hits = if hm.left_has_strong_evidence { 2 } else { 1 };
            } else if self.known_sticky_left_cols.abs_diff(hm.left_cols) <= 4 {
                self.known_sticky_left_cols = (self.known_sticky_left_cols + hm.left_cols) / 2;
                self.known_sticky_left_divider =
                    self.known_sticky_left_divider.max(hm.left_divider_cols);
                self.known_sticky_left_hits += 1;
            }
            if self.known_sticky_left_hits >= 2 && self.sticky_left_bg.is_none() {
                let fill_w = self
                    .known_sticky_left_cols
                    .saturating_sub(self.known_sticky_left_divider.min(2))
                    .max(1) as i32;
                self.sticky_left_bg = sample_dominant_region_color(
                    prev,
                    RectI::from_xywh(0, dyn_top, fill_w, dyn_h),
                );
            }
        }

        if hm.right_cols >= STATIC_RIGHT_MIN_COLS {
            if self.known_sticky_right_cols == 0 {
                self.known_sticky_right_cols = hm.right_cols;
                self.known_sticky_right_divider = hm.right_divider_cols;
                self.known_sticky_right_hits = if hm.right_has_strong_evidence { 2 } else { 1 };
            } else if self.known_sticky_right_cols.abs_diff(hm.right_cols) <= 4 {
                self.known_sticky_right_cols = (self.known_sticky_right_cols + hm.right_cols) / 2;
                self.known_sticky_right_divider =
                    self.known_sticky_right_divider.max(hm.right_divider_cols);
                self.known_sticky_right_hits += 1;
            }
            if self.known_sticky_right_hits >= 2 && self.sticky_right_bg.is_none() {
                let keep_div = self.known_sticky_right_divider.min(2);
                let cols = prev.width() as i32;
                let start_x = (cols - self.known_sticky_right_cols as i32 + keep_div as i32)
                    .clamp(0, (cols - 1).max(0));
                let fill_w = (cols - start_x).max(1);
                self.sticky_right_bg = sample_dominant_region_color(
                    prev,
                    RectI::from_xywh(start_x, dyn_top, fill_w, dyn_h),
                );
            }
        }
    }

    fn apply_sidebar_suppression(&mut self, segment: &mut ImageBuf, is_prepend: bool) {
        let cfg = SidebarSuppressionConfig {
            left_cols: if self.known_sticky_left_hits >= 2 {
                self.known_sticky_left_cols
            } else {
                0
            },
            left_divider_cols: self.known_sticky_left_divider,
            left_bg_bgr: self.sticky_left_bg,
            right_cols: if self.known_sticky_right_hits >= 2 {
                self.known_sticky_right_cols
            } else {
                0
            },
            right_divider_cols: self.known_sticky_right_divider,
            right_bg_bgr: self.sticky_right_bg,
        };
        if cfg.left_cols == 0 && cfg.right_cols == 0 {
            return;
        }
        let first_blend = if is_prepend {
            !self.first_upward_sidebar_blended
        } else {
            !self.first_downward_sidebar_blended
        };
        let top_row = if !is_prepend && first_blend {
            self.first_frame_bottom_row.as_deref()
        } else {
            None
        };
        let bot_row = if is_prepend && first_blend {
            self.first_frame_top_row.as_deref()
        } else {
            None
        };
        suppress_sidebars_in_patch(segment, &cfg, top_row, bot_row);
        if !is_prepend && first_blend {
            self.first_downward_sidebar_blended = true;
        }
        if is_prepend && first_blend {
            self.first_upward_sidebar_blended = true;
        }
    }

    fn extract_tail_window(&self, trim_prev_rows: usize, max_rows: usize) -> Option<ImageBuf> {
        let avail = self.total_rows.saturating_sub(trim_prev_rows);
        let want = avail.min(max_rows);
        if want == 0 || self.width == 0 {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(self.width, want as u32, PixelFormat::Bgr8)?;
        let mut skip_from_end = trim_prev_rows;
        let mut remaining_to_fill = want;
        for rec in self.records.iter().rev() {
            if remaining_to_fill == 0 {
                break;
            }
            let sh = rec.segment.height() as usize;
            if skip_from_end >= sh {
                skip_from_end -= sh;
                continue;
            }
            let usable_end = sh - skip_from_end;
            skip_from_end = 0;
            let take = usable_end.min(remaining_to_fill);
            let src_start = usable_end - take;
            let dst_start = remaining_to_fill - take;
            for r in 0..take {
                out.row_mut((dst_start + r) as u32)
                    .copy_from_slice(rec.segment.row((src_start + r) as u32));
            }
            remaining_to_fill -= take;
        }
        Some(out)
    }

    fn append_matched_bgr(
        &mut self,
        prev_frame: &ImageBuf,
        bgr: ImageBuf,
        tr: &ScrollFrameTransition,
        now_ms: u64,
        is_force_resync: bool,
    ) -> bool {
        let frame_h = bgr.height() as i32;
        if frame_h <= 0 {
            return false;
        }

        if !is_force_resync {
            self.update_static_sidebars(prev_frame, &bgr, tr);
        }

        let prev_world_min = self.world_min_y;
        let prev_world_max = self.world_max_y;
        let prev_view_top = self.current_view_y;

        // 双向世界坐标追踪：画布内向下回看仅同步视口雷达，零重复拼接
        let (effective_delta, new_view_top) = if is_force_resync {
            let eff = tr.scroll_delta.clamp(1, frame_h);
            (eff, self.world_max_y + eff - frame_h)
        } else {
            let nvt = self.current_view_y + tr.scroll_delta;
            let nvb = nvt + frame_h;
            if nvb <= self.world_max_y {
                self.current_view_y = nvt;
                self.current_view_h = frame_h;
                self.last_frame = Some(bgr);
                self.update_radar(now_ms, false);
                return false;
            }
            let eff = tr.scroll_delta.min(nvb - self.world_max_y);
            if eff <= 0 {
                self.current_view_y = nvt;
                self.last_frame = Some(bgr);
                self.update_radar(now_ms, false);
                return false;
            }
            (eff, nvt)
        };

        // 跟踪顶部固定页眉稳定性（供上滚越顶使用）
        if tr.sticky_top_rows >= 12 {
            let st = tr.sticky_top_rows as usize;
            if self.known_sticky_top > 0 && self.known_sticky_top.abs_diff(st) <= 10 {
                self.known_sticky_top = (self.known_sticky_top + st) / 2;
                self.known_sticky_top_hits += 1;
            } else if self.known_sticky_top_hits < 2 {
                self.known_sticky_top = st;
                self.known_sticky_top_hits = 1;
            }
        } else if tr.sticky_top_rows > 0 && self.known_sticky_top == 0 {
            self.known_sticky_top = tr.sticky_top_rows as usize;
        }

        // 加固 2：固定底栏双帧原地静止实证锁
        let mut candidate_bottom = tr.sticky_bottom_rows.max(0);
        if candidate_bottom < 24
            && self.known_sticky_bottom_hits >= 2
            && self.known_sticky_bottom >= 24
            && (candidate_bottom as usize) + 8 < self.known_sticky_bottom
        {
            candidate_bottom = (self.known_sticky_bottom as i32).min((frame_h * 45) / 100);
        }
        let effective_sticky_bottom = if candidate_bottom > 0 && !is_force_resync {
            verify_and_clamp_sticky_bottom_trim(
                prev_frame,
                &bgr,
                candidate_bottom,
                tr.scroll_delta,
                self.known_sticky_bottom_hits,
            )
            .verified_trim_rows
            .max(0) as usize
        } else if is_force_resync {
            candidate_bottom.max(0) as usize
        } else {
            0
        };
        if effective_sticky_bottom >= 24 {
            if self.known_sticky_bottom > 0
                && self.known_sticky_bottom.abs_diff(effective_sticky_bottom) <= 12
            {
                self.known_sticky_bottom =
                    (self.known_sticky_bottom + effective_sticky_bottom) / 2;
                self.known_sticky_bottom_hits += 1;
            } else if self.known_sticky_bottom_hits < 2 {
                self.known_sticky_bottom = effective_sticky_bottom;
                self.known_sticky_bottom_hits = 1;
            }
        } else if effective_sticky_bottom > 0 && self.known_sticky_bottom == 0 {
            self.known_sticky_bottom = effective_sticky_bottom;
        }

        let prev_rows = self
            .records
            .back()
            .map_or(0, |r| r.segment.height() as usize);
        let max_safe_trim = effective_sticky_bottom
            .min(prev_rows.saturating_sub(1))
            .min((frame_h - tr.sticky_top_rows.max(0) - effective_delta).max(0) as usize)
            .min((frame_h as usize).saturating_sub(1));

        let offset = if is_force_resync {
            (tr.lower_start_row.max(0) as usize).min(frame_h as usize)
        } else {
            ((frame_h as usize).saturating_sub(max_safe_trim + effective_delta as usize))
                .min(frame_h as usize)
        };
        let remaining = (frame_h as usize).saturating_sub(offset);
        if remaining == 0 {
            return false;
        }

        // 加固 3：24~55px 短段与 >=56px 长段紧邻尾部防重（100% 豁免周期重复表格）
        let dyn_rows = remaining.saturating_sub(max_safe_trim);
        if !is_force_resync
            && self.records.len() >= 2
            && (dyn_rows as i32) >= MIN_SHORT_DUP_SEGMENT_ROWS
            && offset + dyn_rows <= frame_h as usize
            && let Some(new_dyn) = crop_rows_bgr(&bgr, offset, dyn_rows)
            && let Some(tail_win) = self.extract_tail_window(max_safe_trim, 960)
            && is_duplicate_segment_in_tail(&tail_win, &new_dyn).0
        {
            return false;
        }

        if !self.first_downward_sidebar_blended && (prev_frame.height() as usize) > max_safe_trim {
            let y = (prev_frame.height() as usize) - 1 - max_safe_trim;
            self.first_frame_bottom_row = Some(prev_frame.row(y as u32).to_vec());
        }

        let mut trimmed_backup = None;
        if max_safe_trim > 0
            && let Some(prev_rec) = self.records.back_mut()
            && (prev_rec.segment.height() as usize) > max_safe_trim
        {
            let prev_h = prev_rec.segment.height() as usize;
            let keep_h = prev_h - max_safe_trim;
            let backup = crop_rows_bgr(&prev_rec.segment, keep_h, max_safe_trim);
            if let Some(cropped) = crop_rows_bgr(&prev_rec.segment, 0, keep_h) {
                prev_rec.segment = cropped;
                self.total_rows -= max_safe_trim;
                trimmed_backup = backup;
            }
        }

        let Some(mut new_seg) = crop_rows_bgr(&bgr, offset, remaining) else {
            if let Some(backup) = trimmed_backup
                && let Some(prev_rec) = self.records.back_mut()
                && let Some(restored) = vconcat_bgr(&prev_rec.segment, &backup)
            {
                prev_rec.segment = restored;
                self.total_rows += backup.height() as usize;
            }
            return false;
        };

        if !is_force_resync {
            self.apply_sidebar_suppression(&mut new_seg, false);
        }
        if let Some(prev_rec) = self.records.back() {
            feather_seam_bgr(&prev_rec.segment, &mut new_seg);
        }

        self.total_rows += new_seg.height() as usize;
        self.world_max_y += effective_delta;
        self.current_view_h = frame_h;
        self.current_view_y = new_view_top;
        self.records.push_back(StitchSegmentRecord {
            segment: new_seg,
            full_frame: bgr.clone(),
            trimmed_adjacent_backup: trimmed_backup,
            prev_full_frame: Some(prev_frame.clone()),
            prev_world_min_y: prev_world_min,
            prev_world_max_y: prev_world_max,
            prev_view_top_y: prev_view_top,
            is_prepend: false,
        });
        self.undo_stack.push(false);
        self.last_frame = Some(bgr);
        self.revision = self.revision.wrapping_add(1);
        self.update_radar(now_ms, false);
        true
    }

    fn prepend_backward_bgr(
        &mut self,
        prev_frame: &ImageBuf,
        bgr: ImageBuf,
        tr: &ScrollFrameTransition,
        prepend_rows: usize,
        now_ms: u64,
    ) -> usize {
        let frame_h = bgr.height() as usize;
        if prepend_rows == 0 || frame_h == 0 {
            return 0;
        }
        let prev_world_min = self.world_min_y;
        let prev_world_max = self.world_max_y;
        let prev_view_top = self.current_view_y;

        let mut effective_sticky_top = tr.sticky_top_rows.max(0) as usize;
        if effective_sticky_top >= 12 {
            if self.known_sticky_top > 0
                && self.known_sticky_top.abs_diff(effective_sticky_top) <= 10
            {
                self.known_sticky_top = (self.known_sticky_top + effective_sticky_top) / 2;
                self.known_sticky_top_hits += 1;
            } else if self.known_sticky_top_hits < 2 {
                self.known_sticky_top = effective_sticky_top;
                self.known_sticky_top_hits = 1;
            }
        } else if self.known_sticky_top_hits >= 2 && self.known_sticky_top >= 12 {
            effective_sticky_top = self.known_sticky_top;
        }

        let sticky_bot = (tr.sticky_bottom_rows.max(0) as usize).min(frame_h.saturating_sub(1));
        let top_seg_rows = self
            .records
            .front()
            .map_or(0, |r| r.segment.height() as usize);
        let max_prepend = frame_h.saturating_sub(sticky_bot).max(1);
        let safe_prepend = prepend_rows.clamp(1, max_prepend);
        let trim_top_rows = effective_sticky_top
            .min(top_seg_rows.saturating_sub(1))
            .min(frame_h.saturating_sub(sticky_bot + safe_prepend))
            .min(frame_h.saturating_sub(1));
        let head_seg_rows = (trim_top_rows + safe_prepend).clamp(1, frame_h);

        if !self.first_upward_sidebar_blended && (prev_frame.height() as usize) > trim_top_rows {
            self.first_frame_top_row = Some(prev_frame.row(trim_top_rows as u32).to_vec());
        }

        let mut trimmed_backup = None;
        if trim_top_rows > 0
            && let Some(front_rec) = self.records.front_mut()
            && (front_rec.segment.height() as usize) > trim_top_rows
        {
            let keep_h = (front_rec.segment.height() as usize) - trim_top_rows;
            let backup = crop_rows_bgr(&front_rec.segment, 0, trim_top_rows);
            if let Some(cropped) = crop_rows_bgr(&front_rec.segment, trim_top_rows, keep_h) {
                front_rec.segment = cropped;
                self.total_rows -= trim_top_rows;
                trimmed_backup = backup;
            }
        }

        let Some(mut head_seg) = crop_rows_bgr(&bgr, 0, head_seg_rows) else {
            if let Some(backup) = trimmed_backup
                && let Some(front_rec) = self.records.front_mut()
                && let Some(restored) = vconcat_bgr(&backup, &front_rec.segment)
            {
                front_rec.segment = restored;
                self.total_rows += backup.height() as usize;
            }
            return 0;
        };

        self.apply_sidebar_suppression(&mut head_seg, true);
        if let Some(front_rec) = self.records.front_mut() {
            feather_prepend_seam_bgr(&mut front_rec.segment, &bgr, head_seg_rows);
        }

        self.total_rows += head_seg.height() as usize;
        self.world_min_y -= safe_prepend as i32;
        self.current_view_y = self.world_min_y;
        self.current_view_h = frame_h as i32;
        self.records.push_front(StitchSegmentRecord {
            segment: head_seg,
            full_frame: bgr.clone(),
            trimmed_adjacent_backup: trimmed_backup,
            prev_full_frame: Some(prev_frame.clone()),
            prev_world_min_y: prev_world_min,
            prev_world_max_y: prev_world_max,
            prev_view_top_y: prev_view_top,
            is_prepend: true,
        });
        self.undo_stack.push(true);
        self.last_frame = Some(bgr);
        self.revision = self.revision.wrapping_add(1);
        self.update_radar(now_ms, true);
        safe_prepend
    }

    /// 推入新帧并执行双向追踪（含上滚越顶扩图）+ 加固 2/3 + 侧边栏抑制 + 容错重锚状态机。
    pub fn push_frame(&mut self, frame: &ImageBuf, now_ms: u64) -> VerticalPushOutcome {
        self.push_frame_with_transition(frame, None, now_ms)
    }

    /// 带可选预计算 `ScrollFrameTransition` 的推帧入口（供自动滚动闭环复用，杜绝同帧二次重复匹配）。
    pub fn push_frame_with_transition(
        &mut self,
        frame: &ImageBuf,
        precomputed_tr: Option<ScrollFrameTransition>,
        now_ms: u64,
    ) -> VerticalPushOutcome {
        let bgr = frame.convert_to(PixelFormat::Bgr8).to_tight();
        if self.records.is_empty() {
            self.width = bgr.width();
            self.total_rows = bgr.height() as usize;
            self.world_min_y = 0;
            self.world_max_y = bgr.height() as i32;
            self.current_view_y = 0;
            self.current_view_h = bgr.height() as i32;
            self.records.push_back(StitchSegmentRecord {
                segment: bgr.clone(),
                full_frame: bgr.clone(),
                trimmed_adjacent_backup: None,
                prev_full_frame: None,
                prev_world_min_y: 0,
                prev_world_max_y: 0,
                prev_view_top_y: 0,
                is_prepend: false,
            });
            self.undo_stack.push(false);
            self.last_frame = Some(bgr);
            self.revision = self.revision.wrapping_add(1);
            self.update_radar(now_ms, false);
            return VerticalPushOutcome {
                stitched_changed: true,
                transition: ScrollFrameTransition {
                    matched: true,
                    scroll_delta: 0,
                    confidence: 1.0,
                    ..Default::default()
                },
                overlap_lost_warning: false,
                resync_recovered: false,
                backward_silent: false,
                prepended_rows: 0,
            };
        }

        let Some(prev) = self.last_frame().cloned() else {
            return VerticalPushOutcome {
                stitched_changed: false,
                transition: ScrollFrameTransition::default(),
                overlap_lost_warning: false,
                resync_recovered: false,
                backward_silent: false,
                prepended_rows: 0,
            };
        };

        if bgr.width() != self.width || bgr.height() != prev.height() {
            return VerticalPushOutcome {
                stitched_changed: false,
                transition: ScrollFrameTransition::default(),
                overlap_lost_warning: false,
                resync_recovered: false,
                backward_silent: false,
                prepended_rows: 0,
            };
        }

        let tr = precomputed_tr.unwrap_or_else(|| analyze_frame_transition(&prev, &bgr));

        // 1. 正常正向匹配
        if tr.matched
            && !tr.is_unchanged
            && !tr.is_backward_scroll
            && tr.scroll_delta >= MANUAL_MIN_SCROLL_DELTA_PX
        {
            let was_resync = self.resync_active;
            self.reset_resync();
            let changed = self.append_matched_bgr(&prev, bgr, &tr, now_ms, false);
            return VerticalPushOutcome {
                stitched_changed: changed,
                transition: tr,
                overlap_lost_warning: false,
                resync_recovered: was_resync && changed,
                backward_silent: false,
                prepended_rows: 0,
            };
        }

        // 2. 手动向上回滚：画布内回看静默同步雷达（绝不误弹告警）；越过已知顶边时无损反向扩图！
        if tr.is_backward_scroll {
            self.reset_resync();
            self.update_static_sidebars(&prev, &bgr, &tr);
            let signed = if tr.signed_scroll_delta < 0 {
                tr.signed_scroll_delta
            } else {
                -tr.scroll_delta.abs().max(MANUAL_MIN_SCROLL_DELTA_PX)
            };
            let new_view_top = self.current_view_y + signed;
            if new_view_top >= self.world_min_y {
                self.current_view_y = new_view_top;
                self.current_view_h = bgr.height() as i32;
                self.last_frame = Some(bgr);
                self.update_radar(now_ms, (new_view_top - self.world_min_y) <= 2);
                return VerticalPushOutcome {
                    stitched_changed: false,
                    transition: tr,
                    overlap_lost_warning: false,
                    resync_recovered: false,
                    backward_silent: true,
                    prepended_rows: 0,
                };
            }
            let prepend_rows = (self.world_min_y - new_view_top) as usize;
            let added = self.prepend_backward_bgr(&prev, bgr, &tr, prepend_rows, now_ms);
            return VerticalPushOutcome {
                stitched_changed: added > 0,
                transition: tr,
                overlap_lost_warning: false,
                resync_recovered: false,
                backward_silent: added == 0,
                prepended_rows: added,
            };
        }

        // 3. 静止帧或低纹理纯色帧
        if tr.is_unchanged || tr.is_low_texture {
            if self.resync_active && tr.is_unchanged {
                let _ = self.resync_guard.on_step(
                    true,
                    false,
                    false,
                    0,
                    bgr.height() as i32,
                    MANUAL_MIN_SCROLL_DELTA_PX,
                    now_ms,
                );
            }
            return VerticalPushOutcome {
                stitched_changed: false,
                transition: tr,
                overlap_lost_warning: self.resync_active,
                resync_recovered: false,
                backward_silent: false,
                prepended_rows: 0,
            };
        }

        // 4. 真正的正向过快失配 -> 进入 ManualResyncGuard 容错重锚状态机
        if !self.resync_active || self.resync_chain.is_empty() {
            self.resync_guard.begin_tracking(now_ms);
            self.resync_active = true;
            self.resync_chain.clear();
            self.resync_chain.push(bgr);
            return VerticalPushOutcome {
                stitched_changed: false,
                transition: tr,
                overlap_lost_warning: true,
                resync_recovered: false,
                backward_silent: false,
                prepended_rows: 0,
            };
        }

        let step_tr = {
            let prev_anchor = self.resync_chain.last().expect("non-empty chain");
            analyze_frame_transition(prev_anchor, &bgr)
        };
        let dyn_h =
            (bgr.height() as i32 - step_tr.sticky_top_rows - step_tr.sticky_bottom_rows).max(60);
        let step_forward = step_tr.matched
            && !step_tr.is_unchanged
            && !step_tr.is_backward_scroll
            && step_tr.scroll_delta >= MANUAL_MIN_SCROLL_DELTA_PX;
        let decision = self.resync_guard.on_step(
            step_tr.is_unchanged,
            step_tr.is_backward_scroll,
            step_forward,
            step_tr.scroll_delta,
            dyn_h,
            MANUAL_MIN_SCROLL_DELTA_PX,
            now_ms,
        );

        match decision {
            ManualResyncDecision::ResetChainToCurrent => {
                self.resync_chain.clear();
                self.resync_chain.push(bgr);
                VerticalPushOutcome {
                    stitched_changed: false,
                    transition: tr,
                    overlap_lost_warning: true,
                    resync_recovered: false,
                    backward_silent: false,
                    prepended_rows: 0,
                }
            }
            ManualResyncDecision::TrackContinue => {
                if step_forward {
                    let max_chain = self.resync_policy.max_chain_frames.max(2) as usize;
                    if self.resync_chain.len() >= max_chain {
                        self.resync_chain.remove(0);
                    }
                    self.resync_chain.push(bgr);
                }
                VerticalPushOutcome {
                    stitched_changed: false,
                    transition: tr,
                    overlap_lost_warning: true,
                    resync_recovered: false,
                    backward_silent: false,
                    prepended_rows: 0,
                }
            }
            ManualResyncDecision::ReadyToResync => {
                let max_chain = self.resync_policy.max_chain_frames.max(2) as usize;
                if self.resync_chain.len() >= max_chain {
                    self.resync_chain.remove(0);
                }
                self.resync_chain.push(bgr);

                let chain = std::mem::take(&mut self.resync_chain);
                self.resync_guard.reset();
                self.resync_active = false;
                let top_hint = self.known_sticky_top as i32;
                let bot_hint = self.known_sticky_bottom as i32;
                let mut any_changed = false;

                if let Some(first_anchor) = chain.first() {
                    if let Some(narrow_delta) =
                        try_relaxed_local_overlap(&prev, first_anchor, top_hint, bot_hint)
                    {
                        let rec_tr = ScrollFrameTransition {
                            matched: true,
                            scroll_delta: narrow_delta,
                            signed_scroll_delta: narrow_delta,
                            sticky_top_rows: top_hint,
                            sticky_bottom_rows: bot_hint,
                            trim_prev_bottom_rows: bot_hint.min(
                                (first_anchor.height() as i32 - top_hint - narrow_delta).max(0),
                            ),
                            lower_start_row: (first_anchor.height() as i32 - bot_hint - narrow_delta)
                                .max(top_hint),
                            confidence: 0.90,
                            ..Default::default()
                        };
                        any_changed |= self.append_matched_bgr(
                            &prev,
                            first_anchor.clone(),
                            &rec_tr,
                            now_ms,
                            false,
                        );
                    } else {
                        let force_tr = ScrollFrameTransition {
                            matched: true,
                            scroll_delta: (first_anchor.height() as i32 - top_hint).max(1),
                            signed_scroll_delta: (first_anchor.height() as i32 - top_hint).max(1),
                            sticky_top_rows: top_hint,
                            sticky_bottom_rows: bot_hint,
                            trim_prev_bottom_rows: bot_hint,
                            lower_start_row: top_hint
                                .clamp(0, (first_anchor.height() as i32 - 1).max(0)),
                            confidence: 0.75,
                            ..Default::default()
                        };
                        any_changed |= self.append_matched_bgr(
                            &prev,
                            first_anchor.clone(),
                            &force_tr,
                            now_ms,
                            true,
                        );
                    }
                    for tail_frame in chain.iter().skip(1) {
                        if let Some(last_ref) = self.last_frame().cloned() {
                            let tail_tr = analyze_frame_transition(&last_ref, tail_frame);
                            if tail_tr.matched
                                && !tail_tr.is_unchanged
                                && !tail_tr.is_backward_scroll
                            {
                                any_changed |= self.append_matched_bgr(
                                    &last_ref,
                                    tail_frame.clone(),
                                    &tail_tr,
                                    now_ms,
                                    false,
                                );
                            }
                        }
                    }
                }

                VerticalPushOutcome {
                    stitched_changed: any_changed,
                    transition: tr,
                    overlap_lost_warning: false,
                    resync_recovered: any_changed,
                    backward_silent: false,
                    prepended_rows: 0,
                }
            }
        }
    }

    /// 撤回最后一段（支持尾追加与顶前置）并完整恢复 `last_frame`、被剥离的固定页眉/页脚与世界坐标。
    pub fn undo_last_segment(&mut self, now_ms: u64) -> bool {
        if self.records.len() <= 1 {
            return false;
        }
        let was_prepend = self.undo_stack.pop().unwrap_or(false);
        let removed = if was_prepend {
            self.records.pop_front()
        } else {
            self.records.pop_back()
        };
        let Some(removed) = removed else {
            return false;
        };
        self.total_rows = self
            .total_rows
            .saturating_sub(removed.segment.height() as usize);
        if let Some(backup) = removed.trimmed_adjacent_backup {
            if removed.is_prepend {
                if let Some(front_rec) = self.records.front_mut()
                    && let Some(restored) = vconcat_bgr(&backup, &front_rec.segment)
                {
                    front_rec.segment = restored;
                    self.total_rows += backup.height() as usize;
                }
            } else if let Some(prev_rec) = self.records.back_mut()
                && let Some(restored) = vconcat_bgr(&prev_rec.segment, &backup)
            {
                prev_rec.segment = restored;
                self.total_rows += backup.height() as usize;
            }
        }
        self.reset_resync();
        self.world_min_y = removed.prev_world_min_y;
        self.world_max_y = removed.prev_world_max_y;
        self.current_view_y = removed.prev_view_top_y;
        self.last_frame = removed
            .prev_full_frame
            .or_else(|| self.records.back().map(|r| r.full_frame.clone()));
        if let Some(lf) = self.last_frame.as_ref() {
            self.current_view_h = lf.height() as i32;
        }
        self.revision = self.revision.wrapping_add(1);
        self.update_radar(now_ms, false);
        true
    }

    /// O(1) 查询当前已拼接画布的逻辑像素尺寸（0 整图重建）。
    pub fn stitched_dimensions(&self) -> Option<(i32, i32)> {
        if self.records.is_empty() || self.width == 0 || self.total_rows == 0 {
            return None;
        }
        Some((self.width as i32, self.total_rows as i32))
    }

    /// O(1) 估算完整拼接 BGR8 图像所占字节数（0 整图重建）。
    pub fn estimated_stitched_bytes(&self) -> usize {
        (self.width as usize)
            .saturating_mul(self.total_rows)
            .saturating_mul(3)
    }

    /// O(dst_w * dst_h) 跨段直采抗锯齿缩略图（输出 `Bgra8Premul`，彻底消除滚动期每步 `O(N^2)` 整图重建与全图重缩放）。
    pub fn build_preview_thumbnail(&self, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
        if self.records.is_empty()
            || self.width == 0
            || self.total_rows == 0
            || dst_w == 0
            || dst_h == 0
        {
            return None;
        }
        let src_w = self.width as usize;
        let src_h = self.total_rows;
        let dw = dst_w as usize;
        let dh = dst_h as usize;

        // 预计算每段在全局垂直坐标中的 [start, end)
        let mut seg_bounds: Vec<(usize, usize)> = Vec::with_capacity(self.records.len());
        let mut acc_y = 0usize;
        for rec in &self.records {
            let h = rec.segment.height() as usize;
            seg_bounds.push((acc_y, acc_y + h));
            acc_y += h;
        }
        if acc_y == 0 {
            return None;
        }

        // 预计算水平方向每输出像素的 <= 4 采样点（箱式抗锯齿且 O(1) 封顶）
        let mut x_taps: Vec<([usize; 4], usize)> = Vec::with_capacity(dw);
        let scale_x = (src_w as f64) / (dw as f64);
        for dx in 0..dw {
            let fx0 = (dx as f64) * scale_x;
            let fx1 = ((dx + 1) as f64) * scale_x;
            let x0 = (fx0.floor() as usize).min(src_w - 1);
            let x1 = (fx1.ceil() as usize).clamp(x0 + 1, src_w);
            let span = x1 - x0;
            let mut taps = [0usize; 4];
            let count = if span <= 4 {
                for (i, slot) in taps.iter_mut().take(span).enumerate() {
                    *slot = (x0 + i) * 3;
                }
                span
            } else {
                for (i, slot) in taps.iter_mut().enumerate() {
                    let sx = (x0 + ((i * 2 + 1) * span) / 8).min(x1 - 1);
                    *slot = sx * 3;
                }
                4
            };
            x_taps.push((taps, count));
        }

        let mut out = ImageBuf::new_zeroed(dst_w, dst_h, PixelFormat::Bgra8Premul)?;
        let scale_y = (src_h as f64) / (dh as f64);
        let mut seg_cursor = 0usize;

        for dy in 0..dh {
            let fy0 = (dy as f64) * scale_y;
            let fy1 = ((dy + 1) as f64) * scale_y;
            let y0 = (fy0.floor() as usize).min(src_h - 1);
            let y1 = (fy1.ceil() as usize).clamp(y0 + 1, src_h);
            let y_span = y1 - y0;

            let mut y_indices = [0usize; 4];
            let y_count = if y_span <= 4 {
                for (i, slot) in y_indices.iter_mut().take(y_span).enumerate() {
                    *slot = y0 + i;
                }
                y_span
            } else {
                for (i, slot) in y_indices.iter_mut().enumerate() {
                    *slot = (y0 + ((i * 2 + 1) * y_span) / 8).min(y1 - 1);
                }
                4
            };

            while seg_cursor + 1 < seg_bounds.len() && seg_bounds[seg_cursor].1 <= y0 {
                seg_cursor += 1;
            }

            let mut row_slices: [&[u8]; 4] = [&[]; 4];
            let mut probe_seg = seg_cursor;
            let mut valid_rows = 0usize;
            for &sy in y_indices.iter().take(y_count) {
                while probe_seg + 1 < seg_bounds.len() && seg_bounds[probe_seg].1 <= sy {
                    probe_seg += 1;
                }
                let (s_start, s_end) = seg_bounds[probe_seg];
                if sy >= s_start && sy < s_end {
                    let local_y = (sy - s_start) as u32;
                    row_slices[valid_rows] = self.records[probe_seg].segment.row(local_y);
                    valid_rows += 1;
                }
            }
            if valid_rows == 0 {
                continue;
            }

            let dst_row = out.row_mut(dy as u32);
            for (dx, &(taps, x_count)) in x_taps.iter().enumerate() {
                let mut sum_b = 0u32;
                let mut sum_g = 0u32;
                let mut sum_r = 0u32;
                for src_row in row_slices.iter().take(valid_rows) {
                    for &off in taps.iter().take(x_count) {
                        if off + 2 < src_row.len() {
                            sum_b += u32::from(src_row[off]);
                            sum_g += u32::from(src_row[off + 1]);
                            sum_r += u32::from(src_row[off + 2]);
                        }
                    }
                }
                let denom = (valid_rows * x_count) as u32;
                let half = denom / 2;
                let d_off = dx * 4;
                dst_row[d_off] = ((sum_b + half) / denom) as u8;
                dst_row[d_off + 1] = ((sum_g + half) / denom) as u8;
                dst_row[d_off + 2] = ((sum_r + half) / denom) as u8;
                dst_row[d_off + 3] = 255;
            }
        }
        Some(out)
    }

    /// O(rect.w * rect.h) 跨段直取指定源子矩形（输出 `Bgra8Premul`，供 1:1 裁切/接缝放大镜零整图重建消费）。
    pub fn extract_band_bgra(&self, rect: RectI) -> Option<ImageBuf> {
        if self.records.is_empty() || self.width == 0 || self.total_rows == 0 {
            return None;
        }
        let fw = self.width as i32;
        let fh = self.total_rows as i32;
        let x0 = rect.left.clamp(0, fw);
        let x1 = rect.right.clamp(x0, fw);
        let y0 = rect.top.clamp(0, fh);
        let y1 = rect.bottom.clamp(y0, fh);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let out_w = (x1 - x0) as u32;
        let out_h = (y1 - y0) as u32;
        let mut out = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Premul)?;

        let mut seg_y0 = 0i32;
        let x0_u = x0 as usize;
        let cols = (x1 - x0) as usize;
        for rec in &self.records {
            let seg_h = rec.segment.height() as i32;
            let seg_y1 = seg_y0 + seg_h;
            if seg_y1 <= y0 {
                seg_y0 = seg_y1;
                continue;
            }
            if seg_y0 >= y1 {
                break;
            }
            let ov_y0 = y0.max(seg_y0);
            let ov_y1 = y1.min(seg_y1);
            for gy in ov_y0..ov_y1 {
                let src_row = rec.segment.row((gy - seg_y0) as u32);
                let dst_row = out.row_mut((gy - y0) as u32);
                for c in 0..cols {
                    let s_off = (x0_u + c) * 3;
                    let d_off = c * 4;
                    if s_off + 2 < src_row.len() && d_off + 3 < dst_row.len() {
                        dst_row[d_off] = src_row[s_off];
                        dst_row[d_off + 1] = src_row[s_off + 1];
                        dst_row[d_off + 2] = src_row[s_off + 2];
                        dst_row[d_off + 3] = 255;
                    }
                }
            }
            seg_y0 = seg_y1;
        }
        Some(out)
    }

    /// 构建完整拼接图（BGR8，仅在结束导出/精修/标注/快照等冷路径按需调用）。
    pub fn build_stitched_image(&self) -> Option<ImageBuf> {
        if self.records.is_empty() || self.width == 0 || self.total_rows == 0 {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(self.width, self.total_rows as u32, PixelFormat::Bgr8)?;
        let mut dst_y = 0u32;
        for rec in &self.records {
            for sy in 0..rec.segment.height() {
                out.row_mut(dst_y).copy_from_slice(rec.segment.row(sy));
                dst_y += 1;
            }
        }
        Some(out)
    }
}

fn try_relaxed_local_overlap(
    last_ref: &ImageBuf,
    cand: &ImageBuf,
    sticky_top_hint: i32,
    sticky_bottom_hint: i32,
) -> Option<i32> {
    let ref_h = last_ref.height().min(cand.height()) as i32;
    if ref_h < 48 || last_ref.width() != cand.width() {
        return None;
    }
    let (roi_x, roi_w) = compute_content_horiz_roi(last_ref.width());
    if roi_w < 48 {
        return None;
    }
    let dyn_top = sticky_top_hint.clamp(0, ref_h / 3);
    let dyn_bottom = (ref_h - sticky_bottom_hint.max(0)).clamp(dyn_top + 32, ref_h);
    let dyn_h = dyn_bottom - dyn_top;
    if dyn_h < 40 {
        return None;
    }
    let u_roi = crop_image_buf(
        last_ref,
        RectI::from_xywh(roi_x as i32, last_ref.height() as i32 - ref_h, roi_w as i32, ref_h),
    )?;
    let l_roi = crop_image_buf(cand, RectI::from_xywh(roi_x as i32, 0, roi_w as i32, ref_h))?;
    if compute_frame_texture_std(&u_roi) < 3.0 || compute_frame_texture_std(&l_roi) < 3.0 {
        return None;
    }
    let u_act = compute_row_activity(&u_roi);
    let l_act = compute_row_activity(&l_roi);
    let dyn_top_u = dyn_top as usize;
    let dyn_bottom_u = dyn_bottom as usize;
    let zero_eval =
        evaluate_overlap_at_delta(&u_roi, &l_roi, &u_act, &l_act, dyn_top_u, dyn_bottom_u, 0);

    // 针对 20..=80px 窄重叠区间逐 2px 粗扫 + ±1px 精校
    let min_delta = (dyn_h - 80).max(4);
    let max_delta = (dyn_h - 20).max(min_delta);
    let mut best: Option<(i32, f64)> = None;
    let mut d = min_delta;
    while d <= max_delta {
        let ver =
            evaluate_overlap_at_delta(&u_roi, &l_roi, &u_act, &l_act, dyn_top_u, dyn_bottom_u, d);
        if ver.active_rows >= 8
            && ver.active_ncc >= 0.90
            && ver.active_inlier_ratio >= 0.86
            && ver.active_trimmed_mad <= 6.5
            && !(zero_eval.active_rows >= 6
                && zero_eval.active_ncc >= 0.78
                && !(ver.active_ncc > zero_eval.active_ncc + 0.04
                    && ver.active_trimmed_mad < zero_eval.active_trimmed_mad * 0.78))
        {
            let q = ver.active_ncc * 65.0 + ver.active_inlier_ratio * 55.0 - ver.active_trimmed_mad * 1.6;
            if best.is_none_or(|(_, bq)| q > bq) {
                best = Some((d, q));
            }
        }
        d += 2;
    }
    best.map(|(delta, _)| delta)
}

fn crop_rows_bgr(img: &ImageBuf, start_row: usize, rows: usize) -> Option<ImageBuf> {
    if rows == 0 || start_row + rows > img.height() as usize {
        return None;
    }
    let mut out = ImageBuf::new_zeroed(img.width(), rows as u32, PixelFormat::Bgr8)?;
    for r in 0..rows {
        out.row_mut(r as u32)
            .copy_from_slice(img.row((start_row + r) as u32));
    }
    Some(out)
}

fn vconcat_bgr(top: &ImageBuf, bottom: &ImageBuf) -> Option<ImageBuf> {
    if top.width() != bottom.width() {
        return None;
    }
    let h = top.height() + bottom.height();
    let mut out = ImageBuf::new_zeroed(top.width(), h, PixelFormat::Bgr8)?;
    for y in 0..top.height() {
        out.row_mut(y).copy_from_slice(top.row(y));
    }
    for y in 0..bottom.height() {
        out.row_mut(top.height() + y).copy_from_slice(bottom.row(y));
    }
    Some(out)
}

fn feather_seam_bgr(prev_seg: &ImageBuf, new_seg: &mut ImageBuf) {
    let blend_rows = 3usize.min(prev_seg.height() as usize).min(new_seg.height() as usize);
    if blend_rows == 0 || prev_seg.width() != new_seg.width() {
        return;
    }
    let prev_last = prev_seg.row(prev_seg.height() - 1);
    let new_first = new_seg.row(0);
    let mut sum_diff = 0u64;
    let len = prev_last.len().min(new_first.len());
    for i in 0..len {
        sum_diff += prev_last[i].abs_diff(new_first[i]) as u64;
    }
    if len == 0 || (sum_diff as f64 / len as f64) > 14.0 {
        return;
    }
    let prev_tail = prev_last.to_vec();
    for r in 0..blend_rows {
        let w_prev = (blend_rows - r) as f32 / ((blend_rows + 1) as f32) * 0.5;
        let w_new = 1.0 - w_prev;
        let row = new_seg.row_mut(r as u32);
        for i in 0..len.min(row.len()) {
            row[i] = (f32::from(prev_tail[i]) * w_prev + f32::from(row[i]) * w_new)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
}

fn feather_prepend_seam_bgr(
    existing_top: &mut ImageBuf,
    full_curr: &ImageBuf,
    seam_row_in_frame: usize,
) {
    const FEATHER_ROWS: usize = 3;
    if existing_top.width() != full_curr.width()
        || existing_top.format() != PixelFormat::Bgr8
        || full_curr.format() != PixelFormat::Bgr8
        || (existing_top.height() as usize) < FEATHER_ROWS
        || seam_row_in_frame + FEATHER_ROWS > full_curr.height() as usize
    {
        return;
    }
    let w = existing_top.width() as usize;
    for i in 0..FEATHER_ROWS {
        let w_curr = (FEATHER_ROWS - i) as f32 / (FEATHER_ROWS + 1) as f32;
        let w_old = 1.0 - w_curr;
        let e_row = existing_top.row_mut(i as u32);
        let c_row = full_curr.row((seam_row_in_frame + i) as u32);
        for x in 0..w {
            let off = x * 3;
            let l1 = (i32::from(e_row[off]) - i32::from(c_row[off])).abs()
                + (i32::from(e_row[off + 1]) - i32::from(c_row[off + 1])).abs()
                + (i32::from(e_row[off + 2]) - i32::from(c_row[off + 2])).abs();
            if l1 <= 36 {
                for c in 0..3 {
                    let blended =
                        f32::from(e_row[off + c]) * w_old + f32::from(c_row[off + c]) * w_curr;
                    e_row[off + c] = blended.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}
