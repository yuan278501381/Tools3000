//! 录屏悬浮控制条与倒计时窗纯逻辑度量、动效与防抽搐护栏 (`recording_indicator/metrics.rs`)。
//!
//! 1:1 对齐 C++ 基线 `RecordingIndicatorMetrics.h` 与 `RecordingIndicator.cpp`：
//! - `INDICATOR_MIN_WIDTH=220`, `INDICATOR_COMPLETED_WIDTH=448`, `INDICATOR_HEIGHT=40`, `BTN_SIZE=28`,
//!   `INDICATOR_CORNER_RADIUS=12.0`, `INDICATOR_BTN_RADIUS=7.5`;
//! - `CountdownVisualMetrics` (`220/360 x 204`, `kCardSize=120`, `kCardCornerRadius=28`, `kCardCenterY=86`,
//!   `kDigitFontSize=58`, `kHintPillHeight=26`, `kPulseDurationMs=520`, `kPulseMaxExpand=18`, `kPulsePeakAlpha=0.34`);
//! - `evaluate_countdown_motion` 60FPS 物理动效曲线；
//! - `should_allow_recording_bar_resize` / `should_recenter_recording_bar_on_resize` /
//!   `should_auto_dismiss_completed_indicator` 防抽搐护栏；
//! - 多屏工作区安全夹紧、RTL 镜像布局与命中测试。

use std::f32::consts::{PI, TAU};

use t3k_graphics::{RectF, RectI};

use crate::overlay_i18n::OverlayI18n;

pub const INDICATOR_MIN_WIDTH: i32 = 220;
pub const INDICATOR_COMPLETED_WIDTH: i32 = 448;
pub const INDICATOR_MINI_WIDTH: i32 = 168;
pub const INDICATOR_HEIGHT: i32 = 40;
pub const BTN_SIZE: i32 = 28;
pub const INDICATOR_CORNER_RADIUS: f32 = 12.0;
pub const INDICATOR_BTN_RADIUS: f32 = 7.5;
pub const COMPLETED_AUTO_DISMISS_MS: u32 = 8000;
pub const BORDER_STROKE_PX: i32 = 3;

/// 录屏倒计时视觉与动效单一事实源（逻辑像素 DIP，96 DPI 基准）。
pub struct CountdownVisualMetrics;

impl CountdownVisualMetrics {
    pub const WINDOW_WIDTH_COMPACT: i32 = 220;
    pub const WINDOW_WIDTH_WITH_TIP: i32 = 360;
    pub const WINDOW_HEIGHT: i32 = 204;
    pub const CARD_SIZE: f32 = 120.0;
    pub const CARD_CORNER_RADIUS: f32 = 28.0;
    pub const CARD_CENTER_Y: f32 = 86.0;
    pub const DIGIT_FONT_SIZE: f32 = 58.0;
    pub const HINT_FONT_SIZE: f32 = 12.5;
    pub const HINT_KEY_FONT_SIZE: f32 = 12.0;
    pub const HINT_PILL_HEIGHT: f32 = 26.0;
    pub const HINT_TOP_GAP: f32 = 16.0;
    pub const PULSE_DURATION_MS: f32 = 520.0;
    pub const PULSE_FADE_IN_MS: f32 = 35.0;
    pub const PULSE_MAX_EXPAND: f32 = 18.0;
    pub const PULSE_PEAK_ALPHA: f32 = 0.34;
    pub const PULSE_STROKE_START: f32 = 1.25;
    pub const PULSE_STROKE_END: f32 = 0.90;
    pub const CARD_PULSE_DURATION_MS: f32 = 260.0;
    pub const DIGIT_ENTER_MS: f32 = 220.0;
    pub const DIGIT_ALPHA_ENTER_MS: f32 = 130.0;
    pub const DIGIT_EXIT_START_MS: f32 = 780.0;
    pub const DIGIT_EXIT_DURATION_MS: f32 = 210.0;
    pub const REC_DOT_BREATH_PERIOD_MS: f32 = 1400.0;
}

/// 单帧倒计时物理动效采样快照（纯数据，便于渲染与单测共享验证）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CountdownFrameMotion {
    pub card_scale: f32,
    pub pulse_expand: f32,
    pub pulse_alpha: f32,
    pub pulse_stroke: f32,
    pub digit_scale: f32,
    pub digit_alpha: f32,
    pub digit_offset_y: f32,
    pub rec_dot_alpha: f32,
}

impl Default for CountdownFrameMotion {
    fn default() -> Self {
        Self {
            card_scale: 1.0,
            pulse_expand: 0.0,
            pulse_alpha: 0.0,
            pulse_stroke: CountdownVisualMetrics::PULSE_STROKE_START,
            digit_scale: 1.0,
            digit_alpha: 1.0,
            digit_offset_y: 0.0,
            rec_dot_alpha: 0.85,
        }
    }
}

/// 1:1 复刻 `RecordingIndicatorMetrics.h::evaluateCountdownMotion`。
pub fn evaluate_countdown_motion(sub_sec_ms: f32, total_elapsed_ms: f32) -> CountdownFrameMotion {
    let clamped_sub_ms = sub_sec_ms.max(0.0);
    let clamped_total_ms = total_elapsed_ms.max(0.0);

    // 1. 徽章本体极克制切拍微脉冲 (1.00 -> ~1.017 -> 1.00)
    let card_t = (clamped_sub_ms / CountdownVisualMetrics::CARD_PULSE_DURATION_MS).clamp(0.0, 1.0);
    let card_scale = 1.0 + 0.022 * (card_t * PI).sin() * (1.0 - 0.45 * card_t);

    // 2. 切拍单圈极克制微光涟漪（仅前 520ms 轻柔舒展消散，后半拍绝对静谧）
    let (pulse_expand, pulse_alpha, pulse_stroke) =
        if clamped_sub_ms < CountdownVisualMetrics::PULSE_DURATION_MS {
            let pt =
                (clamped_sub_ms / CountdownVisualMetrics::PULSE_DURATION_MS).clamp(0.0, 1.0);
            let inv = 1.0 - pt;
            let ease_out = 1.0 - inv * inv * inv;
            let fade_in =
                (clamped_sub_ms / CountdownVisualMetrics::PULSE_FADE_IN_MS).clamp(0.0, 1.0);
            let fade_out = (1.0 - ease_out) * (1.0 - 0.55 * ease_out);
            (
                1.0 + (CountdownVisualMetrics::PULSE_MAX_EXPAND - 1.0) * ease_out,
                CountdownVisualMetrics::PULSE_PEAK_ALPHA * fade_in * fade_out,
                CountdownVisualMetrics::PULSE_STROKE_START
                    - (CountdownVisualMetrics::PULSE_STROKE_START
                        - CountdownVisualMetrics::PULSE_STROKE_END)
                        * ease_out,
            )
        } else {
            (
                CountdownVisualMetrics::PULSE_MAX_EXPAND,
                0.0,
                CountdownVisualMetrics::PULSE_STROKE_END,
            )
        };

    // 3. 中心数字三段式电影焦段曲线：弹性微缩入场 -> 稳态停留 -> 末尾平滑微缩淡出
    let (digit_scale, digit_alpha, digit_offset_y) =
        if clamped_sub_ms < CountdownVisualMetrics::DIGIT_ENTER_MS {
            let u = (clamped_sub_ms / CountdownVisualMetrics::DIGIT_ENTER_MS).clamp(0.0, 1.0);
            let damped = (-5.5 * u).exp() * (u * 4.2).cos() * (1.0 - u);
            let a_u =
                (clamped_sub_ms / CountdownVisualMetrics::DIGIT_ALPHA_ENTER_MS).clamp(0.0, 1.0);
            let alpha_ease = 1.0 - (1.0 - a_u) * (1.0 - a_u);
            let inv_u = 1.0 - u;
            (
                1.0 + 0.13 * damped,
                0.35 + 0.65 * alpha_ease,
                3.5 * inv_u * inv_u * inv_u,
            )
        } else if clamped_sub_ms <= CountdownVisualMetrics::DIGIT_EXIT_START_MS {
            (1.0, 1.0, 0.0)
        } else {
            let v = ((clamped_sub_ms - CountdownVisualMetrics::DIGIT_EXIT_START_MS)
                / CountdownVisualMetrics::DIGIT_EXIT_DURATION_MS)
                .clamp(0.0, 1.0);
            let ease_in = v * v;
            (1.0 - 0.12 * ease_in, 1.0 - 0.78 * ease_in, -2.5 * ease_in)
        };

    // 4. 底部珊瑚红待命指示点连续柔和呼吸（跨拍连续不跳变）
    let phase = (clamped_total_ms % CountdownVisualMetrics::REC_DOT_BREATH_PERIOD_MS)
        / CountdownVisualMetrics::REC_DOT_BREATH_PERIOD_MS;
    let rec_dot_alpha = 0.58 + 0.42 * (0.5 + 0.5 * (phase * TAU).sin());

    CountdownFrameMotion {
        card_scale,
        pulse_expand,
        pulse_alpha,
        pulse_stroke,
        digit_scale,
        digit_alpha,
        digit_offset_y,
        rec_dot_alpha,
    }
}

#[inline]
pub fn scaled_indicator_metric(value: i32, scale: f32) -> i32 {
    let clamped = if scale.is_finite() {
        scale.clamp(0.85, 6.0)
    } else {
        1.0
    };
    ((value as f32) * clamped).round().max(1.0) as i32
}

/// 判定录制指示器是否允许调整窗口宽度（#509）：
/// - 拖拽中一律禁止调整；
/// - 收缩时：若鼠标正悬停于指示器、正在按压按钮，或收缩幅度不足 24 DIP，一律拒绝收缩防抽搐/点偏；
/// - 扩容时：允许平滑扩容以防止最右侧停止按钮被裁切。
pub const fn should_allow_recording_bar_resize(
    is_dragging: bool,
    is_pointer_hovering: bool,
    has_pressed_button: bool,
    current_logical_width: i32,
    desired_logical_width: i32,
) -> bool {
    if is_dragging || desired_logical_width == current_logical_width {
        return false;
    }
    if desired_logical_width < current_logical_width {
        if is_pointer_hovering || has_pressed_button {
            return false;
        }
        if (current_logical_width - desired_logical_width) < 24 {
            return false;
        }
    }
    true
}

/// 判定录制指示器改宽时是否允许重算水平居中平移：
/// 鼠标悬停或按压按钮期间绝对禁止水平平移窗口，确保按钮不漂移逃离光标。
pub const fn should_recenter_recording_bar_on_resize(
    is_dragging: bool,
    is_pointer_hovering: bool,
    has_pressed_button: bool,
) -> bool {
    !is_dragging && !is_pointer_hovering && !has_pressed_button
}

/// 判定录制完成态快捷浮岛是否已超时自动隐藏（悬停或按压按钮时暂缓关闭）。
pub const fn should_auto_dismiss_completed_indicator(
    elapsed_ms: u32,
    auto_dismiss_ms: u32,
    is_pointer_hovering: bool,
    has_pressed_button: bool,
) -> bool {
    if is_pointer_hovering || has_pressed_button {
        return false;
    }
    elapsed_ms > auto_dismiss_ms
}

/// 将面板矩形安全夹紧在当前所在显示器工作区之内。
pub fn clamp_panel_to_work_area(
    panel_x: i32,
    panel_y: i32,
    panel_w: i32,
    panel_h: i32,
    work_area: RectI,
) -> (i32, i32) {
    let max_x = work_area.left.max(work_area.right - panel_w.max(1));
    let max_y = work_area.top.max(work_area.bottom - panel_h.max(1));
    (
        panel_x.clamp(work_area.left, max_x),
        panel_y.clamp(work_area.top, max_y),
    )
}

/// 智能计算悬浮控制条锚点（优先贴录制区正下方 8 DIP，放不下贴正上方，仍放不下贴录制区内部顶部）。
pub fn compute_recording_bar_anchor_pos(
    target_rect: Option<RectI>,
    work_area: RectI,
    bar_phys_w: i32,
    bar_phys_h: i32,
    ui_scale: f32,
) -> (i32, i32) {
    let gap = scaled_indicator_metric(8, ui_scale);
    let (raw_x, raw_y) = if let Some(tgt) = target_rect
        && tgt.width() > 0
        && tgt.height() > 0
    {
        let x = tgt.left + (tgt.width() - bar_phys_w) / 2;
        let mut y = tgt.bottom + gap;
        if y + bar_phys_h > work_area.bottom {
            y = tgt.top - bar_phys_h - gap;
        }
        if y < work_area.top {
            y = tgt.top + gap;
        }
        (x, y)
    } else {
        (
            work_area.left + (work_area.width() - bar_phys_w) / 2,
            work_area.top + gap,
        )
    };
    clamp_panel_to_work_area(raw_x, raw_y, bar_phys_w, bar_phys_h, work_area)
}

/// 计算倒计时窗口精确物理屏幕矩形（严格按 `effectiveUiScale` 缩放并居中于录制选区）。
pub fn compute_countdown_window_rect(
    target_rect: Option<RectI>,
    monitor_rect: RectI,
    has_effect_tip: bool,
    ui_scale: f32,
) -> RectI {
    let logical_w = if has_effect_tip {
        CountdownVisualMetrics::WINDOW_WIDTH_WITH_TIP
    } else {
        CountdownVisualMetrics::WINDOW_WIDTH_COMPACT
    };
    let win_w = scaled_indicator_metric(logical_w, ui_scale);
    let win_h = scaled_indicator_metric(CountdownVisualMetrics::WINDOW_HEIGHT, ui_scale);

    let (cx, cy) = if let Some(tgt) = target_rect
        && tgt.width() > 0
        && tgt.height() > 0
    {
        (tgt.left + tgt.width() / 2, tgt.top + tgt.height() / 2)
    } else {
        (
            monitor_rect.left + monitor_rect.width() / 2,
            monitor_rect.top + monitor_rect.height() / 2,
        )
    };

    let raw_x = cx - win_w / 2;
    let raw_y = cy - win_h / 2;
    let max_x = monitor_rect.left.max(monitor_rect.right - win_w);
    let max_y = monitor_rect.top.max(monitor_rect.bottom - win_h);
    let x = raw_x.clamp(monitor_rect.left, max_x);
    let y = raw_y.clamp(monitor_rect.top, max_y);
    RectI::new(x, y, x + win_w, y + win_h)
}

/// 计算穿透录制边框外扩矩形（边框完全画在录制区外侧，绝不侵占录制区域内像素）。
#[inline]
pub fn compute_border_outer_rect(target_rect: RectI, stroke_px: i32) -> RectI {
    let bw = stroke_px.max(1);
    RectI::new(
        target_rect.left - bw,
        target_rect.top - bw,
        target_rect.right + bw,
        target_rect.bottom + bw,
    )
}

/// 控制条按钮枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum IndicatorButton {
    #[default]
    None,
    Grip,
    PinGif,
    OpenFolder,
    CopyFile,
    Close,
    SysAudio,
    Mic,
    Annotator,
    Keycast,
    SendToBack,
    Shortcuts,
    Snapshot,
    Pause,
    Stop,
    MiniToggle,
}

/// 录制控制条逻辑布局（所有坐标均以逻辑面板 `(0, 0)` 为原点）。
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingBarLayout {
    pub grip_rect: RectF,
    pub dot_center: (f32, f32),
    pub status_rect: RectF,
    pub time_rect: RectF,
    pub sep_primary_x: Option<f32>,
    pub res_rect: RectF,
    pub frame_rect: RectF,
    pub sep_action_x: Option<f32>,
    pub sys_audio_btn: RectF,
    pub mic_btn: RectF,
    pub annotator_btn: RectF,
    pub keycast_btn: RectF,
    pub send_to_back_btn: RectF,
    pub shortcuts_btn: RectF,
    pub snapshot_btn: RectF,
    pub pause_btn: RectF,
    pub stop_btn: RectF,
    pub mini_toggle_btn: RectF,
    pub pin_gif_btn: RectF,
    pub open_folder_btn: RectF,
    pub copy_file_btn: RectF,
    pub close_btn: RectF,
    pub secondary_text_rect: RectF,
    pub total_logical_width: i32,
    pub total_logical_height: i32,
    pub is_rtl: bool,
}

impl Default for RecordingBarLayout {
    fn default() -> Self {
        Self {
            grip_rect: RectF::default(),
            dot_center: (22.0, INDICATOR_HEIGHT as f32 * 0.5),
            status_rect: RectF::default(),
            time_rect: RectF::default(),
            sep_primary_x: None,
            res_rect: RectF::default(),
            frame_rect: RectF::default(),
            sep_action_x: None,
            sys_audio_btn: RectF::default(),
            mic_btn: RectF::default(),
            annotator_btn: RectF::default(),
            keycast_btn: RectF::default(),
            send_to_back_btn: RectF::default(),
            shortcuts_btn: RectF::default(),
            snapshot_btn: RectF::default(),
            pause_btn: RectF::default(),
            stop_btn: RectF::default(),
            mini_toggle_btn: RectF::default(),
            pin_gif_btn: RectF::default(),
            open_folder_btn: RectF::default(),
            copy_file_btn: RectF::default(),
            close_btn: RectF::default(),
            secondary_text_rect: RectF::default(),
            total_logical_width: 380,
            total_logical_height: INDICATOR_HEIGHT,
            is_rtl: false,
        }
    }
}

impl RecordingBarLayout {
    /// 针对阿拉伯语等 RTL 语种执行整条布局的逻辑水平镜像（按钮渲染与命中测试同源保持 1:1）。
    pub fn apply_rtl_mirror(&mut self) {
        self.is_rtl = true;
        let w = self.total_logical_width as f32;
        let mirror_rect = |r: &mut RectF| {
            if r.is_valid() {
                *r = RectF::new(w - r.right, r.top, w - r.left, r.bottom);
            }
        };
        let mirror_opt_x = |x: &mut Option<f32>| {
            if let Some(val) = *x {
                *x = Some(w - val);
            }
        };
        mirror_rect(&mut self.grip_rect);
        self.dot_center = (w - self.dot_center.0, self.dot_center.1);
        mirror_rect(&mut self.status_rect);
        mirror_rect(&mut self.time_rect);
        mirror_opt_x(&mut self.sep_primary_x);
        mirror_rect(&mut self.res_rect);
        mirror_rect(&mut self.frame_rect);
        mirror_opt_x(&mut self.sep_action_x);
        mirror_rect(&mut self.sys_audio_btn);
        mirror_rect(&mut self.mic_btn);
        mirror_rect(&mut self.annotator_btn);
        mirror_rect(&mut self.keycast_btn);
        mirror_rect(&mut self.send_to_back_btn);
        mirror_rect(&mut self.shortcuts_btn);
        mirror_rect(&mut self.snapshot_btn);
        mirror_rect(&mut self.pause_btn);
        mirror_rect(&mut self.stop_btn);
        mirror_rect(&mut self.mini_toggle_btn);
        mirror_rect(&mut self.pin_gif_btn);
        mirror_rect(&mut self.open_folder_btn);
        mirror_rect(&mut self.copy_file_btn);
        mirror_rect(&mut self.close_btn);
        mirror_rect(&mut self.secondary_text_rect);
    }

    pub fn button_rect(&self, btn: IndicatorButton) -> RectF {
        match btn {
            IndicatorButton::None => RectF::default(),
            IndicatorButton::Grip => self.grip_rect,
            IndicatorButton::PinGif => self.pin_gif_btn,
            IndicatorButton::OpenFolder => self.open_folder_btn,
            IndicatorButton::CopyFile => self.copy_file_btn,
            IndicatorButton::Close => self.close_btn,
            IndicatorButton::SysAudio => self.sys_audio_btn,
            IndicatorButton::Mic => self.mic_btn,
            IndicatorButton::Annotator => self.annotator_btn,
            IndicatorButton::Keycast => self.keycast_btn,
            IndicatorButton::SendToBack => self.send_to_back_btn,
            IndicatorButton::Shortcuts => self.shortcuts_btn,
            IndicatorButton::Snapshot => self.snapshot_btn,
            IndicatorButton::Pause => self.pause_btn,
            IndicatorButton::Stop => self.stop_btn,
            IndicatorButton::MiniToggle => self.mini_toggle_btn,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BarLayoutInput<'a> {
    pub status_w: f32,
    pub time_w: f32,
    pub res_w: f32,
    pub frame_w: f32,
    pub status_is_paused: bool,
    pub counting_down: bool,
    pub show_sys_audio: bool,
    pub show_mic: bool,
    pub show_send_to_back: bool,
    pub bg_label_w: f32,
    pub rtl: bool,
    pub _marker: &'a str,
}

/// 计算录制中/倒计时/暂停态完整自适应水平布局（含左侧 6 点抓手、音轨电平、画笔标注、按键回显与迷你折叠按钮）。
pub fn compute_recording_bar_layout(input: &BarLayoutInput<'_>) -> RecordingBarLayout {
    let h = INDICATOR_HEIGHT as f32;
    let btn_sz = BTN_SIZE as f32;
    let btn_y = (h - btn_sz) * 0.5;
    let mut out = RecordingBarLayout {
        total_logical_height: INDICATOR_HEIGHT,
        ..Default::default()
    };

    // 左侧 6 点微晶拖拽手柄 [6 .. 22]
    out.grip_rect = RectF::new(6.0, 6.0, 22.0, h - 6.0);
    // 呼吸圆点位于抓手右侧
    out.dot_center = (31.0, h * 0.5);

    let status_left = if input.status_is_paused { 27.0 } else { 44.0 };
    let status_right = (status_left + input.status_w.max(36.0) + 12.0).max(80.0);
    out.status_rect = RectF::new(status_left, 0.0, status_right, h);

    let time_left = out.status_rect.right + 6.0;
    let time_w = (input.time_w + 6.0).max(62.0);
    out.time_rect = RectF::new(time_left, 0.0, time_left + time_w, h);
    out.sep_primary_x = Some(out.time_rect.right + 5.5);

    let res_left = out.time_rect.right + 12.0;
    let min_res_w = if input.counting_down { 96.0 } else { 66.0 };
    let res_w = (input.res_w + 6.0).max(min_res_w);
    out.res_rect = RectF::new(res_left, 0.0, res_left + res_w, h);

    let mut cursor_x = out.res_rect.right;
    if !input.counting_down && input.frame_w > 0.5 {
        let frame_left = out.res_rect.right + 8.0;
        let frame_w = (input.frame_w + 6.0).max(46.0);
        out.frame_rect = RectF::new(frame_left, 0.0, frame_left + frame_w, h);
        cursor_x = out.frame_rect.right;
    } else {
        out.frame_rect = RectF::new(cursor_x, 0.0, cursor_x, h);
    }

    let mut next_x = (cursor_x + 8.0).ceil();
    if !input.counting_down && input.show_sys_audio {
        out.sys_audio_btn = RectF::new(next_x, btn_y, next_x + btn_sz, btn_y + btn_sz);
        next_x = out.sys_audio_btn.right + 5.0;
    }
    if !input.counting_down && input.show_mic {
        out.mic_btn = RectF::new(next_x, btn_y, next_x + btn_sz, btn_y + btn_sz);
        next_x = out.mic_btn.right + 5.0;
    }

    let sep_x = next_x + 2.0;
    out.sep_action_x = Some(sep_x);
    let mut action_x = (sep_x + 6.0).ceil();

    if input.counting_down {
        out.stop_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.stop_btn.right;
    } else {
        // 录制中工具组：画笔标注 + 按键回显 + [可选后台置底] + 快照 + 暂停/继续 + 停止 + 迷你折叠
        out.annotator_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.annotator_btn.right + 4.0;

        out.keycast_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.keycast_btn.right + 4.0;

        if input.show_send_to_back {
            let bg_w = (input.bg_label_w + 14.0).max(38.0);
            out.send_to_back_btn = RectF::new(action_x, btn_y, action_x + bg_w, btn_y + btn_sz);
            action_x = out.send_to_back_btn.right + 4.0;
        }

        out.shortcuts_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.shortcuts_btn.right + 4.0;

        out.snapshot_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.snapshot_btn.right + 4.0;

        out.pause_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.pause_btn.right + 4.0;

        out.stop_btn = RectF::new(action_x, btn_y, action_x + btn_sz, btn_y + btn_sz);
        action_x = out.stop_btn.right + 4.0;

        out.mini_toggle_btn = RectF::new(action_x, btn_y, action_x + 22.0, btn_y + btn_sz);
        action_x = out.mini_toggle_btn.right;
    }

    out.total_logical_width = INDICATOR_MIN_WIDTH.max((action_x + 6.0).ceil() as i32);
    if input.rtl {
        out.apply_rtl_mirror();
    }
    out
}

/// 计算迷你折叠态紧凑控制条布局（抓手 + 呼吸红点 + 计时器 + 暂停 + 停止 + 展开按钮）。
pub fn compute_mini_bar_layout(time_w: f32, counting_down: bool, rtl: bool) -> RecordingBarLayout {
    let h = INDICATOR_HEIGHT as f32;
    let btn_sz = BTN_SIZE as f32;
    let btn_y = (h - btn_sz) * 0.5;
    let mut out = RecordingBarLayout {
        total_logical_height: INDICATOR_HEIGHT,
        ..Default::default()
    };

    out.grip_rect = RectF::new(6.0, 6.0, 20.0, h - 6.0);
    out.dot_center = (28.0, h * 0.5);

    let time_left = 38.0;
    let tw = (time_w + 6.0).max(58.0);
    out.time_rect = RectF::new(time_left, 0.0, time_left + tw, h);

    let sep_x = out.time_rect.right + 4.0;
    out.sep_action_x = Some(sep_x);
    let mut x = (sep_x + 6.0).ceil();

    if !counting_down {
        out.pause_btn = RectF::new(x, btn_y, x + btn_sz, btn_y + btn_sz);
        x = out.pause_btn.right + 4.0;
    }
    out.stop_btn = RectF::new(x, btn_y, x + btn_sz, btn_y + btn_sz);
    x = out.stop_btn.right + 4.0;

    out.mini_toggle_btn = RectF::new(x, btn_y, x + 24.0, btn_y + btn_sz);
    x = out.mini_toggle_btn.right;

    out.total_logical_width = INDICATOR_MINI_WIDTH.max((x + 6.0).ceil() as i32);
    if rtl {
        out.apply_rtl_mirror();
    }
    out
}

/// 计算录制完成态快捷浮岛布局（严格对齐 `INDICATOR_COMPLETED_WIDTH=448`）。
pub fn compute_completed_bar_layout(is_gif: bool, rtl: bool) -> RecordingBarLayout {
    let h = INDICATOR_HEIGHT as f32;
    let btn_sz = BTN_SIZE as f32;
    let btn_y = (h - btn_sz) * 0.5;
    let total_w = if is_gif {
        INDICATOR_COMPLETED_WIDTH + BTN_SIZE + 5
    } else {
        INDICATOR_COMPLETED_WIDTH
    };
    let w_f = total_w as f32;

    let close_btn = RectF::new(w_f - btn_sz - 6.0, btn_y, w_f - 6.0, btn_y + btn_sz);
    let copy_file_btn = RectF::new(
        close_btn.left - btn_sz - 5.0,
        btn_y,
        close_btn.left - 5.0,
        btn_y + btn_sz,
    );
    let open_folder_btn = RectF::new(
        copy_file_btn.left - btn_sz - 5.0,
        btn_y,
        copy_file_btn.left - 5.0,
        btn_y + btn_sz,
    );
    let pin_gif_btn = if is_gif {
        RectF::new(
            open_folder_btn.left - btn_sz - 5.0,
            btn_y,
            open_folder_btn.left - 5.0,
            btn_y + btn_sz,
        )
    } else {
        RectF::default()
    };
    let sep_action_x = if is_gif {
        pin_gif_btn.left - 6.0
    } else {
        open_folder_btn.left - 6.0
    };

    let mut out = RecordingBarLayout {
        grip_rect: RectF::new(6.0, 6.0, 20.0, h - 6.0),
        dot_center: (28.0, h * 0.5),
        status_rect: RectF::new(40.0, 0.0, 96.0, h),
        time_rect: RectF::new(100.0, 0.0, 168.0, h),
        sep_primary_x: Some(173.0),
        secondary_text_rect: RectF::new(180.0, 0.0, (sep_action_x - 6.0).max(186.0), h),
        sep_action_x: Some(sep_action_x),
        pin_gif_btn,
        open_folder_btn,
        copy_file_btn,
        close_btn,
        total_logical_width: total_w,
        total_logical_height: INDICATOR_HEIGHT,
        ..Default::default()
    };
    if rtl {
        out.apply_rtl_mirror();
    }
    out
}

/// 计算后台异步保存/封装态布局。
pub fn compute_saving_bar_layout(
    status_w: f32,
    time_w: f32,
    detail_w: f32,
    rtl: bool,
) -> RecordingBarLayout {
    let h = INDICATOR_HEIGHT as f32;
    let status_left = 34.0;
    let status_r = status_left + status_w.max(48.0) + 6.0;
    let time_left = status_r + 6.0;
    let time_r = time_left + time_w.max(58.0) + 6.0;
    let sep_x = time_r + 6.0;
    let detail_left = sep_x + 8.0;
    let total_w = (268.0_f32)
        .max((detail_left + detail_w + 16.0).ceil()) as i32;

    let mut out = RecordingBarLayout {
        dot_center: (20.0, h * 0.5),
        status_rect: RectF::new(status_left, 0.0, status_r, h),
        time_rect: RectF::new(time_left, 0.0, time_r, h),
        sep_primary_x: Some(sep_x),
        secondary_text_rect: RectF::new(detail_left, 0.0, (total_w as f32 - 10.0).max(detail_left + 8.0), h),
        total_logical_width: total_w,
        total_logical_height: INDICATOR_HEIGHT,
        ..Default::default()
    };
    if rtl {
        out.apply_rtl_mirror();
    }
    out
}

/// 命中测试控制条按钮（支持释放容错边距 `slop`）。
pub fn hit_test_bar_button(
    layout: &RecordingBarLayout,
    logical_pt: (f32, f32),
    slop: f32,
) -> IndicatorButton {
    let candidates = [
        IndicatorButton::PinGif,
        IndicatorButton::OpenFolder,
        IndicatorButton::CopyFile,
        IndicatorButton::Close,
        IndicatorButton::SysAudio,
        IndicatorButton::Mic,
        IndicatorButton::Annotator,
        IndicatorButton::Keycast,
        IndicatorButton::SendToBack,
        IndicatorButton::Shortcuts,
        IndicatorButton::Snapshot,
        IndicatorButton::Pause,
        IndicatorButton::Stop,
        IndicatorButton::MiniToggle,
    ];
    let (x, y) = logical_pt;
    for btn in candidates {
        let rc = layout.button_rect(btn);
        if rc.is_valid() && x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom {
            return btn;
        }
    }
    if slop > 0.0 {
        for btn in candidates {
            let rc = layout.button_rect(btn);
            if rc.is_valid()
                && x >= rc.left - slop
                && x <= rc.right + slop
                && y >= rc.top - slop
                && y <= rc.bottom + slop
            {
                return btn;
            }
        }
    }
    IndicatorButton::None
}

/// 格式化 `HH:MM:SS` 录制计时文本。
pub fn format_duration_hms(elapsed_ms: u64) -> String {
    let total_sec = elapsed_ms / 1000;
    let hours = total_sec / 3600;
    let mins = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// 按 16 语种词典格式化累计帧计数文案（严格区分于实时帧率 fps）。
pub fn format_frame_counter_text(frames: u64, i18n: &OverlayI18n) -> String {
    let f_str = frames.to_string();
    if frames == 1 {
        i18n.tr_fmt("{0}帧", "{0} frame", &[&f_str])
    } else {
        i18n.tr_fmt("{0}帧", "{0} frames", &[&f_str])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_motion_matches_cpp_three_phase_curve() {
        let m0 = evaluate_countdown_motion(0.0, 0.0);
        assert!((m0.card_scale - 1.0).abs() < 1e-4);
        assert!(m0.pulse_alpha < 0.01);
        assert!(m0.digit_scale > 1.05);
        assert!((m0.digit_alpha - 0.35).abs() < 1e-3);

        let m_peak = evaluate_countdown_motion(120.0, 120.0);
        assert!(m_peak.card_scale > 1.01);
        assert!(m_peak.pulse_alpha > 0.05 && m_peak.pulse_alpha <= CountdownVisualMetrics::PULSE_PEAK_ALPHA);

        let m_quiet = evaluate_countdown_motion(600.0, 600.0);
        assert_eq!(m_quiet.pulse_alpha, 0.0);
        assert!((m_quiet.digit_scale - 1.0).abs() < 1e-4);
        assert!((m_quiet.digit_alpha - 1.0).abs() < 1e-4);
        assert_eq!(m_quiet.digit_offset_y, 0.0);

        let m_exit = evaluate_countdown_motion(990.0, 990.0);
        assert!(m_exit.digit_scale < 0.92);
        assert!(m_exit.digit_alpha < 0.30);
        assert!(m_exit.digit_offset_y < 0.0);
    }

    #[test]
    fn resize_and_recenter_guardrails_prevent_hover_jitter() {
        // 拖拽中禁改宽
        assert!(!should_allow_recording_bar_resize(true, false, false, 400, 460));
        // 悬停或按压期间禁止收缩
        assert!(!should_allow_recording_bar_resize(false, true, false, 400, 320));
        assert!(!should_allow_recording_bar_resize(false, false, true, 400, 320));
        // 收缩不足 24 DIP 禁止收缩
        assert!(!should_allow_recording_bar_resize(false, false, false, 400, 382));
        // 收缩 >= 24 DIP 且无悬停/按压允许收缩
        assert!(should_allow_recording_bar_resize(false, false, false, 400, 370));
        // 扩容允许，但悬停期间禁止水平平移重居中
        assert!(should_allow_recording_bar_resize(false, true, false, 380, 440));
        assert!(!should_recenter_recording_bar_on_resize(false, true, false));
        assert!(!should_recenter_recording_bar_on_resize(false, false, true));
        assert!(should_recenter_recording_bar_on_resize(false, false, false));

        // 完成态悬停暂缓自动隐藏
        assert!(!should_auto_dismiss_completed_indicator(12000, 8000, true, false));
        assert!(!should_auto_dismiss_completed_indicator(12000, 8000, false, true));
        assert!(should_auto_dismiss_completed_indicator(8001, 8000, false, false));
    }

    #[test]
    fn countdown_window_rect_scales_and_centers_with_e2e_precision() {
        let target = RectI::new(280, 200, 760, 520); // center (520, 360)
        let monitor = RectI::new(0, 0, 1920, 1080);
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let r = compute_countdown_window_rect(Some(target), monitor, true, scale);
            assert_eq!(r.width(), (360.0 * scale).round() as i32);
            assert_eq!(r.height(), (204.0 * scale).round() as i32);
            assert!((r.left + r.width() / 2 - 520).abs() <= 2);
            assert!((r.top + r.height() / 2 - 360).abs() <= 2);
        }
        let compact = compute_countdown_window_rect(Some(target), monitor, false, 1.0);
        assert_eq!(compact.width(), 220);
        assert_eq!(compact.height(), 204);
    }

    #[test]
    fn border_outer_rect_never_intrudes_into_recording_region() {
        let target = RectI::new(300, 220, 780, 540);
        let outer = compute_border_outer_rect(target, BORDER_STROKE_PX);
        assert_eq!(outer.left, target.left - BORDER_STROKE_PX);
        assert_eq!(outer.top, target.top - BORDER_STROKE_PX);
        assert_eq!(outer.right, target.right + BORDER_STROKE_PX);
        assert_eq!(outer.bottom, target.bottom + BORDER_STROKE_PX);
    }

    #[test]
    fn multi_monitor_negative_coords_clamp_and_rtl_mirror_roundtrip() {
        let neg_work = RectI::new(-1920, 0, 0, 1040);
        let (x, y) = clamp_panel_to_work_area(-2000, -30, 360, 40, neg_work);
        assert_eq!(x, -1920);
        assert_eq!(y, 0);

        let layout = compute_recording_bar_layout(&BarLayoutInput {
            status_w: 32.0,
            time_w: 62.0,
            res_w: 72.0,
            frame_w: 48.0,
            status_is_paused: false,
            counting_down: false,
            show_sys_audio: true,
            show_mic: true,
            show_send_to_back: false,
            bg_label_w: 24.0,
            rtl: true,
            _marker: "",
        });
        assert!(layout.is_rtl);
        // RTL 镜像下停止按钮移到左端，抓手移到右端
        assert!(layout.stop_btn.left < layout.grip_rect.left);
        let stop_center = (
            (layout.stop_btn.left + layout.stop_btn.right) * 0.5,
            (layout.stop_btn.top + layout.stop_btn.bottom) * 0.5,
        );
        assert_eq!(hit_test_bar_button(&layout, stop_center, 0.0), IndicatorButton::Stop);

        let done = compute_completed_bar_layout(false, false);
        assert_eq!(done.total_logical_width, INDICATOR_COMPLETED_WIDTH);
    }

    #[test]
    fn frame_counter_localizes_zh_cn_and_en_us_without_english_fallback() {
        let zh_i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);
        assert_eq!(format_frame_counter_text(1, &zh_i18n), "1帧");
        assert_eq!(format_frame_counter_text(2490, &zh_i18n), "2490帧");

        let en_i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::EnUS);
        assert_eq!(format_frame_counter_text(1, &en_i18n), "1 frame");
        assert_eq!(format_frame_counter_text(2490, &en_i18n), "2490 frames");
    }
}
