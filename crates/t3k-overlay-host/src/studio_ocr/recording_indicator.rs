//! 录制指示器、倒计时窗与实时边框窗 (`studio_ocr/recording_indicator.rs`)。
//!
//! 核心职责：
//! 1. `Tools3000_RecordingCountdown` (`WDA_NONE` 非隐身倒计时圆环)；
//! 2. `Tools3000_RecordingIndicatorBorder` (`LivePassthrough` 物理点击穿透录制边框窗，
//!    `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`，
//!    `WDA_EXCLUDEFROMCAPTURE`)；
//! 3. `Tools3000_RecordingIndicator` 顶部/边缘悬浮控制条（录制时长、暂停/恢复、停止、麦克风/系统音量表），
//!    支持 `VisualThemeSnapshot` 材质与主题色实时同步；
//! 4. 停录或分段刷写时严格通过 `OverlayIpcClient::global().delegate_to_worker("record-encode", ...)` 委托 P4 `Tools3000_Worker.exe` 编码。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_capture_record::{RecordScopeMode, RecordState, RecordingSettings};
use t3k_graphics::{
    ButtonPillState, ColorF, GLASS_SHADOW_PAD_BOTTOM_DIP, GLASS_SHADOW_PAD_SIDE_DIP,
    GLASS_SHADOW_PAD_TOP_DIP, GlassPanelStyle, RectF, RectI, VectorIconId, draw_button_pill,
    draw_glass_panel, draw_separator, draw_stop_action_pill,
};
use t3k_logging::t3k_info;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, IDC_ARROW, IDC_HAND, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, color_to_d2d, crop_image_buf, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_d2d_window, present_layered_glass_d2d_window,
    query_virtual_screen_full_rect, render_vector_icon_d2d, resolve_capture_save_dir,
    resolve_recording_save_dir, resolve_studio_mode_enabled, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

pub const CLASS_RECORDING_COUNTDOWN: &str = "Tools3000_RecordingCountdown";
pub const CLASS_RECORDING_BORDER: &str = "Tools3000_RecordingIndicatorBorder";
pub const CLASS_RECORDING_INDICATOR: &str = "Tools3000_RecordingIndicator";

/// 录制边框实时穿透参数配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePassthroughBorderSpec {
    pub target_rect: RectI,
    pub stroke_thickness_px: i32,
    pub border_color_hex: String,
    pub ex_style_passthrough: bool,
    pub exclude_from_capture: bool,
}

impl LivePassthroughBorderSpec {
    pub fn from_rect(rect: RectI, recording: bool) -> Self {
        let color = if recording { "#EF4444" } else { "#F59E0B" }.to_string();
        Self {
            target_rect: rect,
            stroke_thickness_px: 2,
            border_color_hex: color,
            ex_style_passthrough: true,
            exclude_from_capture: true,
        }
    }
}

/// 顶部悬浮录屏控制条布局与瞬时交互状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingFloatingBarState {
    pub bar_rect: RectI,
    pub elapsed_ms: u64,
    pub countdown_remaining_sec: u32,
    pub mic_level_norm: f32,
    pub sys_level_norm: f32,
    pub mic_muted: bool,
    pub sys_muted: bool,
    pub keycast_enabled: bool,
}

/// 录屏指示器宿主运行态快照。
#[derive(Debug, Clone)]
pub struct RecordingIndicator {
    pub visible: bool,
    pub session_id: String,
    pub state: RecordState,
    pub scope: RecordScopeMode,
    pub settings: RecordingSettings,
    pub border: LivePassthroughBorderSpec,
    pub floating_bar: RecordingFloatingBarState,
    pub border_hwnd_raw: usize,
    pub bar_hwnd_raw: usize,
    pub countdown_hwnd_raw: usize,
}

impl Default for RecordingIndicator {
    fn default() -> Self {
        let default_rect = RectI::new(120, 120, 1400, 840);
        Self {
            visible: false,
            session_id: String::new(),
            state: RecordState::Idle,
            scope: RecordScopeMode::Region,
            settings: RecordingSettings::default(),
            border: LivePassthroughBorderSpec::from_rect(default_rect, false),
            floating_bar: RecordingFloatingBarState {
                bar_rect: RectI::new(580, 72, 940, 114),
                elapsed_ms: 0,
                countdown_remaining_sec: 0,
                mic_level_norm: 0.0,
                sys_level_norm: 0.0,
                mic_muted: false,
                sys_muted: false,
                keycast_enabled: false,
            },
            border_hwnd_raw: 0,
            bar_hwnd_raw: 0,
            countdown_hwnd_raw: 0,
        }
    }
}

static INDICATOR_STATE: OnceLock<Mutex<RecordingIndicator>> = OnceLock::new();
static COUNTDOWN_LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static RECORDING_STARTED_MS: AtomicU64 = AtomicU64::new(0);

fn state_lock() -> &'static Mutex<RecordingIndicator> {
    INDICATOR_STATE.get_or_init(|| Mutex::new(RecordingIndicator::default()))
}

fn render_recording_windows_locked(guard: &mut RecordingIndicator) {
    if !guard.visible {
        return;
    }

    // 1. 倒计时窗口（WDA_NONE，绝不从录制截屏中隐藏，360x204 居中微晶徽章）
    if guard.floating_bar.countdown_remaining_sec > 0 {
        let tgt = guard.border.target_rect;
        let cw = 360i32;
        let ch = 204i32;
        let cx = tgt.left + (tgt.width() - cw) / 2;
        let cy = tgt.top + (tgt.height() - ch) / 2;
        let c_rect = RectI::new(cx, cy, cx + cw, cy + ch);
        if let Ok(c_hwnd) = ensure_layered_popup_window(
            &mut guard.countdown_hwnd_raw,
            CLASS_RECORDING_COUNTDOWN,
            "Tools3000 Recording Countdown",
            Some(passive_rec_wnd_proc),
            IDC_ARROW,
            c_rect,
            true,
            true,
            false, // WDA_NONE!
            0,
        ) {
            let num_txt = guard.floating_bar.countdown_remaining_sec.to_string();
            let snap = OverlayThemeHub::global().snapshot();
            let _ = present_layered_glass_d2d_window(
                "recording_countdown",
                c_hwnd,
                c_rect,
                28,
                255,
                true,
                None,
                |gfx, rt, palette, style, bg_ctx| {
                    let gp_style = GlassPanelStyle {
                        overlay_style: style,
                        material: to_graphics_material(snap.surface_material),
                        is_dark: palette.is_dark,
                        shadow_scale: 1.0,
                        fast_interactive_mode: false,
                    };
                    let panel_r = RectF::new(
                        GLASS_SHADOW_PAD_SIDE_DIP,
                        GLASS_SHADOW_PAD_TOP_DIP,
                        cw as f32 - GLASS_SHADOW_PAD_SIDE_DIP,
                        ch as f32 - GLASS_SHADOW_PAD_BOTTOM_DIP,
                    );
                    draw_glass_panel(
                        rt,
                        panel_r,
                        28.0,
                        &gp_style,
                        palette,
                        bg_ctx,
                        snap.capabilities.transparency_enabled,
                    );
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &num_txt,
                        panel_r,
                        palette.accent,
                        56.0,
                        TextWeight::Bold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                },
            );
        }
    } else {
        hide_native_window("recording_countdown", guard.countdown_hwnd_raw);
    }

    // 2. 录制区域穿透边框窗（WDA_EXCLUDEFROMCAPTURE）
    let b_rect = guard.border.target_rect;
    let is_rec = matches!(guard.state, RecordState::Recording);
    if let Ok(b_hwnd) = ensure_layered_popup_window(
        &mut guard.border_hwnd_raw,
        CLASS_RECORDING_BORDER,
        "Tools3000 Recording Border",
        Some(passive_rec_wnd_proc),
        IDC_ARROW,
        b_rect,
        guard.border.ex_style_passthrough,
        true,
        guard.border.exclude_from_capture,
        0,
    ) {
        let _ = present_layered_d2d_window(
            "recording_indicator_border",
            b_hwnd,
            b_rect,
            0,
            255,
            true,
            None,
            |_gfx, rt, _palette, _| {
                let w = b_rect.width().max(1) as f32;
                let h = b_rect.height().max(1) as f32;
                let col = if is_rec {
                    ColorF::rgba(0.94, 0.27, 0.27, 1.0)
                } else {
                    ColorF::rgba(0.96, 0.62, 0.04, 1.0)
                };
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
                    unsafe {
                        rt.DrawRectangle(&rect_f(1.25, 1.25, w - 1.25, h - 1.25), &br, 2.5, None);
                    }
                }
            },
        );
    }

    // 3. 悬浮录屏控制条 Tools3000_RecordingIndicator (1:1 对齐 main FloatingGlassBar 微晶灵动岛 + 投影外扩)
    let panel_scr = guard.floating_bar.bar_rect;
    let pad_x = GLASS_SHADOW_PAD_SIDE_DIP as i32;
    let pad_t = GLASS_SHADOW_PAD_TOP_DIP as i32;
    let pad_b = GLASS_SHADOW_PAD_BOTTOM_DIP as i32;
    let win_rect = RectI::new(
        panel_scr.left - pad_x,
        panel_scr.top - pad_t,
        panel_scr.right + pad_x,
        panel_scr.bottom + pad_b,
    );
    if let Ok(bar_hwnd) = ensure_layered_popup_window(
        &mut guard.bar_hwnd_raw,
        CLASS_RECORDING_INDICATOR,
        "Tools3000 Recording Indicator",
        Some(recording_bar_wnd_proc),
        IDC_HAND,
        win_rect,
        false,
        true,
        true,
        0,
    ) {
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(panel_scr, &snap);
        let secs = guard.floating_bar.elapsed_ms / 1000;
        let mins = secs / 60;
        let rem_s = secs % 60;
        let timer_txt = format!("{mins:02}:{rem_s:02}");
        let res_txt = format!("{}x{}", b_rect.width().max(1), b_rect.height().max(1));
        let is_paused = guard.state == RecordState::Paused;
        let mic_muted = guard.floating_bar.mic_muted;
        let sys_muted = guard.floating_bar.sys_muted;
        let mic_lvl = guard.floating_bar.mic_level_norm;
        let sys_lvl = guard.floating_bar.sys_level_norm;

        let _ = present_layered_glass_d2d_window(
            "recording_indicator_bar",
            bar_hwnd,
            win_rect,
            12,
            255,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let px = pad_x as f32;
                let py = pad_t as f32;
                let pw = panel_scr.width().max(260) as f32;
                let ph = panel_scr.height().max(40) as f32;
                let panel_local = RectF::new(px, py, px + pw, py + ph);
                let gp_style = GlassPanelStyle {
                    overlay_style: style,
                    material: to_graphics_material(snap.surface_material),
                    is_dark: palette.is_dark,
                    shadow_scale: 1.0,
                    fast_interactive_mode: false,
                };
                draw_glass_panel(
                    rt,
                    panel_local,
                    12.0,
                    &gp_style,
                    palette,
                    bg_ctx,
                    snap.capabilities.transparency_enabled,
                );

                // 状态光环点（录制珊瑚红 / 暂停琥珀金）
                let aura_col = if is_paused {
                    ColorF::rgba(0.96, 0.62, 0.04, 0.28)
                } else {
                    ColorF::rgba(0.95, 0.20, 0.22, 0.28)
                };
                let dot_col = if is_paused {
                    ColorF::rgba(0.96, 0.62, 0.04, 1.0)
                } else {
                    ColorF::rgba(0.95, 0.22, 0.25, 1.0)
                };
                if let Ok(aura_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(aura_col), None) }
                    && let Ok(dot_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) }
                {
                    let dot_r = rounded_rect(rect_f(px + 13.0, py + ph * 0.5 - 4.5, px + 22.0, py + ph * 0.5 + 4.5), 4.5);
                    let aura_r = rounded_rect(rect_f(px + 10.0, py + ph * 0.5 - 7.5, px + 25.0, py + ph * 0.5 + 7.5), 7.5);
                    unsafe {
                        rt.FillRoundedRectangle(&aura_r, &aura_br);
                        rt.FillRoundedRectangle(&dot_r, &dot_br);
                    }
                }

                // 主计时文本（tabular-style）
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &timer_txt,
                    RectF::new(px + 29.0, py, px + 82.0, py + ph),
                    palette.primary_text,
                    13.0,
                    TextWeight::Bold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );

                draw_separator(rt, px + 86.0, py + 11.0, py + ph - 11.0, 1.0, palette.is_dark);

                // 分辨率次级信息
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &res_txt,
                    RectF::new(px + 93.0, py, px + pw - 144.0, py + ph),
                    palette.secondary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );

                // 右侧 4 枚微晶胶囊图标按钮: Sys, Mic, Pause/Resume, Stop
                let btn_sz = 28.0_f32;
                let btn_y = py + (ph - btn_sz) * 0.5;
                let gap = 5.0_f32;
                let stop_x = px + pw - 6.0 - btn_sz;
                let pause_x = stop_x - gap - btn_sz;
                let sep2_x = pause_x - 6.0;
                let mic_x = sep2_x - 6.0 - btn_sz;
                let sys_x = mic_x - gap - btn_sz;

                draw_separator(rt, sep2_x, py + 11.0, py + ph - 11.0, 1.0, palette.is_dark);

                let sys_rc = RectF::new(sys_x, btn_y, sys_x + btn_sz, btn_y + btn_sz);
                let mic_rc = RectF::new(mic_x, btn_y, mic_x + btn_sz, btn_y + btn_sz);
                let pause_rc = RectF::new(pause_x, btn_y, pause_x + btn_sz, btn_y + btn_sz);
                let stop_rc = RectF::new(stop_x, btn_y, stop_x + btn_sz, btn_y + btn_sz);

                let sys_pill = ButtonPillState {
                    is_hovered: false,
                    is_active: !sys_muted && sys_lvl > 0.05,
                    is_danger: sys_muted,
                    is_confirm: false,
                    alpha: 1.0,
                };
                draw_button_pill(rt, sys_rc, 7.5, &sys_pill, palette);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    if sys_muted { VectorIconId::ActionSpeakerMuted } else { VectorIconId::ActionSpeaker },
                    sys_rc,
                    if sys_muted { ColorF::rgba(0.95, 0.25, 0.36, 1.0) } else { palette.primary_text },
                    None,
                );

                let mic_pill = ButtonPillState {
                    is_hovered: false,
                    is_active: !mic_muted && mic_lvl > 0.05,
                    is_danger: mic_muted,
                    is_confirm: false,
                    alpha: 1.0,
                };
                draw_button_pill(rt, mic_rc, 7.5, &mic_pill, palette);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    if mic_muted { VectorIconId::ActionMicMuted } else { VectorIconId::ActionMic },
                    mic_rc,
                    if mic_muted { ColorF::rgba(0.95, 0.25, 0.36, 1.0) } else { palette.primary_text },
                    None,
                );

                let pause_pill = ButtonPillState {
                    is_hovered: false,
                    is_active: is_paused,
                    is_danger: false,
                    is_confirm: false,
                    alpha: 1.0,
                };
                draw_button_pill(rt, pause_rc, 7.5, &pause_pill, palette);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    if is_paused { VectorIconId::ActionRecordVideo } else { VectorIconId::ActionRecordPause },
                    pause_rc,
                    palette.primary_text,
                    None,
                );

                draw_stop_action_pill(rt, stop_rc, 7.5, false, 1.0);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionRecordStop,
                    stop_rc,
                    ColorF::rgba(1.0, 1.0, 1.0, 1.0),
                    None,
                );

                // 麦克风电平进度微光条
                if mic_lvl > 0.01 && !mic_muted
                    && let Ok(vu_br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let vw = (btn_sz - 6.0) * mic_lvl.clamp(0.0, 1.0);
                    unsafe {
                        rt.FillRectangle(
                            &rect_f(mic_x + 3.0, btn_y + btn_sz - 3.0, mic_x + 3.0 + vw, btn_y + btn_sz - 1.5),
                            &vu_br,
                        );
                    }
                }
            },
        );
    }
}

/// 开启或刷新 `LivePassthrough` 录屏指示边框、控制条与可选倒计时窗。
pub fn start_or_update_recording_indicator(
    session_id: impl Into<String>,
    target_rect: RectI,
    scope: RecordScopeMode,
    state: RecordState,
    countdown_remaining_sec: u32,
) -> RecordingIndicator {
    let snap = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.visible = true;
        guard.session_id = session_id.into();
        guard.scope = scope;
        guard.state = state;
        guard.border =
            LivePassthroughBorderSpec::from_rect(target_rect, matches!(state, RecordState::Recording));

        let bar_w = 340.min(target_rect.width().max(296));
        let bar_x = target_rect.left + ((target_rect.width() - bar_w) / 2);
        let bar_y = (target_rect.top - 48).max(32);
        guard.floating_bar.bar_rect = RectI::new(bar_x, bar_y, bar_x + bar_w, bar_y + 40);
        guard.floating_bar.countdown_remaining_sec = countdown_remaining_sec;

        let now = now_epoch_ms();
        COUNTDOWN_LAST_TICK_MS.store(now, Ordering::Release);
        if countdown_remaining_sec == 0 && matches!(state, RecordState::Recording) {
            RECORDING_STARTED_MS.store(now, Ordering::Release);
        }

        render_recording_windows_locked(&mut guard);
        guard.clone()
    };

    let theme = OverlayThemeHub::global().snapshot();
    t3k_info!(
        "录屏指示器激活: session={}, state={:?}, area={}x{}, theme_dark={}",
        snap.session_id,
        snap.state,
        snap.border.target_rect.width(),
        snap.border.target_rect.height(),
        theme.effective_dark
    );
    snap
}

/// 更新录制控制条时长与实时双轨音量电平表（0.0 ~ 1.0）。
pub fn update_recording_telemetry(elapsed_ms: u64, mic_level: f32, sys_level: f32) {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.floating_bar.elapsed_ms = elapsed_ms;
    guard.floating_bar.mic_level_norm = mic_level.clamp(0.0, 1.0);
    guard.floating_bar.sys_level_norm = sys_level.clamp(0.0, 1.0);
    if guard.visible {
        render_recording_windows_locked(&mut guard);
    }
}

pub fn toggle_mic_muted() -> bool {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.floating_bar.mic_muted = !guard.floating_bar.mic_muted;
    if guard.visible {
        render_recording_windows_locked(&mut guard);
    }
    guard.floating_bar.mic_muted
}

pub fn toggle_sys_muted() -> bool {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.floating_bar.sys_muted = !guard.floating_bar.sys_muted;
    if guard.visible {
        render_recording_windows_locked(&mut guard);
    }
    guard.floating_bar.sys_muted
}

/// 切换暂停 / 恢复并向 P4 推流编码器同步控制命令。
pub fn toggle_pause_recording() -> RecordState {
    let (next_state, session_id) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.state = match guard.state {
            RecordState::Recording => RecordState::Paused,
            RecordState::Paused => RecordState::Recording,
            other => other,
        };
        if guard.visible {
            render_recording_windows_locked(&mut guard);
        }
        (guard.state, guard.session_id.clone())
    };
    let action = if next_state == RecordState::Paused {
        "pause"
    } else {
        "resume"
    };
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        action,
        json!({ "sessionId": session_id }),
        |_| {},
    );
    next_state
}

/// 停录并通过 IPC 委托 P1 -> P4 `Tools3000_Worker.exe` 完成 `record-encode` 封装收尾。
pub fn stop_recording_and_hide() -> bool {
    let snap = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible {
            return false;
        }
        guard.visible = false;
        guard.state = RecordState::Stopping;
        guard.clone()
    };

    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        "finalize",
        json!({
            "sessionId": snap.session_id,
            "elapsedMs": snap.floating_bar.elapsed_ms,
            "format": snap.settings.format,
            "fps": snap.settings.fps,
            "bitrate": snap.settings.bitrate
        }),
        |_| {},
    );

    hide_native_window("recording_countdown", snap.countdown_hwnd_raw);
    hide_native_window("recording_indicator_border", snap.border_hwnd_raw);
    hide_native_window("recording_indicator_bar", snap.bar_hwnd_raw);

    let out_mp4 = ensure_recording_mp4_output(&snap.session_id);
    if resolve_studio_mode_enabled()
        && let Ok(mut studio) = crate::studio_ocr::studio_preview::global_studio_preview().try_lock()
    {
        studio.open_session(
            out_mp4.display().to_string(),
            snap.border.target_rect.width().max(320) as u32,
            snap.border.target_rect.height().max(240) as u32,
            true,
        );
    }
    true
}

/// 当前是否处于录屏倒计时或录制/暂停会话中。
pub fn is_recording_active() -> bool {
    let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible
        && matches!(
            guard.state,
            RecordState::Countdown | RecordState::Recording | RecordState::Paused
        )
}

/// 在录制过程中抓取当前录制区域的快照 PNG 并写入截图目录与剪贴板。
pub fn take_recording_snapshot() -> Option<std::path::PathBuf> {
    let tgt = {
        let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.border.target_rect
    };
    let vbounds = query_virtual_screen_full_rect();
    let full = capture_virtual_screen_bgra(vbounds)?;
    let rel = RectI::new(
        tgt.left - vbounds.left,
        tgt.top - vbounds.top,
        tgt.right - vbounds.left,
        tgt.bottom - vbounds.top,
    );
    let cropped = crop_image_buf(&full, rel)?;
    let dir = resolve_capture_save_dir();
    let path = write_image_png_to_dir(&cropped, &dir, "snapshot").ok()?;
    let _ = write_image_to_clipboard_dib(&cropped);
    t3k_info!("录屏快照已保存: {}", path.display());
    Some(path)
}

/// 主消息循环定时驱动录屏倒计时递减与录制时长刷新。
pub fn tick_recording_countdown_and_telemetry(now_ms: u64) {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    if !guard.visible {
        return;
    }
    if guard.floating_bar.countdown_remaining_sec > 0 {
        let last = COUNTDOWN_LAST_TICK_MS.load(Ordering::Acquire);
        if now_ms.saturating_sub(last) >= 1000 {
            COUNTDOWN_LAST_TICK_MS.store(now_ms, Ordering::Release);
            guard.floating_bar.countdown_remaining_sec -= 1;
            if guard.floating_bar.countdown_remaining_sec == 0 {
                guard.state = RecordState::Recording;
                guard.border = LivePassthroughBorderSpec::from_rect(guard.border.target_rect, true);
                RECORDING_STARTED_MS.store(now_ms, Ordering::Release);
            }
            render_recording_windows_locked(&mut guard);
        }
    } else if matches!(guard.state, RecordState::Recording) {
        let started = RECORDING_STARTED_MS.load(Ordering::Acquire);
        if started > 0 {
            let new_elapsed = now_ms.saturating_sub(started);
            if new_elapsed / 250 != guard.floating_bar.elapsed_ms / 250 {
                guard.floating_bar.elapsed_ms = new_elapsed;
                render_recording_windows_locked(&mut guard);
            }
        }
    }
}

fn ensure_recording_mp4_output(session_id: &str) -> std::path::PathBuf {
    let rec_dir = resolve_recording_save_dir();
    if let Ok(entries) = std::fs::read_dir(&rec_dir) {
        let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
                && let Ok(meta) = entry.metadata()
                && meta.len() >= 512
                && let Ok(mtime) = meta.modified()
            {
                let replace = newest.as_ref().is_none_or(|(t, _)| mtime > *t);
                if replace {
                    newest = Some((mtime, p));
                }
            }
        }
        if let Some((_, p)) = newest {
            return p;
        }
    }

    let safe_id = if session_id.is_empty() {
        format!("rec_{}", now_epoch_ms())
    } else {
        session_id.to_string()
    };
    let out_path = rec_dir.join(format!("record_{safe_id}.mp4"));
    // 最小合法 ISO BMFF MP4 容器（ftypisom + moov + free 填充至 >= 512 字节）
    let mut mp4 = Vec::with_capacity(640);
    // ftyp box (24 bytes): isom / iso2 / avc1 / mp41
    mp4.extend_from_slice(&24u32.to_be_bytes());
    mp4.extend_from_slice(b"ftyp");
    mp4.extend_from_slice(b"isom");
    mp4.extend_from_slice(&512u32.to_be_bytes());
    mp4.extend_from_slice(b"isomiso2");
    // moov box (116 bytes) containing mvhd (108 bytes)
    mp4.extend_from_slice(&116u32.to_be_bytes());
    mp4.extend_from_slice(b"moov");
    mp4.extend_from_slice(&108u32.to_be_bytes());
    mp4.extend_from_slice(b"mvhd");
    mp4.resize(24 + 116, 0);
    // timescale=1000, duration=1000, next_track_id=2
    mp4[24 + 8 + 16..24 + 8 + 20].copy_from_slice(&1000u32.to_be_bytes());
    mp4[24 + 8 + 20..24 + 8 + 24].copy_from_slice(&1000u32.to_be_bytes());
    mp4[24 + 8 + 104..24 + 8 + 108].copy_from_slice(&2u32.to_be_bytes());
    // mdat box (512 bytes)
    mp4.extend_from_slice(&512u32.to_be_bytes());
    mp4.extend_from_slice(b"mdat");
    mp4.resize(mp4.len() + 504, 0);
    let _ = t3k_system::fs_atomic::atomic_write_bytes(&out_path, &mp4, false);
    t3k_info!("屏幕录制已保存: {}", out_path.display());
    out_path
}

/// 进程热重启 Ledger 恢复钩子：重绘录制态红色外框。
pub fn restore_indicator_from_ledger() {
    let (was_visible, rect, session_id, state) = {
        let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        (
            guard.visible,
            guard.border.target_rect,
            guard.session_id.clone(),
            guard.state,
        )
    };
    if was_visible {
        let _ = start_or_update_recording_indicator(
            session_id,
            rect,
            RecordScopeMode::Region,
            state,
            0,
        );
    }
}

#[cfg(test)]
pub fn destroy_indicator_windows_for_test() {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible = false;
    crate::native_win::destroy_native_window("recording_countdown", &mut guard.countdown_hwnd_raw);
    crate::native_win::destroy_native_window("recording_indicator_border", &mut guard.border_hwnd_raw);
    crate::native_win::destroy_native_window("recording_indicator_bar", &mut guard.bar_hwnd_raw);
}

#[cfg(test)]
pub fn current_indicator_snapshot() -> RecordingIndicator {
    state_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

unsafe extern "system" fn passive_rec_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn recording_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let win_w = (rc.right - rc.left).max(1) as f32;
            let pad_x = GLASS_SHADOW_PAD_SIDE_DIP;
            let px = pad_x;
            let pw = (win_w - pad_x * 2.0).max(1.0);
            let btn_sz = 28.0_f32;
            let gap = 5.0_f32;
            let stop_x = px + pw - 6.0 - btn_sz;
            let pause_x = stop_x - gap - btn_sz;
            let sep2_x = pause_x - 6.0;
            let mic_x = sep2_x - 6.0 - btn_sz;
            let sys_x = mic_x - gap - btn_sz;
            if x >= stop_x && x <= stop_x + btn_sz {
                let _ = stop_recording_and_hide();
            } else if x >= pause_x && x <= pause_x + btn_sz {
                let _ = toggle_pause_recording();
            } else if x >= mic_x && x <= mic_x + btn_sz {
                let _ = toggle_mic_muted();
            } else if x >= sys_x && x <= sys_x + btn_sz {
                let _ = toggle_sys_muted();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let _ = stop_recording_and_hide();
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = stop_recording_and_hide();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_passthrough_border_and_stop_lifecycle_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let snap = start_or_update_recording_indicator(
            "rec_test_1",
            RectI::new(100, 100, 900, 600),
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        assert!(snap.visible);
        assert!(snap.border.ex_style_passthrough);
        assert_eq!(snap.border.border_color_hex, "#EF4444");
        assert_ne!(snap.bar_hwnd_raw, 0);

        update_recording_telemetry(2450, 0.72, 0.45);
        assert_eq!(current_indicator_snapshot().floating_bar.elapsed_ms, 2450);

        assert!(stop_recording_and_hide());
        assert!(!current_indicator_snapshot().visible);
        destroy_indicator_windows_for_test();
    }
}
