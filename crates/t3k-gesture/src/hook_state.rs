//! 手势底层无锁钩子前置状态机 (`GestureHookFilter`) 与 Wait-Free SPSC 环形缓冲。
//!
//! 严格对照原 C++ `src/gesture/MouseHook.{h,cpp}`：
//! - **零互斥锁、零自旋锁、零堆分配、零 IPC、零 SendInput**，专为独立 `THREAD_PRIORITY_TIME_CRITICAL`
//!   `WH_MOUSE_LL` 输入线程设计，单次调用耗时 `< 5 微秒`；
//! - **`WM_MOUSEMOVE` 恒返回 `false`（绝对不吞掉光标移动，彻底杜绝鼠标钉死/卡死！）**；
//! - Wait-Free 单写单读 4096 槽 POD 环形缓冲 (`RawGestureRing`) 将 24 字节事件包极速推给高优先级
//!   `GestureDispatchWorker` 后台工作线程；
//! - 完整支持：硬件真实按键掩码、摇杆 4 组合 + 6px 防误伤护栏、轨迹末端后缀 + 成对 UP 吞噬、
//!   临时绕行修饰键、`ignoreNext`、前台绕行位掩码（含多屏窗口矩形限定与远控边缘滚轮逃生）、
//!   任务栏/桌面/系统托盘菜单/自身浮层 0ms 原生放行、`#331` SendInput 熔断直通位与 `#332` 权威左键快照。

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::geometry::{ScreenRect, TrackPoint};
use crate::input_policy::{
    GestureBypassModifier, can_trigger_left_middle_rocker, can_trigger_left_right_rocker,
    can_trigger_right_left_rocker, can_trigger_right_middle_rocker, can_trigger_stroke_suffix,
    edge_middle_click_mask_for_zone, is_edge_middle_click_allowed, is_edge_middle_slide_allowed,
    is_within_rocker_left_move_limit, should_bypass_foreground_event_mask,
    should_bypass_hook_for_target_window,
};
use crate::reinject_guard::{GestureTriggerMask, MouseEventType, ScreenEdgeZone, TriggerMode};

// ── Win32 鼠标消息码常量（避免热路径散落魔术字面量） ─────────────────────────
pub const WM_MOUSEMOVE_CODE: u32 = 0x0200;
pub const WM_LBUTTONDOWN_CODE: u32 = 0x0201;
pub const WM_LBUTTONUP_CODE: u32 = 0x0202;
pub const WM_RBUTTONDOWN_CODE: u32 = 0x0204;
pub const WM_RBUTTONUP_CODE: u32 = 0x0205;
pub const WM_MBUTTONDOWN_CODE: u32 = 0x0207;
pub const WM_MBUTTONUP_CODE: u32 = 0x0208;
pub const WM_MOUSEWHEEL_CODE: u32 = 0x020A;
pub const WM_XBUTTONDOWN_CODE: u32 = 0x020B;
pub const WM_XBUTTONUP_CODE: u32 = 0x020C;

pub const XBUTTON1_ID: u16 = 0x0001;
pub const XBUTTON2_ID: u16 = 0x0002;

/// 原始数据包高 3 位标志（与原版 C++ `MouseHook.h` 1:1 位定义对齐）：
/// - bit 31: 该事件在底层钩子中是否被实际拦截吞没 (`downWasSuppressed`)；
/// - bit 30: 本包携带钩子侧权威左键按住状态快照 (`hasLeftHoldTruth`)；
/// - bit 29: 钩子侧权威左键按住态真值 (`leftHoldTruth`，仅 bit 30 置位时有效)；
/// - 低 16 位: Win32 `WM_MOUSE*` 消息码。
pub const RAW_PACKET_DOWN_SUPPRESSED_FLAG: u32 = 0x8000_0000;
pub const RAW_PACKET_HAS_LEFT_TRUTH_FLAG: u32 = 0x4000_0000;
pub const RAW_PACKET_LEFT_HOLD_TRUTH_FLAG: u32 = 0x2000_0000;
pub const RAW_PACKET_MESSAGE_MASK: u32 = 0x0000_FFFF;

/// 24 字节 POD 原始输入数据包（0 堆分配、`Copy`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct RawGesturePacket {
    pub message: u32,
    pub x: i32,
    pub y: i32,
    pub mouse_data: u32,
    pub timestamp_ms: u64,
}

impl RawGesturePacket {
    #[inline]
    pub const fn wm_code(self) -> u32 {
        self.message & RAW_PACKET_MESSAGE_MASK
    }

    #[inline]
    pub const fn down_was_suppressed(self) -> bool {
        (self.message & RAW_PACKET_DOWN_SUPPRESSED_FLAG) != 0
    }

    #[inline]
    pub const fn has_left_hold_truth(self) -> bool {
        (self.message & RAW_PACKET_HAS_LEFT_TRUTH_FLAG) != 0
    }

    #[inline]
    pub const fn left_hold_truth(self) -> bool {
        (self.message & RAW_PACKET_LEFT_HOLD_TRUTH_FLAG) != 0
    }

    #[inline]
    pub const fn to_mouse_event_type(self) -> Option<MouseEventType> {
        match self.wm_code() {
            WM_MOUSEMOVE_CODE => Some(MouseEventType::Move),
            WM_RBUTTONDOWN_CODE => Some(MouseEventType::RightDown),
            WM_RBUTTONUP_CODE => Some(MouseEventType::RightUp),
            WM_MBUTTONDOWN_CODE => Some(MouseEventType::MiddleDown),
            WM_MBUTTONUP_CODE => Some(MouseEventType::MiddleUp),
            WM_LBUTTONDOWN_CODE => Some(MouseEventType::LeftDown),
            WM_LBUTTONUP_CODE => Some(MouseEventType::LeftUp),
            WM_XBUTTONDOWN_CODE => {
                let xbtn = ((self.mouse_data >> 16) & 0xFFFF) as u16;
                if xbtn == XBUTTON2_ID {
                    Some(MouseEventType::X2Down)
                } else {
                    Some(MouseEventType::X1Down)
                }
            }
            WM_XBUTTONUP_CODE => {
                let xbtn = ((self.mouse_data >> 16) & 0xFFFF) as u16;
                if xbtn == XBUTTON2_ID {
                    Some(MouseEventType::X2Up)
                } else {
                    Some(MouseEventType::X1Up)
                }
            }
            WM_MOUSEWHEEL_CODE => {
                let delta = ((self.mouse_data >> 16) as i16) as i32;
                if delta > 0 {
                    Some(MouseEventType::WheelUp)
                } else if delta < 0 {
                    Some(MouseEventType::WheelDown)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// 4096 槽 Wait-Free 缓存行隔离单写单读环形队列（生产者 = `WH_MOUSE_LL` 输入线程，消费者 = `GestureDispatchWorker`）。
///
/// 完全无互斥锁、无自旋等待：
/// - 生产者仅写 `head`，只读 `tail`；
/// - 消费者仅写 `tail`，只读 `head`；
/// - 队列满时安全丢弃并递增 `dropped_count`（绝不阻塞或卡死钩子线程）。
pub const RAW_GESTURE_RING_CAPACITY: usize = 4096;

#[repr(C, align(64))]
struct CacheAligned<T>(T);

pub struct RawGestureRing {
    head: CacheAligned<AtomicUsize>,
    tail: CacheAligned<AtomicUsize>,
    dropped: CacheAligned<AtomicU64>,
    slots: UnsafeCell<[RawGesturePacket; RAW_GESTURE_RING_CAPACITY]>,
}

// SAFETY: 遵循严格 SPSC 协议：单生产者仅写 `head` 与 `slots[head & MASK]`，
// 单消费者仅写 `tail` 与读 `slots[tail & MASK]`，由 Acquire/Release 内存序保障无数据竞争。
unsafe impl Send for RawGestureRing {}
unsafe impl Sync for RawGestureRing {}

impl Default for RawGestureRing {
    fn default() -> Self {
        Self::new()
    }
}

impl RawGestureRing {
    const MASK: usize = RAW_GESTURE_RING_CAPACITY - 1;

    pub fn new() -> Self {
        Self {
            head: CacheAligned(AtomicUsize::new(0)),
            tail: CacheAligned(AtomicUsize::new(0)),
            dropped: CacheAligned(AtomicU64::new(0)),
            slots: UnsafeCell::new([RawGesturePacket::default(); RAW_GESTURE_RING_CAPACITY]),
        }
    }

    pub fn new_boxed() -> Box<Self> {
        Box::new(Self::new())
    }

    /// Wait-Free 单生产者推入（绝不阻塞）。满载时返回 `false` 并记录丢弃计数。
    #[inline]
    pub fn push(&self, pkt: RawGesturePacket) -> bool {
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= RAW_GESTURE_RING_CAPACITY {
            self.dropped.0.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        unsafe {
            (*self.slots.get())[head & Self::MASK] = pkt;
        }
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Wait-Free 单消费者弹出。
    #[inline]
    pub fn pop(&self) -> Option<RawGesturePacket> {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let head = self.head.0.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let pkt = unsafe { (*self.slots.get())[tail & Self::MASK] };
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Some(pkt)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.head.0.load(Ordering::Acquire) == self.tail.0.load(Ordering::Acquire)
    }

    #[inline]
    pub fn len(&self) -> usize {
        let head = self.head.0.load(Ordering::Acquire);
        let tail = self.tail.0.load(Ordering::Acquire);
        head.wrapping_sub(tail).min(RAW_GESTURE_RING_CAPACITY)
    }

    #[inline]
    pub fn dropped_count(&self) -> u64 {
        self.dropped.0.load(Ordering::Relaxed)
    }
}

/// 钩子按下瞬间光标命中的目标窗口分类（单次轻量命中，绝不跨进程发消息）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GestureHookPointClass {
    pub root_hwnd: usize,
    pub is_exempt_overlay: bool,
    pub is_transient_shell_menu: bool,
    pub is_taskbar_host: bool,
    pub is_desktop_host: bool,
}

/// 平台热路径轻量探针接口（由 `t3k-app` 注入真实 Win32 实现，单测可注入纯内存 Mock）。
pub trait HookPlatformProbe {
    /// 单次轻量分类光标下目标窗口（仅在潜在触发按下瞬间调用，1000Hz Move 绝不调用）。
    fn classify_point(&self, x: i32, y: i32) -> GestureHookPointClass;
    /// 检测光标是否处于屏幕极边（仅在已启用边缘触发掩码时调用）。
    fn detect_screen_edge(&self, x: i32, y: i32) -> ScreenEdgeZone;
    /// 检测临时绕行修饰键当前是否物理按下。
    fn is_bypass_modifier_pressed(&self, modifier: GestureBypassModifier) -> bool;
    /// 验证左键物理态（仅用于 `#332` 权威左键快照纠偏，绝不用于被吞掉的触发键）。
    fn is_logical_left_button_physically_down(&self) -> bool;
    /// 查询指定按键物理态（仅在冷路径 `reset_trigger_state` 清理残留吞噬位时使用）。
    fn is_vk_physically_down(&self, vk: u16) -> bool;
    /// 零阻塞唤醒后台 `GestureDispatchWorker`（例如 Win32 `SetEvent`）。
    fn notify_worker(&self);
}

#[inline]
const fn trigger_mode_to_u8(mode: TriggerMode) -> u8 {
    match mode {
        TriggerMode::RightOnly => 0,
        TriggerMode::MiddleOnly => 1,
        TriggerMode::Both => 2,
        TriggerMode::All => 3,
        TriggerMode::X1Only => 4,
        TriggerMode::X2Only => 5,
    }
}

#[inline]
const fn trigger_mode_from_u8(v: u8) -> TriggerMode {
    match v {
        1 => TriggerMode::MiddleOnly,
        2 => TriggerMode::Both,
        3 => TriggerMode::All,
        4 => TriggerMode::X1Only,
        5 => TriggerMode::X2Only,
        _ => TriggerMode::RightOnly,
    }
}

#[inline]
const fn mouse_event_to_u8(ev: MouseEventType) -> u8 {
    match ev {
        MouseEventType::Move => 0,
        MouseEventType::LeftDown => 1,
        MouseEventType::LeftUp => 2,
        MouseEventType::RightDown => 3,
        MouseEventType::RightUp => 4,
        MouseEventType::MiddleDown => 5,
        MouseEventType::MiddleUp => 6,
        MouseEventType::X1Down => 7,
        MouseEventType::X1Up => 8,
        MouseEventType::X2Down => 9,
        MouseEventType::X2Up => 10,
        MouseEventType::WheelUp => 11,
        MouseEventType::WheelDown => 12,
    }
}

#[inline]
const fn mouse_event_from_u8(v: u8) -> MouseEventType {
    match v {
        1 => MouseEventType::LeftDown,
        2 => MouseEventType::LeftUp,
        3 => MouseEventType::RightDown,
        4 => MouseEventType::RightUp,
        5 => MouseEventType::MiddleDown,
        6 => MouseEventType::MiddleUp,
        7 => MouseEventType::X1Down,
        8 => MouseEventType::X1Up,
        9 => MouseEventType::X2Down,
        10 => MouseEventType::X2Up,
        11 => MouseEventType::WheelUp,
        12 => MouseEventType::WheelDown,
        _ => MouseEventType::Move,
    }
}

/// 纯原子无锁手势底层钩子过滤器（1:1 复刻原版 `src/gesture/MouseHook.cpp` 热路径）。
pub struct GestureHookFilter {
    ring: Box<RawGestureRing>,
    paused: AtomicBool,
    screen_record_mode: AtomicBool,
    configured_trigger_mode: AtomicU8,
    active_trigger_mask: AtomicU32,
    bound_stroke_suffix_mask: AtomicU32,
    trigger_button_down: AtomicBool,
    active_trigger_down: AtomicU8,
    is_tracking: AtomicBool,
    trigger_down_start_x: AtomicI32,
    trigger_down_start_y: AtomicI32,
    trigger_down_timestamp_ms: AtomicU64,
    trigger_moved_beyond_stroke: AtomicBool,
    rocker_drag_threshold_px: AtomicI32,
    /// 真实物理按键掩码：bit0=R, bit1=M, bit2=X1, bit3=X2, bit4=L（不受 resetTriggerState 清零）。
    hardware_button_mask: AtomicU32,
    // 摇杆与后缀配对 UP 吞噬标志
    rocker_enabled: AtomicBool,
    rocker_rl_bound: AtomicBool,
    rocker_lr_bound: AtomicBool,
    rocker_rm_bound: AtomicBool,
    rocker_lm_bound: AtomicBool,
    rocker_swallow_left_up: AtomicBool,
    rocker_swallow_right_up: AtomicBool,
    rocker_swallow_middle_up: AtomicBool,
    suffix_swallow_x1_up: AtomicBool,
    suffix_swallow_x2_up: AtomicBool,
    // 左键起手摇杆 6px 护栏
    left_hold_active: AtomicBool,
    left_hold_start_x: AtomicI32,
    left_hold_start_y: AtomicI32,
    left_hold_moved_beyond_limit: AtomicBool,
    left_down_enqueued: AtomicBool,
    // 单次忽略 & 临时绕行修饰键
    ignore_next_count: AtomicU32,
    bypass_modifier_code: AtomicU8,
    // 前台窗口绕行原子快照（由后台 Watchdog / Foreground 监听更新，热路径 O(1) 只读）
    bypass_hook: AtomicBool,
    bypass_button_mask: AtomicU32,
    bypass_restrict_to_rect: AtomicBool,
    bypass_rect_left: AtomicI32,
    bypass_rect_top: AtomicI32,
    bypass_rect_right: AtomicI32,
    bypass_rect_bottom: AtomicI32,
    bypass_allow_edge_wheel: AtomicBool,
    /// `#331` SendInput 熔断自动直通位掩码。
    reinject_blocked_button_mask: AtomicU32,
    // 任务栏 / 桌面 0ms 直通位
    bypass_taskbar_right: AtomicBool,
    bypass_taskbar_middle: AtomicBool,
    bypass_taskbar_all: AtomicBool,
    bypass_desktop_right: AtomicBool,
    bypass_desktop_middle: AtomicBool,
    bypass_desktop_all: AtomicBool,
    recent_bypassed_game_hwnd: AtomicUsize,
    left_double_click_armed: AtomicBool,
    worker_active: AtomicBool,
}

impl Default for GestureHookFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureHookFilter {
    pub fn new() -> Self {
        Self {
            ring: RawGestureRing::new_boxed(),
            paused: AtomicBool::new(false),
            screen_record_mode: AtomicBool::new(false),
            configured_trigger_mode: AtomicU8::new(trigger_mode_to_u8(TriggerMode::RightOnly)),
            active_trigger_mask: AtomicU32::new(GestureTriggerMask::RIGHT),
            bound_stroke_suffix_mask: AtomicU32::new(0),
            trigger_button_down: AtomicBool::new(false),
            active_trigger_down: AtomicU8::new(mouse_event_to_u8(MouseEventType::Move)),
            is_tracking: AtomicBool::new(false),
            trigger_down_start_x: AtomicI32::new(0),
            trigger_down_start_y: AtomicI32::new(0),
            trigger_down_timestamp_ms: AtomicU64::new(0),
            trigger_moved_beyond_stroke: AtomicBool::new(false),
            rocker_drag_threshold_px: AtomicI32::new(24),
            hardware_button_mask: AtomicU32::new(0),
            rocker_enabled: AtomicBool::new(true),
            rocker_rl_bound: AtomicBool::new(false),
            rocker_lr_bound: AtomicBool::new(false),
            rocker_rm_bound: AtomicBool::new(false),
            rocker_lm_bound: AtomicBool::new(false),
            rocker_swallow_left_up: AtomicBool::new(false),
            rocker_swallow_right_up: AtomicBool::new(false),
            rocker_swallow_middle_up: AtomicBool::new(false),
            suffix_swallow_x1_up: AtomicBool::new(false),
            suffix_swallow_x2_up: AtomicBool::new(false),
            left_hold_active: AtomicBool::new(false),
            left_hold_start_x: AtomicI32::new(0),
            left_hold_start_y: AtomicI32::new(0),
            left_hold_moved_beyond_limit: AtomicBool::new(false),
            left_down_enqueued: AtomicBool::new(false),
            ignore_next_count: AtomicU32::new(0),
            bypass_modifier_code: AtomicU8::new(GestureBypassModifier::None as u8),
            bypass_hook: AtomicBool::new(false),
            bypass_button_mask: AtomicU32::new(0),
            bypass_restrict_to_rect: AtomicBool::new(false),
            bypass_rect_left: AtomicI32::new(0),
            bypass_rect_top: AtomicI32::new(0),
            bypass_rect_right: AtomicI32::new(0),
            bypass_rect_bottom: AtomicI32::new(0),
            bypass_allow_edge_wheel: AtomicBool::new(false),
            reinject_blocked_button_mask: AtomicU32::new(0),
            bypass_taskbar_right: AtomicBool::new(true),
            bypass_taskbar_middle: AtomicBool::new(false),
            bypass_taskbar_all: AtomicBool::new(false),
            bypass_desktop_right: AtomicBool::new(false),
            bypass_desktop_middle: AtomicBool::new(false),
            bypass_desktop_all: AtomicBool::new(false),
            recent_bypassed_game_hwnd: AtomicUsize::new(0),
            left_double_click_armed: AtomicBool::new(false),
            worker_active: AtomicBool::new(false),
        }
    }

    #[inline]
    pub fn ring(&self) -> &RawGestureRing {
        &self.ring
    }

    pub fn set_worker_active(&self, active: bool) {
        self.worker_active.store(active, Ordering::Release);
    }

    #[inline]
    pub fn is_worker_active(&self) -> bool {
        self.worker_active.load(Ordering::Acquire)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        if paused {
            self.clear_all_swallow_up_flags();
            self.trigger_button_down.store(false, Ordering::Release);
            self.active_trigger_down
                .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
            self.is_tracking.store(false, Ordering::Release);
            self.trigger_moved_beyond_stroke
                .store(false, Ordering::Release);
        }
    }

    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn set_screen_record_mode(&self, active: bool) {
        self.screen_record_mode.store(active, Ordering::Release);
    }

    #[inline]
    pub fn is_screen_record_mode(&self) -> bool {
        self.screen_record_mode.load(Ordering::Acquire)
    }

    pub fn set_trigger_mode(&self, mode: TriggerMode) {
        self.configured_trigger_mode
            .store(trigger_mode_to_u8(mode), Ordering::Release);
    }

    #[inline]
    pub fn trigger_mode(&self) -> TriggerMode {
        trigger_mode_from_u8(self.configured_trigger_mode.load(Ordering::Acquire))
    }

    pub fn set_active_trigger_mask(&self, mask: u32) {
        self.active_trigger_mask.store(mask, Ordering::Release);
    }

    #[inline]
    pub fn active_trigger_mask(&self) -> u32 {
        self.active_trigger_mask.load(Ordering::Acquire)
    }

    pub fn set_bound_stroke_suffix_mask(&self, mask: u32) {
        self.bound_stroke_suffix_mask.store(mask, Ordering::Release);
    }

    #[inline]
    pub fn bound_stroke_suffix_mask(&self) -> u32 {
        self.bound_stroke_suffix_mask.load(Ordering::Acquire)
    }

    pub fn set_rocker_drag_threshold_px(&self, px: i32) {
        self.rocker_drag_threshold_px
            .store(px.clamp(8, 120), Ordering::Release);
    }

    pub fn set_rocker_bindings(
        &self,
        enabled: bool,
        rl: bool,
        lr: bool,
        rm: bool,
        lm: bool,
    ) {
        self.rocker_enabled.store(enabled, Ordering::Release);
        self.rocker_rl_bound.store(rl, Ordering::Release);
        self.rocker_lr_bound.store(lr, Ordering::Release);
        self.rocker_rm_bound.store(rm, Ordering::Release);
        self.rocker_lm_bound.store(lm, Ordering::Release);
    }

    pub fn set_bypass_modifier(&self, modifier: GestureBypassModifier) {
        self.bypass_modifier_code
            .store(modifier as u8, Ordering::Release);
    }

    pub fn set_ignore_next_count(&self, count: u32) {
        self.ignore_next_count.store(count, Ordering::Release);
    }

    pub fn set_left_double_click_armed(&self, armed: bool) {
        self.left_double_click_armed.store(armed, Ordering::Release);
    }

    pub fn set_is_tracking(&self, tracking: bool) {
        self.is_tracking.store(tracking, Ordering::Release);
    }

    #[inline]
    pub fn is_tracking(&self) -> bool {
        self.is_tracking.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_trigger_button_down(&self) -> bool {
        self.trigger_button_down.load(Ordering::Acquire)
    }

    pub fn set_reinject_blocked_button_mask(&self, mask: u32) {
        self.reinject_blocked_button_mask
            .store(mask, Ordering::Release);
    }

    #[inline]
    pub fn reinject_blocked_button_mask(&self) -> u32 {
        self.reinject_blocked_button_mask.load(Ordering::Acquire)
    }

    pub fn set_taskbar_bypass_state(&self, right: bool, middle: bool, all: bool) {
        self.bypass_taskbar_right.store(right, Ordering::Release);
        self.bypass_taskbar_middle.store(middle, Ordering::Release);
        self.bypass_taskbar_all.store(all, Ordering::Release);
    }

    pub fn set_desktop_bypass_state(&self, right: bool, middle: bool, all: bool) {
        self.bypass_desktop_right.store(right, Ordering::Release);
        self.bypass_desktop_middle.store(middle, Ordering::Release);
        self.bypass_desktop_all.store(all, Ordering::Release);
    }

    pub fn set_recent_bypassed_game_hwnd(&self, hwnd: usize) {
        self.recent_bypassed_game_hwnd
            .store(hwnd, Ordering::Release);
    }

    pub fn set_bypass_state_mask(
        &self,
        bypass_all: bool,
        bypass_button_mask: u32,
        restrict_to_rect: bool,
        rect: ScreenRect,
        allow_edge_wheel: bool,
    ) {
        self.bypass_rect_left.store(rect.left, Ordering::Relaxed);
        self.bypass_rect_top.store(rect.top, Ordering::Relaxed);
        self.bypass_rect_right.store(rect.right, Ordering::Relaxed);
        self.bypass_rect_bottom.store(rect.bottom, Ordering::Relaxed);
        self.bypass_restrict_to_rect
            .store(restrict_to_rect, Ordering::Release);
        self.bypass_allow_edge_wheel
            .store(allow_edge_wheel, Ordering::Release);
        self.bypass_button_mask
            .store(bypass_button_mask, Ordering::Release);
        self.bypass_hook.store(bypass_all, Ordering::Release);
    }

    pub fn set_bypass_hook(&self, bypass: bool) {
        self.bypass_hook.store(bypass, Ordering::Release);
        if !bypass {
            self.bypass_button_mask.store(0, Ordering::Release);
            self.bypass_restrict_to_rect.store(false, Ordering::Release);
            self.bypass_allow_edge_wheel.store(false, Ordering::Release);
        }
    }

    #[inline]
    pub fn is_hardware_button_pressed(&self, ev: MouseEventType) -> bool {
        let mask = self.hardware_button_mask.load(Ordering::Acquire);
        let bit = match ev {
            MouseEventType::RightDown | MouseEventType::RightUp => 1u32 << 0,
            MouseEventType::MiddleDown | MouseEventType::MiddleUp => 1u32 << 1,
            MouseEventType::X1Down | MouseEventType::X1Up => 1u32 << 2,
            MouseEventType::X2Down | MouseEventType::X2Up => 1u32 << 3,
            MouseEventType::LeftDown | MouseEventType::LeftUp => 1u32 << 4,
            _ => 0,
        };
        bit != 0 && (mask & bit) != 0
    }

    pub fn clear_swallow_up_for_trigger(&self, down_event: MouseEventType) {
        match down_event {
            MouseEventType::LeftDown => self.rocker_swallow_left_up.store(false, Ordering::Release),
            MouseEventType::RightDown => {
                self.rocker_swallow_right_up.store(false, Ordering::Release);
            }
            MouseEventType::MiddleDown => {
                self.rocker_swallow_middle_up
                    .store(false, Ordering::Release);
            }
            MouseEventType::X1Down => self.suffix_swallow_x1_up.store(false, Ordering::Release),
            MouseEventType::X2Down => self.suffix_swallow_x2_up.store(false, Ordering::Release),
            _ => {}
        }
    }

    pub fn clear_all_swallow_up_flags(&self) {
        self.rocker_swallow_left_up.store(false, Ordering::Release);
        self.rocker_swallow_right_up.store(false, Ordering::Release);
        self.rocker_swallow_middle_up
            .store(false, Ordering::Release);
        self.suffix_swallow_x1_up.store(false, Ordering::Release);
        self.suffix_swallow_x2_up.store(false, Ordering::Release);
        self.left_hold_active.store(false, Ordering::Release);
        self.left_hold_moved_beyond_limit
            .store(false, Ordering::Release);
        self.left_down_enqueued.store(false, Ordering::Release);
    }

    /// 结束/取消一笔手势时安全复位钩子触发态（不损坏仍按住的辅助键配对 UP 吞噬保护）。
    pub fn reset_trigger_state(
        &self,
        preserve_held_auxiliary_swallow: bool,
        probe: Option<&dyn HookPlatformProbe>,
    ) {
        let prev_hw = self.hardware_button_mask.load(Ordering::Acquire);
        self.trigger_button_down.store(false, Ordering::Release);
        self.active_trigger_down
            .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
        self.is_tracking.store(false, Ordering::Release);
        self.trigger_moved_beyond_stroke
            .store(false, Ordering::Release);

        let paused_now = self.paused.load(Ordering::Acquire);
        let should_keep = |bit: u32, vk: u16| -> bool {
            if paused_now || (prev_hw & bit) == 0 {
                return false;
            }
            if preserve_held_auxiliary_swallow {
                return true;
            }
            probe.is_some_and(|p| p.is_vk_physically_down(vk))
        };

        if !should_keep(1u32 << 4, 0x01) {
            self.rocker_swallow_left_up.store(false, Ordering::Release);
            self.left_hold_active.store(false, Ordering::Release);
            self.left_hold_moved_beyond_limit
                .store(false, Ordering::Release);
            self.left_down_enqueued.store(false, Ordering::Release);
        }
        if !should_keep(1u32 << 0, 0x02) {
            self.rocker_swallow_right_up.store(false, Ordering::Release);
        }
        if !should_keep(1u32 << 1, 0x04) {
            self.rocker_swallow_middle_up
                .store(false, Ordering::Release);
        }
        if !should_keep(1u32 << 2, 0x05) {
            self.suffix_swallow_x1_up.store(false, Ordering::Release);
        }
        if !should_keep(1u32 << 3, 0x06) {
            self.suffix_swallow_x2_up.store(false, Ordering::Release);
        }
    }

    fn consume_ignore_next(&self) -> bool {
        let mut cur = self.ignore_next_count.load(Ordering::Acquire);
        while cur > 0 {
            match self.ignore_next_count.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
        false
    }

    fn clear_swallow_up_for_down_msg(&self, msg: u32, mouse_data: u32) {
        match msg {
            WM_LBUTTONDOWN_CODE => self.rocker_swallow_left_up.store(false, Ordering::Release),
            WM_RBUTTONDOWN_CODE => self.rocker_swallow_right_up.store(false, Ordering::Release),
            WM_MBUTTONDOWN_CODE => {
                self.rocker_swallow_middle_up
                    .store(false, Ordering::Release);
            }
            WM_XBUTTONDOWN_CODE => {
                let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                if xbtn == XBUTTON2_ID {
                    self.suffix_swallow_x2_up.store(false, Ordering::Release);
                } else {
                    self.suffix_swallow_x1_up.store(false, Ordering::Release);
                }
            }
            _ => {}
        }
    }

    fn enqueue_left_up_sync_if_needed(
        &self,
        x: i32,
        y: i32,
        mouse_data: u32,
        ts_ms: u64,
        probe: &dyn HookPlatformProbe,
    ) {
        if !self.left_down_enqueued.swap(false, Ordering::AcqRel) {
            return;
        }
        self.ring.push(RawGesturePacket {
            message: WM_LBUTTONUP_CODE | RAW_PACKET_HAS_LEFT_TRUTH_FLAG,
            x,
            y,
            mouse_data,
            timestamp_ms: ts_ms,
        });
        probe.notify_worker();
    }

    fn resolve_authoritative_left_hold(
        &self,
        allow_hw_verify: bool,
        probe: &dyn HookPlatformProbe,
    ) -> bool {
        let mut held = self.left_hold_active.load(Ordering::Acquire);
        if held
            && allow_hw_verify
            && self.worker_active.load(Ordering::Acquire)
            && !probe.is_logical_left_button_physically_down()
        {
            self.left_hold_active.store(false, Ordering::Release);
            self.left_hold_moved_beyond_limit
                .store(false, Ordering::Release);
            self.left_down_enqueued.store(false, Ordering::Release);
            held = false;
        }
        held
    }

    /// 结合激活掩码过滤当前坐标的屏幕边缘触发区域。
    pub fn active_screen_edge_zone(
        &self,
        raw_zone: ScreenEdgeZone,
        event_type: MouseEventType,
    ) -> ScreenEdgeZone {
        if raw_zone == ScreenEdgeZone::None {
            return ScreenEdgeZone::None;
        }
        let mask = self.active_trigger_mask.load(Ordering::Relaxed);
        let is_wheel = matches!(
            event_type,
            MouseEventType::WheelUp | MouseEventType::WheelDown
        );
        match raw_zone {
            ScreenEdgeZone::Top => {
                if is_wheel {
                    if (mask & GestureTriggerMask::EDGE_TOP_WHEEL) != 0 {
                        ScreenEdgeZone::Top
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::RightDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_TOP_SLIDE | GestureTriggerMask::EDGE_TOP_RIGHT))
                        != 0
                    {
                        ScreenEdgeZone::Top
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::MiddleDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_TOP_SLIDE
                            | GestureTriggerMask::EDGE_TOP_MIDDLE
                            | GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK))
                        != 0
                    {
                        ScreenEdgeZone::Top
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::LeftDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_TOP_SLIDE
                            | GestureTriggerMask::EDGE_TOP_LEFT
                            | GestureTriggerMask::LEFT))
                        != 0
                    {
                        ScreenEdgeZone::Top
                    } else {
                        ScreenEdgeZone::None
                    }
                } else {
                    let top_any = GestureTriggerMask::EDGE_TOP_SLIDE
                        | GestureTriggerMask::EDGE_TOP_WHEEL
                        | GestureTriggerMask::EDGE_TOP_RIGHT
                        | GestureTriggerMask::EDGE_TOP_MIDDLE
                        | GestureTriggerMask::EDGE_TOP_LEFT
                        | GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK;
                    if (mask & top_any) != 0 {
                        ScreenEdgeZone::Top
                    } else {
                        ScreenEdgeZone::None
                    }
                }
            }
            ScreenEdgeZone::Bottom => {
                if is_wheel {
                    if (mask & GestureTriggerMask::EDGE_BOTTOM_WHEEL) != 0 {
                        ScreenEdgeZone::Bottom
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::MiddleDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_BOTTOM_SLIDE
                            | GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK))
                        != 0
                    {
                        ScreenEdgeZone::Bottom
                    } else {
                        ScreenEdgeZone::None
                    }
                } else {
                    let bits = if event_type == MouseEventType::LeftDown {
                        GestureTriggerMask::EDGE_BOTTOM_SLIDE | GestureTriggerMask::LEFT
                    } else {
                        GestureTriggerMask::EDGE_BOTTOM_SLIDE
                    };
                    if (mask & bits) != 0 {
                        ScreenEdgeZone::Bottom
                    } else {
                        ScreenEdgeZone::None
                    }
                }
            }
            ScreenEdgeZone::Left => {
                if is_wheel {
                    if (mask & GestureTriggerMask::EDGE_LEFT_WHEEL) != 0 {
                        ScreenEdgeZone::Left
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::MiddleDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_LEFT_SLIDE
                            | GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK))
                        != 0
                    {
                        ScreenEdgeZone::Left
                    } else {
                        ScreenEdgeZone::None
                    }
                } else {
                    let bits = if event_type == MouseEventType::LeftDown {
                        GestureTriggerMask::EDGE_LEFT_SLIDE | GestureTriggerMask::LEFT
                    } else {
                        GestureTriggerMask::EDGE_LEFT_SLIDE
                    };
                    if (mask & bits) != 0 {
                        ScreenEdgeZone::Left
                    } else {
                        ScreenEdgeZone::None
                    }
                }
            }
            ScreenEdgeZone::Right => {
                if is_wheel {
                    if (mask & GestureTriggerMask::EDGE_RIGHT_WHEEL) != 0 {
                        ScreenEdgeZone::Right
                    } else {
                        ScreenEdgeZone::None
                    }
                } else if event_type == MouseEventType::MiddleDown {
                    if (mask
                        & (GestureTriggerMask::EDGE_RIGHT_SLIDE
                            | GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK))
                        != 0
                    {
                        ScreenEdgeZone::Right
                    } else {
                        ScreenEdgeZone::None
                    }
                } else {
                    let bits = if event_type == MouseEventType::LeftDown {
                        GestureTriggerMask::EDGE_RIGHT_SLIDE | GestureTriggerMask::LEFT
                    } else {
                        GestureTriggerMask::EDGE_RIGHT_SLIDE
                    };
                    if (mask & bits) != 0 {
                        ScreenEdgeZone::Right
                    } else {
                        ScreenEdgeZone::None
                    }
                }
            }
            ScreenEdgeZone::None => ScreenEdgeZone::None,
        }
    }

    fn should_bypass_at_point(&self, x: i32, y: i32, msg: u32, mouse_data: u32) -> bool {
        // 1. `#331` SendInput 拦截自动熔断直通位（全局生效，直到设置页重置）
        let reinject_blocked = self.reinject_blocked_button_mask.load(Ordering::Acquire);
        if reinject_blocked != 0
            && should_bypass_foreground_event_mask(
                false,
                reinject_blocked,
                false,
                TrackPoint::new(x, y),
                ScreenRect::default(),
                msg,
                mouse_data,
            )
        {
            return true;
        }
        // 2. 前台全屏游戏 / 远控 VM / 专业软件 / 禁用名单绕行
        let bypass_all = self.bypass_hook.load(Ordering::Acquire);
        let bypass_mask = self.bypass_button_mask.load(Ordering::Acquire);
        if !bypass_all && bypass_mask == 0 {
            return false;
        }
        let restrict = self.bypass_restrict_to_rect.load(Ordering::Acquire);
        let rect = ScreenRect::new(
            self.bypass_rect_left.load(Ordering::Relaxed),
            self.bypass_rect_top.load(Ordering::Relaxed),
            self.bypass_rect_right.load(Ordering::Relaxed),
            self.bypass_rect_bottom.load(Ordering::Relaxed),
        );
        should_bypass_foreground_event_mask(
            bypass_all,
            bypass_mask,
            restrict,
            TrackPoint::new(x, y),
            rect,
            msg,
            mouse_data,
        )
    }

    /// **热路径核心入口**（运行于独立 `TIME_CRITICAL` `WH_MOUSE_LL` 线程）：
    /// - 返回 `true` 表示吞噬该事件（不向下游传递）；
    /// - 返回 `false` 表示原生放行（`WM_MOUSEMOVE` **永远**返回 `false`！）。
    pub fn handle_raw_mouse_event(
        &self,
        msg: u32,
        x: i32,
        y: i32,
        mouse_data: u32,
        timestamp_ms: u64,
        probe: &dyn HookPlatformProbe,
    ) -> bool {
        // 实时维护真实硬件按键按下掩码（不受 cancelTracking/resetTriggerState 重置）
        match msg {
            WM_RBUTTONDOWN_CODE => {
                self.hardware_button_mask.fetch_or(1u32 << 0, Ordering::Release);
            }
            WM_RBUTTONUP_CODE => {
                self.hardware_button_mask
                    .fetch_and(!(1u32 << 0), Ordering::Release);
            }
            WM_MBUTTONDOWN_CODE => {
                self.hardware_button_mask.fetch_or(1u32 << 1, Ordering::Release);
            }
            WM_MBUTTONUP_CODE => {
                self.hardware_button_mask
                    .fetch_and(!(1u32 << 1), Ordering::Release);
            }
            WM_XBUTTONDOWN_CODE => {
                let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                let bit = if xbtn == XBUTTON2_ID { 1u32 << 3 } else { 1u32 << 2 };
                self.hardware_button_mask.fetch_or(bit, Ordering::Release);
            }
            WM_XBUTTONUP_CODE => {
                let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                let bit = if xbtn == XBUTTON2_ID { 1u32 << 3 } else { 1u32 << 2 };
                self.hardware_button_mask.fetch_and(!bit, Ordering::Release);
            }
            WM_LBUTTONDOWN_CODE => {
                self.hardware_button_mask.fetch_or(1u32 << 4, Ordering::Release);
            }
            WM_LBUTTONUP_CODE => {
                self.hardware_button_mask
                    .fetch_and(!(1u32 << 4), Ordering::Release);
            }
            _ => {}
        }

        // 0a-guard. 暂停态绝对直通（0ms 放行，不吞任何正常按键配对 UP，并同步复位残留触发态防止恢复后误吞左右键）
        if self.paused.load(Ordering::Acquire) {
            self.clear_swallow_up_for_down_msg(msg, mouse_data);
            if matches!(msg, WM_LBUTTONDOWN_CODE | WM_LBUTTONUP_CODE) {
                self.left_hold_active.store(false, Ordering::Release);
                self.left_hold_moved_beyond_limit
                    .store(false, Ordering::Release);
            }
            if msg == WM_LBUTTONUP_CODE {
                self.enqueue_left_up_sync_if_needed(x, y, mouse_data, timestamp_ms, probe);
            }
            if matches!(
                msg,
                WM_LBUTTONUP_CODE | WM_RBUTTONUP_CODE | WM_MBUTTONUP_CODE | WM_XBUTTONUP_CODE
            ) {
                self.clear_all_swallow_up_flags();
                self.trigger_button_down.store(false, Ordering::Release);
                self.active_trigger_down
                    .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                self.trigger_down_timestamp_ms.store(0, Ordering::Release);
                self.trigger_moved_beyond_stroke
                    .store(false, Ordering::Release);
            }
            return false;
        }

        // 0a-heal. 僵尸触发态自愈：
        // 若此前因跨桌面/UAC/暂停丢失触发键 UP，导致 hardware_button_mask 已清零、超时 >15s、
        // 或同一触发键再次收到物理 DOWN，立刻复位残留 trigger_button_down，杜绝摇杆/后缀误吞后续左右键！
        if self.trigger_button_down.load(Ordering::Acquire) {
            let active_trig =
                mouse_event_from_u8(self.active_trigger_down.load(Ordering::Acquire));
            let same_down_reentry = (msg == WM_RBUTTONDOWN_CODE
                && active_trig == MouseEventType::RightDown)
                || (msg == WM_MBUTTONDOWN_CODE && active_trig == MouseEventType::MiddleDown)
                || (msg == WM_XBUTTONDOWN_CODE && {
                    let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                    (xbtn == XBUTTON1_ID && active_trig == MouseEventType::X1Down)
                        || (xbtn == XBUTTON2_ID && active_trig == MouseEventType::X2Down)
                });
            let hw_released = !self.is_hardware_button_pressed(active_trig)
                && !matches!(
                    msg,
                    WM_RBUTTONUP_CODE | WM_MBUTTONUP_CODE | WM_XBUTTONUP_CODE | WM_LBUTTONUP_CODE
                );
            let down_ts = self.trigger_down_timestamp_ms.load(Ordering::Acquire);
            let timed_out = down_ts > 0
                && timestamp_ms > down_ts
                && timestamp_ms.saturating_sub(down_ts) > 15_000;
            if same_down_reentry || hw_released || timed_out {
                self.trigger_button_down.store(false, Ordering::Release);
                self.active_trigger_down
                    .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                self.trigger_down_timestamp_ms.store(0, Ordering::Release);
                self.trigger_moved_beyond_stroke
                    .store(false, Ordering::Release);
            }
        }

        // 0a. 摇杆与轨迹后缀配对按键 UP 优先成对吞噬，杜绝孤立 UP 泄漏
        let swallow_paired_x_up = msg == WM_XBUTTONUP_CODE && {
            let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
            if xbtn == XBUTTON2_ID {
                self.suffix_swallow_x2_up.swap(false, Ordering::AcqRel)
            } else {
                self.suffix_swallow_x1_up.swap(false, Ordering::AcqRel)
            }
        };
        if (msg == WM_LBUTTONUP_CODE && self.rocker_swallow_left_up.swap(false, Ordering::AcqRel))
            || (msg == WM_RBUTTONUP_CODE
                && self.rocker_swallow_right_up.swap(false, Ordering::AcqRel))
            || (msg == WM_MBUTTONUP_CODE
                && self.rocker_swallow_middle_up.swap(false, Ordering::AcqRel))
            || swallow_paired_x_up
        {
            if msg == WM_LBUTTONUP_CODE {
                self.left_hold_active.store(false, Ordering::Release);
                self.left_hold_moved_beyond_limit
                    .store(false, Ordering::Release);
                self.left_down_enqueued.store(false, Ordering::Release);
            }
            let paired_left_truth = if msg == WM_LBUTTONUP_CODE {
                false
            } else {
                self.resolve_authoritative_left_hold(true, probe)
            };
            self.ring.push(RawGesturePacket {
                message: (msg & RAW_PACKET_MESSAGE_MASK)
                    | RAW_PACKET_DOWN_SUPPRESSED_FLAG
                    | RAW_PACKET_HAS_LEFT_TRUTH_FLAG
                    | if paired_left_truth {
                        RAW_PACKET_LEFT_HOLD_TRUTH_FLAG
                    } else {
                        0
                    },
                x,
                y,
                mouse_data,
                timestamp_ms,
            });
            probe.notify_worker();
            return true;
        }

        let trigger_down_before = self.trigger_button_down.load(Ordering::Relaxed);
        let tracking_before = self.is_tracking.load(Ordering::Relaxed);
        let in_screen_record = self.screen_record_mode.load(Ordering::Acquire);

        // 0b-wheel. 滚轮热路径 O(1) 直通：非追踪态且未开启边缘滚轮（或不在边缘）直接放行
        if msg == WM_MOUSEWHEEL_CODE && !trigger_down_before && !tracking_before {
            let active_mask = self.active_trigger_mask.load(Ordering::Relaxed);
            if (active_mask & GestureTriggerMask::ANY_EDGE_WHEEL) == 0 {
                return false;
            }
            let delta = ((mouse_data >> 16) as i16) as i32;
            let wheel_ty = if delta > 0 {
                MouseEventType::WheelUp
            } else {
                MouseEventType::WheelDown
            };
            let raw_edge = probe.detect_screen_edge(x, y);
            if self.active_screen_edge_zone(raw_edge, wheel_ty) == ScreenEdgeZone::None {
                return false;
            }
        }

        // 0b. O(1) 维护触发位移与左键摇杆 6px 防误伤护栏
        let mut left_just_exceeded_rocker_limit = false;
        if msg == WM_LBUTTONUP_CODE {
            self.left_hold_active.store(false, Ordering::Release);
            self.left_hold_moved_beyond_limit
                .store(false, Ordering::Release);
        } else if msg == WM_MOUSEMOVE_CODE {
            if trigger_down_before
                && !self.trigger_moved_beyond_stroke.load(Ordering::Relaxed)
            {
                let dx = i64::from(x) - i64::from(self.trigger_down_start_x.load(Ordering::Relaxed));
                let dy = i64::from(y) - i64::from(self.trigger_down_start_y.load(Ordering::Relaxed));
                let thresh = i64::from(self.rocker_drag_threshold_px.load(Ordering::Relaxed).max(8));
                if dx * dx + dy * dy >= thresh * thresh {
                    self.trigger_moved_beyond_stroke
                        .store(true, Ordering::Release);
                }
            }
            if self.left_hold_active.load(Ordering::Relaxed)
                && !self.left_hold_moved_beyond_limit.load(Ordering::Relaxed)
            {
                let start = TrackPoint::new(
                    self.left_hold_start_x.load(Ordering::Relaxed),
                    self.left_hold_start_y.load(Ordering::Relaxed),
                );
                if !is_within_rocker_left_move_limit(start, TrackPoint::new(x, y)) {
                    self.left_hold_moved_beyond_limit
                        .store(true, Ordering::Release);
                    left_just_exceeded_rocker_limit = true;
                }
            }
        }

        // 0c. 临时绕行修饰键（如按住 Shift 跳过手势）
        if !in_screen_record
            && !trigger_down_before
            && !tracking_before
            && msg != WM_MOUSEMOVE_CODE
        {
            let bypass_mod = GestureBypassModifier::from_u8(
                self.bypass_modifier_code.load(Ordering::Acquire),
            );
            if bypass_mod != GestureBypassModifier::None
                && probe.is_bypass_modifier_pressed(bypass_mod)
            {
                self.clear_swallow_up_for_down_msg(msg, mouse_data);
                if msg == WM_LBUTTONDOWN_CODE {
                    self.left_hold_active.store(false, Ordering::Release);
                    self.left_hold_moved_beyond_limit
                        .store(false, Ordering::Release);
                } else if msg == WM_LBUTTONUP_CODE {
                    self.enqueue_left_up_sync_if_needed(x, y, mouse_data, timestamp_ms, probe);
                }
                return false;
            }
        }

        // 0. 自身交互浮层豁免 + 任务栏 / 桌面 / 系统托盘菜单 0ms 原生放行（1000Hz Move 与普通左键点击零开销）
        let is_potential_trigger = matches!(
            msg,
            WM_RBUTTONDOWN_CODE | WM_MBUTTONDOWN_CODE | WM_XBUTTONDOWN_CODE | WM_MOUSEWHEEL_CODE
        ) || (msg == WM_LBUTTONDOWN_CODE && {
            let mask = self.active_trigger_mask.load(Ordering::Relaxed);
            (mask & GestureTriggerMask::LEFT) != 0
                || ((mask & (GestureTriggerMask::EDGE_TOP_LEFT | GestureTriggerMask::ANY_EDGE)) != 0
                    && self.active_screen_edge_zone(
                        probe.detect_screen_edge(x, y),
                        MouseEventType::LeftDown,
                    ) != ScreenEdgeZone::None)
        });
        if is_potential_trigger && !trigger_down_before && !tracking_before {
            let pt_cls = probe.classify_point(x, y);
            let recent_game = self.recent_bypassed_game_hwnd.load(Ordering::Acquire);
            let is_recent_game = recent_game != 0 && pt_cls.root_hwnd == recent_game;
            if should_bypass_hook_for_target_window(
                pt_cls.is_exempt_overlay,
                pt_cls.is_transient_shell_menu,
                pt_cls.is_taskbar_host,
                msg,
                self.bypass_taskbar_right.load(Ordering::Acquire),
                self.bypass_taskbar_middle.load(Ordering::Acquire),
                self.bypass_taskbar_all.load(Ordering::Acquire),
                pt_cls.is_desktop_host,
                self.bypass_desktop_right.load(Ordering::Acquire),
                self.bypass_desktop_middle.load(Ordering::Acquire),
                self.bypass_desktop_all.load(Ordering::Acquire),
                is_recent_game,
            ) {
                self.clear_swallow_up_for_down_msg(msg, mouse_data);
                if msg == WM_LBUTTONDOWN_CODE {
                    self.left_hold_active.store(false, Ordering::Release);
                    self.left_hold_moved_beyond_limit
                        .store(false, Ordering::Release);
                }
                return false;
            }
        }

        // 0d. 前台全屏游戏 / 远控 VM / CAD·UG·EDA·3D / ScopeRule 禁用 / `#331` SendInput 熔断 0ms 原生放行
        if !trigger_down_before
            && !tracking_before
            && self.should_bypass_at_point(x, y, msg, mouse_data)
        {
            let mut allow_remote_edge_wheel = false;
            if msg == WM_MOUSEWHEEL_CODE && self.bypass_allow_edge_wheel.load(Ordering::Acquire) {
                let delta = ((mouse_data >> 16) as i16) as i32;
                let wty = if delta > 0 {
                    MouseEventType::WheelUp
                } else {
                    MouseEventType::WheelDown
                };
                allow_remote_edge_wheel =
                    self.active_screen_edge_zone(probe.detect_screen_edge(x, y), wty)
                        != ScreenEdgeZone::None;
            }
            let mut allow_edge_middle_click = false;
            if !self.bypass_hook.load(Ordering::Acquire)
                && msg == WM_MBUTTONDOWN_CODE
                && (self.reinject_blocked_button_mask.load(Ordering::Acquire)
                    & GestureTriggerMask::MIDDLE)
                    == 0
            {
                let mask = self.active_trigger_mask.load(Ordering::Relaxed);
                if (mask & GestureTriggerMask::ANY_EDGE_MIDDLE_CLICK) != 0 {
                    let zone = self.active_screen_edge_zone(
                        probe.detect_screen_edge(x, y),
                        MouseEventType::MiddleDown,
                    );
                    let edge_bit = edge_middle_click_mask_for_zone(zone);
                    if edge_bit != GestureTriggerMask::NONE
                        && (mask & edge_bit) != 0
                        && (self.bypass_button_mask.load(Ordering::Acquire) & edge_bit) == 0
                    {
                        allow_edge_middle_click = true;
                    }
                }
            }
            if !allow_remote_edge_wheel && !allow_edge_middle_click {
                self.clear_swallow_up_for_down_msg(msg, mouse_data);
                if msg == WM_LBUTTONDOWN_CODE {
                    self.left_hold_active.store(false, Ordering::Release);
                    self.left_hold_moved_beyond_limit
                        .store(false, Ordering::Release);
                } else if msg == WM_LBUTTONUP_CODE {
                    self.enqueue_left_up_sync_if_needed(x, y, mouse_data, timestamp_ms, probe);
                }
                return false;
            }
        }

        // 1. 纯原子无锁拦截状态机（WM_MOUSEMOVE 绝对返回 false！）
        let gesture_enabled = !self.paused.load(Ordering::Relaxed);
        let bound_suffix_mask = self.bound_stroke_suffix_mask.load(Ordering::Acquire);
        let check_moved_beyond = |active_tracking: bool| -> bool {
            let mut moved = self.trigger_moved_beyond_stroke.load(Ordering::Acquire);
            if active_tracking && !moved {
                let dx = i64::from(x) - i64::from(self.trigger_down_start_x.load(Ordering::Relaxed));
                let dy = i64::from(y) - i64::from(self.trigger_down_start_y.load(Ordering::Relaxed));
                let thresh = i64::from(self.rocker_drag_threshold_px.load(Ordering::Relaxed).max(8));
                if dx * dx + dy * dy >= thresh * thresh {
                    moved = true;
                    self.trigger_moved_beyond_stroke
                        .store(true, Ordering::Release);
                }
            }
            moved
        };

        let mut should_capture = false;
        match msg {
            WM_MOUSEMOVE_CODE => {
                // 铁律：鼠标移动绝不拦截！否则物理光标在屏幕上直接钉死不动！
                should_capture = false;
            }
            WM_RBUTTONDOWN_CODE => {
                let was_down = self.trigger_button_down.load(Ordering::Relaxed);
                let active_trig =
                    mouse_event_from_u8(self.active_trigger_down.load(Ordering::Relaxed));
                if was_down && active_trig != MouseEventType::RightDown {
                    let moved = check_moved_beyond(true);
                    if gesture_enabled
                        && can_trigger_stroke_suffix(
                            bound_suffix_mask,
                            active_trig,
                            MouseEventType::RightDown,
                            moved,
                            in_screen_record,
                        )
                    {
                        self.rocker_swallow_right_up.store(true, Ordering::Release);
                        should_capture = true;
                    } else {
                        self.rocker_swallow_right_up.store(false, Ordering::Release);
                        self.trigger_button_down.store(false, Ordering::Release);
                        self.active_trigger_down
                            .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                        self.trigger_moved_beyond_stroke
                            .store(false, Ordering::Release);
                        should_capture = false;
                    }
                } else {
                    let mask = self.active_trigger_mask.load(Ordering::Relaxed);
                    let rocker_ready_lr = if in_screen_record {
                        (mask & GestureTriggerMask::RIGHT) != 0
                    } else {
                        self.rocker_enabled.load(Ordering::Acquire)
                    };
                    if gesture_enabled
                        && !was_down
                        && rocker_ready_lr
                        && self.resolve_authoritative_left_hold(true, probe)
                    {
                        let left_start = TrackPoint::new(
                            self.left_hold_start_x.load(Ordering::Relaxed),
                            self.left_hold_start_y.load(Ordering::Relaxed),
                        );
                        let within = !self.left_hold_moved_beyond_limit.load(Ordering::Acquire)
                            && is_within_rocker_left_move_limit(left_start, TrackPoint::new(x, y));
                        let lr_allowed =
                            in_screen_record || self.rocker_lr_bound.load(Ordering::Acquire);
                        if can_trigger_left_right_rocker(true, lr_allowed, true, within, false) {
                            if !in_screen_record && self.consume_ignore_next() {
                                self.clear_swallow_up_for_down_msg(msg, mouse_data);
                                return false;
                            }
                            self.rocker_swallow_right_up.store(true, Ordering::Release);
                            should_capture = true;
                        } else {
                            self.rocker_swallow_right_up.store(false, Ordering::Release);
                            should_capture = false;
                        }
                    } else {
                        self.rocker_swallow_right_up.store(false, Ordering::Release);
                        let mode = self.trigger_mode();
                        let right_allowed = (mask & GestureTriggerMask::RIGHT) != 0
                            || ((mask & GestureTriggerMask::ANY_EDGE) != 0
                                && self.active_screen_edge_zone(
                                    probe.detect_screen_edge(x, y),
                                    MouseEventType::RightDown,
                                ) != ScreenEdgeZone::None);
                        let mode_allowed = matches!(
                            mode,
                            TriggerMode::RightOnly | TriggerMode::Both | TriggerMode::All
                        );
                        if gesture_enabled && !was_down && right_allowed && mode_allowed {
                            if !in_screen_record && self.consume_ignore_next() {
                                return false;
                            }
                            self.trigger_down_start_x.store(x, Ordering::Relaxed);
                            self.trigger_down_start_y.store(y, Ordering::Relaxed);
                            self.trigger_down_timestamp_ms
                                .store(timestamp_ms, Ordering::Release);
                            self.trigger_moved_beyond_stroke
                                .store(false, Ordering::Release);
                            self.active_trigger_down.store(
                                mouse_event_to_u8(MouseEventType::RightDown),
                                Ordering::Release,
                            );
                            self.trigger_button_down.store(true, Ordering::Release);
                            should_capture = true;
                        }
                    }
                }
            }
            WM_RBUTTONUP_CODE => {
                if self.trigger_button_down.load(Ordering::Acquire)
                    && mouse_event_from_u8(self.active_trigger_down.load(Ordering::Acquire))
                        == MouseEventType::RightDown
                {
                    should_capture = gesture_enabled;
                    self.trigger_button_down.store(false, Ordering::Release);
                    self.active_trigger_down
                        .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                    self.trigger_moved_beyond_stroke
                        .store(false, Ordering::Release);
                }
            }
            WM_MBUTTONDOWN_CODE => {
                let was_down = self.trigger_button_down.load(Ordering::Relaxed);
                let active_trig =
                    mouse_event_from_u8(self.active_trigger_down.load(Ordering::Relaxed));
                let right_tracking = was_down && active_trig == MouseEventType::RightDown;
                let moved = check_moved_beyond(was_down);
                let rocker_on =
                    gesture_enabled && (in_screen_record || self.rocker_enabled.load(Ordering::Acquire));
                let rm_allowed = in_screen_record || self.rocker_rm_bound.load(Ordering::Acquire);
                let trigger_middle_combo = can_trigger_right_middle_rocker(
                    rocker_on,
                    rm_allowed,
                    right_tracking,
                    moved,
                    false,
                ) || (gesture_enabled
                    && was_down
                    && active_trig != MouseEventType::MiddleDown
                    && can_trigger_stroke_suffix(
                        bound_suffix_mask,
                        active_trig,
                        MouseEventType::MiddleDown,
                        moved,
                        in_screen_record,
                    ));
                if trigger_middle_combo {
                    self.rocker_swallow_middle_up.store(true, Ordering::Release);
                    should_capture = true;
                } else {
                    self.rocker_swallow_middle_up.store(false, Ordering::Release);
                    if was_down && active_trig != MouseEventType::MiddleDown {
                        self.trigger_button_down.store(false, Ordering::Release);
                        self.active_trigger_down
                            .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                        self.trigger_moved_beyond_stroke
                            .store(false, Ordering::Release);
                        should_capture = false;
                    } else {
                        let mask = self.active_trigger_mask.load(Ordering::Relaxed);
                        let rocker_ready_lm = if in_screen_record {
                            (mask & (GestureTriggerMask::RIGHT | GestureTriggerMask::MIDDLE)) != 0
                        } else {
                            self.rocker_enabled.load(Ordering::Acquire)
                        };
                        if gesture_enabled
                            && !was_down
                            && rocker_ready_lm
                            && self.resolve_authoritative_left_hold(true, probe)
                        {
                            let left_start = TrackPoint::new(
                                self.left_hold_start_x.load(Ordering::Relaxed),
                                self.left_hold_start_y.load(Ordering::Relaxed),
                            );
                            let within = !self.left_hold_moved_beyond_limit.load(Ordering::Acquire)
                                && is_within_rocker_left_move_limit(
                                    left_start,
                                    TrackPoint::new(x, y),
                                );
                            let lm_allowed =
                                in_screen_record || self.rocker_lm_bound.load(Ordering::Acquire);
                            if can_trigger_left_middle_rocker(
                                true,
                                lm_allowed,
                                true,
                                within,
                                false,
                            ) {
                                if !in_screen_record && self.consume_ignore_next() {
                                    self.clear_swallow_up_for_down_msg(msg, mouse_data);
                                    return false;
                                }
                                self.rocker_swallow_middle_up.store(true, Ordering::Release);
                                should_capture = true;
                            }
                        } else {
                            let mode = self.trigger_mode();
                            let edge_zone = if (mask & GestureTriggerMask::ANY_EDGE) != 0 {
                                self.active_screen_edge_zone(
                                    probe.detect_screen_edge(x, y),
                                    MouseEventType::MiddleDown,
                                )
                            } else {
                                ScreenEdgeZone::None
                            };
                            let edge_mid_ok = is_edge_middle_click_allowed(mask, edge_zone)
                                || is_edge_middle_slide_allowed(mask, edge_zone);
                            let mid_ok = (mask & GestureTriggerMask::MIDDLE) != 0
                                || edge_zone != ScreenEdgeZone::None;
                            let mode_ok = edge_mid_ok
                                || matches!(
                                    mode,
                                    TriggerMode::MiddleOnly | TriggerMode::Both | TriggerMode::All
                                );
                            if gesture_enabled && !was_down && mid_ok && mode_ok {
                                if !in_screen_record && self.consume_ignore_next() {
                                    return false;
                                }
                                self.trigger_down_start_x.store(x, Ordering::Relaxed);
                                self.trigger_down_start_y.store(y, Ordering::Relaxed);
                                self.trigger_down_timestamp_ms
                                    .store(timestamp_ms, Ordering::Release);
                                self.trigger_moved_beyond_stroke
                                    .store(false, Ordering::Release);
                                self.active_trigger_down.store(
                                    mouse_event_to_u8(MouseEventType::MiddleDown),
                                    Ordering::Release,
                                );
                                self.trigger_button_down.store(true, Ordering::Release);
                                should_capture = true;
                            }
                        }
                    }
                }
            }
            WM_MBUTTONUP_CODE => {
                if self.trigger_button_down.load(Ordering::Acquire)
                    && mouse_event_from_u8(self.active_trigger_down.load(Ordering::Acquire))
                        == MouseEventType::MiddleDown
                {
                    should_capture = gesture_enabled;
                    self.trigger_button_down.store(false, Ordering::Release);
                    self.active_trigger_down
                        .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                    self.trigger_moved_beyond_stroke
                        .store(false, Ordering::Release);
                }
            }
            WM_XBUTTONDOWN_CODE => {
                let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                let ty = if xbtn == XBUTTON2_ID {
                    MouseEventType::X2Down
                } else {
                    MouseEventType::X1Down
                };
                let was_down = self.trigger_button_down.load(Ordering::Relaxed);
                let active_trig =
                    mouse_event_from_u8(self.active_trigger_down.load(Ordering::Relaxed));
                if was_down && active_trig != ty {
                    let moved = check_moved_beyond(true);
                    if gesture_enabled
                        && can_trigger_stroke_suffix(
                            bound_suffix_mask,
                            active_trig,
                            ty,
                            moved,
                            in_screen_record,
                        )
                    {
                        if ty == MouseEventType::X2Down {
                            self.suffix_swallow_x2_up.store(true, Ordering::Release);
                        } else {
                            self.suffix_swallow_x1_up.store(true, Ordering::Release);
                        }
                        should_capture = true;
                    } else {
                        self.clear_swallow_up_for_down_msg(msg, mouse_data);
                        self.trigger_button_down.store(false, Ordering::Release);
                        self.active_trigger_down
                            .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                        self.trigger_moved_beyond_stroke
                            .store(false, Ordering::Release);
                    }
                } else {
                    self.clear_swallow_up_for_down_msg(msg, mouse_data);
                    let mode = self.trigger_mode();
                    let mask = self.active_trigger_mask.load(Ordering::Relaxed);
                    let allow_x = matches!(mode, TriggerMode::Both | TriggerMode::All)
                        || (mode == TriggerMode::X1Only && xbtn == XBUTTON1_ID)
                        || (mode == TriggerMode::X2Only && xbtn == XBUTTON2_ID);
                    let x_allowed = (xbtn == XBUTTON1_ID && (mask & GestureTriggerMask::X1) != 0)
                        || (xbtn == XBUTTON2_ID && (mask & GestureTriggerMask::X2) != 0)
                        || ((mask & GestureTriggerMask::ANY_EDGE) != 0
                            && self.active_screen_edge_zone(probe.detect_screen_edge(x, y), ty)
                                != ScreenEdgeZone::None);
                    if gesture_enabled && !was_down && allow_x && x_allowed {
                        if !in_screen_record && self.consume_ignore_next() {
                            return false;
                        }
                        self.trigger_down_start_x.store(x, Ordering::Relaxed);
                        self.trigger_down_start_y.store(y, Ordering::Relaxed);
                        self.trigger_down_timestamp_ms
                            .store(timestamp_ms, Ordering::Release);
                        self.trigger_moved_beyond_stroke
                            .store(false, Ordering::Release);
                        self.active_trigger_down
                            .store(mouse_event_to_u8(ty), Ordering::Release);
                        self.trigger_button_down.store(true, Ordering::Release);
                        should_capture = true;
                    }
                }
            }
            WM_XBUTTONUP_CODE => {
                let xbtn = ((mouse_data >> 16) & 0xFFFF) as u16;
                if self.trigger_button_down.load(Ordering::Acquire) {
                    let active =
                        mouse_event_from_u8(self.active_trigger_down.load(Ordering::Acquire));
                    if (active == MouseEventType::X1Down && xbtn == XBUTTON1_ID)
                        || (active == MouseEventType::X2Down && xbtn == XBUTTON2_ID)
                    {
                        should_capture = gesture_enabled;
                        self.trigger_button_down.store(false, Ordering::Release);
                        self.active_trigger_down
                            .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                        self.trigger_moved_beyond_stroke
                            .store(false, Ordering::Release);
                    }
                }
            }
            WM_LBUTTONDOWN_CODE => {
                let was_down = self.trigger_button_down.load(Ordering::Relaxed);
                let active_trig =
                    mouse_event_from_u8(self.active_trigger_down.load(Ordering::Relaxed));
                let right_tracking = was_down && active_trig == MouseEventType::RightDown;
                let moved = check_moved_beyond(was_down);
                let rocker_on =
                    gesture_enabled && (in_screen_record || self.rocker_enabled.load(Ordering::Acquire));
                let rl_allowed = in_screen_record || self.rocker_rl_bound.load(Ordering::Acquire);
                let trigger_left_combo = can_trigger_right_left_rocker(
                    rocker_on,
                    rl_allowed,
                    right_tracking,
                    moved,
                    false,
                ) || (gesture_enabled
                    && was_down
                    && active_trig != MouseEventType::LeftDown
                    && can_trigger_stroke_suffix(
                        bound_suffix_mask,
                        active_trig,
                        MouseEventType::LeftDown,
                        moved,
                        in_screen_record,
                    ));
                if trigger_left_combo {
                    self.rocker_swallow_left_up.store(true, Ordering::Release);
                    should_capture = true;
                } else {
                    self.rocker_swallow_left_up.store(false, Ordering::Release);
                    self.trigger_button_down.store(false, Ordering::Release);
                    self.active_trigger_down
                        .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                    self.trigger_moved_beyond_stroke
                        .store(false, Ordering::Release);
                    // 左键普通按下 100% 穿透放行
                    should_capture = false;
                    if gesture_enabled
                        && !was_down
                        && (in_screen_record || self.rocker_enabled.load(Ordering::Acquire))
                    {
                        self.left_hold_start_x.store(x, Ordering::Relaxed);
                        self.left_hold_start_y.store(y, Ordering::Relaxed);
                        self.left_hold_moved_beyond_limit
                            .store(false, Ordering::Release);
                        self.left_hold_active.store(true, Ordering::Release);
                    }
                }
            }
            WM_LBUTTONUP_CODE => {
                if self.trigger_button_down.load(Ordering::Acquire)
                    && mouse_event_from_u8(self.active_trigger_down.load(Ordering::Acquire))
                        == MouseEventType::LeftDown
                {
                    self.trigger_button_down.store(false, Ordering::Release);
                    self.active_trigger_down
                        .store(mouse_event_to_u8(MouseEventType::Move), Ordering::Release);
                    self.trigger_moved_beyond_stroke
                        .store(false, Ordering::Release);
                }
                should_capture = false;
            }
            WM_MOUSEWHEEL_CODE if gesture_enabled => {
                if self.trigger_button_down.load(Ordering::Relaxed) {
                    should_capture = true;
                } else {
                    let delta = ((mouse_data >> 16) as i16) as i32;
                    let wheel_ty = if delta > 0 {
                        MouseEventType::WheelUp
                    } else {
                        MouseEventType::WheelDown
                    };
                    if self.active_screen_edge_zone(probe.detect_screen_edge(x, y), wheel_ty)
                        != ScreenEdgeZone::None
                    {
                        if !in_screen_record && self.consume_ignore_next() {
                            return false;
                        }
                        should_capture = true;
                    }
                }
            }
            _ => {}
        }

        // 铁律兜底：未吞噬 DOWN 时必清该键配对 UP 吞噬位
        if !should_capture {
            self.clear_swallow_up_for_down_msg(msg, mouse_data);
        }

        // 2. 仅在有意义的离散事件、活跃追踪移动、或左键越界瞬间入队 SPSC（平时 1000Hz 空移 0 入队 0 唤醒）
        let left_hold_truth = if msg == WM_LBUTTONUP_CODE {
            false
        } else {
            self.resolve_authoritative_left_hold(msg != WM_LBUTTONDOWN_CODE, probe)
        };
        let need_enqueue = (msg != WM_MOUSEMOVE_CODE)
            || left_just_exceeded_rocker_limit
            || trigger_down_before
            || tracking_before
            || self.trigger_button_down.load(Ordering::Relaxed)
            || self.is_tracking.load(Ordering::Relaxed)
            || (self.left_double_click_armed.load(Ordering::Relaxed)
                && matches!(msg, WM_LBUTTONDOWN_CODE | WM_LBUTTONUP_CODE));
        if need_enqueue {
            if msg == WM_LBUTTONDOWN_CODE {
                self.left_down_enqueued.store(true, Ordering::Release);
            } else if msg == WM_LBUTTONUP_CODE {
                self.left_down_enqueued.store(false, Ordering::Release);
            }
            let encoded = (msg & RAW_PACKET_MESSAGE_MASK)
                | if should_capture {
                    RAW_PACKET_DOWN_SUPPRESSED_FLAG
                } else {
                    0
                }
                | RAW_PACKET_HAS_LEFT_TRUTH_FLAG
                | if left_hold_truth {
                    RAW_PACKET_LEFT_HOLD_TRUTH_FLAG
                } else {
                    0
                };
            self.ring.push(RawGesturePacket {
                message: encoded,
                x,
                y,
                mouse_data,
                timestamp_ms,
            });
            probe.notify_worker();
        }

        should_capture
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct MockProbe {
        point_class: GestureHookPointClass,
        edge: ScreenEdgeZone,
        bypass_pressed: bool,
        left_phys_down: bool,
        wakes: AtomicUsize,
    }

    impl Default for MockProbe {
        fn default() -> Self {
            Self {
                point_class: GestureHookPointClass::default(),
                edge: ScreenEdgeZone::None,
                bypass_pressed: false,
                left_phys_down: false,
                wakes: AtomicUsize::new(0),
            }
        }
    }

    impl HookPlatformProbe for MockProbe {
        fn classify_point(&self, _x: i32, _y: i32) -> GestureHookPointClass {
            self.point_class
        }
        fn detect_screen_edge(&self, _x: i32, _y: i32) -> ScreenEdgeZone {
            self.edge
        }
        fn is_bypass_modifier_pressed(&self, _modifier: GestureBypassModifier) -> bool {
            self.bypass_pressed
        }
        fn is_logical_left_button_physically_down(&self) -> bool {
            self.left_phys_down
        }
        fn is_vk_physically_down(&self, _vk: u16) -> bool {
            false
        }
        fn notify_worker(&self) {
            self.wakes.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn mouse_move_is_never_swallowed_even_during_active_right_drag() {
        let filter = GestureHookFilter::new();
        let probe = MockProbe::default();

        // 按下右键被吞噬以开始手势
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 500, 500, 0, 100, &probe));
        // 连续 1000Hz 移动绝对不能吞噬（返回 false），确保硬件光标永远流畅跟手绝不卡死！
        for i in 1..=200 {
            assert!(
                !filter.handle_raw_mouse_event(
                    WM_MOUSEMOVE_CODE,
                    500 + i * 2,
                    500 + i,
                    0,
                    100 + i as u64,
                    &probe
                ),
                "WM_MOUSEMOVE must NEVER be swallowed at step {i}"
            );
        }
        // 松开右键成对吞噬
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 900, 700, 0, 310, &probe));
        assert!(!filter.is_trigger_button_down());
        assert_eq!(filter.ring().len(), 202);
        assert!(probe.wakes.load(Ordering::Relaxed) >= 202);
    }

    #[test]
    fn taskbar_transient_menu_and_reinject_circuit_breaker_bypass_in_zero_ms() {
        let filter = GestureHookFilter::new();
        // 任务栏右键默认 0ms 直通
        let tb_probe = MockProbe {
            point_class: GestureHookPointClass {
                is_taskbar_host: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 200, 1060, 0, 10, &tb_probe));
        assert!(!filter.is_trigger_button_down());

        // 系统右键菜单 (#32768) 0ms 直通
        let menu_probe = MockProbe {
            point_class: GestureHookPointClass {
                is_transient_shell_menu: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 300, 300, 0, 20, &menu_probe));

        // `#331` SendInput 熔断置位右键直通后立即 0ms 放行
        let normal_probe = MockProbe::default();
        filter.set_reinject_blocked_button_mask(GestureTriggerMask::RIGHT);
        assert!(!filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 400, 400, 0, 30, &normal_probe));
    }

    #[test]
    fn right_left_rocker_swallows_paired_left_up_and_preserves_right_tracking() {
        let filter = GestureHookFilter::new();
        filter.set_rocker_bindings(true, true, true, true, true);
        let probe = MockProbe::default();

        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 400, 400, 0, 10, &probe));
        assert!(filter.handle_raw_mouse_event(WM_LBUTTONDOWN_CODE, 401, 400, 0, 15, &probe));
        // 配对 LeftUp 被成对吞噬，且 RightDown 仍保持按下直至 RightUp 吞掉右键菜单
        assert!(filter.handle_raw_mouse_event(WM_LBUTTONUP_CODE, 401, 400, 0, 25, &probe));
        assert!(filter.is_trigger_button_down());
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 401, 400, 0, 35, &probe));
        assert!(!filter.is_trigger_button_down());
    }

    #[test]
    fn plain_left_click_never_probes_window_class_when_only_edge_wheel_is_bound() {
        struct CountingProbe {
            classify_calls: AtomicUsize,
        }
        impl HookPlatformProbe for CountingProbe {
            fn classify_point(&self, _x: i32, _y: i32) -> GestureHookPointClass {
                self.classify_calls.fetch_add(1, Ordering::Relaxed);
                GestureHookPointClass::default()
            }
            fn detect_screen_edge(&self, _x: i32, _y: i32) -> ScreenEdgeZone {
                ScreenEdgeZone::None
            }
            fn is_bypass_modifier_pressed(&self, _m: GestureBypassModifier) -> bool {
                false
            }
            fn is_logical_left_button_physically_down(&self) -> bool {
                false
            }
            fn is_vk_physically_down(&self, _vk: u16) -> bool {
                false
            }
            fn notify_worker(&self) {}
        }

        let filter = GestureHookFilter::new();
        filter.set_active_trigger_mask(
            GestureTriggerMask::RIGHT
                | GestureTriggerMask::EDGE_LEFT_WHEEL
                | GestureTriggerMask::EDGE_RIGHT_WHEEL,
        );
        let probe = CountingProbe {
            classify_calls: AtomicUsize::new(0),
        };
        assert!(!filter.handle_raw_mouse_event(WM_LBUTTONDOWN_CODE, 800, 500, 0, 100, &probe));
        assert!(!filter.handle_raw_mouse_event(WM_LBUTTONUP_CODE, 950, 500, 0, 160, &probe));
        assert_eq!(
            probe.classify_calls.load(Ordering::Relaxed),
            0,
            "普通屏幕内左键点击/拖选即使开启了边缘滚轮手势也绝不得触发 classify_point 窗口枚举"
        );
    }

    #[test]
    fn stale_trigger_state_self_heals_after_missed_right_up_and_never_swallows_clicks() {
        let filter = GestureHookFilter::new();
        filter.set_rocker_bindings(true, true, true, true, true);
        let probe = MockProbe::default();

        // 1. 模拟右键按下后在 UAC/跨桌面丢失 WM_RBUTTONUP，16 秒后用户在桌面点击左键：必须自愈放行！
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 400, 400, 0, 1_000, &probe));
        assert!(filter.is_trigger_button_down());
        assert!(
            !filter.handle_raw_mouse_event(WM_LBUTTONDOWN_CODE, 402, 402, 0, 17_000, &probe),
            "超时僵尸 trigger_button_down 必须自愈，严禁把普通左键误判为摇杆吞噬"
        );
        assert!(!filter.is_trigger_button_down());
        assert!(!filter.handle_raw_mouse_event(WM_LBUTTONUP_CODE, 402, 402, 0, 17_050, &probe));

        // 2. 模拟右键按下后丢失 WM_RBUTTONUP，用户很快再次按下右键：必须识别为新按下而非卡死失效！
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 500, 500, 0, 20_000, &probe));
        assert!(
            filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 520, 520, 0, 20_200, &probe),
            "同键二次 DOWN 必须自愈旧僵尸态并正常开启新追踪"
        );
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 520, 520, 0, 20_250, &probe));
        assert!(!filter.is_trigger_button_down());

        // 3. 模拟右键按下期间进入 paused 且在 paused 中松开右键，恢复后左键绝不得被误吞
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 600, 600, 0, 25_000, &probe));
        filter.set_paused(true);
        assert!(!filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 600, 600, 0, 25_080, &probe));
        filter.set_paused(false);
        assert!(!filter.is_trigger_button_down());
        assert!(!filter.handle_raw_mouse_event(WM_LBUTTONDOWN_CODE, 601, 600, 0, 25_150, &probe));
        assert!(!filter.handle_raw_mouse_event(WM_LBUTTONUP_CODE, 601, 600, 0, 25_200, &probe));
    }
}
