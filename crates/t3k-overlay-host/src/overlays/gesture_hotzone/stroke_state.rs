//! 高优先级手势渲染线程的 MMCSS 守卫与笔划/独立 OSD/全屏录制横幅状态机 (`stroke_state.rs`)。
//!
//! 从 `engine_dcomp.rs` 拆分以保持单文件严守 `<= 2200` 行红线与高内聚职责分离：
//! - `ScopedMmcss`：活跃绘制/淡出期挂载 Windows MMCSS (`DisplayPostProcessing` / `Games`) 与 1ms 定时器，闲置立即释放；
//! - `RenderStrokeState`：统一管理常规手势绘制/淡出、独立居中实时 OSD (`ShowStandaloneToast`) 与
//!   全屏手势录制顶部常驻引导横幅 (`SetScreenRecordBanner` / `FinishScreenRecordBanner` / `ClearTrailForScreenRecord`) 状态转移；
//! - `append_dedup_points`：热路径轨迹点去重与 4096 点上限钳制。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::Instant;

use t3k_gesture::{
    DEFAULT_TRAIL_FADE_HOLD_MS, DEFAULT_TRAIL_FADE_OUT_MS, SPEECHLESS_FADE_HOLD_MS,
    SPEECHLESS_FADE_OUT_MS, TrackPoint, is_gesture_speechless_marker,
};
use windows::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{PCWSTR, s};

use crate::overlays::gesture_hotzone::trail_render::{
    GestureTrailVisualStyle, RECORD_CAPTURED_TOAST_HOLD_MS, STANDALONE_TOAST_FADE_OUT_MS,
    StandaloneToastIcon, clamp_standalone_toast_fade_ms, clamp_standalone_toast_hold_ms,
};

pub(super) const MAX_TRAIL_POINTS: usize = 4096;

pub(super) fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 动态挂载 Windows MMCSS 实时图形调度服务 (`avrt.dll`)，闲置态 0 占用。
pub(super) struct ScopedMmcss {
    avrt_mod: HMODULE,
    set_fn: Option<unsafe extern "system" fn(*const u16, *mut u32) -> HANDLE>,
    revert_fn: Option<unsafe extern "system" fn(HANDLE) -> i32>,
    set_prio_fn: Option<unsafe extern "system" fn(HANDLE, i32) -> i32>,
    winmm_mod: HMODULE,
    time_begin_fn: Option<unsafe extern "system" fn(u32) -> u32>,
    time_end_fn: Option<unsafe extern "system" fn(u32) -> u32>,
    active_task: HANDLE,
    timer_period_active: bool,
}

impl ScopedMmcss {
    pub(super) fn new() -> Self {
        unsafe {
            let avrt_name = to_wide_null("avrt.dll");
            let avrt_mod = LoadLibraryW(PCWSTR(avrt_name.as_ptr())).unwrap_or_default();
            let (set_fn, revert_fn, set_prio_fn) =
                if !avrt_mod.is_invalid() && !avrt_mod.0.is_null() {
                    (
                        GetProcAddress(avrt_mod, s!("AvSetMmThreadCharacteristicsW")).map(|f| {
                            std::mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn(*const u16, *mut u32) -> HANDLE,
                            >(f)
                        }),
                        GetProcAddress(avrt_mod, s!("AvRevertMmThreadCharacteristics")).map(|f| {
                            std::mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn(HANDLE) -> i32,
                            >(f)
                        }),
                        GetProcAddress(avrt_mod, s!("AvSetMmThreadPriority")).map(|f| {
                            std::mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn(HANDLE, i32) -> i32,
                            >(f)
                        }),
                    )
                } else {
                    (None, None, None)
                };

            let winmm_name = to_wide_null("winmm.dll");
            let winmm_mod = LoadLibraryW(PCWSTR(winmm_name.as_ptr())).unwrap_or_default();
            let (time_begin_fn, time_end_fn) =
                if !winmm_mod.is_invalid() && !winmm_mod.0.is_null() {
                    (
                        GetProcAddress(winmm_mod, s!("timeBeginPeriod")).map(|f| {
                            std::mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn(u32) -> u32,
                            >(f)
                        }),
                        GetProcAddress(winmm_mod, s!("timeEndPeriod")).map(|f| {
                            std::mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn(u32) -> u32,
                            >(f)
                        }),
                    )
                } else {
                    (None, None)
                };

            Self {
                avrt_mod,
                set_fn,
                revert_fn,
                set_prio_fn,
                winmm_mod,
                time_begin_fn,
                time_end_fn,
                active_task: HANDLE::default(),
                timer_period_active: false,
            }
        }
    }

    pub(super) fn enter(&mut self) {
        if !self.timer_period_active
            && let Some(begin_fn) = self.time_begin_fn
            && unsafe { begin_fn(1) } == 0
        {
            self.timer_period_active = true;
        }
        if !self.active_task.is_invalid() && !self.active_task.0.is_null() {
            return;
        }
        let Some(set_fn) = self.set_fn else {
            return;
        };
        let mut idx = 0u32;
        let primary = to_wide_null("DisplayPostProcessing");
        let mut h = unsafe { set_fn(primary.as_ptr(), &mut idx) };
        if h.is_invalid() || h.0.is_null() {
            idx = 0;
            let fallback = to_wide_null("Games");
            h = unsafe { set_fn(fallback.as_ptr(), &mut idx) };
        }
        if !h.is_invalid() && !h.0.is_null() {
            self.active_task = h;
            if let Some(prio_fn) = self.set_prio_fn {
                // AVRT_PRIORITY_HIGH = 1
                unsafe {
                    let _ = prio_fn(h, 1);
                }
            }
        }
    }

    pub(super) fn leave(&mut self) {
        if !self.active_task.is_invalid() && !self.active_task.0.is_null() {
            if let Some(revert_fn) = self.revert_fn {
                unsafe {
                    let _ = revert_fn(self.active_task);
                }
            }
            self.active_task = HANDLE::default();
        }
        if self.timer_period_active {
            if let Some(end_fn) = self.time_end_fn {
                unsafe {
                    let _ = end_fn(1);
                }
            }
            self.timer_period_active = false;
        }
    }
}

impl Drop for ScopedMmcss {
    fn drop(&mut self) {
        self.leave();
        unsafe {
            if !self.avrt_mod.is_invalid() && !self.avrt_mod.0.is_null() {
                let _ = FreeLibrary(self.avrt_mod);
            }
            if !self.winmm_mod.is_invalid() && !self.winmm_mod.0.is_null() {
                let _ = FreeLibrary(self.winmm_mod);
            }
        }
    }
}

/// 关闭渐隐动画时，瞬时无轨迹手势（摇杆/按住滚轮/边缘点击等）的纯硬切确认停留时长（ms，0 淡出拖尾）。
pub(super) const INSTANT_HINT_NO_FADE_HOLD_MS: u32 = 350;

/// 手势 `End` 渲染决策：区分隐藏、标准高光成功脉冲+平滑淡出、与关闭渐隐时的瞬时手势纯硬切停留（选项 B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndPresentationPlan {
    Hide,
    FadeWithPulse,
    InstantNoFadeHold,
}

/// 纯策略：统一裁决 `TrailEnd` 的呈现策略，让普通画线手势与摇杆/滚轮/边缘手势在开关矩阵下 100% 一致且清晰可见。
#[inline]
pub(super) const fn resolve_end_presentation_plan(
    fade_enabled: bool,
    is_excessive: bool,
    has_visual: bool,
    has_points: bool,
    show_action_hint: bool,
    has_action_toast: bool,
) -> EndPresentationPlan {
    if !has_visual {
        return EndPresentationPlan::Hide;
    }
    if fade_enabled || is_excessive {
        return EndPresentationPlan::FadeWithPulse;
    }
    // 关闭渐隐动画：有轨迹绘制过程的手势在画线期已见过提示 -> 松手 0ms 瞬消；
    // 无轨迹瞬时手势（摇杆/滚轮/边缘点击）没有绘制过程 -> 仅当用户开启 showActionHint 时保留 350ms 纯硬切短停留（0 淡出动画）。
    if !has_points && show_action_hint && has_action_toast {
        EndPresentationPlan::InstantNoFadeHold
    } else {
        EndPresentationPlan::Hide
    }
}

/// 渲染线程持有的笔划、独立居中实时 OSD 与全屏手势录制顶部横幅完整状态。
pub(super) struct RenderStrokeState {
    pub(super) style: GestureTrailVisualStyle,
    /// 仅记录已接纳过的最高 P1 笔划代际（严禁由 P3 本地 OSD / 录制横幅自增污染，避免吞掉后续全部 P1 手势轨迹）。
    pub(super) active_epoch: u64,
    /// 当前正在绘制中的 P1 笔划代际（用于 `Points` 与无锁 SHM 环精确匹配；非绘制态恒为 0）。
    pub(super) drawing_epoch: u64,
    /// 已终结 / 已取消 / 已被新独立 OSD 取代的最高 P1 笔划代际（上限恒不超过 `active_epoch` 或显式收到的 P1 `epoch`）。
    pub(super) ended_epoch: u64,
    pub(super) is_drawing: bool,
    pub(super) is_fading: bool,
    pub(super) fade_clock_started: bool,
    pub(super) fade_start: Instant,
    pub(super) post_pulse_baked: bool,
    pub(super) fade_alpha: f32,
    pub(super) pulse_intensity: f32,
    pub(super) live_stroke_surface: bool,
    pub(super) points: Vec<TrackPoint>,
    pub(super) hud_label: String,
    pub(super) is_recognized: bool,
    pub(super) cancelled: bool,
    pub(super) excessive: bool,
    pub(super) standalone_toast_mode: bool,
    pub(super) instant_no_fade_hold: bool,
    pub(super) standalone_toast_icon: StandaloneToastIcon,
    pub(super) standalone_toast_hold_ms: u32,
    pub(super) standalone_toast_fade_out_ms: u32,
    pub(super) screen_record_banner_active: bool,
    pub(super) screen_record_banner_presented: bool,
    pub(super) screen_record_banner_text: String,
    pub(super) last_point_ms: u64,
    pub(super) dirty: bool,
    pub(super) need_raise_zorder: bool,
    pub(super) layered_fallback_hwnd: usize,
}

impl Default for RenderStrokeState {
    fn default() -> Self {
        Self {
            style: GestureTrailVisualStyle::default(),
            active_epoch: 0,
            drawing_epoch: 0,
            ended_epoch: 0,
            is_drawing: false,
            is_fading: false,
            fade_clock_started: false,
            fade_start: Instant::now(),
            post_pulse_baked: false,
            fade_alpha: 1.0,
            pulse_intensity: 0.0,
            live_stroke_surface: false,
            points: Vec::with_capacity(256),
            hud_label: String::new(),
            is_recognized: false,
            cancelled: false,
            excessive: false,
            standalone_toast_mode: false,
            instant_no_fade_hold: false,
            standalone_toast_icon: StandaloneToastIcon::None,
            standalone_toast_hold_ms: 750,
            standalone_toast_fade_out_ms: STANDALONE_TOAST_FADE_OUT_MS,
            screen_record_banner_active: false,
            screen_record_banner_presented: false,
            screen_record_banner_text: String::new(),
            last_point_ms: 0,
            dirty: false,
            need_raise_zorder: false,
            layered_fallback_hwnd: 0,
        }
    }
}

impl RenderStrokeState {
    /// 领域契约：判定来自 P1 的 `Begin(epoch)` 是否应被接纳。
    /// `epoch == 0` 表示无代际合成指令；非零代际须单调不倒退且严格大于已终结代际。
    #[inline]
    pub(super) fn should_accept_begin(&self, epoch: u64) -> bool {
        epoch == 0
            || ((self.active_epoch == 0 || epoch >= self.active_epoch) && epoch > self.ended_epoch)
    }

    /// 领域契约：判定来自 P1 的 `Points(epoch)` 是否应被接纳（必须处于活跃绘制态且匹配当前绘制代际）。
    #[inline]
    pub(super) fn should_accept_points(&self, epoch: u64) -> bool {
        if !self.is_drawing {
            return false;
        }
        epoch == 0
            || ((self.drawing_epoch == 0 || epoch == self.drawing_epoch)
                && epoch > self.ended_epoch)
    }

    /// 领域契约：判定来自 P1 的 `End(epoch)` 是否应被接纳（迟到或已被独立 OSD 取代的旧笔划不得覆盖当前 OSD）。
    #[inline]
    pub(super) fn should_accept_end(&self, epoch: u64) -> bool {
        epoch == 0
            || ((self.active_epoch == 0 || epoch >= self.active_epoch) && epoch > self.ended_epoch)
    }

    /// 领域契约：判定来自 P1 的 `Cancel(epoch)` 是否应被接纳（已被 `StandaloneToast` 抢先接管同笔代际时不误杀 OSD）。
    #[inline]
    pub(super) fn should_accept_cancel(&self, epoch: u64) -> bool {
        epoch == 0 || (epoch >= self.active_epoch && epoch > self.ended_epoch)
    }

    /// 将当前已见 P1 笔划代际封口至 `ended_epoch` 并清空 `drawing_epoch`，绝不虚增 `active_epoch` 污染 P1 命名空间。
    #[inline]
    fn seal_current_stroke_epoch(&mut self) {
        if self.active_epoch != 0 {
            self.ended_epoch = self.ended_epoch.max(self.active_epoch);
        }
        self.drawing_epoch = 0;
    }

    pub(super) fn apply_standalone_toast(
        &mut self,
        text: &str,
        icon: StandaloneToastIcon,
        hold_ms: u32,
        fade_out_ms: u32,
    ) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.seal_current_stroke_epoch();
        self.is_drawing = false;
        self.screen_record_banner_active = false;
        self.screen_record_banner_presented = false;
        self.screen_record_banner_text.clear();
        self.points.clear();
        self.live_stroke_surface = false;
        self.hud_label = trimmed.to_string();
        self.excessive = is_gesture_speechless_marker(trimmed);
        self.is_recognized = true;
        self.cancelled = false;
        self.standalone_toast_mode = true;
        self.instant_no_fade_hold = false;
        self.standalone_toast_icon = icon;
        self.standalone_toast_hold_ms = clamp_standalone_toast_hold_ms(hold_ms);
        self.standalone_toast_fade_out_ms = clamp_standalone_toast_fade_ms(fade_out_ms);
        self.is_fading = true;
        self.fade_clock_started = false;
        self.post_pulse_baked = false;
        self.fade_alpha = 1.0;
        self.pulse_intensity = 0.0;
        self.dirty = true;
        self.need_raise_zorder = true;
        true
    }

    /// 返回 `true` 表示开启/更新横幅，返回 `false` 表示空文本关闭并请求隐藏。
    pub(super) fn apply_set_screen_record_banner(&mut self, banner_text: &str) -> bool {
        let trimmed = banner_text.trim();
        if trimmed.is_empty() {
            self.screen_record_banner_active = false;
            self.screen_record_banner_presented = false;
            self.screen_record_banner_text.clear();
            return false;
        }
        self.seal_current_stroke_epoch();
        self.is_drawing = false;
        self.is_fading = false;
        self.fade_clock_started = false;
        self.post_pulse_baked = false;
        self.standalone_toast_mode = false;
        self.instant_no_fade_hold = false;
        self.standalone_toast_icon = StandaloneToastIcon::None;
        self.excessive = false;
        self.cancelled = false;
        self.is_recognized = true;
        self.fade_alpha = 1.0;
        self.pulse_intensity = 0.0;
        self.live_stroke_surface = false;
        self.points.clear();
        self.hud_label.clear();
        self.screen_record_banner_text = trimmed.to_string();
        self.screen_record_banner_presented = false;
        self.screen_record_banner_active = true;
        self.dirty = true;
        self.need_raise_zorder = true;
        true
    }

    /// 退出全屏录制横幅：返回 `true` 表示继续淡出/弹捕获结果 OSD，返回 `false` 表示直接隐藏清屏。
    pub(super) fn apply_finish_screen_record_banner(&mut self, captured_label: &str) -> bool {
        self.screen_record_banner_active = false;
        self.screen_record_banner_presented = false;
        self.screen_record_banner_text.clear();
        let trimmed = captured_label.trim();
        if trimmed.is_empty() {
            return false;
        }
        let has_points = !self.points.is_empty();
        if has_points
            && self.style.fade_enabled
            && self.style.show_trail
            && self.style.show_action_hint
        {
            self.seal_current_stroke_epoch();
            self.is_drawing = false;
            self.standalone_toast_mode = false;
            self.standalone_toast_icon = StandaloneToastIcon::None;
            self.excessive = false;
            self.cancelled = false;
            self.is_recognized = true;
            self.hud_label = trimmed.to_string();
            self.is_fading = true;
            self.fade_clock_started = false;
            self.post_pulse_baked = false;
            self.fade_alpha = 1.0;
            self.pulse_intensity = 1.0;
            self.dirty = true;
            return true;
        }
        self.apply_standalone_toast(
            trimmed,
            StandaloneToastIcon::RecordCaptured,
            RECORD_CAPTURED_TOAST_HOLD_MS,
            STANDALONE_TOAST_FADE_OUT_MS,
        )
    }

    /// 录制态仅清空轨迹线并保留顶部常驻横幅：返回 `true` 表示保留横幅并重绘，返回 `false` 表示横幅未激活应隐藏。
    pub(super) fn apply_clear_trail_for_screen_record(&mut self) -> bool {
        if !self.screen_record_banner_active {
            return false;
        }
        self.seal_current_stroke_epoch();
        self.is_drawing = false;
        self.is_fading = false;
        self.fade_clock_started = false;
        self.post_pulse_baked = false;
        self.fade_alpha = 1.0;
        self.pulse_intensity = 0.0;
        self.live_stroke_surface = false;
        self.points.clear();
        self.hud_label.clear();
        self.is_recognized = true;
        self.cancelled = false;
        self.excessive = false;
        self.screen_record_banner_presented = false;
        self.dirty = true;
        true
    }

    #[inline]
    pub(super) fn is_banner_mode(&self) -> bool {
        !self.standalone_toast_mode && self.screen_record_banner_active
    }

    #[inline]
    pub(super) fn is_banner_static_idle(&self) -> bool {
        self.screen_record_banner_active
            && self.screen_record_banner_presented
            && !self.is_drawing
            && !self.is_fading
            && !self.dirty
            && self.points.is_empty()
            && !self.live_stroke_surface
    }

    #[inline]
    pub(super) fn effective_toast_text(&self) -> &str {
        if self.is_banner_mode() && self.hud_label.trim().is_empty() {
            self.screen_record_banner_text.as_str()
        } else {
            self.hud_label.as_str()
        }
    }

    #[inline]
    pub(super) fn effective_fade_durations(&self) -> (u32, u32) {
        if self.standalone_toast_mode {
            (
                self.standalone_toast_hold_ms,
                self.standalone_toast_fade_out_ms,
            )
        } else if self.instant_no_fade_hold {
            (INSTANT_HINT_NO_FADE_HOLD_MS, 0)
        } else if self.excessive {
            (SPEECHLESS_FADE_HOLD_MS, SPEECHLESS_FADE_OUT_MS)
        } else {
            (DEFAULT_TRAIL_FADE_HOLD_MS, DEFAULT_TRAIL_FADE_OUT_MS)
        }
    }
}

pub(super) fn append_dedup_points(dst: &mut Vec<TrackPoint>, src: &[TrackPoint]) -> bool {
    let mut changed = false;
    for &p in src {
        if let Some(&last) = dst.last() {
            let dx = (p.x - last.x) as f32;
            let dy = (p.y - last.y) as f32;
            let min_d = if dst.len() > 120 { 2.5 } else { 1.0 };
            if dx * dx + dy * dy < min_d * min_d {
                continue;
            }
        }
        if dst.len() < MAX_TRAIL_POINTS {
            dst.push(p);
        } else if let Some(last) = dst.last_mut() {
            *last = p;
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use t3k_gesture::ScreenRect;
    use t3k_graphics::{PointF, SurfaceMaterial, ThemePalette};
    use t3k_i18n::UiLanguage;

    use crate::overlay_i18n::OverlayI18n;
    use crate::overlays::gesture_hotzone::trail_render::{
        compute_banner_card_metrics, compute_screen_record_banner_center,
        draw_screen_record_banner_v1725, draw_standalone_toast_v1725,
    };
    use crate::render::d2d::SharedGraphics;

    use super::*;

    #[test]
    fn standalone_toast_and_screen_record_banner_state_machine_transitions() {
        let mut st = RenderStrokeState::default();

        // 1. 独立 OSD：钳制时长、无轨迹、进入淡出且无脉冲
        assert!(st.apply_standalone_toast(
            "亮度 75%",
            StandaloneToastIcon::Brightness,
            50, // 低于 150ms 下限应钳制到 150ms
            0,  // 0 回退 160ms
        ));
        assert!(st.standalone_toast_mode);
        assert_eq!(st.standalone_toast_icon, StandaloneToastIcon::Brightness);
        assert_eq!(st.effective_fade_durations(), (150, 160));
        assert!(st.is_fading && st.pulse_intensity == 0.0);
        assert_eq!(st.effective_toast_text(), "亮度 75%");

        // 2. 开启全屏手势录制顶部常驻横幅：清除独立 OSD，进入横幅态
        assert!(st.apply_set_screen_record_banner("正在录制手势，按 Esc 取消"));
        assert!(st.is_banner_mode());
        assert!(!st.standalone_toast_mode);
        assert!(!st.is_fading);
        assert_eq!(st.effective_toast_text(), "正在录制手势，按 Esc 取消");
        assert!(!st.is_banner_static_idle());
        st.dirty = false;
        st.screen_record_banner_presented = true;
        assert!(st.is_banner_static_idle());

        // 3. 录制期间产生轨迹点后执行 ClearTrailForScreenRecord：仅清轨迹，保留顶部横幅常驻
        st.points.push(TrackPoint::new(300, 300));
        st.points.push(TrackPoint::new(420, 300));
        st.hud_label = "R".to_string();
        assert_eq!(st.effective_toast_text(), "R");
        assert!(st.apply_clear_trail_for_screen_record());
        assert!(st.points.is_empty());
        assert!(st.screen_record_banner_active);
        assert_eq!(st.effective_toast_text(), "正在录制手势，按 Esc 取消");

        // 4. FinishScreenRecordBanner（无轨迹点但有捕获标签）：平滑切换为 480ms 独立 OSD
        assert!(st.apply_finish_screen_record_banner("已录制: R-D"));
        assert!(!st.screen_record_banner_active);
        assert!(st.standalone_toast_mode);
        assert_eq!(st.standalone_toast_icon, StandaloneToastIcon::RecordCaptured);
        assert_eq!(
            st.effective_fade_durations(),
            (RECORD_CAPTURED_TOAST_HOLD_MS, 160)
        );
        assert_eq!(st.effective_toast_text(), "已录制: R-D");

        // 5. 空文本 SetScreenRecordBanner / FinishScreenRecordBanner 返回 false（触发隐藏）
        assert!(!st.apply_set_screen_record_banner("   "));
        assert!(!st.apply_finish_screen_record_banner(""));
    }

    #[test]
    fn screen_record_banner_and_standalone_toast_offscreen_d2d_and_geometry_check() {
        // 1. 顶部横幅居中几何（兼容负坐标副屏与 200% DPI）
        let neg_work = ScreenRect::new(-2560, 0, 0, 1400);
        let center = compute_screen_record_banner_center(neg_work, 2.0);
        assert_eq!(center, TrackPoint::new(-1280, 88));

        let (bw, bh, cr) = compute_banner_card_metrics(240.0, 20.0, 1.5, 900.0);
        assert!(bw >= 220.0 * 1.5 && bh >= 44.0 * 1.5);
        assert!((cr - bh * 0.5).abs() < 1e-3);

        // 2. 真实 D2D 离屏渲染验证（顶部录制横幅 + 带图标独立 OSD + RTL 阿拉伯语）
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = OverlayI18n::with_dirs(None, None, UiLanguage::ZhCN);
        let i18n_ar = OverlayI18n::with_dirs(None, None, UiLanguage::ArSA);
        let pal_dark =
            ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue");
        let pal_light = ThemePalette::resolve_for_state(
            false,
            false,
            SurfaceMaterial::PurePorcelain,
            "emerald",
        );

        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 760, 240, |rt| {
            draw_screen_record_banner_v1725(
                &gfx,
                rt,
                PointF::new(380.0, 48.0),
                720.0,
                "按住鼠标绘制新自定义手势，Esc 取消",
                1.0,
                (0.23, 0.51, 0.96),
                &pal_dark,
                1.0,
                &i18n_zh,
            );
            draw_standalone_toast_v1725(
                &gfx,
                rt,
                PointF::new(220.0, 160.0),
                360.0,
                "亮度 80%",
                StandaloneToastIcon::Brightness,
                1.0,
                (0.23, 0.51, 0.96),
                &pal_light,
                1.0,
                &i18n_zh,
            );
            draw_standalone_toast_v1725(
                &gfx,
                rt,
                PointF::new(560.0, 160.0),
                320.0,
                "已静音",
                StandaloneToastIcon::VolumeMuted,
                1.0,
                (0.23, 0.51, 0.96),
                &pal_dark,
                1.0,
                &i18n_ar,
            );
        })
        .expect("offscreen standalone OSD + banner render");
        assert_eq!((img.width(), img.height()), (760, 240));
        assert!(img.as_bytes().iter().any(|&b| b != 0));
    }

    #[test]
    fn standalone_toast_osd_always_anchors_at_bottom_center_like_v1725() {
        use t3k_gesture::{GestureHudPosition, compute_gesture_hud_center};
        use crate::overlays::gesture_hotzone::trail_render::resolve_standalone_toast_hud_position;

        let work = ScreenRect::new(0, 0, 1920, 1040);
        let cursor_on_left_edge = TrackPoint::new(4, 200);
        for user_pos in [
            GestureHudPosition::Bottom,
            GestureHudPosition::Center,
            GestureHudPosition::Cursor,
        ] {
            let eff = resolve_standalone_toast_hud_position(user_pos);
            assert_eq!(eff, GestureHudPosition::Bottom);
            let pt = compute_gesture_hud_center(eff, work, cursor_on_left_edge, 260, 72, 1.0);
            // 水平居中且位于屏幕下方 82% 位置（绝不挡屏幕正中央 520px，也不跟左边缘光标贴边）
            assert_eq!(pt.x, 960);
            assert!(
                pt.y >= 800 && pt.y <= 920,
                "standalone OSD must sit near bottom center (expected ~852, got {})",
                pt.y
            );
        }
    }

    #[test]
    fn standalone_toast_and_screen_record_banner_never_poison_p1_stroke_epoch() {
        let mut st = RenderStrokeState::default();

        // 1. 启动后尚未划过任何手势，先滚轮调音量/亮度 25 次，绝不能污染 P1 代际导致首笔 epoch=1 被吞
        for i in 0..25 {
            assert!(st.apply_standalone_toast(
                &format!("音量 {}%", 50 + i),
                StandaloneToastIcon::Volume,
                750,
                160,
            ));
        }
        assert_eq!(st.active_epoch, 0);
        assert_eq!(st.ended_epoch, 0);
        assert_eq!(st.drawing_epoch, 0);
        assert!(st.should_accept_begin(1));

        // 2. 正常完成第 68 笔手势后，连续调亮度/音量 30 次，第 69/70 笔手势必须 100% 正常接纳绘制
        st.active_epoch = 68;
        st.ended_epoch = 68;
        for i in 0..30 {
            assert!(st.apply_standalone_toast(
                &format!("亮度 {}%", 40 + i),
                StandaloneToastIcon::Brightness,
                750,
                160,
            ));
        }
        assert_eq!(st.active_epoch, 68);
        assert_eq!(st.ended_epoch, 68);
        assert!(st.should_accept_begin(69));
        assert!(st.should_accept_begin(70));

        // 3. 乱序竞态防回退：Begin(70) 正在绘制时动作线程抢先送达 StandaloneToast("已静音")，
        //    随后迟到的 Points(70) / End(70) / Cancel(70) 必须被忽略不误杀 OSD，而下一笔 Begin(71) 必须接纳
        st.active_epoch = 70;
        st.drawing_epoch = 70;
        st.is_drawing = true;
        assert!(st.apply_standalone_toast(
            "已静音",
            StandaloneToastIcon::VolumeMuted,
            750,
            160,
        ));
        assert_eq!(st.active_epoch, 70);
        assert_eq!(st.ended_epoch, 70);
        assert_eq!(st.drawing_epoch, 0);
        assert!(!st.should_accept_points(70));
        assert!(!st.should_accept_end(70));
        assert!(!st.should_accept_cancel(70));
        assert!(st.should_accept_begin(71));

        // 4. 全屏手势录制横幅与清轨也不得虚增 P1 代际
        assert!(st.apply_set_screen_record_banner("正在录制手势"));
        assert_eq!(st.active_epoch, 70);
        assert!(st.should_accept_begin(71));
        st.active_epoch = 71;
        st.drawing_epoch = 71;
        st.is_drawing = true;
        assert!(st.apply_clear_trail_for_screen_record());
        assert_eq!(st.active_epoch, 71);
        assert_eq!(st.ended_epoch, 71);
        assert_eq!(st.drawing_epoch, 0);
        assert!(st.should_accept_begin(72));
    }

    #[test]
    fn unified_gesture_end_plan_honors_fade_switch_and_instant_rocker_visibility() {
        // 1. 开启渐隐：有轨迹/无轨迹摇杆均走统一高光成功脉冲 + 平滑淡出
        assert_eq!(
            resolve_end_presentation_plan(true, false, true, true, true, true),
            EndPresentationPlan::FadeWithPulse
        );
        assert_eq!(
            resolve_end_presentation_plan(true, false, true, false, true, true),
            EndPresentationPlan::FadeWithPulse
        );
        // 2. 关闭渐隐：有轨迹画线手势（绘制期已显示）松手 0ms 瞬消；无轨迹摇杆保留 350ms 硬切停留 (fade_ms=0)
        assert_eq!(
            resolve_end_presentation_plan(false, false, true, true, true, true),
            EndPresentationPlan::Hide
        );
        assert_eq!(
            resolve_end_presentation_plan(false, false, true, false, true, true),
            EndPresentationPlan::InstantNoFadeHold
        );
        // 3. 关闭显示描述文字：摇杆无视觉内容，直接 Hide（0 弹窗）
        assert_eq!(
            resolve_end_presentation_plan(false, false, false, false, false, false),
            EndPresentationPlan::Hide
        );
        let mut st = RenderStrokeState {
            instant_no_fade_hold: true,
            ..Default::default()
        };
        assert_eq!(st.effective_fade_durations(), (INSTANT_HINT_NO_FADE_HOLD_MS, 0));
        st.instant_no_fade_hold = false;
        assert_eq!(
            st.effective_fade_durations(),
            (DEFAULT_TRAIL_FADE_HOLD_MS, DEFAULT_TRAIL_FADE_OUT_MS)
        );
    }
}
