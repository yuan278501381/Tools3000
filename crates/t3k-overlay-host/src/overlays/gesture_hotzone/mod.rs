//! 多屏手势轨迹实时窗 & 8 触发角微光指示器 (`overlays/gesture_hotzone/mod.rs`)。
//!
//! 严格落实 FocusAssistAvoidance 与多屏混合 DPI 契约：
//! - 彻底消除硬编码 `1920x1080` 与 `dpi_scale = 1.0`，统一调用 `enumerate_monitor_topology` 与
//!   `shared_ui::overlay_effective_scale_for_point` 解析真实多屏负坐标拓扑与每屏 DPI；
//! - `Tools3000_GestureTrailOverlay` 始终基于 `compute_local_trail_bounds` 计算局部最小包围盒，
//!   绝对禁止创建全屏窗口（全屏退让 1px + `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT`）；
//! - `Tools3000_HotZoneIndicator` 严格守住 `<= 24px` 指示条厚度、0 抢焦与 0 鼠标/滚轮拦截。

mod dcomp_compositor;
pub mod engine_dcomp;
pub mod hotzone_render;
pub mod pacer;
mod stroke_state;
pub mod trail_render;

#[allow(unused_imports)]
pub use engine_dcomp::{
    CLASS_GESTURE_DCOMP_OVERLAY, GestureRenderCmd, GestureRenderEngine, consume_low_memory_epoch,
    consume_trim_memory_epoch, current_low_memory_epoch, current_trim_memory_epoch,
    ensure_memory_governance_observers_installed,
};
#[allow(unused_imports)]
pub use trail_render::{
    DEFAULT_STANDALONE_TOAST_HOLD_MS, GestureTrailRenderParams, GestureTrailVisualStyle,
    HUD_BOTTOM_RESERVE_DIP, RECORD_CAPTURED_TOAST_HOLD_MS, SCREEN_RECORD_BANNER_FONT_SIZE_DIP,
    STANDALONE_TOAST_FADE_OUT_MS, StandaloneToastIcon, clamp_standalone_toast_fade_ms,
    clamp_standalone_toast_hold_ms, compute_banner_card_metrics, compute_hud_capsule_rect,
    compute_screen_record_banner_center, compute_standalone_toast_box_metrics,
    draw_screen_record_banner_v1725, draw_standalone_toast_v1725, parse_gesture_direction_icons,
    resolve_standalone_toast_hud_position,
    render_gesture_trail_scene_d2d,
};

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_gesture::{
    HotCornerState, HotZone, HotZoneGeometryParams, LocalTrailBounds, MonitorRectInfo,
    ScreenRect as GestureScreenRect, TrackPoint, compute_fullscreen_avoidance_span,
    compute_local_trail_bounds, compute_stepped_trail_surface_bounds,
};
use t3k_graphics::RectI;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, HTTRANSPARENT, IDC_ARROW, KillTimer, MA_NOACTIVATE, SC_CONTEXTHELP, SC_KEYMENU,
    SW_HIDE, SetTimer, ShowWindow, WM_CLOSE, WM_HELP, WM_MOUSEACTIVATE, WM_NCHITTEST,
    WM_SYSCOMMAND, WM_TIMER,
};

use crate::capture::live_window::screen_grab::enumerate_monitor_topology;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, now_epoch_ms, present_layered_d2d_window,
    query_virtual_screen_full_rect,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::overlay_effective_scale_for_point;

#[allow(unused_imports)]
pub use hotzone_render::{
    HotZoneRenderParams, MAX_HOTZONE_CORNER_SIZE_PX, MAX_HOTZONE_INDICATOR_THICKNESS_PX,
    compute_clamped_zone_indicator_rect, localized_hotzone_name, render_hotzone_scene_d2d,
};

pub const CLASS_GESTURE_TRAIL: &str = "Tools3000_GestureTrailOverlay";
pub const CLASS_HOT_ZONE_INDICATOR: &str = "Tools3000_HotZoneIndicator";
/// 热区触发脉冲高亮持续时长（毫秒，1:1 对齐 `HotZoneIndicatorOverlay.cpp:17`）。
pub const HOTZONE_PULSE_DURATION_MS: u64 = 150;
/// 热区指示条优雅淡出时长（毫秒，离开触发角/边时走硬件透明平滑收尾）。
pub const HOTZONE_FADE_OUT_MS: u64 = 140;
const HOTZONE_DEFAULT_ALPHA: u8 = 245;
const HOTZONE_PULSE_TIMER_ID: usize = 1;

#[inline]
fn to_gesture_rect(r: RectI) -> GestureScreenRect {
    GestureScreenRect::new(r.left, r.top, r.right, r.bottom)
}

/// 查询真实多屏虚拟桌面全矩形与全部物理显示器列表（原生兼容负坐标与混合 DPI）。
fn query_real_virtual_topology() -> (GestureScreenRect, Vec<GestureScreenRect>, Vec<f32>) {
    let fallback = query_virtual_screen_full_rect();
    let topo = enumerate_monitor_topology(fallback);
    let mut union_l = i32::MAX;
    let mut union_t = i32::MAX;
    let mut union_r = i32::MIN;
    let mut union_b = i32::MIN;
    let mut mons = Vec::with_capacity(topo.monitor_rects.len());
    for mr in &topo.monitor_rects {
        if mr.is_valid() {
            union_l = union_l.min(mr.left);
            union_t = union_t.min(mr.top);
            union_r = union_r.max(mr.right);
            union_b = union_b.max(mr.bottom);
            mons.push(to_gesture_rect(*mr));
        }
    }
    let virt = if union_r > union_l && union_b > union_t {
        GestureScreenRect::new(union_l, union_t, union_r, union_b)
    } else {
        to_gesture_rect(fallback)
    };
    if mons.is_empty() {
        mons.push(virt);
    }
    (virt, mons, topo.effective_scales)
}

/// 纯函数：在 `compute_local_trail_bounds` 基础上按需为 HUD 胶囊预留底部/水平安全区，
/// 并严格保证永不覆盖整块显示器或整个虚拟桌面（专注助手避让 `vw-1, vh-1`）。
pub fn compute_trail_bounds_with_hud(
    points: &[TrackPoint],
    virt: GestureScreenRect,
    monitors: &[GestureScreenRect],
    dpi_scale: f64,
    has_hud: bool,
) -> Option<LocalTrailBounds> {
    let base = compute_local_trail_bounds(points, virt, monitors, dpi_scale, 24.0)?;
    if !has_hud {
        return Some(base);
    }
    let scale = dpi_scale.clamp(1.0, 4.0) as f32;
    let min_w = (220.0 * scale).ceil() as i32;
    let hud_reserve_h = (HUD_BOTTOM_RESERVE_DIP * scale).ceil() as i32;

    let mut left = base.rect.left;
    let mut top = base.rect.top;
    let mut right = base.rect.right;
    let mut bottom = base.rect.bottom.saturating_add(hud_reserve_h);

    if right - left < min_w {
        let extra = min_w - (right - left);
        left = left.saturating_sub(extra / 2);
        right = left.saturating_add(min_w);
    }

    // 严格钳位回虚拟屏，优先向内收缩保持尺寸
    if right > virt.right {
        let shift = right - virt.right;
        left = (left - shift).max(virt.left);
        right = virt.right;
    }
    if left < virt.left {
        let shift = virt.left - left;
        right = (right + shift).min(virt.right);
        left = virt.left;
    }
    if bottom > virt.bottom {
        let shift = bottom - virt.bottom;
        top = (top - shift).max(virt.top);
        bottom = virt.bottom;
    }
    if top < virt.top {
        top = virt.top;
    }

    let mut avoided = base.avoided_fullscreen;
    let max_vw = compute_fullscreen_avoidance_span(virt.width());
    let max_vh = compute_fullscreen_avoidance_span(virt.height());
    if (right - left) >= virt.width() && (bottom - top) >= virt.height() {
        right = left + max_vw;
        bottom = top + max_vh;
        avoided = true;
    }
    for mon in monitors {
        if !mon.is_valid() {
            continue;
        }
        if left <= mon.left
            && top <= mon.top
            && right >= mon.right
            && bottom >= mon.bottom
            && (right - left) == mon.width()
            && (bottom - top) == mon.height()
        {
            if right - left > 1 {
                right -= 1;
            }
            if bottom - top > 1 {
                bottom -= 1;
            }
            avoided = true;
        }
    }

    Some(LocalTrailBounds {
        rect: GestureScreenRect::new(left, top, right.max(left + 1), bottom.max(top + 1)),
        avoided_fullscreen: avoided,
    })
}

/// 旧版 GDI 分层手势轨迹浮窗最小兼容桩（`Tools3000_GestureTrailOverlay`）。
///
/// 生产手势轨迹管线已统一收口至 `GestureRenderEngine` (`engine_dcomp.rs`)；
/// 此处仅保留被 `main.rs`、`ipc_dispatch.rs` 与 `probe.rs` 引用的最小兼容面，
/// 空载时 `flush_dirty_render` / `tick_fade` O(1) 零开销早退，待 `@overlays-fixer` 清除旧分支后即可下线。
#[derive(Debug, Clone)]
pub struct GestureTrailOverlay {
    pub visible: bool,
    pub is_drawing: bool,
    pub active_epoch: u64,
    pub ended_epoch: u64,
    pub last_point_ms: u64,
    pub trigger_vk: u16,
    pub points: Vec<TrackPoint>,
    pub hud_label: String,
    pub bounds: Option<LocalTrailBounds>,
    pub hwnd_raw: usize,
    pub gesture_code: String,
    pub is_recognized: bool,
    pub cancelled: bool,
    pub fade_enabled: bool,
    pub fade_alpha: f32,
    pub fade_started_ms: Option<u64>,
    pub dpi_scale: f32,
    pub dirty: bool,
    cached_virt: Option<GestureScreenRect>,
    cached_monitors: Vec<GestureScreenRect>,
}

impl Default for GestureTrailOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            is_drawing: false,
            active_epoch: 0,
            ended_epoch: 0,
            last_point_ms: 0,
            trigger_vk: 0,
            points: Vec::new(),
            hud_label: String::new(),
            bounds: None,
            hwnd_raw: 0,
            gesture_code: String::new(),
            is_recognized: false,
            cancelled: false,
            fade_enabled: true,
            fade_alpha: 1.0,
            fade_started_ms: None,
            dpi_scale: 1.0,
            dirty: false,
            cached_virt: None,
            cached_monitors: Vec::new(),
        }
    }
}

const MAX_TRAIL_POINTS: usize = 2048;
/// 原版 `e3fb5d09` 利落淡出节拍：`150ms` 停留展示结果 + `180ms` 平滑淡出。
const TRAIL_FADE_HOLD_MS: f32 = 150.0;
const TRAIL_FADE_OUT_MS: f32 = 180.0;
/// 跨进程极端丢包兜底看门狗（绝不使用 `GetAsyncKeyState` 误杀被钩子吞掉的触发键！）。
const TRAIL_STALE_WATCHDOG_MS: u64 = 2800;

#[allow(dead_code)]
impl GestureTrailOverlay {
    fn ensure_topology_cached(&mut self) -> (GestureScreenRect, Vec<GestureScreenRect>) {
        if let Some(virt) = self.cached_virt
            && !self.cached_monitors.is_empty()
        {
            return (virt, self.cached_monitors.clone());
        }
        let (virt, mons, _) = query_real_virtual_topology();
        self.cached_virt = Some(virt);
        self.cached_monitors = mons.clone();
        (virt, mons)
    }

    fn update_stepped_live_bounds(&mut self) {
        let Some(&anchor_pt) = self.points.last() else {
            return;
        };
        let (mut min_x, mut max_x) = (anchor_pt.x, anchor_pt.x);
        let (mut min_y, mut max_y) = (anchor_pt.y, anchor_pt.y);
        for pt in &self.points {
            min_x = min_x.min(pt.x);
            max_x = max_x.max(pt.x);
            min_y = min_y.min(pt.y);
            max_y = max_y.max(pt.y);
        }
        let (virt, monitors) = self.ensure_topology_cached();
        let scale = self.dpi_scale.clamp(1.0, 4.0);
        let hud_extra_b = (HUD_BOTTOM_RESERVE_DIP * scale).ceil() as i32;
        let pts_rect = GestureScreenRect::new(min_x, min_y, max_x + 1, max_y + 1 + hud_extra_b);
        let cur_rect = self.bounds.map(|b| b.rect);
        let stepped = compute_stepped_trail_surface_bounds(
            pts_rect,
            cur_rect,
            self.visible && cur_rect.is_some(),
            virt,
            &monitors,
        );
        self.bounds = Some(LocalTrailBounds {
            rect: stepped,
            avoided_fullscreen: true,
        });
    }

    /// 开始新一笔手势轨迹：缓存一次多屏拓扑与 DPI，采用 1024×1024 阶梯预分配防绘制期抽搐。
    pub fn begin_trail(
        &mut self,
        epoch: u64,
        pts: &[TrackPoint],
        code: &str,
        hud_label: &str,
        trigger_vk: u16,
        now_ms: u64,
    ) {
        if epoch != 0
            && ((self.active_epoch != 0 && epoch < self.active_epoch) || epoch <= self.ended_epoch)
        {
            return;
        }
        self.points.clear();
        self.bounds = None;
        self.cached_virt = None;
        self.cached_monitors.clear();
        self.active_epoch = epoch.max(self.active_epoch);
        self.is_drawing = true;
        self.last_point_ms = now_ms;
        self.trigger_vk = trigger_vk;
        self.gesture_code = code.trim().to_string();
        self.hud_label = hud_label.trim().to_string();
        self.is_recognized = !self.hud_label.is_empty();
        self.cancelled = false;
        self.fade_enabled = true;
        self.fade_alpha = 1.0;
        self.fade_started_ms = None;
        if let Some(&first_pt) = pts.first() {
            self.dpi_scale = overlay_effective_scale_for_point((first_pt.x, first_pt.y)).clamp(1.0, 4.0);
            self.points.extend_from_slice(pts);
            self.update_stepped_live_bounds();
            self.visible = true;
            self.dirty = false;
            if let Err(err) = self.render_trail() {
                t3k_logging::t3k_warn!("手势轨迹首次渲染失败: epoch={}, err={}", epoch, err);
            } else {
                t3k_logging::t3k_info!(
                    "手势轨迹窗口已显示: epoch={}, points={}, hwnd={}",
                    epoch,
                    self.points.len(),
                    self.hwnd_raw
                );
            }
        }
    }

    /// 批处理延迟追加轨迹点（同 tick 多条 `trailPoint` 合并后统一调用 `flush_dirty_render` 只画 1 帧！）。
    #[allow(clippy::too_many_arguments)]
    pub fn append_points_deferred(
        &mut self,
        epoch: u64,
        pts: &[TrackPoint],
        code: &str,
        hud_label: &str,
        recognized: bool,
        cancelled: bool,
        now_ms: u64,
    ) {
        if !self.is_drawing {
            return;
        }
        if epoch != 0
            && ((self.active_epoch != 0 && epoch < self.active_epoch) || epoch <= self.ended_epoch)
        {
            return;
        }
        self.last_point_ms = now_ms;
        if !code.trim().is_empty() || cancelled {
            self.gesture_code = code.trim().to_string();
        }
        if !hud_label.trim().is_empty() || cancelled || !recognized {
            self.hud_label = hud_label.trim().to_string();
        }
        self.is_recognized = recognized && !cancelled;
        self.cancelled = cancelled;
        if !pts.is_empty() {
            self.points.extend_from_slice(pts);
            if self.points.len() > MAX_TRAIL_POINTS {
                let overflow = self.points.len() - MAX_TRAIL_POINTS;
                self.points.drain(..overflow);
            }
            self.fade_alpha = 1.0;
            self.fade_started_ms = None;
            self.update_stepped_live_bounds();
            self.visible = true;
        }
        if self.visible {
            self.dirty = true;
        }
    }

    /// 单帧刷出本 tick 内累积的全部高频轨迹点（避免 1000Hz 移动产生管道积压掉帧）。
    pub fn flush_dirty_render(&mut self) {
        if self.dirty && self.visible {
            self.dirty = false;
            if let Err(err) = self.render_trail() {
                t3k_logging::t3k_warn!("手势轨迹帧刷新失败: err={}", err);
            }
        }
    }

    /// 立即追加轨迹点并渲染（供单测直接调用）。
    #[cfg(test)]
    pub fn append_points(
        &mut self,
        epoch: u64,
        pts: &[TrackPoint],
        code: &str,
        hud_label: &str,
        cancelled: bool,
        now_ms: u64,
    ) {
        let recognized = !cancelled && (!hud_label.trim().is_empty() || !code.trim().is_empty());
        self.append_points_deferred(epoch, pts, code, hud_label, recognized, cancelled, now_ms);
        self.flush_dirty_render();
    }

    pub fn push_points_and_resize(&mut self, pts: &[TrackPoint]) {
        if pts.is_empty() {
            return;
        }
        self.points.extend_from_slice(pts);
        if self.points.len() > MAX_TRAIL_POINTS {
            let overflow = self.points.len() - MAX_TRAIL_POINTS;
            self.points.drain(..overflow);
        }
        self.fade_alpha = 1.0;
        self.fade_started_ms = None;

        let anchor_pt = *self.points.last().expect("non-empty points");
        let (virt, monitors, _) = query_real_virtual_topology();
        let scale = overlay_effective_scale_for_point((anchor_pt.x, anchor_pt.y)).clamp(1.0, 4.0);
        self.dpi_scale = scale;

        let has_hud = !self.hud_label.trim().is_empty()
            || !self.gesture_code.trim().is_empty()
            || self.cancelled;
        let Some(b) = compute_trail_bounds_with_hud(
            &self.points,
            virt,
            &monitors,
            f64::from(scale),
            has_hud,
        ) else {
            return;
        };
        self.bounds = Some(b);
        self.visible = true;
        let _ = self.render_trail();
    }

    fn render_trail(&mut self) -> Result<(), String> {
        let Some(ref b) = self.bounds else {
            return Ok(());
        };
        let rect = RectI::new(
            b.rect.left,
            b.rect.top,
            b.rect.left + b.rect.width().max(24),
            b.rect.top + b.rect.height().max(24),
        );
        let hide_gesture = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
        );
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_GESTURE_TRAIL,
            "Tools3000 Gesture Trail",
            Some(passive_gesture_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            hide_gesture,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
        );
        let pts = self.points.clone();
        let hud = self.hud_label.clone();
        let code = self.gesture_code.clone();
        let recognized = self.is_recognized;
        let cancelled = self.cancelled;
        let fade_alpha = self.fade_alpha;
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);

        present_layered_d2d_window(
            "gesture_trail_overlay",
            hwnd,
            rect,
            12,
            252,
            true,
            None,
            |gfx, rt, palette, style| {
                let mut rp = GestureTrailRenderParams::new(
                    &pts,
                    (rect.left, rect.top),
                    (rect.width().max(24) as f32, rect.height().max(24) as f32),
                );
                rp.dpi_scale = dpi_scale;
                rp.hud_label = &hud;
                rp.gesture_code = &code;
                rp.is_recognized = !cancelled && (recognized || !hud.is_empty() || pts.len() < 4);
                rp.cancelled = cancelled;
                rp.fade_alpha = fade_alpha;
                let i18n = OverlayI18n::global();
                render_gesture_trail_scene_d2d(gfx, rt, &rp, palette, style, None, i18n);
            },
        )
    }

    /// 结束手势轨迹绘制并启动原版节奏平滑渐隐（兼容旧桩）。
    #[allow(clippy::too_many_arguments)]
    pub fn end_trail_with_options(
        &mut self,
        epoch: u64,
        code: &str,
        hud_label: &str,
        recognized: bool,
        cancelled: bool,
        fade_enabled: bool,
        now_ms: u64,
    ) {
        if epoch != 0 && self.active_epoch != 0 && epoch < self.active_epoch {
            return;
        }
        if epoch != 0 {
            self.ended_epoch = self.ended_epoch.max(epoch);
        }
        self.is_recognized = recognized && !cancelled;
        self.fade_enabled = fade_enabled;
        if !fade_enabled && hud_label.trim().is_empty() {
            self.clear();
            return;
        }
        self.end_trail(code, hud_label, cancelled, now_ms);
    }

    #[cfg(test)]
    pub fn end_trail_with_epoch(
        &mut self,
        epoch: u64,
        code: &str,
        hud_label: &str,
        cancelled: bool,
        now_ms: u64,
    ) {
        let recognized = !cancelled && (!hud_label.trim().is_empty() || !code.trim().is_empty());
        self.end_trail_with_options(epoch, code, hud_label, recognized, cancelled, true, now_ms);
    }

    /// 结束手势轨迹绘制并启动平滑渐隐（保留最终识别码与动作 HUD 标签）。
    pub fn end_trail(&mut self, code: &str, hud_label: &str, cancelled: bool, now_ms: u64) {
        self.is_drawing = false;
        self.dirty = false;
        if !self.visible && self.points.is_empty() {
            return;
        }
        if !code.trim().is_empty() {
            self.gesture_code = code.trim().to_string();
        }
        self.hud_label = hud_label.trim().to_string();
        self.cancelled = cancelled;
        self.fade_alpha = 1.0;
        self.fade_started_ms = Some(now_ms);
        let _ = self.render_trail();
    }

    /// 带代际校验的瞬时隐藏清屏（用于截图/录屏/OCR 命令零轨迹残影污染底图）。
    pub fn clear_with_epoch(&mut self, epoch: u64) {
        if epoch != 0 && self.active_epoch != 0 && epoch < self.active_epoch {
            return;
        }
        if epoch != 0 {
            self.ended_epoch = self.ended_epoch.max(epoch);
        }
        self.clear();
    }

    /// 步进手势轨迹渐隐动画 + 孤儿轨迹超时看门狗（严禁使用 `GetAsyncKeyState` 误杀正在画的手势！）。
    pub fn tick_fade(&mut self, now_ms: u64) -> bool {
        if !self.visible {
            return false;
        }
        if self.is_drawing && self.fade_started_ms.is_none() {
            let silent_ms = now_ms.saturating_sub(self.last_point_ms);
            if silent_ms >= TRAIL_STALE_WATCHDOG_MS {
                self.is_drawing = false;
                self.fade_started_ms = Some(now_ms);
            } else {
                return true;
            }
        }

        let Some(started) = self.fade_started_ms else {
            return false;
        };
        let hold_ms = if self.cancelled
            || (self.hud_label.trim().is_empty() && self.gesture_code.trim().is_empty())
        {
            0.0
        } else {
            TRAIL_FADE_HOLD_MS
        };
        let fade_dur = if self.fade_enabled {
            TRAIL_FADE_OUT_MS
        } else {
            0.0
        };
        let total_ms = hold_ms + fade_dur;
        let elapsed = now_ms.saturating_sub(started) as f32;
        if elapsed >= total_ms {
            self.clear();
            return false;
        }
        if elapsed <= hold_ms {
            return true;
        }
        let fade_progress = ((elapsed - hold_ms) / fade_dur.max(1.0)).clamp(0.0, 1.0);
        let next_alpha = (1.0 - fade_progress).clamp(0.0, 1.0);
        if (self.fade_alpha - next_alpha).abs() >= 0.03 {
            self.fade_alpha = next_alpha;
            if self.visible {
                let _ = self.render_trail();
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.is_drawing = false;
        self.dirty = false;
        self.points.clear();
        self.hud_label.clear();
        self.gesture_code.clear();
        self.is_recognized = false;
        self.cancelled = false;
        self.fade_alpha = 1.0;
        self.fade_started_ms = None;
        self.bounds = None;
        if self.visible {
            self.visible = false;
            hide_native_window("gesture_trail_overlay", self.hwnd_raw);
        }
    }
}

/// 屏幕 8 触发角微光指示条浮窗 (`Tools3000_HotZoneIndicator`)。
///
/// 1:1 对齐 `main:src/gesture/HotZoneIndicatorOverlay.cpp`：
/// - 支持真实动态悬停进度条 `dwell_progress (0.0..=1.0)` 与 `dpi_scale` 感知尺寸/圆角；
/// - 触发后呈现 150ms 高亮脉冲确认并经 `tick_pulse(now_ms)` / `WM_TIMER` 自动复原。
#[derive(Debug, Clone)]
pub struct HotZoneIndicatorOverlay {
    pub visible: bool,
    pub active_zone: HotZone,
    pub state: HotCornerState,
    pub indicator_rect: RectI,
    pub hwnd_raw: usize,
    pub dpi_scale: f32,
    pub dwell_progress: f32,
    pub pulsed: bool,
    pub pulse_expires_at_ms: Option<u64>,
    pub fade_out_started_ms: Option<u64>,
    last_alpha_byte: u8,
    pub action_label: String,
}

impl Default for HotZoneIndicatorOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            active_zone: HotZone::None,
            state: HotCornerState::default(),
            indicator_rect: RectI::default(),
            hwnd_raw: 0,
            dpi_scale: 1.0,
            dwell_progress: 0.0,
            pulsed: false,
            pulse_expires_at_ms: None,
            fade_out_started_ms: None,
            last_alpha_byte: HOTZONE_DEFAULT_ALPHA,
            action_label: String::new(),
        }
    }
}

impl HotZoneIndicatorOverlay {
    /// 兼容旧签名的热区显示入口（自动按显示器中心点探测 DPI）。
    pub fn show_zone(&mut self, zone: HotZone, monitor_rect: RectI) {
        self.show_zone_with_dpi(zone, monitor_rect, None);
    }

    /// 完整热区显示入口：真实消费外部传入的 `dpi_scale` 计算指示条尺寸与圆角，切换热区时重置进度与脉冲态。
    #[allow(dead_code)]
    pub fn show_zone_with_dpi(
        &mut self,
        zone: HotZone,
        monitor_rect: RectI,
        dpi_scale: Option<f32>,
    ) {
        if zone == HotZone::None {
            self.hide();
            return;
        }
        let effective_mon_rect = if monitor_rect.is_valid() {
            monitor_rect
        } else {
            let fallback = query_virtual_screen_full_rect();
            let topo = enumerate_monitor_topology(fallback);
            topo.monitor_rects.first().copied().unwrap_or(fallback)
        };
        let resolved_dpi = dpi_scale
            .filter(|&s| s.is_finite() && s > 0.25 && s < 8.0)
            .unwrap_or_else(|| {
                let cx = effective_mon_rect.left + effective_mon_rect.width() / 2;
                let cy = effective_mon_rect.top + effective_mon_rect.height() / 2;
                overlay_effective_scale_for_point((cx, cy))
            })
            .clamp(1.0, 4.0);

        let mon = MonitorRectInfo {
            id: "active".to_string(),
            device_name: "DISPLAY".to_string(),
            display_name: "Active".to_string(),
            index: 0,
            is_primary: effective_mon_rect.left == 0 && effective_mon_rect.top == 0,
            rc_monitor: to_gesture_rect(effective_mon_rect),
            dpi_scale: f64::from(resolved_dpi),
        };
        let params = HotZoneGeometryParams::default();
        let zr = compute_clamped_zone_indicator_rect(&mon, zone, &params);
        let next_rect = RectI::new(zr.left, zr.top, zr.right, zr.bottom);

        let was_fading_out = self.fade_out_started_ms.take().is_some();
        let same_target = self.visible
            && self.active_zone == zone
            && self.indicator_rect == next_rect
            && (self.dpi_scale - resolved_dpi).abs() <= 0.01;
        if same_target {
            if was_fading_out {
                self.last_alpha_byte = HOTZONE_DEFAULT_ALPHA;
                if !crate::dcomp_surface::set_dcomp_window_opacity_fast(
                    self.hwnd_raw,
                    HOTZONE_DEFAULT_ALPHA,
                ) {
                    let _ = self.render_indicator();
                }
            }
            return;
        }

        let zone_changed = !self.visible || self.active_zone != zone || self.indicator_rect != next_rect;
        self.dpi_scale = resolved_dpi;
        self.indicator_rect = next_rect;
        self.active_zone = zone;
        self.state.active_zone = zone;
        if zone_changed {
            self.state.hover_fired_for_entry = false;
            self.dwell_progress = 0.0;
            self.pulsed = false;
            self.pulse_expires_at_ms = None;
        }
        self.last_alpha_byte = HOTZONE_DEFAULT_ALPHA;
        self.visible = true;
        let _ = self.render_indicator();
    }

    /// 主题快照热切换时若热区指示器当前可见则立即按新主题重绘。
    pub fn refresh_theme_if_visible(&mut self) {
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
        }
    }

    /// 实时更新悬停驻留进度条 (`0.0..=1.0`)，变化 `>= 0.01` 时立即重绘。
    #[allow(dead_code)]
    pub fn set_dwell_progress(&mut self, progress: f32) {
        let clamped = progress.clamp(0.0, 1.0);
        if (self.dwell_progress - clamped).abs() < 0.01 && !self.pulsed {
            return;
        }
        self.dwell_progress = clamped;
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
        }
    }

    /// 触发动作瞬态高亮脉冲反馈（150ms 后由 `tick_pulse` 或 `WM_TIMER` 自动复原）。
    #[allow(dead_code)]
    pub fn pulse_trigger(&mut self) {
        self.pulse_trigger_at(now_epoch_ms());
    }

    /// 带显式时间戳的触发脉冲入口（便于确定性单测与统一主循环时间基准）。
    #[allow(dead_code)]
    pub fn pulse_trigger_at(&mut self, now_ms: u64) {
        self.pulsed = true;
        self.state.hover_fired_for_entry = true;
        self.dwell_progress = 1.0;
        self.pulse_expires_at_ms = Some(now_ms.saturating_add(HOTZONE_PULSE_DURATION_MS));
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
            if self.hwnd_raw != 0 {
                unsafe {
                    let _ = SetTimer(
                        Some(HWND(self.hwnd_raw as *mut c_void)),
                        HOTZONE_PULSE_TIMER_ID,
                        HOTZONE_PULSE_DURATION_MS as u32,
                        None,
                    );
                }
            }
        }
    }

    /// 步进 150ms 触发脉冲自动复原计时器；返回 `true` 表示仍在脉冲高亮期内，返回 `false` 表示已复原或未激活。
    #[allow(dead_code)]
    pub fn tick_pulse(&mut self, now_ms: u64) -> bool {
        if !self.pulsed {
            return false;
        }
        let Some(expires_at) = self.pulse_expires_at_ms else {
            self.pulsed = false;
            self.state.hover_fired_for_entry = false;
            return false;
        };
        if now_ms < expires_at {
            return true;
        }
        self.pulsed = false;
        self.state.hover_fired_for_entry = false;
        self.pulse_expires_at_ms = None;
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    HOTZONE_PULSE_TIMER_ID,
                );
            }
        }
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
        }
        false
    }

    /// 当前是否正处于 150ms 触发脉冲高亮期。
    #[allow(dead_code)]
    pub const fn is_pulse_active(&self) -> bool {
        self.pulsed && self.pulse_expires_at_ms.is_some()
    }

    /// 当前是否正处于 140ms 平滑淡出期。
    pub const fn is_fading_out(&self) -> bool {
        self.visible && self.fade_out_started_ms.is_some()
    }

    /// 优雅退场：非减弱动画下启动 140ms 硬件透明平滑淡出；减弱动画或本就不可见时立即隐藏。
    pub fn dismiss_graceful(&mut self) {
        self.dismiss_graceful_at(now_epoch_ms());
    }

    /// 带显式时间戳的优雅淡出入口（供离线单测与主循环复用）。
    pub fn dismiss_graceful_at(&mut self, now_ms: u64) {
        if !self.visible {
            self.hide();
            return;
        }
        if crate::theme_sync::OverlayThemeHub::global()
            .capabilities()
            .reduced_motion
        {
            self.hide();
            return;
        }
        if self.fade_out_started_ms.is_some() {
            return;
        }
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    HOTZONE_PULSE_TIMER_ID,
                );
            }
        }
        self.pulse_expires_at_ms = None;
        self.fade_out_started_ms = Some(now_ms);
    }

    /// 步进 140ms 平滑淡出动画（优先走 DComp 0 重绘硬件透明快车道）；返回 `true` 表示仍在淡出中。
    pub fn tick_fade_out(&mut self, now_ms: u64) -> bool {
        let Some(started) = self.fade_out_started_ms else {
            return false;
        };
        if !self.visible {
            self.fade_out_started_ms = None;
            return false;
        }
        let elapsed = now_ms.saturating_sub(started);
        if elapsed >= HOTZONE_FADE_OUT_MS {
            self.hide();
            return false;
        }
        let t = (elapsed as f32 / HOTZONE_FADE_OUT_MS as f32).clamp(0.0, 1.0);
        let alpha = ((HOTZONE_DEFAULT_ALPHA as f32) * (1.0 - t) * (1.0 - t))
            .round()
            .clamp(1.0, HOTZONE_DEFAULT_ALPHA as f32) as u8;
        if alpha != self.last_alpha_byte {
            self.last_alpha_byte = alpha;
            if !crate::dcomp_surface::set_dcomp_window_opacity_fast(self.hwnd_raw, alpha) {
                let _ = self.render_indicator_with_alpha(alpha);
            }
        }
        true
    }

    fn render_indicator(&mut self) -> Result<(), String> {
        self.render_indicator_with_alpha(self.last_alpha_byte.max(1))
    }

    fn render_indicator_with_alpha(&mut self, alpha_byte: u8) -> Result<(), String> {
        let rect = self.indicator_rect;
        if !rect.is_valid() {
            return Ok(());
        }
        let hide_gesture = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
        );
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_HOT_ZONE_INDICATOR,
            "Tools3000 HotZone",
            Some(passive_gesture_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            hide_gesture,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
        );
        let zone = self.active_zone;
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);
        let dwell = self.dwell_progress;
        let pulsed = self.pulsed || self.state.hover_fired_for_entry;
        let action_label = self.action_label.clone();

        crate::dcomp_surface::present_dcomp_or_layered_d2d_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "hot_zone_indicator",
            hwnd,
            rect,
            6,
            alpha_byte.max(1),
            true,
            None,
            |gfx, rt, palette, style| {
                let mut rp = HotZoneRenderParams::new(
                    zone,
                    (rect.width().max(4) as f32, rect.height().max(4) as f32),
                    dpi_scale,
                );
                rp.dwell_progress = dwell;
                rp.pulsed = pulsed;
                rp.action_label = &action_label;
                rp.show_label_capsule = false;
                let i18n = OverlayI18n::global();
                render_hotzone_scene_d2d(gfx, rt, &rp, palette, style, None, i18n);
            },
        )
    }

    pub fn hide(&mut self) {
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    HOTZONE_PULSE_TIMER_ID,
                );
            }
        }
        self.active_zone = HotZone::None;
        self.state.active_zone = HotZone::None;
        self.state.hover_fired_for_entry = false;
        self.pulsed = false;
        self.pulse_expires_at_ms = None;
        self.fade_out_started_ms = None;
        self.last_alpha_byte = HOTZONE_DEFAULT_ALPHA;
        self.dwell_progress = 0.0;
        if self.visible {
            self.visible = false;
            hide_native_window("hot_zone_indicator", self.hwnd_raw);
        }
    }
}

#[allow(dead_code)]
static GESTURE_TRAIL: OnceLock<Mutex<GestureTrailOverlay>> = OnceLock::new();
static HOT_ZONE_IND: OnceLock<Mutex<HotZoneIndicatorOverlay>> = OnceLock::new();

#[allow(dead_code)]
pub fn global_gesture_trail() -> &'static Mutex<GestureTrailOverlay> {
    GESTURE_TRAIL.get_or_init(|| Mutex::new(GestureTrailOverlay::default()))
}

pub fn global_hot_zone_indicator() -> &'static Mutex<HotZoneIndicatorOverlay> {
    HOT_ZONE_IND.get_or_init(|| Mutex::new(HotZoneIndicatorOverlay::default()))
}

unsafe extern "system" fn passive_gesture_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_TIMER if wparam.0 == HOTZONE_PULSE_TIMER_ID => {
            unsafe {
                let _ = KillTimer(Some(hwnd), HOTZONE_PULSE_TIMER_ID);
            }
            if let Ok(mut hz) = global_hot_zone_indicator().try_lock()
                && hz.hwnd_raw == hwnd.0 as usize
            {
                let _ = hz.tick_pulse(now_epoch_ms().saturating_add(1));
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
    use t3k_gesture::ALL_HOT_ZONES;
    use t3k_graphics::{FloatingOverlayStyle, SurfaceMaterial, ThemePalette};
    use t3k_i18n::UiLanguage;

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn negative_multimonitor_and_mixed_dpi_local_trail_bounds_never_go_fullscreen() {
        let left_mon = GestureScreenRect::new(-1920, -120, 0, 960);
        let primary_mon = GestureScreenRect::new(0, 0, 2560, 1440);
        let virt = GestureScreenRect::new(-1920, -120, 2560, 1440);
        let monitors = [left_mon, primary_mon];

        // 1. 左侧负坐标副屏 (150% DPI) 的局部手势轨迹
        let pts_neg = [
            TrackPoint { x: -1200, y: 200 },
            TrackPoint { x: -980, y: 200 },
            TrackPoint { x: -980, y: 420 },
        ];
        let b_neg = compute_trail_bounds_with_hud(&pts_neg, virt, &monitors, 1.5, true)
            .expect("neg bounds");
        assert!(b_neg.rect.left < 0 && b_neg.rect.right <= 0);
        assert!(b_neg.rect.width() < left_mon.width());
        assert!(b_neg.rect.height() < left_mon.height());

        // 2. 跨双屏超长轨迹，必须严格退让避免触发 Focus Assist 全屏判定
        let pts_span = [
            TrackPoint { x: -1920, y: -120 },
            TrackPoint { x: 2559, y: 1439 },
        ];
        let b_span = compute_trail_bounds_with_hud(&pts_span, virt, &monitors, 2.0, true)
            .expect("span bounds");
        assert!(b_span.avoided_fullscreen);
        assert!(
            b_span.rect.width() < virt.width() || b_span.rect.height() < virt.height(),
            "must never cover full virtual screen"
        );
    }

    #[test]
    fn all_eight_hotzones_enforce_24px_thickness_across_dpi_and_negative_monitors() {
        let params = HotZoneGeometryParams::default();
        for &dpi_scale in &[1.0, 1.5, 2.0, 2.5] {
            let mon = MonitorRectInfo {
                id: "neg_left".to_string(),
                device_name: "DISPLAY2".to_string(),
                display_name: "Left 4K".to_string(),
                index: 1,
                is_primary: false,
                rc_monitor: GestureScreenRect::new(-2560, -200, 0, 1240),
                dpi_scale,
            };
            for &zone in &ALL_HOT_ZONES {
                let zr = compute_clamped_zone_indicator_rect(&mon, zone, &params);
                assert!(zr.is_valid(), "invalid rect for {zone:?} @ {dpi_scale}x");
                assert!(zr.left >= mon.rc_monitor.left && zr.right <= mon.rc_monitor.right);
                assert!(zr.top >= mon.rc_monitor.top && zr.bottom <= mon.rc_monitor.bottom);
                if zone.is_corner() {
                    let expected_corner = (14.0 * dpi_scale).round() as i32;
                    assert_eq!(zr.width(), expected_corner);
                    assert_eq!(zr.height(), expected_corner);
                    assert!(
                        zr.width() <= MAX_HOTZONE_CORNER_SIZE_PX
                            && zr.height() <= MAX_HOTZONE_CORNER_SIZE_PX
                    );
                } else if matches!(zone, HotZone::LeftEdge | HotZone::RightEdge) {
                    assert!(
                        zr.width() <= MAX_HOTZONE_INDICATOR_THICKNESS_PX,
                        "edge width {} > 24 for {zone:?}",
                        zr.width()
                    );
                } else {
                    assert!(
                        zr.height() <= MAX_HOTZONE_INDICATOR_THICKNESS_PX,
                        "edge height {} > 24 for {zone:?}",
                        zr.height()
                    );
                }
            }
        }
    }

    #[test]
    fn gesture_trail_and_hotzone_hwnd_and_d2d_offscreen_render_cleanly() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut trail = GestureTrailOverlay {
            gesture_code: "R-D".to_string(),
            hud_label: "关闭标签页".to_string(),
            ..Default::default()
        };
        trail.push_points_and_resize(&[
            TrackPoint { x: 400, y: 300 },
            TrackPoint { x: 520, y: 305 },
            TrackPoint { x: 520, y: 430 },
        ]);
        let b = trail.bounds.expect("bounds");
        assert!(b.rect.width() < 500 && b.rect.height() < 500);
        trail.clear();
        assert!(!trail.visible);
        crate::native_win::destroy_native_window("gesture_trail_overlay", &mut trail.hwnd_raw);

        let mut hz = HotZoneIndicatorOverlay::default();
        hz.show_zone(HotZone::RightEdge, RectI::new(0, 0, 1920, 1080));
        assert!(hz.indicator_rect.width() <= 24);
        hz.hide();
        crate::native_win::destroy_native_window("hot_zone_indicator", &mut hz.hwnd_raw);

        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let i18n_ar = test_i18n(UiLanguage::ArSA);
        let pal_dark = ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue");
        let pal_hc = ThemePalette::resolve_for_state(true, true, SurfaceMaterial::PurePorcelain, "cyan");

        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 420, |rt| {
            let pts = [
                TrackPoint::new(80, 100),
                TrackPoint::new(220, 104),
                TrackPoint::new(260, 140),
                TrackPoint::new(265, 290),
            ];
            let mut rp = GestureTrailRenderParams::new(&pts, (0, 0), (420.0, 360.0));
            rp.hud_label = "关闭标签页";
            rp.gesture_code = "R-D";
            render_gesture_trail_scene_d2d(
                &gfx,
                rt,
                &rp,
                &pal_dark,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n_zh,
            );

            let mut hp = HotZoneRenderParams::new(HotZone::TopRight, (200.0, 120.0), 1.0);
            hp.origin = (420.0, 20.0);
            hp.action_label = "截图";
            hp.show_label_capsule = true;
            render_hotzone_scene_d2d(
                &gfx,
                rt,
                &hp,
                &pal_hc,
                FloatingOverlayStyle::Solid,
                None,
                &i18n_ar,
            );
        })
        .expect("offscreen gesture_hotzone render");
        assert_eq!((img.width(), img.height()), (640, 420));
    }

    #[test]
    fn gesture_trail_never_revives_during_fade_and_watchdog_auto_clears_orphan_trail() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut trail = GestureTrailOverlay::default();

        // 1. 新手势 epoch=1 开始 -> 收到 trailEnd 进入淡出 -> 后续普通鼠标流或迟到 trailPoint 绝不可复活淡出！
        trail.begin_trail(
            1,
            &[TrackPoint { x: 200, y: 200 }, TrackPoint { x: 300, y: 200 }],
            "R",
            "前进",
            0,
            1000,
        );
        assert!(trail.visible && trail.is_drawing);
        trail.end_trail_with_epoch(1, "R", "前进", false, 1100);
        assert!(trail.visible && !trail.is_drawing && trail.fade_started_ms == Some(1100));

        // 模拟淡出期间收到迟到 trailPoint：绝不可复活淡出！
        trail.append_points(1, &[TrackPoint { x: 520, y: 520 }], "R", "前进", false, 1150);
        assert_eq!(trail.fade_started_ms, Some(1100));

        // 到达 hold(150ms) + fade(180ms) 后自动彻底清窗消失
        assert!(!trail.tick_fade(1500));
        assert!(!trail.visible && trail.points.is_empty());

        // 2. 孤儿 trailBegin 无 trailEnd -> 超过看门狗时限自动淡出并清窗
        trail.begin_trail(
            2,
            &[TrackPoint { x: 220, y: 220 }, TrackPoint { x: 260, y: 260 }],
            "",
            "",
            0,
            2000,
        );
        assert!(trail.visible && trail.is_drawing);
        assert!(trail.tick_fade(5000)); // 触发 stale watchdog 进入淡出
        assert!(!trail.is_drawing && trail.fade_started_ms == Some(5000));
        assert!(!trail.tick_fade(5300)); // 淡出结束清窗
        assert!(!trail.visible);

        // 3. 过期旧代际 epoch=1 的 trailBegin 绝不可覆盖新代际 epoch=2
        trail.begin_trail(1, &[TrackPoint { x: 100, y: 100 }], "L", "后退", 0, 6000);
        assert!(!trail.visible);

        // 4. 冷启并发乱序防线：若 epoch=5 先收到 trailEnd/trailClear，随后迟到的 epoch=5 trailBegin 绝不可留下幽灵轨迹
        trail.end_trail_with_options(5, "R-D", "测试", true, false, true, 7000);
        trail.begin_trail(
            5,
            &[TrackPoint { x: 240, y: 240 }, TrackPoint { x: 320, y: 240 }],
            "R-D",
            "测试",
            0,
            7050,
        );
        assert!(!trail.visible && !trail.is_drawing);

        crate::native_win::destroy_native_window("gesture_trail_overlay", &mut trail.hwnd_raw);
    }

    #[test]
    fn gesture_trail_uses_wda_none_while_hotzone_indicator_keeps_safe_exclusion() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_NONE};

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut trail = GestureTrailOverlay::default();
        trail.push_points_and_resize(&[
            TrackPoint { x: 200, y: 200 },
            TrackPoint { x: 320, y: 260 },
        ]);
        let mut trail_aff = 0xFFFFu32;
        unsafe {
            GetWindowDisplayAffinity(
                HWND(trail.hwnd_raw as *mut std::ffi::c_void),
                &mut trail_aff,
            )
            .expect("GetWindowDisplayAffinity(gesture_trail)");
        }
        assert_eq!(trail_aff, WDA_NONE.0);
        trail.clear();
        crate::native_win::destroy_native_window("gesture_trail_overlay", &mut trail.hwnd_raw);

        // 1. 开发测试默认策略：手势轨迹与热区指示均默认允许第三方截取 (WDA_NONE)
        crate::capture_visibility::reset_policy_for_test(
            crate::capture_visibility::OverlayCaptureVisibilityPolicy::default(),
        );
        let mut hz = HotZoneIndicatorOverlay::default();
        hz.show_zone(HotZone::TopRight, RectI::new(0, 0, 1920, 1080));
        let mut hz_aff = 0xFFFFu32;
        unsafe {
            GetWindowDisplayAffinity(
                HWND(hz.hwnd_raw as *mut std::ffi::c_void),
                &mut hz_aff,
            )
            .expect("GetWindowDisplayAffinity(hot_zone_indicator)");
        }
        assert_eq!(hz_aff, WDA_NONE.0);

        // 2. 开启 /capture/hideGestureTrailInCapture 后实时热切换至安全防捕获亲和性
        let hide_policy = crate::capture_visibility::OverlayCaptureVisibilityPolicy {
            hide_gesture_trail: true,
            ..Default::default()
        };
        crate::capture_visibility::set_policy_and_reapply(hide_policy);
        unsafe {
            GetWindowDisplayAffinity(
                HWND(hz.hwnd_raw as *mut std::ffi::c_void),
                &mut hz_aff,
            )
            .expect("GetWindowDisplayAffinity(hot_zone_indicator after toggle)");
        }
        let caps = t3k_system::RuntimeCapabilitiesHub::global().snapshot();
        let expected = crate::native_win::resolve_safe_display_affinity(
            true,
            caps.is_remote_session,
            caps.os_build,
        );
        assert_eq!(hz_aff, expected.0);
        crate::capture_visibility::reset_policy_for_test(
            crate::capture_visibility::OverlayCaptureVisibilityPolicy::default(),
        );
        hz.hide();
        crate::native_win::destroy_native_window("hot_zone_indicator", &mut hz.hwnd_raw);
    }

    #[test]
    fn hotzone_indicator_tracks_dynamic_dwell_dpi_scale_and_150ms_pulse_auto_revert() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut hz = HotZoneIndicatorOverlay::default();
        // 默认进度不再写死 0.45，必须为 0.0
        assert_eq!(hz.dwell_progress, 0.0);
        assert!(!hz.is_pulse_active());

        // 1. 传入 200% DPI 显示器尺寸，验证真实消费 dpi_scale 并对齐 main 14 DIP = 28x28px
        hz.show_zone_with_dpi(HotZone::TopRight, RectI::new(0, 0, 3840, 2160), Some(2.0));
        assert!(hz.visible);
        assert_eq!(hz.dpi_scale, 2.0);
        assert_eq!(hz.dwell_progress, 0.0);
        assert_eq!(hz.indicator_rect.width(), 28);
        assert_eq!(hz.indicator_rect.height(), 28);

        // 2. 动态更新驻留进度
        hz.set_dwell_progress(0.35);
        assert!((hz.dwell_progress - 0.35).abs() < 1e-4);
        hz.set_dwell_progress(0.82);
        assert!((hz.dwell_progress - 0.82).abs() < 1e-4);

        // 3. 触发 150ms 脉冲高亮 -> 100ms 时仍处于脉冲态 -> 150ms 时自动复原
        hz.pulse_trigger_at(5_000);
        assert!(hz.pulsed && hz.is_pulse_active());
        assert_eq!(hz.dwell_progress, 1.0);
        assert!(hz.tick_pulse(5_100));
        assert!(hz.pulsed);
        assert!(!hz.tick_pulse(5_150));
        assert!(!hz.pulsed && !hz.is_pulse_active());

        // 4. 隐藏后状态彻底归零
        hz.hide();
        assert!(!hz.visible);
        assert_eq!(hz.dwell_progress, 0.0);
        assert!(!hz.pulsed);
        crate::native_win::destroy_native_window("hot_zone_indicator", &mut hz.hwnd_raw);
    }

    #[test]
    fn hotzone_indicator_graceful_fade_out_and_reentry_cancel() {
        let _ui_guard = crate::native_win::lock_test_ui();
        if crate::theme_sync::OverlayThemeHub::global()
            .capabilities()
            .reduced_motion
        {
            return;
        }
        let mut hz = HotZoneIndicatorOverlay::default();
        hz.show_zone_with_dpi(HotZone::TopRight, RectI::new(0, 0, 1920, 1080), Some(1.0));
        assert!(hz.visible && !hz.is_fading_out());

        // 启动 140ms 优雅淡出，半途不透明度平滑递减
        hz.dismiss_graceful_at(10_000);
        assert!(hz.is_fading_out());
        assert!(hz.tick_fade_out(10_070));
        assert!(hz.visible && hz.last_alpha_byte < HOTZONE_DEFAULT_ALPHA);

        // 淡出中途再次回到同热区：必须立即取消淡出并恢复满不透明，绝不被残留淡出隐藏
        hz.show_zone_with_dpi(HotZone::TopRight, RectI::new(0, 0, 1920, 1080), Some(1.0));
        assert!(hz.visible && !hz.is_fading_out());
        assert_eq!(hz.last_alpha_byte, HOTZONE_DEFAULT_ALPHA);

        // 再次淡出至 140ms 完整结束自动隐藏
        hz.dismiss_graceful_at(20_000);
        assert!(!hz.tick_fade_out(20_140));
        assert!(!hz.visible && !hz.is_fading_out());
        crate::native_win::destroy_native_window("hot_zone_indicator", &mut hz.hwnd_raw);
    }
}
