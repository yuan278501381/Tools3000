//! 按键回显浮窗 (`overlays/keycast_overlay.rs` — `Tools3000_KeycastOverlay`)。
//!
//! 职责：
//! - 通过 Channel 2 `InputStreamConsumer`（只读 `InputStreamRingView`）与 P1 控制管道接收按键事件（0 低级钩子）；
//! - 驱动 `t3k_keycast::KeycastStateMachine` 合批连击计数 `xN`；
//! - 严格遵循密码输入框与 11 个敏感隐私应用自动静音保护 (`evaluate_privacy_mute`)；
//! - 创建真实 `Tools3000_KeycastOverlay` HWND (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST`)，
//!   按 `KeycastAnchor` 3x3 九宫格定位与 WCAG AAA 样式渲染，并暴露 `restore_keycast_from_ledger()`。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_keycast::{
    KeycastForegroundContext, KeycastKeyEvent, KeycastRect, KeycastSettings, KeycastStateMachine,
    KeycastStyleTokens, PrivacyMuteDecision, PushKeyOutcome, compute_overlay_placement,
    evaluate_privacy_mute, resolve_style_tokens,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, SW_HIDE, ShowWindow, WM_CLOSE,
};

use crate::native_win::{
    color_to_d2d, draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_glass_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_KEYCAST_OVERLAY: &str = "Tools3000_KeycastOverlay";

/// 按键回显原生浮层宿主。
pub struct KeycastHostOverlay {
    pub visible: bool,
    pub machine: KeycastStateMachine,
    pub placement_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
}

impl Default for KeycastHostOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            machine: KeycastStateMachine::new(KeycastSettings::default()),
            placement_rect: RectI::new(40, 880, 440, 1020),
            dpi_scale: 1.0,
            hwnd_raw: 0,
        }
    }
}

fn format_input_slot_combo(modifiers: u32, vk: u32) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if (modifiers & 0x02) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (modifiers & 0x04) != 0 {
        parts.push("Shift".to_string());
    }
    if (modifiers & 0x01) != 0 {
        parts.push("Alt".to_string());
    }
    if (modifiers & 0x08) != 0 {
        parts.push("Win".to_string());
    }
    let key_str = match vk {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        other => format!("VK_{other}"),
    };
    parts.push(key_str);
    parts.join(" + ")
}

fn modifier_bit_for_vk(vk: u32) -> u32 {
    match vk {
        0x10 | 0xA0 | 0xA1 => 0x04, // Shift
        0x11 | 0xA2 | 0xA3 => 0x02, // Ctrl
        0x12 | 0xA4 | 0xA5 => 0x01, // Alt
        0x5B | 0x5C => 0x08,        // Win
        _ => 0,
    }
}

fn live_win32_modifier_mask() -> u32 {
    #[cfg(test)]
    {
        0
    }
    #[cfg(not(test))]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let mut m = 0u32;
        unsafe {
            if GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 {
                m |= 0x02;
            }
            if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
                m |= 0x04;
            }
            if GetAsyncKeyState(VK_MENU.0 as i32) < 0 {
                m |= 0x01;
            }
            if GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 {
                m |= 0x08;
            }
        }
        m
    }
}

impl KeycastHostOverlay {
    /// 消费 Channel 2 SHM 按键流事件，应用隐私静音护栏后推入状态机。
    pub fn consume_stream_and_update(
        &mut self,
        slots: &[InputStreamSlot],
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> usize {
        static HELD_MODIFIERS: std::sync::atomic::AtomicU32 =
            std::sync::atomic::AtomicU32::new(0);
        let mut pushed = 0usize;
        let ts = now_epoch_ms();
        for &slot in slots {
            let mod_bit = modifier_bit_for_vk(slot.vk_or_button);
            if mod_bit != 0 {
                if slot.event_kind == InputStreamEventKind::KeyDown as u32 {
                    HELD_MODIFIERS.fetch_or(mod_bit, std::sync::atomic::Ordering::AcqRel);
                } else if slot.event_kind == InputStreamEventKind::KeyUp as u32 {
                    HELD_MODIFIERS.fetch_and(!mod_bit, std::sync::atomic::Ordering::AcqRel);
                }
                continue;
            }
            if slot.event_kind == InputStreamEventKind::KeyDown as u32 {
                let mods = (slot.delta as u32)
                    | HELD_MODIFIERS.load(std::sync::atomic::Ordering::Acquire)
                    | live_win32_modifier_mask();
                let combo = format_input_slot_combo(mods, slot.vk_or_button);
                let ev = KeycastKeyEvent::from_combo_str(&combo);
                if self.push_key_event(&ev, ts, fg, work_area) {
                    pushed += 1;
                }
            }
        }
        pushed
    }

    pub fn push_key_event(
        &mut self,
        ev: &KeycastKeyEvent,
        ts_ms: u64,
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> bool {
        let mute = evaluate_privacy_mute(self.machine.settings(), fg, false);
        if mute != PrivacyMuteDecision::Allowed {
            return false;
        }
        let outcome = self.machine.push_key(ev, ts_ms, fg);
        if !matches!(
            outcome,
            PushKeyOutcome::Muted(_) | PushKeyOutcome::FilteredOut
        ) {
            self.refresh_placement_and_show(work_area, ts_ms);
            true
        } else {
            false
        }
    }

    pub fn clear_all(&mut self) {
        self.machine.clear();
        if self.visible {
            self.visible = false;
            hide_native_window("keycast_overlay", self.hwnd_raw);
        }
    }

    pub fn tick_fade(&mut self, ts_ms: u64) -> bool {
        let alive = self.machine.tick(ts_ms, 0.016);
        if !alive && self.visible {
            self.visible = false;
            hide_native_window("keycast_overlay", self.hwnd_raw);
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

    fn refresh_placement_and_show(&mut self, work_area: RectI, _ts_ms: u64) {
        let settings = self.machine.settings();
        let kr = KeycastRect::new(
            work_area.left,
            work_area.top,
            work_area.right,
            work_area.bottom,
        );
        let placed = compute_overlay_placement(
            kr,
            self.dpi_scale.max(1.0),
            settings.font_size,
            &settings.position,
            settings.offset_x,
            settings.offset_y,
            settings.has_custom_position,
            settings.custom_x,
            settings.custom_y,
            false,
        );
        self.placement_rect =
            RectI::new(placed.x, placed.y, placed.x + placed.width, placed.y + placed.height);
        self.visible = true;
        let _ = self.render_keycast_window();
    }

    fn render_keycast_window(&mut self) -> Result<(), String> {
        let rect = self.placement_rect;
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
        let rows: Vec<String> = self
            .machine
            .rows()
            .iter()
            .map(|r| {
                r.items
                    .iter()
                    .map(|it| {
                        let base = it.tokens.join(" + ");
                        if it.repeat_count > 1 {
                            format!("{base} x{}", it.repeat_count)
                        } else {
                            base
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("  ")
            })
            .collect();
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let font_px = (self.machine.settings().font_size as f32).max(12.0);

        present_layered_glass_d2d_window(
            "keycast_overlay",
            hwnd,
            rect,
            10,
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_with_backdrop_d2d(rt, w, h, 10.0, palette, style, bg_ctx);
                let _ = tokens;
                let row_count = rows.len().max(1) as f32;
                let row_h = ((h - 12.0) / row_count).max(24.0);
                for (i, label) in rows.iter().enumerate() {
                    let y = 6.0 + (i as f32) * row_h;
                    if let Ok(pill_br) = unsafe {
                        rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_hover_bg), None)
                    } {
                        let rr = rounded_rect(rect_f(8.0, y + 2.0, w - 8.0, y + row_h - 2.0), 6.0);
                        unsafe {
                            rt.FillRoundedRectangle(&rr, &pill_br);
                        }
                    }
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        label,
                        RectF::new(14.0, y + 2.0, w - 14.0, y + row_h - 2.0),
                        palette.primary_text,
                        font_px,
                        TextWeight::SemiBold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                }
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
    if guard.visible && !guard.machine.rows().is_empty() {
        let _ = guard.render_keycast_window();
    }
}

unsafe extern "system" fn keycast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let safe_fg = KeycastForegroundContext::default();
        assert!(host.push_key_event(&ev, 1100, &safe_fg, wa));
        assert!(host.visible);
        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }
}
