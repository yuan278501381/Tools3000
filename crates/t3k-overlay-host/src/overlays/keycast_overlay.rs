//! 按键回显原生浮窗 (`overlays/keycast_overlay.rs` — `Tools3000_KeycastOverlay`)。
//!
//! 1:1 对齐原正式版 `main` (`KeycastOverlay.cpp` + `KeycastStyle.h`) 并融合纯 D2D 矢量拟物鼠标回显：
//! - **严格 Channel 1 vs Channel 2 分工**：
//!   - Channel 1 (`keycast.pushKey`) 是唯一键盘事件源（支持 `preFiltered` 避免 P1/P3 二次过滤误吞）；
//!   - Channel 2 (`consume_stream_and_update`) 仅在 `enabled && show_mouse` 时消费鼠标点击与纵向滚轮流，
//!     绝不重复推入键盘按键；消费前强制核验 Bit 13 密码隐私位与 `evaluate_privacy_mute`；
//! - **1:1 视觉与交互还原**：
//!   - 严格按用户 `backgroundColor` + `opacity` 绘制像素级预乘胶囊底色（`win_alpha` 恒为 255 保持文字 ~98% 锐利不发虚），
//!     淡出时外框与内容按 `row.opacity * item.opacity` 同步消融零跳闪；
//!   - 主键视觉层次：修饰键主题色微晶框、功能/图标键半透微框、普通字符键无底框纯高亮悬浮；
//!   - 全部 12 种纯 D2D 手绘矢量图标（4 方向键 + `Backspace` 五边形叉 + 4 媒体键 + 3 音量键）+ 四窗格 Windows 徽标；
//!   - 连击 `×N` 高对比强调色文字 + 二阶弹簧缩放 `badge_scale` 动画；
//!   - `Alt + 左键` 动态切 `WS_EX_TRANSPARENT` 自由拖拽定位，松手吸附回写 P1 持久化 `hasCustomPosition/customX/customY`；
//!   - 消费 `machine.docking_region()` 实现录屏选区停靠与窄选区防裁剪等比缩放；
//!   - 真实 `Instant` `dt` 物理步进；密码框隐私静音直接静默丢弃并隐藏浮窗（绝不弹出泄密提示）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use t3k_graphics::{RectI, SharedGpuContext};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_keycast::{
    KeycastAnchor, KeycastForegroundContext, KeycastHorizontalAlign, KeycastKeyEvent,
    KeycastModule, KeycastRect, KeycastSettings, KeycastStyleTokens, KeycastVerticalAlign,
    PrivacyMuteDecision, PushKeyOutcome, clamp_custom_compact_placement, compute_overlay_placement,
    evaluate_privacy_mute, is_function_key_token, is_modifier_token, resolve_style_tokens,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetForegroundWindow, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST,
    IDC_ARROW, IDC_SIZEALL, LoadCursorW, MA_NOACTIVATE, SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetCursor, SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_CLOSE, WM_HELP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_NCHITTEST, WM_SETCURSOR, WM_SYSCOMMAND,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    hide_native_window, now_epoch_ms, query_primary_work_area, release_native_presenter_for_hwnd,
    with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::gesture_hotzone::engine_dcomp::{
    consume_low_memory_epoch, current_low_memory_epoch, ensure_memory_governance_observers_installed,
};
use crate::overlays::keycast_mouse_widget::{
    KeycastMouseWidgetState, query_physical_mouse_buttons_win32,
};
use crate::overlays::keycast_render::{clear_keycast_render_caches, measure_keycast_compact_size};
pub use crate::overlays::keycast_render::{KeycastSceneRenderParams, render_keycast_scene_d2d};
use crate::overlays::shared_ui::{
    overlay_effective_scale_for_point, query_monitor_work_area_at_point,
};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_KEYCAST_OVERLAY: &str = "Tools3000_KeycastOverlay";

/// 查询当前活动显示器工作区（优先前台窗口所在显示器，其次鼠标光标所在显示器，最后回退 `fallback`/主屏）。
///
/// 1:1 对齐 `main:KeycastOverlay.cpp:1106` `activeMonitor()`，供非自定义定位模式多屏跟随及 `main.rs`/`ipc_dispatch.rs` 调用。
pub fn query_active_monitor_work_area(fallback: RectI) -> RectI {
    unsafe {
        let fg = GetForegroundWindow();
        let mut mon = if !fg.0.is_null() {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONULL)
        } else {
            windows::Win32::Graphics::Gdi::HMONITOR::default()
        };
        if mon.is_invalid() {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            }
        }
        if !mon.is_invalid() {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let rc = RectI::new(
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                );
                if rc.is_valid() {
                    return rc;
                }
            }
        }
    }
    if fallback.is_valid() {
        fallback
    } else {
        query_primary_work_area()
    }
}

/// 活跃动画期动态启停 `timeBeginPeriod(1)` 的 RAII 守卫（供 P3 主循环在活跃动画期平滑步进 8ms / 120Hz，静止期自动归还节能时钟）。
#[allow(dead_code)]
pub struct HighResTimerBoostGuard {
    active: bool,
}

#[allow(dead_code)]
impl HighResTimerBoostGuard {
    pub fn new() -> Self {
        Self { active: false }
    }

    pub fn set_active(&mut self, want_active: bool) {
        #[cfg(windows)]
        {
            #[link(name = "winmm")]
            unsafe extern "system" {
                fn timeBeginPeriod(uPeriod: u32) -> u32;
                fn timeEndPeriod(uPeriod: u32) -> u32;
            }
            if want_active && !self.active {
                if unsafe { timeBeginPeriod(1) } == 0 {
                    self.active = true;
                }
            } else if !want_active && self.active {
                unsafe {
                    let _ = timeEndPeriod(1);
                }
                self.active = false;
            }
        }
        #[cfg(not(windows))]
        {
            self.active = want_active;
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl Default for HighResTimerBoostGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HighResTimerBoostGuard {
    fn drop(&mut self) {
        self.set_active(false);
    }
}

/// P1 `SharedInputCoherenceBlock::host_context_bits` 实时上下文静默位（与 `t3k-hooks::input_context_bits` 1:1 对齐）。
pub const CONTEXT_BIT_CAPTURE_OVERLAY: u64 = 1 << 5;
pub const CONTEXT_BIT_SCROLL_OVERLAY: u64 = 1 << 6;
pub const CONTEXT_BIT_SESSION_LOCKED: u64 = 1 << 11;
pub const CONTEXT_BIT_POWER_SUSPENDED: u64 = 1 << 12;
pub const CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD: u64 = 1 << 13;
pub const CONTEXT_BIT_UI_RECORDING_HOTKEY: u64 = 1 << 16;

/// 从 `keycast.pushKey` IPC 载荷构建精确 `KeycastKeyEvent`（优先保留 P1 权威 `tokens`，防 `Ctrl + +` 或 AltGr 符号被二次拆分破坏）。
pub fn build_keycast_event_from_ipc_payload(combo: &str, payload: &Value) -> KeycastKeyEvent {
    if let Some(arr) = payload.get("tokens").and_then(Value::as_array) {
        let tokens: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        if !tokens.is_empty() {
            let has_mod = tokens.iter().any(|t| is_modifier_token(t));
            let is_single_modifier = tokens.len() == 1 && has_mod;
            let is_shortcut = tokens.len() > 1 && has_mod;
            let is_function_key = tokens.iter().any(|t| is_function_key_token(t));
            let raw_key = if combo.trim().is_empty() {
                tokens.join(" + ")
            } else {
                combo.trim().to_string()
            };
            return KeycastKeyEvent {
                tokens,
                raw_key,
                is_shortcut,
                is_single_modifier,
                is_function_key,
            };
        }
    }
    KeycastKeyEvent::from_combo_str(combo)
}

const STATUS_BANNER_HOLD_MS: u64 = 1200;
const STATUS_BANNER_FADE_MS: u64 = 320;
const POST_FADE_CLEANUP_DELAY: Duration = Duration::from_millis(1500);

static CAPTURE_FROZEN_HIDDEN: AtomicBool = AtomicBool::new(false);
static KEYCAST_TRIM_PENDING: AtomicBool = AtomicBool::new(false);
static KEYCAST_TRIM_HOOK_INSTALLED: OnceLock<()> = OnceLock::new();

fn ensure_keycast_memory_hooks() {
    if cfg!(test) {
        return;
    }
    ensure_memory_governance_observers_installed();
    KEYCAST_TRIM_HOOK_INSTALLED.get_or_init(|| {
        crate::ipc_dispatch::register_trim_memory_hook(std::sync::Arc::new(|| {
            KEYCAST_TRIM_PENDING.store(true, Ordering::Release);
            crate::ipc_dispatch::wake_main_ui_thread();
        }));
    });
}

/// 供 M3 截图冻屏前隐藏 Keycast 按键回显浮窗，退出截图或切录屏时恢复。
#[allow(dead_code)]
pub fn set_capture_frozen_hidden(hidden: bool) {
    let host_bits = if cfg!(test) {
        0
    } else {
        OverlayIpcClient::global().read_host_context_bits()
    };
    set_capture_frozen_hidden_with_bits(hidden, host_bits);
}

fn set_capture_frozen_hidden_with_bits(hidden: bool, host_bits: u64) {
    CAPTURE_FROZEN_HIDDEN.store(hidden, Ordering::Release);
    if let Ok(mut g) = global_keycast_overlay().lock() {
        if hidden {
            if g.visible && !g.machine.is_docked() {
                g.restore_after_capture_freeze = true;
                g.hide_and_reset_drag();
                if !cfg!(test) {
                    unsafe {
                        let _ = DwmFlush();
                    }
                }
            }
        } else if g.restore_after_capture_freeze
            && !is_capture_overlay_active(host_bits, g.machine.is_docked())
        {
            g.restore_after_capture_freeze = false;
            let has_content = !g.machine.rows().is_empty()
                || g.mouse_widget.is_visible()
                || g.status_banner.is_some();
            if has_content {
                let wa = g.last_work_area;
                g.refresh_placement_and_show(wa, now_epoch_ms());
            }
        }
    }
}

/// 只读查询当前是否处于截图冻屏隐藏锁定态。
#[allow(dead_code)]
pub fn is_capture_frozen_hidden() -> bool {
    CAPTURE_FROZEN_HIDDEN.load(Ordering::Acquire)
}

/// `recording.keycastToggle` / `Toggle Keycast` 瞬态开启/关闭状态胶囊。
#[derive(Debug, Clone, PartialEq)]
pub struct KeycastStatusBanner {
    pub enabled: bool,
    pub text: String,
    pub start_ms: u64,
    pub opacity: f32,
}

/// 纯策略：判定 Keycast 是否应切换为 `Alt+左键` 拖拽交互态（仅在拖拽中或按住 Alt 且光标位于面板 16px 邻域内为真）。
#[inline]
pub(crate) fn should_keycast_enter_alt_drag_hit_test(
    docked: bool,
    is_dragging: bool,
    alt_down: bool,
    cursor_pt: (i32, i32),
    placement_rect: RectI,
) -> bool {
    if docked {
        return false;
    }
    if is_dragging {
        return true;
    }
    if !alt_down || !placement_rect.is_valid() {
        return false;
    }
    const PAD: i32 = 16;
    cursor_pt.0 >= placement_rect.left - PAD
        && cursor_pt.0 <= placement_rect.right + PAD
        && cursor_pt.1 >= placement_rect.top - PAD
        && cursor_pt.1 <= placement_rect.bottom + PAD
}

/// `Alt + 左键` 自由拖拽定位运行态。
#[derive(Debug, Clone, Copy, Default)]
struct AltDragState {
    interactive_hit_test: bool,
    is_dragging: bool,
    drag_start_cursor: (i32, i32),
    drag_start_pos: (i32, i32),
}

/// 按键回显原生浮层宿主 (`Tools3000_KeycastOverlay`)。
pub struct KeycastHostOverlay {
    pub visible: bool,
    pub machine: t3k_keycast::KeycastStateMachine,
    pub placement_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
    pub mouse_widget: KeycastMouseWidgetState,
    pub status_banner: Option<KeycastStatusBanner>,
    pub last_cursor_pt: (i32, i32),
    pub last_work_area: RectI,
    pub is_password_muted: bool,
    pub last_fg_context: KeycastForegroundContext,
    pub restore_after_capture_freeze: bool,
    last_anim_tick: Option<Instant>,
    last_hidden_at: Option<Instant>,
    last_low_mem_epoch: u64,
    post_fade_cold_cleaned: bool,
    needs_final_steady_frame: bool,
    has_active_anim: bool,
    alt_drag: AltDragState,
}

impl Default for KeycastHostOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            machine: t3k_keycast::KeycastStateMachine::new(KeycastSettings::default()),
            placement_rect: RectI::new(40, 880, 320, 960),
            dpi_scale: 1.0,
            hwnd_raw: 0,
            mouse_widget: KeycastMouseWidgetState::default(),
            status_banner: None,
            last_cursor_pt: (0, 0),
            last_work_area: RectI::new(0, 0, 1920, 1040),
            is_password_muted: false,
            last_fg_context: KeycastForegroundContext::default(),
            restore_after_capture_freeze: false,
            last_anim_tick: None,
            last_hidden_at: None,
            last_low_mem_epoch: current_low_memory_epoch(),
            post_fade_cold_cleaned: false,
            needs_final_steady_frame: false,
            has_active_anim: false,
            alt_drag: AltDragState::default(),
        }
    }
}

#[inline]
fn is_capture_overlay_active(host_context_bits: u64, is_docked: bool) -> bool {
    if is_docked {
        return false;
    }
    CAPTURE_FROZEN_HIDDEN.load(Ordering::Acquire)
        || (host_context_bits & CONTEXT_BIT_CAPTURE_OVERLAY) != 0
}

fn is_sensitive_password_context(fg: &KeycastForegroundContext, host_context_bits: u64) -> bool {
    (host_context_bits & CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD) != 0
        || fg.uia_is_password
        || (fg.focused_control_style & t3k_keycast::constants::ES_PASSWORD_STYLE) != 0
        || fg.password_char != 0
}

fn apply_host_context_bits_to_fg(
    fg: &KeycastForegroundContext,
    host_context_bits: u64,
) -> (KeycastForegroundContext, bool, bool) {
    let mut eff = fg.clone();
    if (host_context_bits & (CONTEXT_BIT_CAPTURE_OVERLAY | CONTEXT_BIT_SCROLL_OVERLAY)) != 0 {
        eff.capture_overlay_visible = true;
    }
    let sensitive = is_sensitive_password_context(&eff, host_context_bits);
    let hard_silenced = (host_context_bits
        & (CONTEXT_BIT_SESSION_LOCKED
            | CONTEXT_BIT_POWER_SUSPENDED
            | CONTEXT_BIT_UI_RECORDING_HOTKEY))
        != 0;
    (eff, sensitive, hard_silenced)
}

impl KeycastHostOverlay {
    pub fn last_foreground_context(&self) -> &KeycastForegroundContext {
        &self.last_fg_context
    }

    /// 刷新前景窗口缓存（供鼠标流实时探测写回，杜绝离开隐私应用后下一帧 `MouseMove` 沿用陈旧进程名误杀鼠标回显）。
    pub fn update_foreground_context(
        &mut self,
        process_name: String,
        window_class: String,
        is_fullscreen_exclusive: bool,
    ) {
        self.last_fg_context.process_name = process_name;
        self.last_fg_context.window_class = window_class;
        self.last_fg_context.is_fullscreen_exclusive = is_fullscreen_exclusive;
        self.last_fg_context.capture_overlay_visible = false;
    }

    /// Channel 2 消费入口：严格仅在 `enabled && show_mouse`（或录屏停靠且 `show_mouse`）时消费鼠标点击与纵向滚轮流；
    /// 绝不重复推入键盘按键；消费前强制校验 Bit 13 密码隐私位、截图/锁屏位与 `evaluate_privacy_mute`。
    pub fn consume_stream_and_update(
        &mut self,
        slots: &[InputStreamSlot],
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> usize {
        let bits = OverlayIpcClient::global().read_host_context_bits();
        self.consume_stream_with_context_bits(slots, fg, work_area, bits, now_epoch_ms())
    }

    /// 可确定性离线单测的 Channel 2 鼠标流消费实现。
    pub fn consume_stream_with_context_bits(
        &mut self,
        slots: &[InputStreamSlot],
        fg: &KeycastForegroundContext,
        work_area: RectI,
        host_context_bits: u64,
        ts_ms: u64,
    ) -> usize {
        for &slot in slots {
            if slot.event_kind == InputStreamEventKind::MouseMove as u32 {
                self.last_cursor_pt = (slot.x, slot.y);
            }
        }

        let (eff_fg, bit13_sensitive, hard_silenced) =
            apply_host_context_bits_to_fg(fg, host_context_bits);
        let mute = evaluate_privacy_mute(self.machine.settings(), &eff_fg, self.machine.is_docked());
        if bit13_sensitive || hard_silenced || mute != PrivacyMuteDecision::Allowed {
            self.is_password_muted =
                bit13_sensitive || mute == PrivacyMuteDecision::PasswordFieldFocused;
            if self.is_password_muted
                || hard_silenced
                || mute == PrivacyMuteDecision::CaptureOverlayVisible
                || mute == PrivacyMuteDecision::PrivacyExcludedApp
            {
                self.mouse_widget.clear();
                self.machine.clear();
                if self.visible {
                    self.hide_and_reset_drag();
                }
            }
            return 0;
        }
        self.is_password_muted = false;

        let s = self.machine.settings();
        if (!s.enabled && !self.machine.is_docked()) || !s.show_mouse {
            return 0;
        }

        // 精准 `Alt + 左键` 拖拽浮层自干扰守卫：仅当正在拖拽或 Alt+左键落在浮层外框内时屏蔽，
        // 绝不因纯 Alt+MouseMove 毒害后续普通左键，也绝不误吞外部应用（如 VS Code/PS）的 Alt+点击
        let is_dragging = self.alt_drag.is_dragging;
        let docked = self.machine.is_docked();
        let alt_down = (self.visible && !docked)
            && unsafe { (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 };
        let rect = self.placement_rect;
        let interactive_drag_ready =
            self.visible && !docked && alt_down && self.alt_drag.interactive_hit_test;

        let (consumed, visual_changed) = self.mouse_widget.consume_slots_with_drag_guard(
            slots,
            ts_ms,
            is_dragging,
            |x, y| {
                interactive_drag_ready
                    && x >= rect.left
                    && x <= rect.right
                    && y >= rect.top
                    && y <= rect.bottom
            },
        );
        if visual_changed {
            self.status_banner = None;
            self.refresh_placement_and_show(work_area, ts_ms);
        }
        consumed
    }

    /// Channel 1 键盘组合键推入入口（兼容旧签名，默认执行完整过滤）。
    pub fn push_key_event(
        &mut self,
        ev: &KeycastKeyEvent,
        ts_ms: u64,
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> bool {
        self.push_key_event_with_filter_hint(ev, ts_ms, fg, work_area, false)
    }

    /// Channel 1 键盘组合键推入入口（支持 `pre_filtered` 避免与 P1 重复过滤冲突误吞）。
    pub fn push_key_event_with_filter_hint(
        &mut self,
        ev: &KeycastKeyEvent,
        ts_ms: u64,
        fg: &KeycastForegroundContext,
        work_area: RectI,
        pre_filtered: bool,
    ) -> bool {
        if !fg.process_name.is_empty() || !fg.window_class.is_empty() {
            self.last_fg_context = fg.clone();
        }
        let bits = OverlayIpcClient::global().read_host_context_bits();
        let (eff_fg, bit13_sensitive, hard_silenced) = apply_host_context_bits_to_fg(fg, bits);
        if bit13_sensitive
            || hard_silenced
            || is_capture_overlay_active(bits, self.machine.is_docked())
        {
            self.is_password_muted = bit13_sensitive;
            if bit13_sensitive || hard_silenced {
                self.machine.clear();
                self.mouse_widget.clear();
            } else {
                self.restore_after_capture_freeze = true;
            }
            if self.visible {
                self.hide_and_reset_drag();
            }
            return false;
        }
        let mute =
            evaluate_privacy_mute(self.machine.settings(), &eff_fg, self.machine.is_docked());
        if mute != PrivacyMuteDecision::Allowed {
            self.is_password_muted = mute == PrivacyMuteDecision::PasswordFieldFocused;
            if self.is_password_muted
                || mute == PrivacyMuteDecision::CaptureOverlayVisible
                || mute == PrivacyMuteDecision::PrivacyExcludedApp
            {
                self.machine.clear();
                self.mouse_widget.clear();
                if self.visible {
                    self.hide_and_reset_drag();
                }
            }
            return false;
        }
        self.is_password_muted = false;

        if !self.machine.settings().show_keyboard {
            return false;
        }

        self.sync_dpi_and_viewport(work_area);
        let outcome = if pre_filtered {
            self.machine.push_key_pre_filtered(ev, ts_ms, &eff_fg)
        } else {
            self.machine.push_key(ev, ts_ms, &eff_fg)
        };
        if !matches!(
            outcome,
            PushKeyOutcome::Muted(_) | PushKeyOutcome::FilteredOut
        ) {
            self.status_banner = None;
            self.refresh_placement_and_show(work_area, ts_ms);
            true
        } else {
            false
        }
    }

    /// 增量应用来自 P1 的配置补丁，保持单源同步并实时重绘或隐藏。
    pub fn apply_settings_patch(&mut self, payload: &Value, work_area: RectI) {
        let mut next = self.machine.settings().clone();
        KeycastModule::apply_patch_to_settings(&mut next, payload);
        self.machine.update_settings(next);

        let s = self.machine.settings().clone();
        if !s.enabled && !self.machine.is_docked() {
            self.machine.clear();
            self.mouse_widget.clear();
            if self.status_banner.is_none() && self.visible {
                self.hide_and_reset_drag();
            }
            return;
        }
        if !s.show_keyboard {
            self.machine.clear();
        }
        if !s.show_mouse {
            self.mouse_widget.clear();
        }
        if !s.show_keyboard && !s.show_mouse && self.status_banner.is_none() {
            if self.visible {
                self.hide_and_reset_drag();
            }
            return;
        }
        if self.visible {
            self.refresh_placement_and_show(work_area, now_epoch_ms());
        }
    }

    /// 触发九宫格实时定位预览脉冲（同步更新位置与偏移，按双子开关呈现键盘/拟物鼠标预览）。
    pub fn preview_position(
        &mut self,
        payload: &Value,
        work_area: RectI,
    ) -> bool {
        if payload.is_object() {
            let mut next = self.machine.settings().clone();
            KeycastModule::apply_patch_to_settings(&mut next, payload);
            self.machine.update_settings(next);
        }
        let sample = payload
            .get("sample")
            .and_then(Value::as_str)
            .unwrap_or(t3k_keycast::constants::DEFAULT_PREVIEW_SAMPLE_COMBO);
        let duration = payload
            .get("durationMs")
            .and_then(Value::as_u64)
            .unwrap_or(t3k_keycast::constants::DEFAULT_PREVIEW_DURATION_MS);
        let force = payload
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let s = self.machine.settings().clone();
        if !force && !self.machine.is_docked() && !s.enabled {
            return false;
        }
        let ts = now_epoch_ms();
        self.status_banner = None;
        let mut shown = false;
        if s.show_keyboard {
            shown |= self
                .machine
                .show_position_preview(sample, duration, force, ts);
        } else {
            self.machine.clear();
        }
        if s.show_mouse {
            self.mouse_widget.trigger_demo_pulse(ts, duration);
            shown = true;
        } else {
            self.mouse_widget.clear();
        }
        if !shown {
            // 双子开关全关时，若明确预览定位仍回退展示位置占位脉冲便于确认屏幕锚点
            shown = self
                .machine
                .show_position_preview(sample, duration, true, ts);
        }
        if shown {
            self.refresh_placement_and_show(work_area, ts);
        }
        shown
    }

    /// 触发设置页「立即桌面测试」演示（按双子开关触发键盘和/或拟物鼠标实时展示）。
    pub fn trigger_demo(&mut self, combo: &str, force: bool, work_area: RectI) -> bool {
        let s = self.machine.settings().clone();
        if !force && !self.machine.is_docked() && !s.enabled {
            return false;
        }
        if !s.show_keyboard && !s.show_mouse {
            return false;
        }
        let ts = now_epoch_ms();
        self.status_banner = None;
        self.sync_dpi_and_viewport(work_area);
        let mut triggered = false;
        if s.show_keyboard {
            let effective_combo = if combo.trim().is_empty() {
                "Win + E"
            } else {
                combo.trim()
            };
            let ev = KeycastKeyEvent::from_combo_str(effective_combo);
            let out = self.machine.push_key_pre_filtered(
                &ev,
                ts,
                &KeycastForegroundContext::default(),
            );
            if !matches!(out, PushKeyOutcome::Muted(_) | PushKeyOutcome::FilteredOut) {
                triggered = true;
            }
        }
        if s.show_mouse {
            self.mouse_widget
                .trigger_demo_pulse(ts, s.display_duration_ms.min(2000));
            triggered = true;
        }
        if triggered {
            self.refresh_placement_and_show(work_area, ts);
        }
        triggered
    }

    /// 设置或退出录屏选区停靠区域（真实消费 `machine.docking_region()` 并立即重算浮窗落位）。
    pub fn set_docking_region(&mut self, region: Option<KeycastRect>, work_area: RectI) {
        self.machine.set_docking_region(region);
        if self.machine.is_docked() {
            if self.visible {
                self.refresh_placement_and_show(work_area, now_epoch_ms());
            } else {
                self.sync_dpi_and_viewport(work_area);
            }
        } else {
            self.mouse_widget.clear();
            if self.visible && self.machine.rows().is_empty() && self.status_banner.is_none() {
                self.hide_and_reset_drag();
            }
        }
    }

    /// 展示短暂渐隐的 Keycast 开启/关闭状态胶囊（用于 `Toggle Keycast` / `recording.keycastToggle`），
    /// 并同步向 P1 发射 `("keycast", "stateChanged", {"enabled": ...})` 防止设置页开关与实际状态脑裂。
    pub fn show_status_capsule(&mut self, enabled: bool, work_area: RectI) {
        let i18n = OverlayI18n::global();
        let text = if enabled {
            i18n.tr("按键回显已开启", "Keycast Enabled")
        } else {
            i18n.tr("按键回显已关闭", "Keycast Disabled")
        };
        let mut settings = self.machine.settings().clone();
        settings.enabled = enabled;
        self.machine.update_settings(settings);
        if !enabled {
            self.machine.clear();
            self.mouse_widget.clear();
        }
        if !cfg!(test) {
            let _ = tools3000_ipc_client::emit_event(
                "keycast",
                "stateChanged",
                json!({ "enabled": enabled }),
            );
        }
        self.status_banner = Some(KeycastStatusBanner {
            enabled,
            text,
            start_ms: now_epoch_ms(),
            opacity: 1.0,
        });
        self.refresh_placement_and_show(work_area, now_epoch_ms());
    }

    /// 供 `ipc_dispatch.rs` 调用的显式开关翻转并回写 P1 持久化状态入口。
    #[allow(dead_code)]
    pub fn toggle_and_sync_state(&mut self, work_area: RectI) -> bool {
        let target_on = !self.machine.settings().enabled;
        self.show_status_capsule(target_on, work_area);
        target_on
    }

    /// 供 P3 主循环查询 Keycast 当前是否处于活跃动画推进期（配合 `HighResTimerBoostGuard` 与 8ms 等待）。
    #[allow(dead_code)]
    pub fn has_active_animation(&self) -> bool {
        self.visible && self.has_active_anim
    }

    pub fn clear_all(&mut self) {
        self.machine.clear();
        self.mouse_widget.clear();
        self.status_banner = None;
        self.last_anim_tick = None;
        if self.visible {
            self.hide_and_reset_drag();
        }
    }

    fn hide_and_reset_drag(&mut self) {
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut std::ffi::c_void);
            if self.alt_drag.is_dragging {
                self.alt_drag.is_dragging = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            if self.alt_drag.interactive_hit_test {
                crate::dcomp_surface::sync_popup_click_through_ex_style(hwnd, true, None);
                self.alt_drag.interactive_hit_test = false;
            }
        }
        self.mouse_widget.suppress_drag_left_click = false;
        self.visible = false;
        self.last_anim_tick = None;
        self.needs_final_steady_frame = false;
        self.has_active_anim = false;
        self.last_hidden_at = Some(Instant::now());
        self.post_fade_cold_cleaned = false;
        hide_native_window("keycast_overlay", self.hwnd_raw);
    }

    /// 淡出完成 1.5s 后的 L1 轻量回收：释放 Keycast 自身表面显存与 D2D 缓存并执行 `dxgi3.Trim()`，
    /// **保活核心 `SharedGpuContext` GPU 设备壳**（避免按一次键盘就摧毁全进程 GPU 设备导致 F1 截屏变慢）。
    fn run_post_fade_cold_cleanup(&mut self) {
        if self.visible {
            return;
        }
        clear_keycast_render_caches();
        crate::dcomp_surface::release_dcomp_surface_for_hwnd(self.hwnd_raw);
        release_native_presenter_for_hwnd(self.hwnd_raw);
        SharedGpuContext::global().trim_cold_path();
        self.post_fade_cold_cleaned = true;
    }

    /// 同步 `Alt + 左键` 自由拖拽命中穿透态（仅当已处于拖拽态，或按住 `Alt` 且光标位于面板 16px 邻域内才解除穿透，
    /// 杜绝日常 `Alt+Tab` / 跨应用 `Alt+点击` 把紧贴任务栏的按键回显浮窗剥离为实心拦截挡板）。
    pub fn sync_alt_drag_hit_test_mode(&mut self, ts_ms: u64) {
        if self.hwnd_raw == 0 || !self.visible {
            return;
        }
        let docked = self.machine.is_docked();
        let alt_down = unsafe { (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 };
        let cursor_near = if alt_down && !self.alt_drag.is_dragging {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                should_keycast_enter_alt_drag_hit_test(
                    docked,
                    false,
                    true,
                    (pt.x, pt.y),
                    self.placement_rect,
                )
            } else {
                false
            }
        } else {
            false
        };
        let want_interactive = !docked && (self.alt_drag.is_dragging || cursor_near);
        if want_interactive != self.alt_drag.interactive_hit_test {
            let hwnd = HWND(self.hwnd_raw as *mut std::ffi::c_void);
            crate::dcomp_surface::sync_popup_click_through_ex_style(hwnd, !want_interactive, None);
            self.alt_drag.interactive_hit_test = want_interactive;
        }
        if self.alt_drag.is_dragging {
            self.machine.hold_rows_during_drag(ts_ms);
            self.mouse_widget.hold_during_drag(ts_ms);
        }
    }

    /// `Alt + 左键` 拖拽松手后执行工作区夹紧、最近 3x3 锚点吸附并通过 IPC 回写 P1 持久化。
    pub fn commit_dragged_position(&mut self, final_x: i32, final_y: i32) -> (String, i32, i32) {
        let w = self.placement_rect.width().max(1);
        let h = self.placement_rect.height().max(1);
        let center = (final_x + w / 2, final_y + h / 2);
        let work = query_monitor_work_area_at_point(center);
        let work_w = work.width().max(1);
        let work_h = work.height().max(1);
        let clamped_x = final_x.clamp(work.left, work.left.max(work.right - w));
        let clamped_y = final_y.clamp(work.top, work.top.max(work.bottom - h));

        let rel_x = ((clamped_x + w / 2) - work.left) as f32 / (work_w as f32);
        let rel_y = ((clamped_y + h / 2) - work.top) as f32 / (work_h as f32);
        let nearest = KeycastAnchor::from_normalized_point(rel_x, rel_y)
            .as_canonical_str()
            .to_string();

        self.placement_rect = RectI::new(clamped_x, clamped_y, clamped_x + w, clamped_y + h);
        let mut s = self.machine.settings().clone();
        s.has_custom_position = true;
        s.custom_x = clamped_x;
        s.custom_y = clamped_y;
        s.position = nearest.clone();
        self.machine.update_settings(s);

        let _ = OverlayIpcClient::global().notify_host(
            "keycast.positionDragged",
            json!({
                "position": nearest,
                "hasCustomPosition": true,
                "customX": clamped_x,
                "customY": clamped_y,
            }),
        );

        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut std::ffi::c_void);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    clamped_x,
                    clamped_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            let _ = self.render_keycast_window();
        }
        (nearest, clamped_x, clamped_y)
    }

    /// 帧率无关真实 `Instant` `dt` 动画步进、截图冻屏自动隐身轮询、物理按键防卡键兜底与淡出隐藏。
    pub fn tick_fade(&mut self, ts_ms: u64) -> bool {
        let now_inst = Instant::now();
        let dt_sec = match self.last_anim_tick {
            Some(prev) => prev.elapsed().as_secs_f32().clamp(0.001, 0.05),
            None => 1.0 / 60.0,
        };
        self.last_anim_tick = Some(now_inst);
        self.tick_fade_with_dt(ts_ms, dt_sec)
    }

    /// 按显式 `dt_sec` 步进动画状态与画布收缩（供 `tick_fade` 与确定性单元测试复用）。
    pub(crate) fn tick_fade_with_dt(&mut self, ts_ms: u64, dt_sec: f32) -> bool {
        let host_bits = if cfg!(test) {
            0
        } else {
            OverlayIpcClient::global().read_host_context_bits()
        };
        self.tick_fade_with_dt_and_bits(ts_ms, dt_sec, host_bits)
    }

    /// 显式注入 `host_bits` 步进动画状态（用于覆盖 `CONTEXT_BIT_CAPTURE_OVERLAY` 与停靠豁免实测）。
    pub(crate) fn tick_fade_with_dt_and_bits(
        &mut self,
        ts_ms: u64,
        dt_sec: f32,
        host_bits: u64,
    ) -> bool {
        // 轮询共享上下文位 CONTEXT_BIT_CAPTURE_OVERLAY 与冻屏标志：截图遮罩活跃即刻隐身暂停渲染（录屏停靠态豁免）
        let capture_active = is_capture_overlay_active(host_bits, self.machine.is_docked());
        if capture_active {
            if self.visible {
                self.restore_after_capture_freeze = true;
                self.hide_and_reset_drag();
            }
            return !self.machine.rows().is_empty()
                || self.mouse_widget.is_visible()
                || self.status_banner.is_some();
        } else if self.restore_after_capture_freeze {
            self.restore_after_capture_freeze = false;
            if !self.machine.rows().is_empty()
                || self.mouse_widget.is_visible()
                || self.status_banner.is_some()
            {
                let wa = self.last_work_area;
                self.refresh_placement_and_show(wa, ts_ms);
            }
        }

        if self.visible {
            self.sync_alt_drag_hit_test_mode(ts_ms);
        }

        // 拖拽期间冻结并持续续期行寿命（对齐 main:KeycastOverlay.cpp:2005），松手后平稳停留
        let rows_alive = if self.alt_drag.is_dragging {
            self.machine.hold_rows_during_drag(ts_ms);
            !self.machine.rows().is_empty()
        } else {
            self.machine.tick(ts_ms, dt_sec)
        };

        let phys = self
            .mouse_widget
            .any_pressed()
            .then(query_physical_mouse_buttons_win32);
        let mouse_alive = self.mouse_widget.tick(
            ts_ms,
            dt_sec,
            self.machine.settings().display_duration_ms,
            phys,
        );

        if let Some(ref mut banner) = self.status_banner {
            let elapsed = ts_ms.saturating_sub(banner.start_ms);
            if elapsed > STATUS_BANNER_HOLD_MS {
                let over = elapsed - STATUS_BANNER_HOLD_MS;
                banner.opacity =
                    (1.0 - (over as f32) / (STATUS_BANNER_FADE_MS as f32)).max(0.0);
            }
        }
        if self
            .status_banner
            .as_ref()
            .is_some_and(|b| b.opacity <= 0.02)
        {
            self.status_banner = None;
        }

        let alive = rows_alive || mouse_alive || self.status_banner.is_some();
        if alive && self.visible {
            let mut animating =
                self.mouse_widget.take_dirty() || self.mouse_widget.has_active_animation();
            if let Some(ref b) = self.status_banner
                && b.opacity < 0.995
            {
                animating = true;
            }
            if !animating {
                for r in self.machine.rows() {
                    if r.opacity < 0.995 || r.offset_y.abs() > 0.05 || r.is_exiting {
                        animating = true;
                        break;
                    }
                    for it in &r.items {
                        // 必须收敛至 1.0 终值（严禁早停于 0.995 导致连击徽章停在 0.994 被裁）
                        if (it.scale - 1.0).abs() > 0.005
                            || it.opacity < 0.995
                            || it.offset_x.abs() > 0.05
                            || it.offset_y.abs() > 0.05
                            || (it.repeat_count > 1
                                && (it.badge_width_progress < 0.9999
                                    || (it.badge_scale - 1.0).abs() > 0.01))
                        {
                            animating = true;
                            break;
                        }
                    }
                    if animating {
                        break;
                    }
                }
            }

            // 活跃动画期禁止中途收缩画布导致滑入跳宽抖动；仅允许即时扩张防裁切，全部条目动画收敛静止后再收缩紧致画布
            self.has_active_anim = animating;
            let mut needs_render = animating;
            if animating {
                self.needs_final_steady_frame = true;
            } else if self.needs_final_steady_frame {
                needs_render = true;
                self.needs_final_steady_frame = false;
            }

            if needs_render {
                if !self.alt_drag.is_dragging {
                    let compact = self.compute_compact_placement_rect();
                    let need_grow = compact.width() > self.placement_rect.width()
                        || compact.height() > self.placement_rect.height();
                    let dw = (self.placement_rect.width() - compact.width()).abs();
                    let dh = (self.placement_rect.height() - compact.height()).abs();
                    let allow_shrink = !animating && (dw > 24 || dh > 16);
                    if need_grow || allow_shrink {
                        self.placement_rect = compact;
                    }
                }
                let _ = self.render_keycast_window();
            }
        } else if !alive && self.visible {
            self.hide_and_reset_drag();
        } else if !self.visible && !self.post_fade_cold_cleaned {
            let trim_req = KEYCAST_TRIM_PENDING.swap(false, Ordering::AcqRel)
                || (!cfg!(test) && consume_low_memory_epoch(&mut self.last_low_mem_epoch));
            let fade_timeout = self
                .last_hidden_at
                .is_some_and(|t| t.elapsed() >= POST_FADE_CLEANUP_DELAY);
            if trim_req || fade_timeout {
                self.run_post_fade_cold_cleanup();
            }
        }
        alive
    }

    pub fn current_style_tokens(&self) -> KeycastStyleTokens {
        let snap = OverlayThemeHub::global().snapshot();
        resolve_style_tokens(
            self.machine.settings(),
            &snap.accent_id,
            snap.capabilities.high_contrast,
            !snap.effective_dark,
        )
    }

    fn effective_target_bounds(&self, work_area: RectI) -> KeycastRect {
        if let Some(dock) = self.machine.docking_region() {
            return dock;
        }
        // 1:1 对齐 main:KeycastOverlay::updatePlacement：
        // (1) 自由拖拽自定义定位时按 customX/customY 所在显示器工作区夹紧（支持跨副屏）；
        // (2) 非自定义定位模式下跟随当前活动显示器（前台窗口/光标所在显示器），杜绝多屏锁死主屏。
        let settings = self.machine.settings();
        if settings.has_custom_position {
            if !cfg!(test) {
                let mon_wa =
                    query_monitor_work_area_at_point((settings.custom_x, settings.custom_y));
                if mon_wa.is_valid() {
                    return KeycastRect::new(mon_wa.left, mon_wa.top, mon_wa.right, mon_wa.bottom);
                }
            }
            let wa = if work_area.is_valid() {
                work_area
            } else {
                query_primary_work_area()
            };
            return KeycastRect::new(wa.left, wa.top, wa.right, wa.bottom);
        }
        let wa = if !cfg!(test) {
            let primary = query_primary_work_area();
            if !work_area.is_valid() || work_area == primary {
                query_active_monitor_work_area(primary)
            } else {
                work_area
            }
        } else if work_area.is_valid() {
            work_area
        } else {
            query_primary_work_area()
        };
        KeycastRect::new(wa.left, wa.top, wa.right, wa.bottom)
    }

    fn sync_dpi_and_viewport(&mut self, work_area: RectI) {
        if work_area.is_valid() {
            self.last_work_area = work_area;
        } else if !self.last_work_area.is_valid() {
            self.last_work_area = query_primary_work_area();
        }
        let target = self.effective_target_bounds(self.last_work_area);
        let cx = target.left + target.width() / 2;
        let cy = target.top + target.height() / 2;
        let scale = overlay_effective_scale_for_point((cx, cy)).clamp(1.0, 4.0);
        self.dpi_scale = scale;

        let placed = compute_overlay_placement(
            target,
            scale,
            self.machine.settings().font_size,
            &self.machine.settings().position,
            self.machine.settings().offset_x,
            self.machine.settings().offset_y,
            self.machine.settings().has_custom_position,
            self.machine.settings().custom_x,
            self.machine.settings().custom_y,
            self.machine.is_docked(),
        );
        self.machine.set_viewport(placed.width.max(160), scale);
    }

    /// 按当前活跃内容精确计算紧致窗口外框（保持对齐锚点一致，不常驻 `1804×376` 超大画布）。
    pub fn compute_compact_placement_rect(&self) -> RectI {
        let target = self.effective_target_bounds(self.last_work_area);
        let settings = self.machine.settings();
        let scale = self.dpi_scale.clamp(1.0, 4.0);
        let placed = compute_overlay_placement(
            target,
            scale,
            settings.font_size,
            &settings.position,
            settings.offset_x,
            settings.offset_y,
            settings.has_custom_position,
            settings.custom_x,
            settings.custom_y,
            self.machine.is_docked(),
        );
        let rows = self.machine.rows();
        let mouse_opt = if self.mouse_widget.is_visible() {
            Some(&self.mouse_widget)
        } else {
            None
        };
        let banner_opt = self.status_banner.as_ref();
        let docked = self.machine.is_docked();
        let (cw, ch) = with_overlay_gfx(|gfx| {
            measure_keycast_compact_size(
                gfx,
                rows,
                mouse_opt,
                banner_opt,
                settings,
                scale,
                docked,
                (placed.width, placed.height),
                OverlayI18n::global(),
            )
        })
        .unwrap_or((placed.width.min(360), placed.height.min(120)));

        let compact_w = cw.clamp(110, placed.width.max(110));
        let compact_h = ch.clamp(60, placed.height.max(60));

        if !docked && settings.has_custom_position {
            // 严禁使用 placed.x/placed.y（其已按 1200px 宽默认画布预夹紧），直接按紧致窗口真实尺寸夹紧 custom_x/custom_y
            let clamped = clamp_custom_compact_placement(
                target,
                settings.custom_x,
                settings.custom_y,
                compact_w,
                compact_h,
            );
            return RectI::new(clamped.left, clamped.top, clamped.right, clamped.bottom);
        }

        let is_rtl = OverlayI18n::global().is_rtl();
        let h_align = match (placed.anchor.horizontal_align(), is_rtl) {
            (KeycastHorizontalAlign::Left, true) => KeycastHorizontalAlign::Right,
            (KeycastHorizontalAlign::Right, true) => KeycastHorizontalAlign::Left,
            (other, _) => other,
        };
        let v_align = placed.anchor.vertical_align();

        let x = match h_align {
            KeycastHorizontalAlign::Left => placed.x,
            KeycastHorizontalAlign::Center => placed.x + (placed.width - compact_w) / 2,
            KeycastHorizontalAlign::Right => placed.x + placed.width - compact_w,
        };
        let y = if docked || v_align == KeycastVerticalAlign::Bottom {
            placed.y + placed.height - compact_h
        } else if v_align == KeycastVerticalAlign::Middle {
            placed.y + (placed.height - compact_h) / 2
        } else {
            placed.y
        };
        RectI::new(x, y, x + compact_w, y + compact_h)
    }

    fn refresh_placement_and_show(&mut self, work_area: RectI, _ts_ms: u64) {
        ensure_keycast_memory_hooks();
        self.sync_dpi_and_viewport(work_area);
        self.placement_rect = self.compute_compact_placement_rect();
        self.visible = true;
        self.last_hidden_at = None;
        self.post_fade_cold_cleaned = false;
        self.needs_final_steady_frame = true;
        if self.last_anim_tick.is_none() {
            self.last_anim_tick = Some(Instant::now());
        }
        let _ = self.render_keycast_window();
    }

    fn render_keycast_window(&mut self) -> Result<(), String> {
        let rect = self.placement_rect;
        if !rect.is_valid() {
            return Ok(());
        }
        // 1:1 对齐 main:KeycastOverlay.cpp:225 — 经通用 DComp B 档硬件表面呈递，默认允许截取并支持热切防捕获
        let hide_assist = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_KEYCAST_OVERLAY,
            "Tools3000 Keycast",
            Some(keycast_wnd_proc),
            IDC_ARROW,
            rect,
            !self.alt_drag.interactive_hit_test,
            true,
            hide_assist,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );

        let tokens = self.current_style_tokens();
        let settings = self.machine.settings().clone();
        let rows = self.machine.rows().to_vec();
        let mouse_widget = self.mouse_widget.clone();
        let status_banner = self.status_banner.clone();
        let docked = self.machine.is_docked();
        let anchor = KeycastAnchor::parse_or_default(&settings.position);
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);

        // 严禁传入 backdrop_query (None)：Keycast 为纯矢量微晶胶囊，消除每次按键整窗抓屏模糊与 GPU 位图暴涨！
        // 严格对齐原正式版：整窗全局 alpha 恒为 255，由像素级预乘 alpha 控制胶囊透明与同步淡出，
        // 彻底保障文字永久 ~98% 锐利不发虚且淡出零跳闪！
        crate::dcomp_surface::present_dcomp_or_layered_glass_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "keycast_overlay",
            hwnd,
            rect,
            10,
            255u8,
            true,
            Some(true),
            None,
            |gfx, rt, palette, style, bg_ctx| {
                let params = KeycastSceneRenderParams {
                    rows: &rows,
                    mouse_widget: Some(&mouse_widget),
                    status_banner: status_banner.as_ref(),
                    settings: &settings,
                    tokens: &tokens,
                    anchor,
                    viewport_size: (rect.width().max(1) as f32, rect.height().max(1) as f32),
                    dpi_scale,
                    docked,
                };
                let i18n = OverlayI18n::global();
                render_keycast_scene_d2d(gfx, rt, &params, palette, style, bg_ctx, i18n);
            },
        )
    }
}

static KEYCAST_HOST: OnceLock<Mutex<KeycastHostOverlay>> = OnceLock::new();

pub fn global_keycast_overlay() -> &'static Mutex<KeycastHostOverlay> {
    KEYCAST_HOST.get_or_init(|| Mutex::new(KeycastHostOverlay::default()))
}

/// 进程热重启 Ledger 恢复钩子：保持上次激活中的按键提示胶囊。
pub fn restore_keycast_from_ledger() {
    let mut guard = global_keycast_overlay()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if guard.visible && (!guard.machine.rows().is_empty() || guard.mouse_widget.is_visible()) {
        let _ = guard.render_keycast_window();
    }
}

unsafe extern "system" fn keycast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            if let Ok(g) = global_keycast_overlay().try_lock()
                && (g.alt_drag.is_dragging || g.alt_drag.interactive_hit_test)
            {
                return LRESULT(HTCLIENT as isize);
            }
            LRESULT(HTTRANSPARENT as isize)
        }
        WM_SETCURSOR => {
            if let Ok(g) = global_keycast_overlay().try_lock()
                && (g.alt_drag.is_dragging || g.alt_drag.interactive_hit_test)
            {
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, IDC_SIZEALL) {
                        SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let alt_down = unsafe { (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 };
            if alt_down
                && let Ok(mut g) = global_keycast_overlay().try_lock()
                && !g.machine.is_docked()
            {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let now_ms = now_epoch_ms();
                g.alt_drag.is_dragging = true;
                g.alt_drag.drag_start_cursor = (pt.x, pt.y);
                g.alt_drag.drag_start_pos = (g.placement_rect.left, g.placement_rect.top);
                g.mouse_widget.suppress_drag_left_click = true;
                g.machine.hold_rows_during_drag(now_ms);
                g.mouse_widget.hold_during_drag(now_ms);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(mut g) = global_keycast_overlay().try_lock()
                && g.alt_drag.is_dragging
            {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    let next_x =
                        g.alt_drag.drag_start_pos.0 + (pt.x - g.alt_drag.drag_start_cursor.0);
                    let next_y =
                        g.alt_drag.drag_start_pos.1 + (pt.y - g.alt_drag.drag_start_cursor.1);
                    let w = g.placement_rect.width().max(1);
                    let h = g.placement_rect.height().max(1);
                    g.placement_rect = RectI::new(next_x, next_y, next_x + w, next_y + h);
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            next_x,
                            next_y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        );
                    }
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut g) = global_keycast_overlay().try_lock()
                && g.alt_drag.is_dragging
            {
                g.alt_drag.is_dragging = false;
                g.mouse_widget.suppress_drag_left_click = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (fx, fy) = (g.placement_rect.left, g.placement_rect.top);
                let _ = g.commit_dragged_position(fx, fy);
                g.sync_alt_drag_hit_test_mode(now_epoch_ms());
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_keycast_overlay().try_lock()
                && g.alt_drag.is_dragging
                && lparam.0 as usize != hwnd.0 as usize
            {
                g.alt_drag.is_dragging = false;
                g.mouse_widget.suppress_drag_left_click = false;
                let (fx, fy) = (g.placement_rect.left, g.placement_rect.top);
                let _ = g.commit_dragged_position(fx, fy);
                g.sync_alt_drag_hit_test_mode(now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_HELP => LRESULT(0),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::keycast_glyphs::{KeycastGlyphKind, resolve_keycast_glyph_kind};
    use std::path::PathBuf;
    use t3k_graphics::{FloatingOverlayStyle, RectF, SurfaceMaterial, ThemePalette, wcag_contrast_ratio};
    use t3k_i18n::UiLanguage;
    use t3k_keycast::KeycastStateMachine;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_NONE, IDWriteInlineObject,
    };

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn all_12_vector_glyphs_resolve_cleanly() {
        let cases = [
            ("Up", KeycastGlyphKind::ArrowUp),
            ("Down", KeycastGlyphKind::ArrowDown),
            ("Left", KeycastGlyphKind::ArrowLeft),
            ("Right", KeycastGlyphKind::ArrowRight),
            ("Backspace", KeycastGlyphKind::Backspace),
            ("MediaPrev", KeycastGlyphKind::MediaPrev),
            ("MediaNext", KeycastGlyphKind::MediaNext),
            ("PlayPause", KeycastGlyphKind::MediaPlayPause),
            ("MediaStop", KeycastGlyphKind::MediaStop),
            ("VolumeMute", KeycastGlyphKind::VolumeMute),
            ("VolumeDown", KeycastGlyphKind::VolumeDown),
            ("VolumeUp", KeycastGlyphKind::VolumeUp),
        ];
        for (tok, expected) in cases {
            assert_eq!(resolve_keycast_glyph_kind(tok), Some(expected));
        }
    }

    #[test]
    fn keycast_batches_repeats_and_respects_password_privacy_mute() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);

        let secret_fg = KeycastForegroundContext {
            uia_is_password: true,
            ..Default::default()
        };
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + A");
        assert!(!host.push_key_event(&ev, 1000, &secret_fg, wa));
        assert!(!host.visible);

        let safe_fg = KeycastForegroundContext::default();
        assert!(host.push_key_event(&ev, 1100, &safe_fg, wa));
        assert!(host.push_key_event(&ev, 1180, &safe_fg, wa));
        assert_eq!(host.machine.rows().last().unwrap().items[0].repeat_count, 2);
        assert!(host.visible);
        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn channel2_consumes_mouse_widget_respects_show_mouse_and_bit13() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let safe_fg = KeycastForegroundContext::default();

        // 1. KeyDown 绝不重复入键盘队列
        let kb_slot = InputStreamSlot {
            seq: 1,
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: 0x50,
            x: 0,
            y: 0,
            delta: 0x06,
            timestamp_ms: 1000,
        };
        assert_eq!(
            host.consume_stream_with_context_bits(&[kb_slot], &safe_fg, wa, 0, 1000),
            0
        );
        assert!(host.machine.rows().is_empty());

        // 2. 右键 + 纵向滚轮上滑同时点亮拟物鼠标，横向滚轮被忽略
        let click_slot = InputStreamSlot {
            seq: 2,
            event_kind: InputStreamEventKind::MouseButtonDown as u32,
            vk_or_button: 2,
            x: 500,
            y: 400,
            delta: 0,
            timestamp_ms: 1100,
        };
        let wheel_slot = InputStreamSlot {
            seq: 3,
            event_kind: InputStreamEventKind::MouseWheel as u32,
            vk_or_button: 0,
            x: 500,
            y: 400,
            delta: 120,
            timestamp_ms: 1150,
        };
        let hwheel_slot = InputStreamSlot {
            seq: 4,
            event_kind: InputStreamEventKind::MouseWheel as u32,
            vk_or_button: 1,
            x: 500,
            y: 400,
            delta: -120,
            timestamp_ms: 1160,
        };
        let consumed = host.consume_stream_with_context_bits(
            &[click_slot, wheel_slot, hwheel_slot],
            &safe_fg,
            wa,
            0,
            1160,
        );
        assert_eq!(consumed, 2);
        assert!(host.visible);
        assert!(host.mouse_widget.right.pressed);
        assert_eq!(host.mouse_widget.wheel.direction, 1);

        // 3. 关闭 showMouse 子开关后不再消费鼠标流
        host.apply_settings_patch(&json!({ "showMouse": false }), wa);
        assert!(!host.mouse_widget.is_visible());
        assert_eq!(
            host.consume_stream_with_context_bits(&[click_slot], &safe_fg, wa, 0, 1200),
            0
        );

        // 4. 重开 showMouse 并检验 Bit 13 密码框静默隐藏
        host.apply_settings_patch(&json!({ "showMouse": true }), wa);
        let _ = host.consume_stream_with_context_bits(&[click_slot], &safe_fg, wa, 0, 1250);
        assert!(host.visible);
        let muted = host.consume_stream_with_context_bits(
            &[click_slot],
            &safe_fg,
            wa,
            CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD,
            1300,
        );
        assert_eq!(muted, 0);
        assert!(host.is_password_muted);
        assert!(!host.visible);
        assert!(!host.mouse_widget.is_visible());

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn capsule_colors_presets_fade_alpha_and_skeuomorphic_mouse_render_offscreen() {
        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let i18n_ar = test_i18n(UiLanguage::ArSA);

        // 验证 4 套核心预设（深色经典 / 浅色磨砂 / 主题跟随 / 高对比琥珀演示）+ 12 种矢量图标 + 拟物鼠标并发渲染
        let presets = [
            ("#1c1c22", "#FFFFFF", "auto", "auto", 80),
            ("#F8FAFC", "#0F172A", "auto", "auto", 92),
            ("#0B0D12", "#FACC15", "#F59E0B", "#0B0D12", 94),
        ];

        for (bg, txt, mod_bg, mod_txt, opa) in presets {
            let settings = KeycastSettings {
                background_color: bg.to_string(),
                text_color: txt.to_string(),
                modifier_keycap_color: mod_bg.to_string(),
                modifier_text_color: mod_txt.to_string(),
                opacity: opa,
                ..Default::default()
            };
            let mut machine = KeycastStateMachine::new(settings.clone());
            let fg = KeycastForegroundContext::default();
            let ev1 = KeycastKeyEvent::from_combo_str("Ctrl + Shift + K");
            let _ = machine.push_key(&ev1, 1000, &fg);
            let _ = machine.push_key(&ev1, 1100, &fg);
            let ev2 = KeycastKeyEvent::from_combo_str("Win + Backspace");
            let _ = machine.push_key(&ev2, 1600, &fg);
            let _ = machine.tick(1650, 0.016);

            let mut mouse = KeycastMouseWidgetState::default();
            mouse.trigger_demo_pulse(1600, 1500);
            let pal = ThemePalette::resolve_for_state(
                bg != "#F8FAFC",
                false,
                SurfaceMaterial::Mica,
                "blue",
            );
            let tokens = resolve_style_tokens(&settings, "blue", false, !pal.is_dark);

            let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 760, 260, |rt| {
                let params = KeycastSceneRenderParams {
                    rows: machine.rows(),
                    mouse_widget: Some(&mouse),
                    status_banner: None,
                    settings: &settings,
                    tokens: &tokens,
                    anchor: KeycastAnchor::BottomCenter,
                    viewport_size: (760.0, 260.0),
                    dpi_scale: 1.0,
                    docked: false,
                };
                render_keycast_scene_d2d(
                    &gfx,
                    rt,
                    &params,
                    &pal,
                    FloatingOverlayStyle::Frosted,
                    None,
                    &i18n_zh,
                );
            })
            .expect("render preset offscreen");
            assert_eq!((img.width(), img.height()), (760, 260));
            // 校验画面确有非透明像素绘制出来
            assert!(img.as_bytes().as_chunks::<4>().0.iter().any(|px| px[3] > 20));
        }

        // 高对比度 WCAG AAA + RTL 阿拉伯语渲染
        let hc_pal =
            ThemePalette::resolve_for_state(true, true, SurfaceMaterial::PurePorcelain, "cyan");
        assert!(wcag_contrast_ratio(hc_pal.primary_text, hc_pal.panel_bg) >= 7.0);
        let hc_settings = KeycastSettings::default();
        let hc_tokens = resolve_style_tokens(&hc_settings, "cyan", true, false);
        let mut mouse_rtl = KeycastMouseWidgetState::default();
        mouse_rtl.trigger_demo_pulse(2000, 1500);
        let img_hc = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 220, |rt| {
            let params = KeycastSceneRenderParams {
                rows: &[],
                mouse_widget: Some(&mouse_rtl),
                status_banner: None,
                settings: &hc_settings,
                tokens: &hc_tokens,
                anchor: KeycastAnchor::TopRight,
                viewport_size: (640.0, 220.0),
                dpi_scale: 1.25,
                docked: false,
            };
            render_keycast_scene_d2d(
                &gfx,
                rt,
                &params,
                &hc_pal,
                FloatingOverlayStyle::Solid,
                None,
                &i18n_ar,
            );
        })
        .expect("render hc rtl mouse");
        assert_eq!((img_hc.width(), img_hc.height()), (640, 220));
    }

    #[test]
    fn commit_dragged_position_clamps_and_snaps_anchor() {
        let mut host = KeycastHostOverlay {
            placement_rect: RectI::new(0, 0, 400, 140),
            ..Default::default()
        };
        let (anchor, cx, cy) = host.commit_dragged_position(100, 100);
        assert!(host.machine.settings().has_custom_position);
        assert_eq!(host.machine.settings().custom_x, cx);
        assert_eq!(host.machine.settings().custom_y, cy);
        assert_eq!(host.machine.settings().position, anchor);
    }

    #[test]
    fn fade_alpha_syncs_capsule_outline_and_docking_region_constrains_placement() {
        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let settings = KeycastSettings {
            background_color: "#F8FAFC".to_string(),
            text_color: "#0F172A".to_string(),
            opacity: 92,
            ..Default::default()
        };
        let mut machine = KeycastStateMachine::new(settings.clone());
        let _ = machine.push_key(
            &KeycastKeyEvent::from_combo_str("Ctrl + C"),
            1000,
            &KeycastForegroundContext::default(),
        );
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");
        let tokens = resolve_style_tokens(&settings, "blue", false, true);
        let render_max_alpha = |row_opacity: f32| -> u8 {
            let mut rows = machine.rows().to_vec();
            rows[0].opacity = row_opacity;
            rows[0].items[0].opacity = 1.0;
            let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 420, 140, |rt| {
                let params = KeycastSceneRenderParams {
                    rows: &rows,
                    mouse_widget: None,
                    status_banner: None,
                    settings: &settings,
                    tokens: &tokens,
                    anchor: KeycastAnchor::Center,
                    viewport_size: (420.0, 140.0),
                    dpi_scale: 1.0,
                    docked: false,
                };
                render_keycast_scene_d2d(
                    &gfx,
                    rt,
                    &params,
                    &pal,
                    FloatingOverlayStyle::Frosted,
                    None,
                    &i18n_zh,
                );
            })
            .expect("render capsule");
            img.as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| px[3])
                .max()
                .unwrap_or(0)
        };
        let full_a = render_max_alpha(1.0);
        let mid_a = render_max_alpha(0.15);
        let tail_a = render_max_alpha(0.02);
        // 满不透明清晰饱和、中段同步淡出无外框僵住、尾帧趋近透明零跳闪
        assert!(full_a >= 230, "expected full alpha >= 230, got {full_a}");
        assert!(mid_a <= 95 && mid_a < full_a / 2, "expected mid fade alpha <= 95, got {mid_a}");
        assert!(tail_a <= 18 && tail_a < mid_a, "expected tail fade alpha <= 18, got {tail_a}");

        // 验证录屏停靠区域真实约束 placement_rect
        let mut host = KeycastHostOverlay::default();
        let dock = KeycastRect::new(200, 150, 760, 550);
        host.set_docking_region(Some(dock), RectI::new(0, 0, 1920, 1040));
        host.sync_dpi_and_viewport(RectI::new(0, 0, 1920, 1040));
        let placed = compute_overlay_placement(
            host.effective_target_bounds(RectI::new(0, 0, 1920, 1040)),
            host.dpi_scale,
            host.machine.settings().font_size,
            &host.machine.settings().position,
            0,
            0,
            false,
            0,
            0,
            host.machine.is_docked(),
        );
        assert!(placed.x >= dock.left && placed.x + placed.width <= dock.right);
        assert!(placed.y >= dock.top && placed.y + placed.height <= dock.bottom);
    }

    #[test]
    fn keycast_disables_ellipsis_and_keeps_full_width_across_repeat_animation() {
        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);

        // 1. Keycast 使用的 TextFormat 严禁挂载任何省略号修剪符号 (ellipsis = false)
        let fmt = crate::overlays::shared_ui::overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            24.0,
            crate::render::d2d::TextWeight::Bold,
            crate::render::d2d::TextAlign::Center,
            crate::render::d2d::TextParaAlign::Center,
            false,
            false,
            &i18n_zh,
        )
        .expect("rep_fmt");
        let mut trimming = DWRITE_TRIMMING::default();
        let mut sign: Option<IDWriteInlineObject> = None;
        unsafe {
            fmt.GetTrimming(&mut trimming, &mut sign)
                .expect("GetTrimming");
        }
        assert_eq!(trimming.granularity, DWRITE_TRIMMING_GRANULARITY_NONE);
        assert!(sign.is_none(), "Keycast 文本格式绝不允许挂载 CreateEllipsisTrimmingSign");

        // 2. Ctrl+F 连击 x2 在动画 0.25 / 0.5 / 0.994 / 1.0 各阶段，brect 宽度恒为 rep_tw + >=6px，绝不压窄
        let badge_txt = "×2";
        let rep_tw = crate::overlays::shared_ui::measure_text_width_dip(
            &gfx.dwrite_factory,
            badge_txt,
            &fmt,
        );
        let cap_rect = RectF::from_xywh(12.0, 12.0, 220.0, 48.0);
        for &prog in &[0.25f32, 0.5, 0.994, 1.0] {
            let layout = crate::overlays::keycast_render::compute_repeat_badge_layout_rects(
                cap_rect,
                140.0,
                rep_tw,
                prog,
                27.0,
                34.0,
                36.0,
                1.0,
                false,
            );
            assert!(layout.safe_overhang_px >= 6.0);
            assert!(
                layout.text_layout_rect.width() >= rep_tw + 6.0 - 1e-3,
                "prog={prog}: text_layout_rect width {} < rep_tw + 6.0 ({})",
                layout.text_layout_rect.width(),
                rep_tw + 6.0
            );
            if (prog - 1.0).abs() < 1e-5 {
                assert!(
                    layout.clip_slot_rect.width() >= rep_tw + 6.0 - 1e-3,
                    "prog=1.0 时裁剪槽位必须完全展开"
                );
            }
        }

        // 3. 验证连续按两次 Ctrl+F 渲染无异常且各动画阶段完整收敛到 1.0
        let settings = KeycastSettings::default();
        let mut machine = KeycastStateMachine::new(settings.clone());
        let fg = KeycastForegroundContext::default();
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + F");
        assert_eq!(
            machine.push_key(&ev, 1000, &fg),
            PushKeyOutcome::StartedNewRow { total_rows: 1 }
        );
        assert_eq!(
            machine.push_key(&ev, 1120, &fg),
            PushKeyOutcome::Repeated { repeat_count: 2 }
        );
        let pal = ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Mica, "blue");
        let tokens = resolve_style_tokens(&settings, "blue", false, false);
        for &prog in &[0.25f32, 0.5, 0.994, 1.0] {
            let mut rows = machine.rows().to_vec();
            rows[0].opacity = 1.0;
            rows[0].items[0].opacity = 1.0;
            rows[0].items[0].badge_width_progress = prog;
            rows[0].items[0].badge_opacity = 1.0;
            rows[0].items[0].badge_scale = 1.0;
            let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 360, 120, |rt| {
                let params = KeycastSceneRenderParams {
                    rows: &rows,
                    mouse_widget: None,
                    status_banner: None,
                    settings: &settings,
                    tokens: &tokens,
                    anchor: KeycastAnchor::TopLeft,
                    viewport_size: (360.0, 120.0),
                    dpi_scale: 1.0,
                    docked: false,
                };
                render_keycast_scene_d2d(
                    &gfx,
                    rt,
                    &params,
                    &pal,
                    FloatingOverlayStyle::Solid,
                    None,
                    &i18n_zh,
                );
            })
            .expect("render ctrl+f x2");
            assert!(img.as_bytes().as_chunks::<4>().0.iter().any(|px| px[3] > 20));
        }

        // 4. 验证紧致画布收缩：单条 Ctrl+F 绝不分配 1804x376 超大画布，且宽组合退场后可紧致回缩
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa_2k = RectI::new(0, 0, 2560, 1400);
        assert!(host.push_key_event(&ev, 2000, &fg, wa_2k));
        let scale = host.dpi_scale.clamp(1.0, 4.0);
        assert!(
            host.placement_rect.width() < (360.0 * scale).ceil() as i32
                && host.placement_rect.height() < (140.0 * scale).ceil() as i32,
            "Ctrl+F 必须紧致收缩画布 (scale={scale})，实际为 {:?}",
            host.placement_rect
        );
        // 滑入动画收敛后画布应进一步收紧（去除 slide 预留偏置）
        for step in 1..=60u64 {
            let _ = host.tick_fade_with_dt(2000 + step * 16, 0.016);
        }
        assert!(
            host.placement_rect.width() < (260.0 * scale).ceil() as i32,
            "稳态 Ctrl+F 紧致画布宽度应进一步收紧 (scale={scale})，实际={:?}",
            host.placement_rect
        );
        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn keycast_capture_freeze_hides_and_restores_without_leaking() {
        let _ui_guard = crate::native_win::lock_test_ui();
        {
            let mut g = global_keycast_overlay().lock().unwrap();
            g.clear_all();
            let wa = RectI::new(0, 0, 1920, 1040);
            let fg = KeycastForegroundContext::default();
            assert!(g.push_key_event(&KeycastKeyEvent::from_combo_str("Ctrl + F"), 1000, &fg, wa));
            assert!(g.visible);
        }

        set_capture_frozen_hidden(true);
        {
            let g = global_keycast_overlay().lock().unwrap();
            assert!(!g.visible);
            assert!(g.restore_after_capture_freeze);
        }

        set_capture_frozen_hidden(false);
        {
            let mut g = global_keycast_overlay().lock().unwrap();
            assert!(g.visible);
            assert!(!g.restore_after_capture_freeze);

            // 验证 Keycast 窗口强制保持 WDA_NONE (0)，绝不触发黑框
            let mut aff: u32 = 0xFFFF;
            let ok = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity(
                    HWND(g.hwnd_raw as *mut std::ffi::c_void),
                    &mut aff,
                )
            };
            assert!(ok.is_ok());
            assert_eq!(aff, windows::Win32::UI::WindowsAndMessaging::WDA_NONE.0);

            g.clear_all();
            crate::native_win::destroy_native_window("keycast_overlay", &mut g.hwnd_raw);
        }
    }

    #[test]
    fn keycast_tick_fade_converges_repeat_badge_to_1_0_and_renders_steady_final_frame() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let fg = KeycastForegroundContext::default();
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + F");
        assert!(host.push_key_event(&ev, 1000, &fg, wa));
        assert!(host.push_key_event(&ev, 1100, &fg, wa));
        assert_eq!(host.machine.rows()[0].items[0].repeat_count, 2);

        // 连续步进 16ms 帧直至所有参数包括 badge_width_progress 精确收敛到 1.0，并验证额外终态稳态帧提交
        for step in 1..=90u64 {
            assert!(host.tick_fade_with_dt(1100 + step * 16, 0.016));
            if !host.needs_final_steady_frame
                && host.machine.rows()[0].items[0].badge_width_progress >= 1.0
            {
                break;
            }
        }
        let item = &host.machine.rows()[0].items[0];
        assert!(
            (item.badge_width_progress - 1.0).abs() < 1e-6,
            "badge_width_progress 必须精确收敛到 1.0，实际={}",
            item.badge_width_progress
        );
        // 终态稳态帧必须已提交且清除 pending 标志
        assert!(!host.needs_final_steady_frame);

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn capture_overlay_context_bit_hides_floating_keycast_and_exempts_docked_mode() {
        let _ui_guard = crate::native_win::lock_test_ui();
        set_capture_frozen_hidden_with_bits(false, 0);

        // 1. 悬浮态下 CONTEXT_BIT_CAPTURE_OVERLAY 置位时，tick_fade_with_dt_and_bits 必须立即隐身并标记待恢复
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let fg = KeycastForegroundContext::default();
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + F");
        assert!(host.push_key_event(&ev, 1000, &fg, wa));
        assert!(host.visible);

        assert!(host.tick_fade_with_dt_and_bits(1016, 0.016, CONTEXT_BIT_CAPTURE_OVERLAY));
        assert!(!host.visible);
        assert!(host.restore_after_capture_freeze);

        // 全局静态锁若解除冻屏但 host_bits 仍带 CONTEXT_BIT_CAPTURE_OVERLAY，绝不抢跑闪现
        {
            let mut g = global_keycast_overlay().lock().unwrap();
            *g = KeycastHostOverlay::default();
            assert!(g.push_key_event(&ev, 1000, &fg, wa));
        }
        set_capture_frozen_hidden_with_bits(true, CONTEXT_BIT_CAPTURE_OVERLAY);
        set_capture_frozen_hidden_with_bits(false, CONTEXT_BIT_CAPTURE_OVERLAY);
        {
            let g = global_keycast_overlay().lock().unwrap();
            assert!(
                !g.visible && g.restore_after_capture_freeze,
                "CONTEXT_BIT_CAPTURE_OVERLAY 未清除前解冻不得闪现 Keycast"
            );
        }
        set_capture_frozen_hidden_with_bits(false, 0);
        {
            let mut g = global_keycast_overlay().lock().unwrap();
            assert!(g.visible);
            g.clear_all();
            crate::native_win::destroy_native_window("keycast_overlay", &mut g.hwnd_raw);
        }

        // 上下文位清零后，tick_fade_with_dt_and_bits 自动恢复显示
        assert!(host.tick_fade_with_dt_and_bits(1032, 0.016, 0));
        assert!(host.visible);
        assert!(!host.restore_after_capture_freeze);

        // 2. 切入录屏停靠区域后，即使 host_bits 仍携带 CONTEXT_BIT_CAPTURE_OVERLAY 也不得误隐 Keycast
        host.set_docking_region(Some(KeycastRect::new(200, 120, 900, 620)), wa);
        assert!(host.tick_fade_with_dt_and_bits(1048, 0.016, CONTEXT_BIT_CAPTURE_OVERLAY));
        assert!(
            host.visible,
            "录屏停靠模式下 CONTEXT_BIT_CAPTURE_OVERLAY 不得误隐 Keycast"
        );

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn repeat_badge_frame_zero_and_height_expansion_behave_smoothly() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let fg = KeycastForegroundContext::default();
        let ev_f = KeycastKeyEvent::from_combo_str("Ctrl + F");

        assert!(host.push_key_event(&ev_f, 1000, &fg, wa));
        assert!(host.push_key_event(&ev_f, 1080, &fg, wa));
        let frame0_prog = host.machine.rows()[0].items[0].badge_width_progress;
        assert!(
            frame0_prog > 0.05 && frame0_prog < 0.25,
            "第 0 帧连击进度必须以连续小初值起步（>0.05），实测={frame0_prog}"
        );
        assert_eq!(
            crate::overlays::keycast_render::effective_repeat_badge_width_progress(frame0_prog),
            frame0_prog
        );

        // 第 1 帧步进必须单调递增，不得出现 1.0 -> 0.27 的回跳
        assert!(host.tick_fade_with_dt_and_bits(1096, 0.016, 0));
        let frame1_prog = host.machine.rows()[0].items[0].badge_width_progress;
        assert!(
            frame1_prog > frame0_prog,
            "badge_width_progress 必须单调展开: frame0={frame0_prog} frame1={frame1_prog}"
        );

        // 增高检测：新行触发高度增加即便宽度未变且差值 <= 16px，也必须立即随 compact.height() 扩窗
        let mut prev_h = host.placement_rect.height();
        let new_row_ts = 1096 + host.machine.settings().merge_timeout_ms.max(400) + 50;
        let ev_s = KeycastKeyEvent::from_combo_str("Ctrl + S");
        assert!(host.push_key_event(&ev_s, new_row_ts, &fg, wa));
        assert!(host.machine.rows().len() >= 2);
        assert!(host.tick_fade_with_dt_and_bits(new_row_ts + 16, 0.016, 0));
        assert!(
            host.placement_rect.height() > prev_h,
            "新行加入后窗口高度必须扩展: prev={prev_h} now={}",
            host.placement_rect.height()
        );
        // 人为将 placement_rect 压矮 12px（<= 16px 阈值）验证 compact.height() > placement_rect.height() 仍可立即扩窗
        host.placement_rect.bottom = host.placement_rect.bottom.saturating_sub(12);
        prev_h = host.placement_rect.height();
        assert!(host.tick_fade_with_dt_and_bits(new_row_ts + 32, 0.016, 0));
        assert!(
            host.placement_rect.height() > prev_h,
            "compact.height() > placement_rect.height() 即便差值 <= 16px 也必须立即扩高"
        );

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn custom_right_bottom_position_and_centered_slide_width_stay_stable() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let fg = KeycastForegroundContext::default();
        host.apply_settings_patch(
            &json!({
                "hasCustomPosition": true,
                "customX": 1580,
                "customY": 920,
                "position": "bottom_right",
                "keyAnim": "slide"
            }),
            wa,
        );
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + K");
        assert!(host.push_key_event(&ev, 1000, &fg, wa));
        let expected_left = 1580i32.min(wa.right - host.placement_rect.width());
        let expected_top = 920i32.min(wa.bottom - host.placement_rect.height());
        assert_eq!(
            (host.placement_rect.left, host.placement_rect.top),
            (expected_left, expected_top),
            "右半屏/底边自定义坐标必须按紧致窗宽精确夹紧，不得被 1200px 默认画布拉回中左区，实际={:?}",
            host.placement_rect
        );
        assert!(
            host.placement_rect.left > wa.width() / 2,
            "自定义右半屏坐标必须保持在屏幕右半区，实际={:?}",
            host.placement_rect
        );
        host.clear_all();

        // 验证居中 slide 动画对称预留 2*max_slide_pad 且动画进行中不中途缩窗
        let mut center_host = KeycastHostOverlay::default();
        center_host.apply_settings_patch(
            &json!({
                "hasCustomPosition": false,
                "position": "bottom_center",
                "keyAnim": "slide"
            }),
            wa,
        );
        assert!(center_host.push_key_event(&ev, 2000, &fg, wa));
        let initial_w = center_host.placement_rect.width();
        assert!(center_host.tick_fade_with_dt_and_bits(2016, 0.016, 0));
        if center_host.has_active_anim {
            assert!(
                center_host.placement_rect.width() >= initial_w,
                "活跃 slide 动画期不得中途缩窗抖动: init={initial_w} mid={}",
                center_host.placement_rect.width()
            );
        }
        center_host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
        crate::native_win::destroy_native_window("keycast_overlay", &mut center_host.hwnd_raw);
    }

    #[test]
    fn alt_drag_hit_test_stays_click_through_when_cursor_far_from_keycast() {
        let rect = RectI::new(1000, 1250, 1200, 1350);
        assert!(!should_keycast_enter_alt_drag_hit_test(false, false, true, (400, 400), rect));
        assert!(should_keycast_enter_alt_drag_hit_test(false, false, true, (1050, 1300), rect));
        assert!(should_keycast_enter_alt_drag_hit_test(false, true, false, (200, 200), rect));
        assert!(!should_keycast_enter_alt_drag_hit_test(true, false, true, (1050, 1300), rect));
    }
}
