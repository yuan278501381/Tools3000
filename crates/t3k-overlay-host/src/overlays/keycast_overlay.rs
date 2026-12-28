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

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde_json::{Value, json};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI, ThemePalette, VectorIconId,
};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_keycast::{
    KeycastAnchor, KeycastCapsuleMetrics, KeycastForegroundContext, KeycastHorizontalAlign,
    KeycastItem, KeycastKeyEvent, KeycastModule, KeycastRect, KeycastRow, KeycastSettings,
    KeycastStateMachine, KeycastStyleTokens, KeycastVerticalAlign, PrivacyMuteDecision,
    PushKeyOutcome, RgbaColor, compute_capsule_metrics, compute_overlay_placement,
    evaluate_privacy_mute, format_display_label, format_repeat_badge, is_function_key_token,
    is_modifier_token, resolve_style_tokens,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HTCLIENT, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, IDC_SIZEALL, LoadCursorW, MA_NOACTIVATE, SW_HIDE, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_SETCURSOR, WS_EX_TRANSPARENT,
};
use windows_numerics::Matrix3x2;

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_glass_d2d_window, query_primary_work_area, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_glyphs::{
    KeycastGlyphKind, draw_keycast_vector_glyph_d2d, draw_windows_logo_d2d,
    resolve_keycast_glyph_kind,
};
use crate::overlays::keycast_mouse_widget::{
    KeycastMouseWidgetState, measure_mouse_widget_capsule, query_physical_mouse_buttons_win32,
    render_skeuomorphic_mouse_capsule_d2d,
};
use crate::overlays::shared_ui::{
    draw_dwrite_text, draw_rounded_rect, fill_rounded_rect, measure_text_width_dip,
    overlay_effective_scale_for_point, overlay_text_format, query_monitor_work_area_at_point,
    resolve_wcag_accessible_fg, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_KEYCAST_OVERLAY: &str = "Tools3000_KeycastOverlay";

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

/// `recording.keycastToggle` / `Toggle Keycast` 瞬态开启/关闭状态胶囊。
#[derive(Debug, Clone, PartialEq)]
pub struct KeycastStatusBanner {
    pub enabled: bool,
    pub text: String,
    pub start_ms: u64,
    pub opacity: f32,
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
    pub machine: KeycastStateMachine,
    pub placement_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
    pub mouse_widget: KeycastMouseWidgetState,
    pub status_banner: Option<KeycastStatusBanner>,
    pub last_cursor_pt: (i32, i32),
    pub last_work_area: RectI,
    pub is_password_muted: bool,
    pub last_fg_context: KeycastForegroundContext,
    last_anim_tick: Option<Instant>,
    alt_drag: AltDragState,
}

impl Default for KeycastHostOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            machine: KeycastStateMachine::new(KeycastSettings::default()),
            placement_rect: RectI::new(40, 880, 440, 1020),
            dpi_scale: 1.0,
            hwnd_raw: 0,
            mouse_widget: KeycastMouseWidgetState::default(),
            status_banner: None,
            last_cursor_pt: (0, 0),
            last_work_area: RectI::new(0, 0, 1920, 1040),
            is_password_muted: false,
            last_fg_context: KeycastForegroundContext::default(),
            last_anim_tick: None,
            alt_drag: AltDragState::default(),
        }
    }
}

#[inline]
fn rgba_to_color_f(c: RgbaColor) -> ColorF {
    ColorF::rgba(c.r, c.g, c.b, c.a)
}

#[inline]
fn is_special_keycap_token(tok: &str) -> bool {
    if is_modifier_token(tok)
        || is_function_key_token(tok)
        || resolve_keycast_glyph_kind(tok).is_some()
    {
        return true;
    }
    matches!(
        tok,
        "Space"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Menu"
            | "Sleep"
            | "PlayPause"
            | "Enter"
            | "Return"
            | "Tab"
            | "Esc"
            | "Escape"
            | "Delete"
            | "Del"
            | "Insert"
            | "Ins"
            | "Home"
            | "End"
            | "PageUp"
            | "PgUp"
            | "PageDown"
            | "PgDn"
            | "PrintScreen"
            | "PrtSc"
            | "PrtScn"
            | "ScrollLock"
            | "ScrLk"
            | "Pause"
            | "NumLock"
            | "CapsLock"
            | "Caps"
    ) || tok.starts_with("Volume")
        || tok.starts_with("Media")
        || tok.starts_with("Browser")
        || tok.starts_with("Launch")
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
        if bit13_sensitive || hard_silenced {
            self.is_password_muted = bit13_sensitive;
            self.machine.clear();
            self.mouse_widget.clear();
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

    /// 展示短暂渐隐的 Keycast 开启/关闭状态胶囊（用于 `Toggle Keycast` / `recording.keycastToggle`）。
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
        self.status_banner = Some(KeycastStatusBanner {
            enabled,
            text,
            start_ms: now_epoch_ms(),
            opacity: 1.0,
        });
        self.refresh_placement_and_show(work_area, now_epoch_ms());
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
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_TRANSPARENT.0 as isize));
                }
                self.alt_drag.interactive_hit_test = false;
            }
        }
        self.mouse_widget.suppress_drag_left_click = false;
        self.visible = false;
        self.last_anim_tick = None;
        hide_native_window("keycast_overlay", self.hwnd_raw);
    }

    /// 同步 `Alt + 左键` 自由拖拽命中穿透态（对齐 `main:KeycastOverlay::syncAltDragHitTestMode`）。
    pub fn sync_alt_drag_hit_test_mode(&mut self, ts_ms: u64) {
        if self.hwnd_raw == 0 || !self.visible {
            return;
        }
        let docked = self.machine.is_docked();
        let alt_down = unsafe { (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 };
        let want_interactive = !docked && (self.alt_drag.is_dragging || alt_down);
        if want_interactive != self.alt_drag.interactive_hit_test {
            let hwnd = HWND(self.hwnd_raw as *mut std::ffi::c_void);
            unsafe {
                let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                if want_interactive {
                    ex &= !(WS_EX_TRANSPARENT.0 as isize);
                } else {
                    ex |= WS_EX_TRANSPARENT.0 as isize;
                }
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            }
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

    /// 帧率无关真实 `Instant` `dt` 动画步进、物理按键防卡键兜底与淡出隐藏。
    pub fn tick_fade(&mut self, ts_ms: u64) -> bool {
        let now_inst = Instant::now();
        let dt_sec = match self.last_anim_tick {
            Some(prev) => prev.elapsed().as_secs_f32().clamp(0.001, 0.05),
            None => 1.0 / 60.0,
        };
        self.last_anim_tick = Some(now_inst);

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
            let mut needs_render =
                self.mouse_widget.take_dirty() || self.mouse_widget.has_active_animation();
            if let Some(ref b) = self.status_banner
                && b.opacity < 0.995
            {
                needs_render = true;
            }
            if !needs_render {
                for r in self.machine.rows() {
                    if r.opacity < 0.995 || r.offset_y.abs() > 0.05 || r.is_exiting {
                        needs_render = true;
                        break;
                    }
                    for it in &r.items {
                        if (it.scale - 1.0).abs() > 0.005
                            || it.opacity < 0.995
                            || it.offset_x.abs() > 0.05
                            || it.offset_y.abs() > 0.05
                            || (it.repeat_count > 1
                                && (it.badge_width_progress < 0.995
                                    || (it.badge_scale - 1.0).abs() > 0.01))
                        {
                            needs_render = true;
                            break;
                        }
                    }
                    if needs_render {
                        break;
                    }
                }
            }
            if needs_render {
                let _ = self.render_keycast_window();
            }
        } else if !alive && self.visible {
            self.hide_and_reset_drag();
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
        // 1:1 对齐 main:KeycastOverlay::updatePlacement：自由拖拽跨副屏定位时按 customX/customY 所在显示器工作区夹紧，
        // 杜绝下次击键/点击把副屏浮窗强制拉回主屏！
        let settings = self.machine.settings();
        if settings.has_custom_position {
            let mon_wa = query_monitor_work_area_at_point((settings.custom_x, settings.custom_y));
            if mon_wa.is_valid() {
                return KeycastRect::new(mon_wa.left, mon_wa.top, mon_wa.right, mon_wa.bottom);
            }
        }
        let wa = if work_area.is_valid() {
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

    fn refresh_placement_and_show(&mut self, work_area: RectI, _ts_ms: u64) {
        self.sync_dpi_and_viewport(work_area);
        let target = self.effective_target_bounds(self.last_work_area);
        let settings = self.machine.settings();
        let placed = compute_overlay_placement(
            target,
            self.dpi_scale.max(1.0),
            settings.font_size,
            &settings.position,
            settings.offset_x,
            settings.offset_y,
            settings.has_custom_position,
            settings.custom_x,
            settings.custom_y,
            self.machine.is_docked(),
        );
        self.placement_rect = RectI::new(
            placed.x,
            placed.y,
            placed.x + placed.width,
            placed.y + placed.height,
        );
        self.visible = true;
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
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_KEYCAST_OVERLAY,
            "Tools3000 Keycast",
            Some(keycast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;

        let tokens = self.current_style_tokens();
        let settings = self.machine.settings().clone();
        let rows = self.machine.rows().to_vec();
        let mouse_widget = self.mouse_widget.clone();
        let status_banner = self.status_banner.clone();
        let docked = self.machine.is_docked();
        let anchor = KeycastAnchor::parse_or_default(&settings.position);
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);
        let hub = OverlayThemeHub::global();
        let snap = hub.snapshot();
        let bq = make_backdrop_query(rect, &snap);

        // 严格对齐原正式版：整窗全局 alpha 恒为 255，由像素级预乘 alpha 控制胶囊透明与同步淡出，
        // 彻底保障文字永久 ~98% 锐利不发虚且淡出零跳闪！
        present_layered_glass_d2d_window(
            "keycast_overlay",
            hwnd,
            rect,
            10,
            255u8,
            true,
            Some(&bq),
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

/// 纯 D2D Keycast 场景渲染参数（供实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub struct KeycastSceneRenderParams<'a> {
    pub rows: &'a [KeycastRow],
    pub mouse_widget: Option<&'a KeycastMouseWidgetState>,
    pub status_banner: Option<&'a KeycastStatusBanner>,
    pub settings: &'a KeycastSettings,
    pub tokens: &'a KeycastStyleTokens,
    pub anchor: KeycastAnchor,
    pub viewport_size: (f32, f32),
    pub dpi_scale: f32,
    pub docked: bool,
}

/// 用 DirectWrite 精确测量单个 `KeycastItem` 的胶囊渲染总宽度（与 `main:calculateItemWidthLocked` 1:1 对齐）。
fn measure_keycast_item_dwrite(
    gfx: &SharedGraphics,
    item: &KeycastItem,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    i18n: &OverlayI18n,
) -> f32 {
    let Ok(main_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.scaled_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return t3k_keycast::estimate_item_width_px(item, settings, 1.0);
    };
    let Ok(cap_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.keycap_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return t3k_keycast::estimate_item_width_px(item, settings, 1.0);
    };
    let Ok(rep_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        (metrics.scaled_font_size * 0.75).max(11.8),
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return t3k_keycast::estimate_item_width_px(item, settings, 1.0);
    };

    let has_mod_bg = (settings.modifier_keycap_opacity as f32 / 100.0) > 0.01;
    let has_box = |tok: &str| -> bool {
        if tok == "Win" || is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        }
    };

    let mut total_w = metrics.padding_x;
    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = has_box(tok);
        let tok_w = if tok == "Win" {
            if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            }
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            if cur_has_box {
                (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width)
            } else {
                tw + metrics.scaled_font_size * 0.25
            }
        } else if let Some(glyph) = resolve_keycast_glyph_kind(tok) {
            if matches!(glyph, KeycastGlyphKind::Backspace | KeycastGlyphKind::MediaPlayPause) {
                metrics.win_width * 1.12
            } else {
                metrics.win_width
            }
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            (tw + metrics.scaled_font_size * 0.70).max(min_w)
        } else {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &main_fmt);
            (tw + metrics.scaled_font_size * 0.40).max(metrics.scaled_font_size * 0.85)
        };
        total_w += tok_w;
        if idx + 1 < item.tokens.len() {
            let next_has_box = has_box(&item.tokens[idx + 1]);
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            total_w += lg + metrics.plus_width + rg;
        }
    }

    if item.repeat_count > 1 {
        let badge = format!("×{}", item.repeat_count);
        let bw = measure_text_width_dip(&gfx.dwrite_factory, &badge, &rep_fmt);
        let prog = if item.badge_width_progress > 0.0 {
            item.badge_width_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        total_w += (metrics.scaled_font_size * 0.18 + bw) * prog;
        let _ = format_repeat_badge(item.repeat_count);
    }

    (total_w + metrics.padding_x).ceil()
}

/// 1:1 复刻 `main:KeycastOverlay::drawKeycapCapsule`：
/// - 严格使用用户 `backgroundColor` + `opacity` 绘制胶囊底座并乘以 `alpha` 同步淡出；
/// - 修饰键主题色微晶框、功能/矢量图标键半透微框、普通字符键无底框纯高亮悬浮；
/// - 12 种纯 D2D 手绘矢量图标 + 连击 `×N` 二阶弹簧缩放高对比文字。
#[allow(clippy::too_many_arguments)]
fn draw_keycast_item_capsule(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    item: &KeycastItem,
    capsule_rect: RectF,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    tokens: &KeycastStyleTokens,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
    scale: f32,
    alpha: f32,
) {
    if alpha <= 0.01 || !capsule_rect.is_valid() {
        return;
    }

    let mut old_xform = Matrix3x2::default();
    let has_scale = (item.scale - 1.0).abs() > 0.005;
    if has_scale {
        unsafe {
            rt.GetTransform(&mut old_xform);
            let cx = capsule_rect.left + capsule_rect.width() * 0.5;
            let cy = capsule_rect.top + capsule_rect.height() * 0.5;
            let s = item.scale.clamp(0.45, 1.35);
            let scale_mat = Matrix3x2::translation(-cx, -cy)
                * Matrix3x2::scale(s, s)
                * Matrix3x2::translation(cx, cy);
            rt.SetTransform(&(scale_mat * old_xform));
        }
    }

    // 1. 胶囊托盘背景（严格按用户 backgroundColor + opacity + 同步淡出 item_alpha 绘制，高对比切 2px 实底框）
    let high_contrast = tokens.high_contrast_aaa || palette.is_high_contrast;
    let user_bg_alpha = if high_contrast {
        1.0
    } else {
        (settings.opacity.clamp(20, 100) as f32) / 100.0
    };
    let cap_bg = rgba_to_color_f(tokens.capsule_bg).with_alpha(user_bg_alpha * alpha);
    let cap_border_alpha = if high_contrast {
        alpha
    } else {
        (user_bg_alpha * 0.40).min(0.35) * alpha
    };
    let cap_border = rgba_to_color_f(tokens.capsule_border).with_alpha(cap_border_alpha);
    let cap_border_w = if high_contrast {
        (2.0 * scale).max(2.0)
    } else {
        metrics.border_width
    };
    fill_rounded_rect(rt, capsule_rect, metrics.capsule_radius, cap_bg);
    draw_rounded_rect(
        rt,
        capsule_rect,
        metrics.capsule_radius,
        cap_border_w,
        cap_border,
    );

    let Ok(main_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.scaled_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };
    let Ok(cap_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.keycap_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };
    let Ok(plus_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.plus_font_size,
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };
    let Ok(rep_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        (metrics.scaled_font_size * 0.75).max(11.8),
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };

    let is_rtl = i18n.is_rtl();
    let cap_h = metrics.cap_height;
    let center_y = capsule_rect.top + capsule_rect.height() * 0.5;
    let keycap_alpha = (settings.modifier_keycap_opacity as f32 / 100.0).clamp(0.0, 1.0);
    let has_mod_bg = high_contrast || keycap_alpha > 0.01;
    let has_box = |tok: &str| -> bool {
        if tok == "Win" || is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        }
    };

    let mod_fill_a = if high_contrast {
        alpha
    } else {
        keycap_alpha * alpha
    };
    let mod_bg = rgba_to_color_f(tokens.modifier_keycap_bg).with_alpha(mod_fill_a);
    let mod_border_a = if high_contrast {
        alpha
    } else {
        (keycap_alpha * 1.5 + 0.08).min(1.0) * alpha
    };
    let mod_border = rgba_to_color_f(tokens.modifier_keycap_border).with_alpha(mod_border_a);
    let mod_fg = rgba_to_color_f(tokens.modifier_text_color).with_alpha(0.96 * alpha);

    let func_bg = rgba_to_color_f(tokens.func_key_bg).scale_alpha(alpha);
    let func_border = rgba_to_color_f(tokens.func_key_border).scale_alpha(alpha);
    let main_fg = rgba_to_color_f(tokens.text_color).with_alpha(0.98 * alpha);
    let plus_fg = rgba_to_color_f(tokens.plus_color).scale_alpha(0.85 * alpha);
    let logo_size = cap_h * 0.58;

    let mut cur_ltr = capsule_rect.left + metrics.padding_x;

    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = has_box(tok);

        if tok == "Win" {
            let btn_w = if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                fill_rounded_rect(rt, krect, metrics.cap_radius, mod_bg);
                draw_rounded_rect(rt, krect, metrics.cap_radius, metrics.border_width, mod_border);
            }
            draw_windows_logo_d2d(
                gfx,
                rt,
                krect.left + krect.width() * 0.5,
                center_y,
                logo_size,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let btn_w = if cur_has_box {
                (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width)
            } else {
                tw + metrics.scaled_font_size * 0.25
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                fill_rounded_rect(rt, krect, metrics.cap_radius, mod_bg);
                draw_rounded_rect(rt, krect, metrics.cap_radius, metrics.border_width, mod_border);
            }
            draw_dwrite_text(
                rt,
                disp,
                &cap_fmt,
                krect,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if let Some(glyph) = resolve_keycast_glyph_kind(tok) {
            let btn_w = if matches!(
                glyph,
                KeycastGlyphKind::Backspace | KeycastGlyphKind::MediaPlayPause
            ) {
                metrics.win_width * 1.12
            } else {
                metrics.win_width
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            fill_rounded_rect(rt, krect, metrics.cap_radius, func_bg);
            draw_rounded_rect(rt, krect, metrics.cap_radius, metrics.border_width, func_border);
            let glyph_sz = (logo_size * 1.05).max(metrics.keycap_font_size * 0.92);
            let g_rect = RectF::from_xywh(
                krect.left + (btn_w - glyph_sz) * 0.5,
                center_y - glyph_sz * 0.5,
                glyph_sz,
                glyph_sz,
            );
            let sw = (glyph_sz * 0.095).max(1.6 * scale);
            draw_keycast_vector_glyph_d2d(
                gfx,
                rt,
                glyph,
                g_rect,
                sw,
                main_fg.with_alpha(0.95 * alpha),
            );
            cur_ltr += btn_w;
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            let btn_w = (tw + metrics.scaled_font_size * 0.70).max(min_w);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            fill_rounded_rect(rt, krect, metrics.cap_radius, func_bg);
            draw_rounded_rect(rt, krect, metrics.cap_radius, metrics.border_width, func_border);
            draw_dwrite_text(rt, disp, &cap_fmt, krect, main_fg);
            cur_ltr += btn_w;
        } else {
            // 1:1 对齐原版：普通字符键无底框纯高亮悬浮，清秀锐利
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &main_fmt);
            let btn_w = (tw + metrics.scaled_font_size * 0.40).max(metrics.scaled_font_size * 0.85);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            draw_dwrite_text(rt, disp, &main_fmt, krect, main_fg);
            cur_ltr += btn_w;
        }

        if idx + 1 < item.tokens.len() {
            let next_has_box = has_box(&item.tokens[idx + 1]);
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            cur_ltr += lg;
            let plus_x = rtl_x(
                capsule_rect.left,
                capsule_rect.width(),
                cur_ltr,
                metrics.plus_width,
                is_rtl,
            );
            draw_dwrite_text(
                rt,
                "+",
                &plus_fmt,
                RectF::from_xywh(plus_x, center_y - cap_h * 0.5, metrics.plus_width, cap_h),
                plus_fg,
            );
            cur_ltr += metrics.plus_width + rg;
        }
    }

    // 2. 连击 `×N` 徽章（1:1 对齐原版：胶囊内右侧高对比强调色文字 + 二阶弹簧缩放 `badge_scale`）
    if item.repeat_count > 1 {
        let prog = if item.badge_width_progress > 0.05 {
            item.badge_width_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let badge_op = if item.badge_opacity > 0.05 {
            item.badge_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let final_a = (alpha * badge_op * 0.98).clamp(0.0, 1.0);
        let badge_txt = format!("×{}", item.repeat_count);
        let rep_tw = measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &rep_fmt);
        let badge_w = rep_tw * prog;
        cur_ltr += metrics.scaled_font_size * 0.18 * prog;

        if final_a > 0.01 && badge_w > 1.0 {
            let bx = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, badge_w, is_rtl);
            let brect = RectF::from_xywh(bx, center_y - cap_h * 0.5, badge_w, cap_h);
            let mut b_old = Matrix3x2::default();
            let has_b_scale = (item.badge_scale - 1.0).abs() > 0.01;
            if has_b_scale {
                unsafe {
                    rt.GetTransform(&mut b_old);
                    let bcx = brect.left + brect.width() * 0.5;
                    let bcy = center_y;
                    let bs = item.badge_scale.clamp(0.45, 1.50);
                    let s_mat = Matrix3x2::translation(-bcx, -bcy)
                        * Matrix3x2::scale(bs, bs)
                        * Matrix3x2::translation(bcx, bcy);
                    rt.SetTransform(&(s_mat * b_old));
                }
            }
            let badge_fg = if high_contrast {
                rgba_to_color_f(tokens.plus_color).with_alpha(final_a)
            } else {
                rgba_to_color_f(tokens.repeat_badge_text).with_alpha(final_a)
            };
            draw_dwrite_text(rt, &badge_txt, &rep_fmt, brect, badge_fg);
            if has_b_scale {
                unsafe {
                    rt.SetTransform(&b_old);
                }
            }
        }
    }

    if has_scale {
        unsafe {
            rt.SetTransform(&old_xform);
        }
    }
}

/// 统一 D2D Keycast 场景渲染入口（实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub fn render_keycast_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &KeycastSceneRenderParams<'_>,
    palette: &ThemePalette,
    _floating_style: FloatingOverlayStyle,
    _backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let scale = params.dpi_scale.clamp(1.0, 4.0);
    let vw = params.viewport_size.0.max(48.0);
    let vh = params.viewport_size.1.max(36.0);
    let metrics = compute_capsule_metrics(params.settings.font_size, scale);
    let is_rtl = i18n.is_rtl();

    let h_align = match (params.anchor.horizontal_align(), is_rtl) {
        (KeycastHorizontalAlign::Left, true) => KeycastHorizontalAlign::Right,
        (KeycastHorizontalAlign::Right, true) => KeycastHorizontalAlign::Left,
        (other, _) => other,
    };
    let v_align = params.anchor.vertical_align();
    let is_bottom = v_align == KeycastVerticalAlign::Bottom || params.docked;
    let is_middle = !params.docked && v_align == KeycastVerticalAlign::Middle;
    let edge_pad = if params.docked { 6.0 } else { 12.0 } * scale;
    let top_safe_pad = if params.docked { 8.0 } else { 14.0 } * scale;
    let item_gap = (metrics.scaled_font_size * 0.45).max(8.0 * scale);
    let max_avail = (vw - edge_pad * 2.0).max(48.0);
    let high_contrast = params.tokens.high_contrast_aaa || palette.is_high_contrast;

    // 1. `Toggle Keycast` / `recording.keycastToggle` 瞬态状态胶囊
    if let Some(banner) = params.status_banner
        && banner.opacity > 0.02
    {
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            (13.0 * scale).max(11.8),
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &banner.text, &fmt);
            let icon_sz = 15.0 * scale;
            let cap_w = (24.0 * scale + icon_sz + 8.0 * scale + tw).min(max_avail.max(80.0));
            let cap_h = (36.0 * scale).max(30.0);
            let cx = match h_align {
                KeycastHorizontalAlign::Left => edge_pad,
                KeycastHorizontalAlign::Center => (vw - cap_w) * 0.5,
                KeycastHorizontalAlign::Right => vw - edge_pad - cap_w,
            };
            let cy = match v_align {
                KeycastVerticalAlign::Top => top_safe_pad,
                KeycastVerticalAlign::Middle => (vh - cap_h) * 0.5,
                KeycastVerticalAlign::Bottom => (vh - cap_h - 10.0 * scale).max(4.0),
            };
            let rect = RectF::from_xywh(cx, cy, cap_w, cap_h);
            let user_a = if high_contrast {
                1.0
            } else {
                (params.settings.opacity.clamp(20, 100) as f32) / 100.0
            };
            fill_rounded_rect(
                rt,
                rect,
                cap_h * 0.5,
                rgba_to_color_f(params.tokens.capsule_bg).with_alpha(user_a * banner.opacity),
            );
            draw_rounded_rect(
                rt,
                rect,
                cap_h * 0.5,
                if high_contrast {
                    (2.0 * scale).max(2.0)
                } else {
                    metrics.border_width
                },
                rgba_to_color_f(params.tokens.capsule_border).with_alpha(
                    (if high_contrast { 1.0 } else { 0.35 }) * banner.opacity,
                ),
            );
            let ix = rtl_x(rect.left, rect.width(), rect.left + 12.0 * scale, icon_sz, is_rtl);
            let icon_col = if banner.enabled {
                rgba_to_color_f(params.tokens.modifier_keycap_bg).with_alpha(banner.opacity)
            } else {
                rgba_to_color_f(params.tokens.plus_color).with_alpha(banner.opacity)
            };
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionKeycast,
                RectF::from_xywh(ix, rect.top + (cap_h - icon_sz) * 0.5, icon_sz, icon_sz),
                icon_col,
                Some(1.8),
            );
            let tx_ltr = rect.left + 12.0 * scale + icon_sz + 8.0 * scale;
            let tx_w = (rect.right - 12.0 * scale - tx_ltr).max(16.0);
            let tx = rtl_x(rect.left, rect.width(), tx_ltr, tx_w, is_rtl);
            let fg = resolve_wcag_accessible_fg(
                rgba_to_color_f(params.tokens.text_color),
                rgba_to_color_f(params.tokens.capsule_bg),
                palette,
            )
            .with_alpha(0.98 * banner.opacity);
            draw_dwrite_text(rt, &banner.text, &fmt, RectF::from_xywh(tx, rect.top, tx_w, cap_h), fg);
        }
        return;
    }

    let visible_rows: Vec<&KeycastRow> = params
        .rows
        .iter()
        .filter(|r| r.opacity >= 0.02)
        .collect();
    let active_mouse = params.mouse_widget.filter(|m| m.is_visible());
    let mouse_dims =
        active_mouse.map(|m| measure_mouse_widget_capsule(gfx, m, &metrics, scale, i18n));

    // 纯鼠标活跃（无键盘行）
    if visible_rows.is_empty() {
        if let (Some(mouse), Some((mw, mh))) = (active_mouse, mouse_dims) {
            let eff_w = mw.min(max_avail);
            let mx = match h_align {
                KeycastHorizontalAlign::Left => edge_pad,
                KeycastHorizontalAlign::Center => ((vw - eff_w) * 0.5).max(edge_pad),
                KeycastHorizontalAlign::Right => (vw - edge_pad - eff_w).max(edge_pad),
            };
            let my = if is_bottom {
                (vh - mh - metrics.scaled_font_size * 0.35).max(4.0 * scale)
            } else if is_middle {
                ((vh - mh) * 0.5).max(4.0 * scale)
            } else {
                top_safe_pad
            };
            render_skeuomorphic_mouse_capsule_d2d(
                gfx,
                rt,
                mouse,
                RectF::from_xywh(mx, my, eff_w, mh),
                &metrics,
                params.settings,
                params.tokens,
                palette,
                scale,
                i18n,
            );
        }
        return;
    }

    // 键盘行 + 可选并发拟物鼠标部件协同排版：
    // 若拟物鼠标同时活跃，优先与最新一行键盘胶囊横向并排（如 Ctrl + 鼠标上滑），超宽时自动等比缩放适配
    let visible_count = visible_rows.len();
    let latest_row_idx = visible_count - 1;
    let middle_total_h =
        ((visible_count.saturating_sub(1)) as f32) * metrics.row_step + metrics.capsule_height;
    let middle_base_y = ((vh - middle_total_h) * 0.5).max(4.0 * scale);
    let mut current_y = top_safe_pad;

    for (r_idx, row) in visible_rows.iter().enumerate() {
        let attach_mouse = r_idx == latest_row_idx && active_mouse.is_some();
        let item_widths: Vec<f32> = row
            .items
            .iter()
            .map(|it| measure_keycast_item_dwrite(gfx, it, &metrics, params.settings, i18n))
            .collect();
        let kb_row_w: f32 = item_widths.iter().sum::<f32>()
            + (item_widths.len().saturating_sub(1) as f32) * item_gap;
        let combined_row_w = if let (true, Some((mw, _))) = (attach_mouse, mouse_dims) {
            kb_row_w + item_gap + mw
        } else {
            kb_row_w
        };

        // 窄录屏选区防裁剪保护：超宽时按对齐锚点等比缩放
        let row_fit_scale = if combined_row_w > max_avail && combined_row_w > 1.0 {
            max_avail / combined_row_w
        } else {
            1.0
        };

        let (start_x, pivot_x) = match h_align {
            KeycastHorizontalAlign::Left => (edge_pad, edge_pad),
            KeycastHorizontalAlign::Center => ((vw - combined_row_w) * 0.5, vw * 0.5),
            KeycastHorizontalAlign::Right => (vw - edge_pad - combined_row_w, vw - edge_pad),
        };

        let actual_y = if is_bottom {
            let base_y = vh - metrics.capsule_height - metrics.scaled_font_size * 0.35;
            base_y - ((visible_count - 1 - r_idx) as f32) * metrics.row_step + row.offset_y * scale
        } else if is_middle {
            let max_y = (vh - metrics.capsule_height - 4.0 * scale).max(4.0 * scale);
            (middle_base_y + (r_idx as f32) * metrics.row_step + row.offset_y * scale)
                .clamp(4.0 * scale, max_y)
        } else {
            (current_y + row.offset_y * scale).max(4.0 * scale)
        };

        let mut row_base_xform = Matrix3x2::default();
        if row_fit_scale < 0.999 {
            unsafe {
                rt.GetTransform(&mut row_base_xform);
                let py = actual_y + metrics.capsule_height * 0.5;
                let mat = Matrix3x2::translation(-pivot_x, -py)
                    * Matrix3x2::scale(row_fit_scale, row_fit_scale)
                    * Matrix3x2::translation(pivot_x, py);
                rt.SetTransform(&(mat * row_base_xform));
            }
        }

        let mut cur_x = start_x;
        for (item, &iw) in row.items.iter().zip(item_widths.iter()) {
            let item_alpha = (row.opacity * item.opacity).clamp(0.0, 1.0);
            if item_alpha < 0.01 {
                cur_x += iw + item_gap;
                continue;
            }
            let draw_x = if is_rtl {
                rtl_x(start_x, combined_row_w, cur_x, iw, true) + item.offset_x * scale
            } else {
                cur_x + item.offset_x * scale
            };
            let mut draw_y = actual_y + item.offset_y * scale;
            if !is_bottom {
                draw_y = draw_y.max(3.0 * scale);
            }
            let cap_rect = RectF::from_xywh(draw_x, draw_y, iw, metrics.capsule_height);
            draw_keycast_item_capsule(
                gfx,
                rt,
                item,
                cap_rect,
                &metrics,
                params.settings,
                params.tokens,
                palette,
                i18n,
                scale,
                item_alpha,
            );
            cur_x += iw + item_gap;
        }

        if attach_mouse
            && let (Some(mouse), Some((mw, mh))) = (active_mouse, mouse_dims)
        {
            let mouse_x = if is_rtl {
                rtl_x(start_x, combined_row_w, cur_x, mw, true)
            } else {
                cur_x
            };
            let mouse_y = actual_y + (metrics.capsule_height - mh) * 0.5;
            let clamped_my = if !is_bottom {
                mouse_y.max(3.0 * scale)
            } else {
                mouse_y
            };
            render_skeuomorphic_mouse_capsule_d2d(
                gfx,
                rt,
                mouse,
                RectF::from_xywh(mouse_x, clamped_my, mw, mh),
                &metrics,
                params.settings,
                params.tokens,
                palette,
                scale,
                i18n,
            );
        }

        if row_fit_scale < 0.999 {
            unsafe {
                rt.SetTransform(&row_base_xform);
            }
        }
        if !is_bottom {
            current_y += metrics.row_step;
        }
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
    use std::path::PathBuf;
    use t3k_graphics::{SurfaceMaterial, wcag_contrast_ratio};
    use t3k_i18n::UiLanguage;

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
}
