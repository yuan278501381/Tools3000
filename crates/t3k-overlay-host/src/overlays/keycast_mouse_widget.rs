//! 按键回显纯 D2D 矢量拟物鼠标部件 (`overlays/keycast_mouse_widget.rs`)。
//!
//! 设计契约：
//! 1. **单一实时并发状态部件 (`KeycastMouseWidgetState`)**：支持左键、右键、中键与纵向滚轮上滑/下滑
//!    多通道并行点亮（如 `Ctrl` + 滚轮上滑、按住左键拖拽并滚轮），绝不堆叠重复波纹胶囊；
//! 2. **纯 D2D `ID2D1PathGeometry` 人体工学垂直鼠身**（0 位图 / 0 Emoji，任意 DPI 锐利，随字号等比缩放）：
//!    - 左键（左上壳）：主题主强调色点亮；
//!    - 右键（右上壳）：高区分暖琥珀 `#F59E0B` 点亮；
//!    - 中键（滚轮整体）：翠绿 `#10B981` 点亮；
//!    - 滚轮上滑：滚轮滑块上移 + 顶部向上高亮矢量箭头脉冲；
//!    - 滚轮下滑：滚轮滑块下移 + 底部向下高亮矢量箭头脉冲；
//!    - 连击角标：双击/三击在鼠标胶囊侧旁弹簧展示 `×2` / `×3`；
//!    - 高对比度 WCAG AAA 自动切实底高反差线框；
//! 3. **工程防坑保障**：
//!    - `GetAsyncKeyState` 物理电平防卡键兜底（跨 UAC/切窗丢 `WM_*BUTTONUP` 自动复位）；
//!    - 高精度触控板 `< 120` 微 delta 同向累积与 `70ms` 方向节流防高频闪烁；
//!    - `Alt + 左键` 拖拽定位态自动屏蔽本轮左键点亮自干扰。

use t3k_graphics::{ColorF, PointF, RectF, ThemePalette, Vector2Ext};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_keycast::{KeycastCapsuleMetrics, KeycastSettings, KeycastStyleTokens, RgbaColor};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Brush, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1StrokeStyle,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    create_solid_brush, draw_dwrite_text, draw_line, draw_rounded_rect, fill_rounded_rect,
    measure_text_width_dip, overlay_text_format_with_ellipsis, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 拟物鼠标连击角标 `×N` 额外 overhang 安全余量（至少 >= 6.0px，彻底消灭零余量省略号或右边缘裁切）。
const MOUSE_BADGE_SAFE_OVERHANG_DIP: f32 = 8.0;

#[inline]
fn compute_mouse_badge_safe_box(measured_width_dip: f32, scale: f32) -> f32 {
    let safe_overhang = (MOUSE_BADGE_SAFE_OVERHANG_DIP * scale.max(1.0)).max(6.0);
    measured_width_dip + safe_overhang
}

/// 按键松开后保留的高亮余晖时长（毫秒）。
const MOUSE_BUTTON_GLOW_MS: u64 = 460;
/// 滚轮上/下滑脉冲高亮余晖时长（毫秒）。
const MOUSE_WHEEL_GLOW_MS: u64 = 540;
/// 连击合并判定窗口（毫秒）。
const MOUSE_REPEAT_WINDOW_MS: u64 = 450;
/// 触控板微 delta 同向累积触发阈值（标准鼠标一格为 120）。
const TOUCHPAD_WHEEL_ACCUM_THRESHOLD: i32 = 60;
/// 滚轮同向高频触发节流窗口（毫秒，60~80ms 区间防触控板闪烁）。
const WHEEL_DIRECTION_THROTTLE_MS: u64 = 70;
/// 物理按键电平兜底自愈宽限期（毫秒，防止刚按下瞬态误判）。
const PHYSICAL_LEVEL_HEAL_GRACE_MS: u64 = 90;
/// 部件整体可见透明度消融阈值。
const WIDGET_VISIBLE_ALPHA_THRESHOLD: f32 = 0.015;

/// 物理鼠标三键实时电平快照（可由 Win32 实时读取或单元测试确定性注入）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhysicalMouseButtons {
    pub left: bool,
    pub right: bool,
    pub middle: bool,
}

/// 读取当前 Win32 逻辑左右中键物理按压电平（自动适配系统左右手主次键互换设置）。
pub fn query_physical_mouse_buttons_win32() -> PhysicalMouseButtons {
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let phys_left = (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0;
        let phys_right = (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0;
        let phys_mid = (GetAsyncKeyState(i32::from(VK_MBUTTON.0)) as u16 & 0x8000) != 0;
        if swapped {
            PhysicalMouseButtons {
                left: phys_right,
                right: phys_left,
                middle: phys_mid,
            }
        } else {
            PhysicalMouseButtons {
                left: phys_left,
                right: phys_right,
                middle: phys_mid,
            }
        }
    }
}

/// 单个鼠标物理按键（左/右/中）并发通道状态。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MouseButtonChannel {
    pub pressed: bool,
    pub pressed_since_ms: u64,
    pub glow_until_ms: u64,
    pub intensity: f32,
    pub repeat_count: u32,
    pub last_down_ms: u64,
}

impl MouseButtonChannel {
    fn on_down(&mut self, ts_ms: u64) -> u32 {
        if self.last_down_ms > 0 && ts_ms.saturating_sub(self.last_down_ms) <= MOUSE_REPEAT_WINDOW_MS
        {
            self.repeat_count = self.repeat_count.saturating_add(1);
        } else {
            self.repeat_count = 1;
        }
        self.pressed = true;
        self.pressed_since_ms = ts_ms;
        self.last_down_ms = ts_ms;
        self.glow_until_ms = ts_ms.saturating_add(MOUSE_BUTTON_GLOW_MS);
        self.intensity = 1.0;
        self.repeat_count
    }

    fn on_up(&mut self, ts_ms: u64) {
        if self.pressed {
            self.pressed = false;
            self.glow_until_ms = ts_ms.saturating_add(MOUSE_BUTTON_GLOW_MS);
        }
    }

    fn tick(&mut self, ts_ms: u64, dt60: f32, physical_down: Option<bool>) {
        // 防跨 UAC / 切窗丢失 WM_*BUTTONUP 导致按键永远常亮卡键
        if self.pressed
            && let Some(false) = physical_down
            && ts_ms.saturating_sub(self.pressed_since_ms) >= PHYSICAL_LEVEL_HEAL_GRACE_MS
        {
            self.pressed = false;
            self.glow_until_ms = ts_ms.saturating_add(300);
        }

        if self.pressed {
            self.intensity = 1.0;
            self.glow_until_ms = ts_ms.saturating_add(MOUSE_BUTTON_GLOW_MS);
        } else if ts_ms <= self.glow_until_ms {
            let rem = self.glow_until_ms.saturating_sub(ts_ms) as f32;
            let target = (rem / (MOUSE_BUTTON_GLOW_MS as f32)).clamp(0.0, 1.0);
            self.intensity = target.powf(0.75);
        } else if self.intensity > 0.0 {
            self.intensity = (self.intensity - 0.12 * dt60).max(0.0);
        }
    }

    #[inline]
    pub fn is_lit(&self) -> bool {
        self.pressed || self.intensity > 0.02
    }
}

/// 纵向滚轮通道状态（含高精度触控板微 delta 同向累积与节流防抖）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MouseWheelChannel {
    /// `+1` 上滑、`-1` 下滑、`0` 静止。
    pub direction: i8,
    pub glow_until_ms: u64,
    pub last_trigger_ms: u64,
    pub intensity: f32,
    pub arrow_pulse: f32,
    pub repeat_count: u32,
    pub accum_delta: i32,
}

impl MouseWheelChannel {
    /// 处理纵向滚轮 delta（返回是否触发了可见视觉更新）。
    pub fn on_vertical_delta(&mut self, delta: i32, ts_ms: u64) -> Option<u32> {
        if delta == 0 {
            return None;
        }
        let dir: i8 = if delta > 0 { 1 } else { -1 };

        // 方向反转时立刻重置微 delta 累积器，保障反向零迟滞
        if (self.accum_delta > 0 && delta < 0) || (self.accum_delta < 0 && delta > 0) {
            self.accum_delta = 0;
        }

        let trigger = if delta.abs() >= 120 {
            self.accum_delta = 0;
            true
        } else {
            self.accum_delta = self.accum_delta.saturating_add(delta);
            if self.accum_delta.abs() >= TOUCHPAD_WHEEL_ACCUM_THRESHOLD {
                self.accum_delta %= TOUCHPAD_WHEEL_ACCUM_THRESHOLD;
                true
            } else {
                false
            }
        };

        if !trigger {
            return None;
        }

        // 同向 70ms 高频节流：刷新余晖但避免高精度触控板每 8ms 狂闪重触发脉冲
        let same_dir = self.direction == dir;
        if same_dir
            && self.last_trigger_ms > 0
            && ts_ms.saturating_sub(self.last_trigger_ms) < WHEEL_DIRECTION_THROTTLE_MS
        {
            self.glow_until_ms = ts_ms.saturating_add(MOUSE_WHEEL_GLOW_MS);
            self.intensity = 1.0;
            return None;
        }

        if same_dir
            && self.last_trigger_ms > 0
            && ts_ms.saturating_sub(self.last_trigger_ms) <= MOUSE_REPEAT_WINDOW_MS
        {
            self.repeat_count = self.repeat_count.saturating_add(1);
        } else {
            self.repeat_count = 1;
        }

        self.direction = dir;
        self.last_trigger_ms = ts_ms;
        self.glow_until_ms = ts_ms.saturating_add(MOUSE_WHEEL_GLOW_MS);
        self.intensity = 1.0;
        self.arrow_pulse = 1.0;
        Some(self.repeat_count)
    }

    fn tick(&mut self, ts_ms: u64, dt60: f32) {
        let exp = |r: f32| 1.0 - (1.0 - r).powf(dt60);
        if self.arrow_pulse > 0.005 {
            self.arrow_pulse += (0.0 - self.arrow_pulse) * exp(0.16);
            if self.arrow_pulse < 0.005 {
                self.arrow_pulse = 0.0;
            }
        }
        if ts_ms <= self.glow_until_ms {
            let rem = self.glow_until_ms.saturating_sub(ts_ms) as f32;
            self.intensity = (rem / (MOUSE_WHEEL_GLOW_MS as f32)).clamp(0.0, 1.0).powf(0.70);
        } else if self.intensity > 0.0 {
            self.intensity = (self.intensity - 0.12 * dt60).max(0.0);
            if self.intensity <= 0.01 {
                self.intensity = 0.0;
                self.direction = 0;
            }
        }
    }

    #[inline]
    pub fn is_lit(&self) -> bool {
        self.direction != 0 && self.intensity > 0.02
    }
}

/// 单一实时并发拟物鼠标状态机（替代旧版堆叠波纹队列）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeycastMouseWidgetState {
    pub left: MouseButtonChannel,
    pub right: MouseButtonChannel,
    pub middle: MouseButtonChannel,
    pub wheel: MouseWheelChannel,
    pub last_active_ms: u64,
    pub custom_hold_ms: u64,
    pub opacity: f32,
    pub scale: f32,
    pub scale_vel: f32,
    pub badge_repeat_count: u32,
    pub badge_scale: f32,
    pub badge_scale_vel: f32,
    pub badge_opacity: f32,
    /// `Alt + 左键` 拖拽 Keycast 浮层期间屏蔽本轮左键点亮，杜绝自干扰。
    pub suppress_drag_left_click: bool,
    /// 自上次渲染以来是否存在需要提交的新帧变化（确保余晖归零/箭头消失的最终静止帧必被重绘）。
    pub dirty: bool,
}

impl KeycastMouseWidgetState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    #[inline]
    pub fn take_dirty(&mut self) -> bool {
        let d = self.dirty;
        self.dirty = false;
        d
    }

    #[inline]
    pub fn is_visible(&self) -> bool {
        self.opacity > WIDGET_VISIBLE_ALPHA_THRESHOLD
    }

    #[inline]
    pub fn any_pressed(&self) -> bool {
        self.left.pressed || self.right.pressed || self.middle.pressed
    }

    #[inline]
    pub fn has_active_animation(&self) -> bool {
        if !self.is_visible() {
            return false;
        }
        self.opacity < 0.995
            || (self.scale - 1.0).abs() > 0.005
            || self.left.is_lit()
            || self.right.is_lit()
            || self.middle.is_lit()
            || self.wheel.is_lit()
            || (self.badge_repeat_count > 1 && (self.badge_scale - 1.0).abs() > 0.01)
    }

    fn wake_widget(&mut self, ts_ms: u64, repeat_count: u32, custom_hold_ms: u64) {
        if self.opacity < 0.15 {
            self.opacity = 0.25;
            self.scale = 0.88;
            self.scale_vel = 0.07;
        } else {
            self.scale_vel = (self.scale_vel + 0.055).min(0.14);
        }
        self.last_active_ms = ts_ms;
        self.custom_hold_ms = custom_hold_ms;

        if repeat_count > 1 {
            if self.badge_repeat_count <= 1 {
                self.badge_scale = 0.52;
                self.badge_scale_vel = 0.16;
                self.badge_opacity = 0.15;
            } else {
                self.badge_scale_vel += 0.16;
            }
            self.badge_repeat_count = repeat_count;
        } else {
            self.badge_repeat_count = 1;
            self.badge_opacity = 0.0;
        }
    }

    /// 消费来自 Channel 2 SHM 环的一批输入槽位（离线单元测试便捷入口，不带拖拽自干扰守卫）。
    #[cfg(test)]
    pub fn consume_slots(&mut self, slots: &[InputStreamSlot], ts_ms: u64) -> (usize, bool) {
        self.consume_slots_with_drag_guard(slots, ts_ms, false, |_, _| false)
    }

    /// 带精准 `Alt + 左键` 浮层自拖拽判定守卫的鼠标流消费（绝不误伤正常左键或外部窗口 `Alt + 点击`）。
    pub fn consume_slots_with_drag_guard<F>(
        &mut self,
        slots: &[InputStreamSlot],
        ts_ms: u64,
        is_dragging_overlay: bool,
        alt_click_targets_overlay: F,
    ) -> (usize, bool)
    where
        F: Fn(i32, i32) -> bool,
    {
        let mut consumed = 0usize;
        let mut visual_changed = false;
        for &slot in slots {
            match slot.event_kind {
                k if k == InputStreamEventKind::MouseButtonDown as u32 => {
                    if slot.vk_or_button == 1
                        && (is_dragging_overlay
                            || self.suppress_drag_left_click
                            || alt_click_targets_overlay(slot.x, slot.y))
                    {
                        self.suppress_drag_left_click = true;
                        continue;
                    }
                    let rep = match slot.vk_or_button {
                        2 => self.right.on_down(ts_ms),
                        3 => self.middle.on_down(ts_ms),
                        _ => self.left.on_down(ts_ms),
                    };
                    self.wake_widget(ts_ms, rep, 0);
                    self.dirty = true;
                    consumed += 1;
                    visual_changed = true;
                }
                k if k == InputStreamEventKind::MouseButtonUp as u32 => {
                    if slot.vk_or_button == 1 && self.suppress_drag_left_click {
                        self.suppress_drag_left_click = false;
                        continue;
                    }
                    match slot.vk_or_button {
                        2 => self.right.on_up(ts_ms),
                        3 => self.middle.on_up(ts_ms),
                        _ => self.left.on_up(ts_ms),
                    }
                    self.dirty = true;
                    consumed += 1;
                }
                k if k == InputStreamEventKind::MouseWheel as u32
                    && slot.vk_or_button == 0
                    && slot.delta != 0 =>
                {
                    if let Some(rep) = self.wheel.on_vertical_delta(slot.delta, ts_ms) {
                        self.wake_widget(ts_ms, rep, 0);
                        self.dirty = true;
                        visual_changed = true;
                    } else if self.wheel.is_lit() {
                        self.last_active_ms = ts_ms;
                        self.dirty = true;
                    }
                    consumed += 1;
                }
                _ => {}
            }
        }
        (consumed, visual_changed)
    }

    /// 触发设置页「立即桌面测试」或九宫格定位预览的拟物鼠标演示脉冲。
    pub fn trigger_demo_pulse(&mut self, ts_ms: u64, duration_ms: u64) {
        let _ = self.left.on_down(ts_ms);
        self.left.on_up(ts_ms);
        self.left.glow_until_ms = ts_ms.saturating_add(duration_ms.min(1200));
        self.left.intensity = 1.0;
        let _ = self.wheel.on_vertical_delta(120, ts_ms);
        self.wheel.glow_until_ms = ts_ms.saturating_add(duration_ms.min(1200));
        self.wake_widget(ts_ms, 1, duration_ms);
        self.opacity = 1.0;
        self.scale = 0.94;
        self.scale_vel = 0.05;
        self.dirty = true;
    }

    /// 拖拽定位期间冻结当前鼠标部件寿命防止中途消失。
    pub fn hold_during_drag(&mut self, ts_ms: u64) {
        if self.is_visible() {
            self.last_active_ms = ts_ms;
            self.opacity = 1.0;
            self.dirty = true;
        }
    }

    /// 帧率无关物理步进与物理电平防卡键自愈（返回部件是否仍可见）。
    pub fn tick(
        &mut self,
        ts_ms: u64,
        dt_sec: f32,
        display_duration_ms: u64,
        physical_buttons: Option<PhysicalMouseButtons>,
    ) -> bool {
        if !self.is_visible() && !self.any_pressed() && !self.left.is_lit() && !self.right.is_lit()
            && !self.middle.is_lit() && !self.wheel.is_lit()
        {
            return false;
        }

        let prev_sig = (
            self.opacity,
            self.scale,
            self.left.intensity,
            self.right.intensity,
            self.middle.intensity,
            self.wheel.intensity,
            self.wheel.direction,
            self.wheel.arrow_pulse,
            self.badge_scale,
            self.badge_opacity,
        );

        let clamped_dt = dt_sec.clamp(0.001, 0.05);
        let dt60 = clamped_dt * 60.0;
        let exp = |r: f32| 1.0 - (1.0 - r).powf(dt60);

        self.left.tick(ts_ms, dt60, physical_buttons.map(|b| b.left));
        self.right.tick(ts_ms, dt60, physical_buttons.map(|b| b.right));
        self.middle.tick(ts_ms, dt60, physical_buttons.map(|b| b.middle));
        self.wheel.tick(ts_ms, dt60);

        if self.any_pressed() {
            self.last_active_ms = ts_ms;
        }

        if (self.scale - 1.0).abs() > 0.004 || self.scale_vel.abs() > 0.004 {
            let damping = 0.65_f32.powf(dt60);
            let force = 0.36 * (1.0 - self.scale) * dt60;
            self.scale_vel = (self.scale_vel + force) * damping;
            self.scale += self.scale_vel * dt60;
        } else {
            self.scale = 1.0;
            self.scale_vel = 0.0;
        }

        if self.badge_repeat_count > 1 {
            let b_damping = 0.62_f32.powf(dt60);
            let b_force = 0.40 * (1.0 - self.badge_scale) * dt60;
            self.badge_scale_vel = (self.badge_scale_vel + b_force) * b_damping;
            self.badge_scale += self.badge_scale_vel * dt60;
            self.badge_opacity += (1.0 - self.badge_opacity) * exp(0.35);
            if self.badge_opacity > 0.99 {
                self.badge_opacity = 1.0;
            }
        }

        let hold_ms = if self.custom_hold_ms > 0 {
            self.custom_hold_ms.clamp(400, 10_000)
        } else {
            display_duration_ms.clamp(500, 10_000)
        };
        let elapsed = ts_ms.saturating_sub(self.last_active_ms);
        if !self.any_pressed() && elapsed > hold_ms {
            self.opacity = (self.opacity - 0.055 * dt60).max(0.0);
        } else {
            self.opacity += (1.0 - self.opacity) * exp(0.28);
            if self.opacity > 0.995 {
                self.opacity = 1.0;
            }
        }

        let next_sig = (
            self.opacity,
            self.scale,
            self.left.intensity,
            self.right.intensity,
            self.middle.intensity,
            self.wheel.intensity,
            self.wheel.direction,
            self.wheel.arrow_pulse,
            self.badge_scale,
            self.badge_opacity,
        );
        if (next_sig.0 - prev_sig.0).abs() > 1e-4
            || (next_sig.1 - prev_sig.1).abs() > 1e-4
            || (next_sig.2 - prev_sig.2).abs() > 1e-4
            || (next_sig.3 - prev_sig.3).abs() > 1e-4
            || (next_sig.4 - prev_sig.4).abs() > 1e-4
            || (next_sig.5 - prev_sig.5).abs() > 1e-4
            || next_sig.6 != prev_sig.6
            || (next_sig.7 - prev_sig.7).abs() > 1e-4
            || (next_sig.8 - prev_sig.8).abs() > 1e-4
            || (next_sig.9 - prev_sig.9).abs() > 1e-4
        {
            self.dirty = true;
        }

        if self.opacity <= WIDGET_VISIBLE_ALPHA_THRESHOLD {
            self.opacity = 0.0;
            self.badge_repeat_count = 0;
            false
        } else {
            true
        }
    }
}

#[inline]
fn rgba_to_color_f(c: RgbaColor) -> ColorF {
    ColorF::rgba(c.r, c.g, c.b, c.a)
}

/// 测量拟物鼠标胶囊尺寸 `(width, height)`（随 `metrics.capsule_height` 与 `dpi_scale` 自适应）。
pub fn measure_mouse_widget_capsule(
    gfx: &SharedGraphics,
    state: &KeycastMouseWidgetState,
    metrics: &KeycastCapsuleMetrics,
    scale: f32,
    i18n: &OverlayI18n,
) -> (f32, f32) {
    let cap_h = metrics.capsule_height.max(46.0 * scale);
    let inner_h = (cap_h - 8.0 * scale).max(34.0 * scale);
    // 垂直人体工学鼠身（占内部高度 60%，上下各留 20% 给上滑/下滑双层脉冲箭头呼吸留白）
    let body_h = inner_h * 0.60;
    let body_w = (body_h * 0.68).max(20.0 * scale);
    let pad_x = metrics.padding_x.max(11.0 * scale);

    let mut total_w = pad_x + body_w + pad_x;
    if state.badge_repeat_count > 1 {
        let badge_txt = format!("×{}", state.badge_repeat_count);
        let badge_font = (metrics.scaled_font_size * 0.75).max(11.8 * scale);
        let tw = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            badge_font,
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .map(|fmt| measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &fmt))
        .unwrap_or(badge_font * 1.4);
        let badge_box_w = compute_mouse_badge_safe_box(tw, scale);
        total_w += metrics.scaled_font_size * 0.24 + badge_box_w;
    }
    (total_w.ceil(), cap_h)
}

/// 绘制纯 D2D 矢量垂直人体工学拟物鼠标胶囊（0 位图 / 0 Emoji，支持 RTL 镜像与 WCAG AAA 高对比）。
#[allow(clippy::too_many_arguments)]
pub fn render_skeuomorphic_mouse_capsule_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    state: &KeycastMouseWidgetState,
    capsule_rect: RectF,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    tokens: &KeycastStyleTokens,
    palette: &ThemePalette,
    scale: f32,
    i18n: &OverlayI18n,
) {
    let alpha = state.opacity.clamp(0.0, 1.0);
    if alpha <= WIDGET_VISIBLE_ALPHA_THRESHOLD || !capsule_rect.is_valid() {
        return;
    }

    let mut old_xform = Matrix3x2::default();
    let has_scale = (state.scale - 1.0).abs() > 0.005;
    if has_scale {
        unsafe {
            rt.GetTransform(&mut old_xform);
            let cx = capsule_rect.left + capsule_rect.width() * 0.5;
            let cy = capsule_rect.top + capsule_rect.height() * 0.5;
            let s = state.scale.clamp(0.55, 1.30);
            let mat = Matrix3x2::translation(-cx, -cy)
                * Matrix3x2::scale(s, s)
                * Matrix3x2::translation(cx, cy);
            rt.SetTransform(&(mat * old_xform));
        }
    }

    // 1. 胶囊底壳（100% 复用用户选定 Keycast 背景色、透明度与 WCAG AAA 高对比策略）
    let high_contrast = tokens.high_contrast_aaa || palette.is_high_contrast;
    let user_bg_alpha = if high_contrast {
        1.0
    } else {
        (settings.opacity.clamp(20, 100) as f32) / 100.0
    };
    let bg_col = rgba_to_color_f(tokens.capsule_bg).with_alpha(user_bg_alpha * alpha);
    let border_alpha = if high_contrast {
        alpha
    } else {
        (user_bg_alpha * 0.40).min(0.35) * alpha
    };
    let border_col = rgba_to_color_f(tokens.capsule_border).with_alpha(border_alpha);
    let cap_radius = metrics
        .capsule_radius
        .min(capsule_rect.height() * 0.5)
        .max(6.0 * scale);
    fill_rounded_rect(rt, capsule_rect, cap_radius, bg_col);
    draw_rounded_rect(
        rt,
        capsule_rect,
        cap_radius,
        if high_contrast {
            (2.0 * scale).max(2.0)
        } else {
            metrics.border_width
        },
        border_col,
    );

    // 2. 计算垂直人体工学鼠身与上/下箭头区域（支持 RTL 水平镜像）
    let is_rtl = i18n.is_rtl();
    let inner_h = (capsule_rect.height() - 8.0 * scale).max(34.0 * scale);
    let arrow_h = inner_h * 0.20;
    let body_h = inner_h * 0.60;
    let body_w = (body_h * 0.68).max(20.0 * scale);
    let pad_x = metrics.padding_x.max(11.0 * scale);

    let mouse_ltr_x = if state.badge_repeat_count > 1 {
        capsule_rect.left + pad_x
    } else {
        capsule_rect.left + (capsule_rect.width() - body_w) * 0.5
    };
    let mouse_x = rtl_x(capsule_rect.left, capsule_rect.width(), mouse_ltr_x, body_w, is_rtl);
    let body_y = capsule_rect.top + (capsule_rect.height() - body_h) * 0.5;
    let body_rect = RectF::from_xywh(mouse_x, body_y, body_w, body_h);

    draw_ergonomic_mouse_vector_d2d(
        gfx,
        rt,
        state,
        body_rect,
        capsule_rect,
        arrow_h,
        tokens,
        high_contrast,
        scale,
        alpha,
    );

    // 3. 连击角标 `×2` / `×3`（紧靠鼠身右侧，RTL 自动镜像至左侧，禁用省略号并预留 >= 6px 安全余量）
    if state.badge_repeat_count > 1 && state.badge_opacity > 0.02 {
        let badge_txt = format!("×{}", state.badge_repeat_count);
        let badge_font = (metrics.scaled_font_size * 0.75).max(11.8 * scale);
        if let Ok(badge_fmt) = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            badge_font,
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &badge_fmt);
            let badge_box_w = compute_mouse_badge_safe_box(tw, scale);
            let badge_ltr_x = mouse_ltr_x + body_w + metrics.scaled_font_size * 0.22;
            let bx = rtl_x(
                capsule_rect.left,
                capsule_rect.width(),
                badge_ltr_x,
                badge_box_w,
                is_rtl,
            );
            let brect = RectF::from_xywh(bx, capsule_rect.top, badge_box_w, capsule_rect.height());
            let mut b_old = Matrix3x2::default();
            let has_b_scale = (state.badge_scale - 1.0).abs() > 0.01;
            if has_b_scale {
                unsafe {
                    rt.GetTransform(&mut b_old);
                    let bcx = brect.left + brect.width() * 0.5;
                    let bcy = brect.top + brect.height() * 0.5;
                    let bs = state.badge_scale.clamp(0.45, 1.45);
                    let mat = Matrix3x2::translation(-bcx, -bcy)
                        * Matrix3x2::scale(bs, bs)
                        * Matrix3x2::translation(bcx, bcy);
                    rt.SetTransform(&(mat * b_old));
                }
            }
            let badge_fg = rgba_to_color_f(tokens.repeat_badge_text)
                .with_alpha((0.98 * alpha * state.badge_opacity).clamp(0.0, 1.0));
            draw_dwrite_text(rt, &badge_txt, &badge_fmt, brect, badge_fg);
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

/// 在 `body_rect` 中绘制纯矢量人体工学鼠标与上/下滚轮脉冲箭头（全 `ID2D1PathGeometry` 贝塞尔曲线）。
#[allow(clippy::too_many_arguments)]
fn draw_ergonomic_mouse_vector_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    state: &KeycastMouseWidgetState,
    body: RectF,
    capsule: RectF,
    arrow_h: f32,
    tokens: &KeycastStyleTokens,
    high_contrast: bool,
    scale: f32,
    alpha: f32,
) {
    let w = body.width();
    let h = body.height();
    let pt = |nx: f32, ny: f32| -> PointF { PointF::new(body.left + nx * w, body.top + ny * h) };
    let v2 = |nx: f32, ny: f32| pt(nx, ny).to_vector2();

    let is_dark = tokens.is_dark_surface;
    let stroke_w = (if high_contrast { 1.9 } else { 1.35 } * scale).max(1.2);
    let round_stroke = create_round_stroke_style(gfx);

    // 色彩令牌：左键主题主强调色、右键暖琥珀 #F59E0B、中键翠绿 #10B981
    let left_lit_color = if high_contrast {
        rgba_to_color_f(tokens.modifier_keycap_bg).with_alpha(1.0)
    } else {
        let base = rgba_to_color_f(tokens.modifier_keycap_bg);
        ColorF::rgba(base.r, base.g, base.b, 1.0)
    };
    let right_lit_color = if high_contrast {
        if is_dark {
            ColorF::rgba(0.0, 1.0, 1.0, 1.0)
        } else {
            ColorF::rgba(0.58, 0.25, 0.05, 1.0)
        }
    } else {
        ColorF::from_hex(0xF59E0B, 1.0)
    };
    let middle_lit_color = if high_contrast {
        if is_dark {
            ColorF::rgba(0.0, 1.0, 0.45, 1.0)
        } else {
            ColorF::rgba(0.02, 0.42, 0.28, 1.0)
        }
    } else {
        ColorF::from_hex(0x10B981, 1.0)
    };
    let scroll_up_color = if high_contrast {
        left_lit_color
    } else if is_dark {
        ColorF::from_hex(0x38BDF8, 1.0)
    } else {
        ColorF::from_hex(0x0284C7, 1.0)
    };
    let scroll_down_color = if high_contrast {
        right_lit_color
    } else if is_dark {
        ColorF::from_hex(0xF472B6, 1.0)
    } else {
        ColorF::from_hex(0xDB2777, 1.0)
    };

    let body_base_fill = if high_contrast {
        rgba_to_color_f(tokens.capsule_bg).with_alpha(alpha)
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.08 * alpha)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.07 * alpha)
    };
    let idle_btn_fill = if high_contrast {
        ColorF::rgba(0.0, 0.0, 0.0, 0.0)
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.06 * alpha)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.05 * alpha)
    };
    let outline_col = if high_contrast {
        rgba_to_color_f(tokens.text_color).with_alpha(alpha)
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.62 * alpha)
    } else {
        ColorF::rgba(0.08, 0.11, 0.18, 0.56 * alpha)
    };
    let seam_col = if high_contrast {
        outline_col
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.34 * alpha)
    } else {
        ColorF::rgba(0.08, 0.11, 0.18, 0.28 * alpha)
    };

    // 1. 人体工学鼠身外轮廓 PathGeometry（对称平滑三次贝塞尔曲线）
    if let Some(body_geo) = build_mouse_body_geometry(gfx, &v2) {
        fill_geometry_solid(rt, &body_geo, body_base_fill);

        // 2. 左键独立高亮壳（左上壳贴合外轮廓并避开中央滚轮槽）
        if let Some(left_geo) = build_mouse_left_button_geometry(gfx, &v2) {
            if state.left.is_lit() {
                let lit_a = (0.35 + 0.65 * state.left.intensity).clamp(0.0, 1.0) * alpha;
                fill_geometry_solid(rt, &left_geo, left_lit_color.with_alpha(lit_a));
            } else if idle_btn_fill.a > 0.005 {
                fill_geometry_solid(rt, &left_geo, idle_btn_fill);
            }
        }

        // 3. 右键独立高亮壳（右上壳镜像贴合外轮廓并避开中央滚轮槽）
        if let Some(right_geo) = build_mouse_right_button_geometry(gfx, &v2) {
            if state.right.is_lit() {
                let lit_a = (0.35 + 0.65 * state.right.intensity).clamp(0.0, 1.0) * alpha;
                fill_geometry_solid(rt, &right_geo, right_lit_color.with_alpha(lit_a));
            } else if idle_btn_fill.a > 0.005 {
                fill_geometry_solid(rt, &right_geo, idle_btn_fill);
            }
        }

        // 4. T 型按键分界微弧与中轴分缝线
        if let Some(seam_geo) = build_mouse_seam_geometry(gfx, &v2) {
            draw_geometry_solid(rt, &seam_geo, seam_col, (stroke_w * 0.78).max(1.0), round_stroke.as_ref());
        }

        // 5. 鼠身精致外描边
        draw_geometry_solid(rt, &body_geo, outline_col, stroke_w, round_stroke.as_ref());
    }

    // 6. 中央滚轮槽与可动滚轮滑块（中键翠绿 / 上滑上移 / 下滑下移）
    let slot_w = (w * 0.22).max(4.4 * scale);
    let slot_h = (h * 0.30).max(8.5 * scale);
    let slot_x = body.left + (w - slot_w) * 0.5;
    let slot_y = body.top + h * 0.11;
    let slot_rect = RectF::from_xywh(slot_x, slot_y, slot_w, slot_h);
    let slot_r = slot_w * 0.5;

    let slot_bg = if high_contrast {
        rgba_to_color_f(tokens.capsule_bg).with_alpha(alpha)
    } else if is_dark {
        ColorF::rgba(0.05, 0.06, 0.10, 0.78 * alpha)
    } else {
        ColorF::rgba(0.10, 0.13, 0.20, 0.16 * alpha)
    };
    fill_rounded_rect(rt, slot_rect, slot_r, slot_bg);
    draw_rounded_rect(rt, slot_rect, slot_r, (stroke_w * 0.72).max(1.0), seam_col);

    // 滚轮滑块纵向偏移（上滑上移、下滑下移）
    let wheel_shift_px = if state.wheel.is_lit() {
        let dir_f = -(state.wheel.direction as f32);
        let motion = (0.35 + 0.65 * state.wheel.arrow_pulse) * state.wheel.intensity;
        dir_f * (slot_h * 0.20) * motion
    } else {
        0.0
    };
    let thumb_inset = (0.8 * scale).min(slot_w * 0.14);
    let thumb_w = (slot_w - thumb_inset * 2.0).max(2.6 * scale);
    let thumb_h = (slot_h * 0.66).max(5.0 * scale);
    let thumb_x = body.left + (w - thumb_w) * 0.5;
    let thumb_y = (slot_y + (slot_h - thumb_h) * 0.5 + wheel_shift_px)
        .clamp(slot_y + thumb_inset * 0.5, slot_rect.bottom - thumb_h - thumb_inset * 0.5);
    let thumb_rect = RectF::from_xywh(thumb_x, thumb_y, thumb_w, thumb_h);

    let thumb_col = if state.middle.is_lit() {
        middle_lit_color.with_alpha((0.45 + 0.55 * state.middle.intensity) * alpha)
    } else if state.wheel.is_lit() {
        let wc = if state.wheel.direction > 0 {
            scroll_up_color
        } else {
            scroll_down_color
        };
        wc.with_alpha((0.45 + 0.55 * state.wheel.intensity) * alpha)
    } else if high_contrast {
        outline_col
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.58 * alpha)
    } else {
        ColorF::rgba(0.12, 0.16, 0.24, 0.52 * alpha)
    };
    fill_rounded_rect(rt, thumb_rect, thumb_w * 0.5, thumb_col);

    // 滚轮中心防滑细刻纹
    let mid_y = thumb_rect.top + thumb_rect.height() * 0.5;
    let ridge_col = if is_dark {
        ColorF::rgba(0.0, 0.0, 0.0, 0.35 * alpha)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.55 * alpha)
    };
    draw_line(
        rt,
        PointF::new(thumb_rect.left + 1.0, mid_y),
        PointF::new(thumb_rect.right - 1.0, mid_y),
        (0.9 * scale).max(0.8),
        ridge_col,
    );

    // 7. 滚轮上滑/下滑顶部与底部高亮矢量箭头脉冲（严格夹紧在胶囊内边距中，绝不顶边越界）
    let cx = body.left + w * 0.5;
    let chev_w = (w * 0.34).max(5.2 * scale);
    let chev_h = (arrow_h * 0.42).max(3.4 * scale);
    let arrow_stroke = (1.75 * scale).max(1.4);
    let safe_pad = (3.4 * scale).max(3.0);

    if state.wheel.direction > 0 && state.wheel.intensity > 0.02 {
        let lift = state.wheel.arrow_pulse * (1.8 * scale);
        let tip_y = (body.top - (2.2 * scale) - chev_h - lift).max(capsule.top + safe_pad);
        let a_col = scroll_up_color.with_alpha((state.wheel.intensity * alpha).clamp(0.0, 1.0));
        draw_chevron_arrow_d2d(
            gfx,
            rt,
            cx,
            tip_y,
            chev_w,
            chev_h,
            true,
            a_col,
            arrow_stroke,
            round_stroke.as_ref(),
        );
        // 双层微光副脉冲箭头，强化上滑方向动感
        if state.wheel.arrow_pulse > 0.08 {
            let sub_tip = (tip_y + chev_h * 0.72).min(body.top - (1.8 * scale) - chev_h * 0.70);
            let sub_col = scroll_up_color
                .with_alpha((state.wheel.intensity * state.wheel.arrow_pulse * 0.58 * alpha).clamp(0.0, 1.0));
            draw_chevron_arrow_d2d(
                gfx,
                rt,
                cx,
                sub_tip,
                chev_w * 0.78,
                chev_h * 0.74,
                true,
                sub_col,
                (arrow_stroke * 0.82).max(1.2),
                round_stroke.as_ref(),
            );
        }
    } else if state.wheel.direction < 0 && state.wheel.intensity > 0.02 {
        let drop = state.wheel.arrow_pulse * (1.8 * scale);
        let tip_y = (body.bottom + (2.2 * scale) + chev_h + drop).min(capsule.bottom - safe_pad);
        let a_col = scroll_down_color.with_alpha((state.wheel.intensity * alpha).clamp(0.0, 1.0));
        draw_chevron_arrow_d2d(
            gfx,
            rt,
            cx,
            tip_y,
            chev_w,
            chev_h,
            false,
            a_col,
            arrow_stroke,
            round_stroke.as_ref(),
        );
        if state.wheel.arrow_pulse > 0.08 {
            let sub_tip = (tip_y - chev_h * 0.72).max(body.bottom + (1.8 * scale) + chev_h * 0.70);
            let sub_col = scroll_down_color
                .with_alpha((state.wheel.intensity * state.wheel.arrow_pulse * 0.58 * alpha).clamp(0.0, 1.0));
            draw_chevron_arrow_d2d(
                gfx,
                rt,
                cx,
                sub_tip,
                chev_w * 0.78,
                chev_h * 0.74,
                false,
                sub_col,
                (arrow_stroke * 0.82).max(1.2),
                round_stroke.as_ref(),
            );
        }
    }
}

fn create_round_stroke_style(gfx: &SharedGraphics) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, None) }.ok()
}

fn fill_geometry_solid(rt: &ID2D1RenderTarget, geo: &ID2D1PathGeometry, color: ColorF) {
    if color.a <= 0.005 {
        return;
    }
    if let Some(brush) = create_solid_brush(rt, color) {
        let b: ID2D1Brush = brush.cast().unwrap();
        unsafe {
            rt.FillGeometry(geo, &b, None);
        }
    }
}

fn draw_geometry_solid(
    rt: &ID2D1RenderTarget,
    geo: &ID2D1PathGeometry,
    color: ColorF,
    stroke_w: f32,
    style: Option<&ID2D1StrokeStyle>,
) {
    if color.a <= 0.005 {
        return;
    }
    if let Some(brush) = create_solid_brush(rt, color) {
        let b: ID2D1Brush = brush.cast().unwrap();
        unsafe {
            rt.DrawGeometry(geo, &b, stroke_w, style);
        }
    }
}

fn build_mouse_body_geometry<F>(gfx: &SharedGraphics, v2: &F) -> Option<ID2D1PathGeometry>
where
    F: Fn(f32, f32) -> windows_numerics::Vector2,
{
    let geo = unsafe { gfx.d2d_factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geo.Open() }.ok()?;
    unsafe {
        sink.BeginFigure(v2(0.50, 0.02), D2D1_FIGURE_BEGIN_FILLED);
        // 顶部右弧 -> 右肩 -> 右腰线微收 -> 底部圆润掌托
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.84, 0.02),
            point2: v2(0.97, 0.16),
            point3: v2(0.97, 0.39),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.97, 0.62),
            point2: v2(0.94, 0.98),
            point3: v2(0.50, 0.98),
        });
        // 底部左弧 -> 左腰线 -> 左肩 -> 回到顶部中点
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.06, 0.98),
            point2: v2(0.03, 0.62),
            point3: v2(0.03, 0.39),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.03, 0.16),
            point2: v2(0.16, 0.02),
            point3: v2(0.50, 0.02),
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn build_mouse_left_button_geometry<F>(gfx: &SharedGraphics, v2: &F) -> Option<ID2D1PathGeometry>
where
    F: Fn(f32, f32) -> windows_numerics::Vector2,
{
    let geo = unsafe { gfx.d2d_factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geo.Open() }.ok()?;
    unsafe {
        sink.BeginFigure(v2(0.48, 0.03), D2D1_FIGURE_BEGIN_FILLED);
        // 沿中央滚轮槽左侧下切至水平按键分界线
        sink.AddLine(v2(0.48, 0.11));
        sink.AddLine(v2(0.38, 0.13));
        sink.AddLine(v2(0.38, 0.40));
        sink.AddLine(v2(0.48, 0.42));
        sink.AddLine(v2(0.48, 0.46));
        // 水平按键底边向左延展至左边缘
        sink.AddLine(v2(0.04, 0.45));
        sink.AddLine(v2(0.04, 0.39));
        // 左肩弧线回到顶部中缝
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.04, 0.17),
            point2: v2(0.17, 0.03),
            point3: v2(0.48, 0.03),
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn build_mouse_right_button_geometry<F>(gfx: &SharedGraphics, v2: &F) -> Option<ID2D1PathGeometry>
where
    F: Fn(f32, f32) -> windows_numerics::Vector2,
{
    let geo = unsafe { gfx.d2d_factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geo.Open() }.ok()?;
    unsafe {
        sink.BeginFigure(v2(0.52, 0.03), D2D1_FIGURE_BEGIN_FILLED);
        // 右肩弧线
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.83, 0.03),
            point2: v2(0.96, 0.17),
            point3: v2(0.96, 0.39),
        });
        sink.AddLine(v2(0.96, 0.45));
        // 水平按键底边向左切至中缝
        sink.AddLine(v2(0.52, 0.46));
        sink.AddLine(v2(0.52, 0.42));
        sink.AddLine(v2(0.62, 0.40));
        sink.AddLine(v2(0.62, 0.13));
        sink.AddLine(v2(0.52, 0.11));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn build_mouse_seam_geometry<F>(gfx: &SharedGraphics, v2: &F) -> Option<ID2D1PathGeometry>
where
    F: Fn(f32, f32) -> windows_numerics::Vector2,
{
    let geo = unsafe { gfx.d2d_factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geo.Open() }.ok()?;
    unsafe {
        // 微笑微弧按键/掌托分界线
        sink.BeginFigure(v2(0.04, 0.45), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: v2(0.32, 0.48),
            point2: v2(0.68, 0.48),
            point3: v2(0.96, 0.45),
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);

        // 顶部中缝线（滚轮上方短段 + 滚轮下方短段）
        sink.BeginFigure(v2(0.50, 0.03), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLine(v2(0.50, 0.11));
        sink.EndFigure(D2D1_FIGURE_END_OPEN);

        sink.BeginFigure(v2(0.50, 0.41), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLine(v2(0.50, 0.47));
        sink.EndFigure(D2D1_FIGURE_END_OPEN);

        sink.Close().ok()?;
    }
    Some(geo)
}

#[allow(clippy::too_many_arguments)]
fn draw_chevron_arrow_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cx: f32,
    tip_y: f32,
    half_w: f32,
    height: f32,
    point_up: bool,
    color: ColorF,
    stroke_w: f32,
    style: Option<&ID2D1StrokeStyle>,
) {
    let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geo.Open() }) else {
        return;
    };
    let base_y = if point_up {
        tip_y + height
    } else {
        tip_y - height
    };
    unsafe {
        sink.BeginFigure(
            PointF::new(cx - half_w, base_y).to_vector2(),
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddLine(PointF::new(cx, tip_y).to_vector2());
        sink.AddLine(PointF::new(cx + half_w, base_y).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            draw_geometry_solid(rt, &geo, color, stroke_w, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_slot(kind: InputStreamEventKind, btn: u32, delta: i32, ts: u32) -> InputStreamSlot {
        InputStreamSlot {
            seq: 1,
            event_kind: kind as u32,
            vk_or_button: btn,
            x: 500,
            y: 400,
            delta,
            timestamp_ms: ts,
        }
    }

    #[test]
    fn skeuomorphic_mouse_tracks_concurrent_channels_and_ignores_horizontal_wheel() {
        let mut st = KeycastMouseWidgetState::default();
        let slots = [
            mk_slot(InputStreamEventKind::MouseButtonDown, 1, 0, 1000),
            mk_slot(InputStreamEventKind::MouseButtonDown, 2, 0, 1010),
            mk_slot(InputStreamEventKind::MouseWheel, 0, 120, 1020),
            // 横向滚轮 vk_or_button=1 必须被忽略，绝不误报下滑
            mk_slot(InputStreamEventKind::MouseWheel, 1, -120, 1030),
        ];
        let (consumed, changed) = st.consume_slots(&slots, 1030);
        assert_eq!(consumed, 3);
        assert!(changed);
        assert!(st.left.pressed);
        assert!(st.right.pressed);
        assert_eq!(st.wheel.direction, 1);
        assert!(st.is_visible());
    }

    #[test]
    fn touchpad_micro_deltas_accumulate_and_throttle_without_flicker() {
        let mut st = KeycastMouseWidgetState::default();
        // 两次 30 微 delta 累积达 60 才触发一次上滑
        assert!(st.wheel.on_vertical_delta(30, 1000).is_none());
        assert_eq!(st.wheel.on_vertical_delta(30, 1010), Some(1));
        assert_eq!(st.wheel.direction, 1);

        // 70ms 节流窗内同向再次到达 120 不重触发脉冲，但维持高亮
        assert!(st.wheel.on_vertical_delta(120, 1040).is_none());
        assert_eq!(st.wheel.repeat_count, 1);

        // 超过 70ms 再次同向触发累加连击
        assert_eq!(st.wheel.on_vertical_delta(120, 1100), Some(2));

        // 反向微 delta 立即清零正向残余并反向上报下滑
        assert_eq!(st.wheel.on_vertical_delta(-120, 1120), Some(1));
        assert_eq!(st.wheel.direction, -1);
    }

    #[test]
    fn physical_level_heal_prevents_stuck_button_after_missed_up() {
        let mut st = KeycastMouseWidgetState::default();
        let _ = st.consume_slots(
            &[mk_slot(InputStreamEventKind::MouseButtonDown, 1, 0, 1000)],
            1000,
        );
        assert!(st.left.pressed);

        // 宽限期内（< 90ms）不误复位
        let _ = st.tick(
            1050,
            0.016,
            1500,
            Some(PhysicalMouseButtons {
                left: false,
                right: false,
                middle: false,
            }),
        );
        assert!(st.left.pressed);

        // 超过 90ms 且物理电平弹起 -> 自动自愈防卡键
        let _ = st.tick(
            1120,
            0.016,
            1500,
            Some(PhysicalMouseButtons {
                left: false,
                right: false,
                middle: false,
            }),
        );
        assert!(!st.left.pressed);
    }

    #[test]
    fn alt_drag_suppresses_left_click_self_interference() {
        let mut st = KeycastMouseWidgetState {
            suppress_drag_left_click: true,
            ..Default::default()
        };
        let (consumed, changed) = st.consume_slots(
            &[
                mk_slot(InputStreamEventKind::MouseButtonDown, 1, 0, 2000),
                mk_slot(InputStreamEventKind::MouseButtonUp, 1, 0, 2100),
            ],
            2100,
        );
        assert_eq!(consumed, 0);
        assert!(!changed);
        assert!(!st.left.is_lit());
        assert!(!st.suppress_drag_left_click);

        // 外部区域 Alt + 左键不被吞，且余晖衰减至 0 的那一帧必须置 dirty=true 触发最终静止帧重绘
        let (c_ext, vis_ext) = st.consume_slots_with_drag_guard(
            &[mk_slot(InputStreamEventKind::MouseButtonDown, 1, 0, 2200)],
            2200,
            false,
            |x, y| (0..100).contains(&x) && (0..100).contains(&y),
        );
        assert_eq!(c_ext, 1);
        assert!(vis_ext);
        assert!(st.left.pressed);

        let _ = st.consume_slots(&[mk_slot(InputStreamEventKind::MouseButtonUp, 1, 0, 2250)], 2250);
        let _ = st.take_dirty();
        // 步进至余晖彻底归零（仍在 display_duration_ms=2500 内）
        let mut saw_settled_dirty = false;
        let mut t = 2266u64;
        for _ in 0..80 {
            let was_lit = st.left.is_lit();
            let alive = st.tick(t, 0.016, 2500, None);
            assert!(alive);
            if was_lit && !st.left.is_lit() {
                saw_settled_dirty = st.take_dirty();
                break;
            }
            let _ = st.take_dirty();
            t += 16;
        }
        assert!(saw_settled_dirty, "final settled frame when glow turns off must mark dirty");
    }

    #[test]
    fn keycast_overlay_mutes_capture_bits_clears_stale_privacy_preserves_tokens_and_holds_drag() {
        use crate::overlays::keycast_overlay::{
            CONTEXT_BIT_CAPTURE_OVERLAY, CONTEXT_BIT_SCROLL_OVERLAY, CONTEXT_BIT_SESSION_LOCKED,
            KeycastHostOverlay, build_keycast_event_from_ipc_payload,
        };
        use serde_json::json;
        use t3k_graphics::RectI;
        use t3k_keycast::{KeycastForegroundContext, KeycastKeyEvent, KeycastRect};

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let safe_fg = KeycastForegroundContext::default();

        // 1. IPC tokens 权威保留（Ctrl + + 与 AltGr 字符不被二次 split 破坏）
        let plus_ev = build_keycast_event_from_ipc_payload(
            "Ctrl + +",
            &json!({ "tokens": ["Ctrl", "+"] }),
        );
        assert_eq!(plus_ev.tokens, vec!["Ctrl", "+"]);
        assert!(plus_ev.is_shortcut);

        // 2. 截图 / 滚动截屏 / 锁屏上下文位必须实时静默并清隐鼠标回显
        let click = mk_slot(InputStreamEventKind::MouseButtonDown, 1, 0, 1000);
        let move_slot = mk_slot(InputStreamEventKind::MouseMove, 0, 0, 1010);
        assert_eq!(
            host.consume_stream_with_context_bits(&[click], &safe_fg, wa, 0, 1000),
            1
        );
        assert!(host.visible);
        assert_eq!(
            host.consume_stream_with_context_bits(
                &[click],
                &safe_fg,
                wa,
                CONTEXT_BIT_CAPTURE_OVERLAY,
                1020
            ),
            0
        );
        assert!(!host.visible);
        assert!(!host.mouse_widget.is_visible());

        assert_eq!(
            host.consume_stream_with_context_bits(
                &[click],
                &safe_fg,
                wa,
                CONTEXT_BIT_SCROLL_OVERLAY,
                1030
            ),
            0
        );
        assert_eq!(
            host.consume_stream_with_context_bits(
                &[click],
                &safe_fg,
                wa,
                CONTEXT_BIT_SESSION_LOCKED,
                1040
            ),
            0
        );

        // 3. 离开隐私应用 KeePassXC.exe 切回 chrome.exe 后，下一帧 MouseMove 绝不因陈旧 last_fg_context 误杀鼠标回显
        let keepass_fg = KeycastForegroundContext {
            process_name: "KeePassXC.exe".to_string(),
            ..Default::default()
        };
        let _ = host.push_key_event(
            &KeycastKeyEvent::from_combo_str("Ctrl + V"),
            1100,
            &keepass_fg,
            wa,
        );
        assert_eq!(host.last_foreground_context().process_name, "KeePassXC.exe");
        host.update_foreground_context(
            "chrome.exe".to_string(),
            "Chrome_WidgetWin_1".to_string(),
            false,
        );
        let live_fg = host.last_foreground_context().clone();
        assert_eq!(
            host.consume_stream_with_context_bits(&[click], &live_fg, wa, 0, 1200),
            1
        );
        assert!(host.visible);
        let live_fg_after = host.last_foreground_context().clone();
        let _ = host.consume_stream_with_context_bits(&[move_slot], &live_fg_after, wa, 0, 1210);
        assert!(host.visible, "subsequent MouseMove after leaving KeePassXC must not clear mouse echo");

        // 4. 拖拽期间 hold_rows_during_drag 持续续期行寿命，松手后在 displayDurationMs 内绝不瞬淡
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + Shift + K");
        assert!(host.push_key_event_with_filter_hint(&ev, 2000, &safe_fg, wa, true));
        host.machine.hold_rows_during_drag(5000);
        assert!(host.machine.tick(5200, 0.016));
        assert!(!host.machine.rows().is_empty());
        assert!(host.machine.rows()[0].opacity > 0.9);

        // 5. 可见态切入录屏停靠区域应立即将 placement_rect 约束至停靠框内
        let dock = KeycastRect::new(240, 160, 840, 560);
        host.set_docking_region(Some(dock), wa);
        assert!(host.placement_rect.left >= dock.left && host.placement_rect.right <= dock.right);
        assert!(host.placement_rect.top >= dock.top && host.placement_rect.bottom <= dock.bottom);

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn mouse_repeat_badge_disables_ellipsis_and_keeps_safe_overhang_margin() {
        use windows::Win32::Graphics::DirectWrite::{
            DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_NONE, IDWriteInlineObject,
        };

        let i18n = OverlayI18n::global();
        crate::native_win::with_overlay_gfx(|gfx| {
            let mut st = KeycastMouseWidgetState::default();
            let metrics = t3k_keycast::compute_capsule_metrics(16, 1.0);
            let (base_w, _) = measure_mouse_widget_capsule(gfx, &st, &metrics, 1.0, i18n);

            for count in [2u32, 3, 12, 99, 999] {
                st.badge_repeat_count = count;
                st.badge_opacity = 1.0;
                let badge_txt = format!("×{}", count);
                let badge_font = (metrics.scaled_font_size * 0.75).max(11.8);
                let fmt = overlay_text_format_with_ellipsis(
                    &gfx.dwrite_factory,
                    None,
                    badge_font,
                    TextWeight::Bold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    false,
                    false,
                    i18n,
                )
                .expect("create mouse badge text format");

                let mut trimming = DWRITE_TRIMMING::default();
                let mut sign: Option<IDWriteInlineObject> = None;
                unsafe {
                    fmt.GetTrimming(&mut trimming, &mut sign)
                        .expect("GetTrimming");
                }
                assert_eq!(trimming.granularity, DWRITE_TRIMMING_GRANULARITY_NONE);
                assert!(sign.is_none(), "鼠标连击角标绝不允许挂载省略号 TrimmingSign");

                let tw = measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &fmt);
                let safe_w = compute_mouse_badge_safe_box(tw, 1.0);
                assert!(
                    safe_w >= tw + 6.0,
                    "×{count} 安全文本盒宽度 {safe_w} 必须保留 >= 6.0px overhang 余量 (tw={tw})"
                );

                let (full_w, _) = measure_mouse_widget_capsule(gfx, &st, &metrics, 1.0, i18n);
                assert!(
                    full_w >= base_w + metrics.scaled_font_size * 0.24 + safe_w - 1.0,
                    "鼠标胶囊总宽 {full_w} 必须完整容纳 ×{count} 安全余量"
                );
            }
        });
    }
}
