//! 双轴独立「摇晃鼠标寻光标」四重物理抗误触状态机 (`MouseShakeDetector`)。
//!
//! 四重抗误触机制：
//! 1. X / Y 双轴独立折返追踪：杜绝 45 度斜线直线滑动伪造高频假折返；
//! 2. 单次折返最小摆幅死区 (`>= 32 DIP`)：过滤日常手抖与高回报率微噪；
//! 3. 累计距离门槛 (`>= 400 DIP`) + 平均速度门槛 (`>= 700 DIP/s`) + 停顿断链 (`> 220ms`) + 爆发窗 (`> 750ms`)；
//! 4. 鼠标按键按住拖拽自动静默：框选文字/拖表格/画手势期间 0 误触。

use serde::{Deserialize, Serialize};

/// 摇晃寻光标参数配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseShakeConfig {
    /// 所需有效折返次数 `[3, 20]`，默认 4。
    pub reversal_threshold: i32,
    /// 爆发窗内累计最小移动距离 (DIP) `[100, 2000]`，默认 400。
    pub min_distance_dip: i32,
}

impl Default for MouseShakeConfig {
    fn default() -> Self {
        Self {
            reversal_threshold: MouseShakeDetector::DEFAULT_REVERSAL_THRESHOLD,
            min_distance_dip: MouseShakeDetector::DEFAULT_MIN_DISTANCE_DIP,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct AxisTracker {
    current_dir: i8, // -1 / 0 / +1
    candidate_dir: i8,
    confirmed_travel_dip: f32,
    pending_reversal_dip: f32,
    reversals: i32,
    total_distance_dip: f32,
    window_start_ms: i64,
    last_active_ms: i64,
}

/// 纯状态机双轴独立摇晃寻光标检测器（零堆分配、零系统调用）。
#[derive(Debug, Clone, Default)]
pub struct MouseShakeDetector {
    has_last_sample: bool,
    last_x: i32,
    last_y: i32,
    last_sample_ms: i64,
    x_axis: AxisTracker,
    y_axis: AxisTracker,
}

impl MouseShakeDetector {
    pub const MIN_REVERSAL_THRESHOLD: i32 = 3;
    pub const MAX_REVERSAL_THRESHOLD: i32 = 20;
    pub const DEFAULT_REVERSAL_THRESHOLD: i32 = 4;

    pub const MIN_DISTANCE_DIP_FLOOR: i32 = 100;
    pub const MAX_DISTANCE_DIP_CEILING: i32 = 2000;
    pub const DEFAULT_MIN_DISTANCE_DIP: i32 = 400;

    /// 单次有效方向冲程最小摆幅死区 (DIP)。
    pub const MIN_STROKE_DIP: f32 = 32.0;
    /// 忽略亚像素级传感器微噪。
    pub const MIN_STEP_NOISE_DIP: f32 = 0.5;
    /// 停顿超过 220ms 立即断链清零。
    pub const MAX_SAMPLE_GAP_MS: i64 = 220;
    /// 有效摇晃爆发时间窗上限 (ms)。
    pub const MAX_BURST_WINDOW_MS: i64 = 750;
    /// 持续时长 >= 80ms 时启用速度门槛。
    pub const MIN_SPEED_EVAL_WINDOW_MS: i64 = 80;
    /// 快速甩动最低平均速率 (DIP/s)。
    pub const MIN_AVERAGE_SPEED_DIP_PER_SEC: f32 = 700.0;

    pub const fn new() -> Self {
        Self {
            has_last_sample: false,
            last_x: 0,
            last_y: 0,
            last_sample_ms: 0,
            x_axis: AxisTracker {
                current_dir: 0,
                candidate_dir: 0,
                confirmed_travel_dip: 0.0,
                pending_reversal_dip: 0.0,
                reversals: 0,
                total_distance_dip: 0.0,
                window_start_ms: 0,
                last_active_ms: 0,
            },
            y_axis: AxisTracker {
                current_dir: 0,
                candidate_dir: 0,
                confirmed_travel_dip: 0.0,
                pending_reversal_dip: 0.0,
                reversals: 0,
                total_distance_dip: 0.0,
                window_start_ms: 0,
                last_active_ms: 0,
            },
        }
    }

    #[inline]
    pub fn clamp_reversal_threshold(raw: i32) -> i32 {
        raw.clamp(Self::MIN_REVERSAL_THRESHOLD, Self::MAX_REVERSAL_THRESHOLD)
    }

    #[inline]
    pub fn clamp_min_distance_dip(raw: i32) -> i32 {
        raw.clamp(Self::MIN_DISTANCE_DIP_FLOOR, Self::MAX_DISTANCE_DIP_CEILING)
    }

    /// 彻底清零双轴追踪状态。
    pub fn reset(&mut self) {
        self.has_last_sample = false;
        self.last_x = 0;
        self.last_y = 0;
        self.last_sample_ms = 0;
        self.x_axis = AxisTracker::default();
        self.y_axis = AxisTracker::default();
    }

    /// 推入一条鼠标位移样本；命中四重物理判据时自动重置状态并返回 `true`。
    pub fn feed(
        &mut self,
        x: i32,
        y: i32,
        timestamp_ms: i64,
        dpi_scale: f32,
        mouse_button_down: bool,
        cfg: &MouseShakeConfig,
    ) -> bool {
        if mouse_button_down {
            self.reset();
            return false;
        }

        if !self.has_last_sample {
            self.has_last_sample = true;
            self.last_x = x;
            self.last_y = y;
            self.last_sample_ms = timestamp_ms;
            return false;
        }

        let dt_ms = timestamp_ms.saturating_sub(self.last_sample_ms);
        if !(0..=Self::MAX_SAMPLE_GAP_MS).contains(&dt_ms) {
            self.x_axis = AxisTracker::default();
            self.y_axis = AxisTracker::default();
            self.last_x = x;
            self.last_y = y;
            self.last_sample_ms = timestamp_ms;
            return false;
        }

        let safe_scale = if dpi_scale.is_finite() && dpi_scale >= 0.5 {
            dpi_scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        let dx_dip = (x - self.last_x) as f32 / safe_scale;
        let dy_dip = (y - self.last_y) as f32 / safe_scale;
        self.last_x = x;
        self.last_y = y;
        self.last_sample_ms = timestamp_ms;

        let threshold = Self::clamp_reversal_threshold(cfg.reversal_threshold);
        let min_distance = Self::clamp_min_distance_dip(cfg.min_distance_dip) as f32;

        let hit_x = Self::update_axis(&mut self.x_axis, dx_dip, timestamp_ms, threshold, min_distance);
        let hit_y = Self::update_axis(&mut self.y_axis, dy_dip, timestamp_ms, threshold, min_distance);
        if hit_x || hit_y {
            self.reset();
            return true;
        }
        false
    }

    #[inline]
    pub fn current_max_reversals(&self) -> i32 {
        self.x_axis.reversals.max(self.y_axis.reversals)
    }

    #[inline]
    pub fn current_max_distance_dip(&self) -> f32 {
        self.x_axis
            .total_distance_dip
            .max(self.y_axis.total_distance_dip)
    }

    fn update_axis(
        axis: &mut AxisTracker,
        delta_dip: f32,
        timestamp_ms: i64,
        threshold: i32,
        min_distance_dip: f32,
    ) -> bool {
        let mag = delta_dip.abs();
        if mag < Self::MIN_STEP_NOISE_DIP {
            return false;
        }
        let step_dir: i8 = if delta_dip > 0.0 { 1 } else { -1 };

        if axis.current_dir != 0
            && timestamp_ms.saturating_sub(axis.last_active_ms) > Self::MAX_SAMPLE_GAP_MS
        {
            *axis = AxisTracker::default();
        }

        if axis.current_dir == 0 {
            if axis.candidate_dir != step_dir {
                axis.candidate_dir = step_dir;
                axis.confirmed_travel_dip = mag;
                axis.window_start_ms = timestamp_ms;
            } else {
                axis.confirmed_travel_dip += mag;
            }
            if axis.confirmed_travel_dip >= Self::MIN_STROKE_DIP {
                axis.current_dir = step_dir;
                axis.reversals = 0;
                axis.total_distance_dip = axis.confirmed_travel_dip;
                axis.pending_reversal_dip = 0.0;
                axis.last_active_ms = timestamp_ms;
            }
            return false;
        }

        if step_dir == axis.current_dir {
            axis.pending_reversal_dip = 0.0;
            axis.confirmed_travel_dip += mag;
            axis.total_distance_dip += mag;
            axis.last_active_ms = timestamp_ms;
            return Self::check_triggered(axis, timestamp_ms, threshold, min_distance_dip);
        }

        axis.pending_reversal_dip += mag;
        if axis.pending_reversal_dip < Self::MIN_STROKE_DIP {
            return false;
        }

        if timestamp_ms.saturating_sub(axis.window_start_ms) > Self::MAX_BURST_WINDOW_MS {
            axis.current_dir = step_dir;
            axis.confirmed_travel_dip = axis.pending_reversal_dip;
            axis.pending_reversal_dip = 0.0;
            axis.reversals = 0;
            axis.total_distance_dip = axis.confirmed_travel_dip;
            axis.window_start_ms = timestamp_ms;
            axis.last_active_ms = timestamp_ms;
            return false;
        }

        axis.current_dir = step_dir;
        axis.confirmed_travel_dip = axis.pending_reversal_dip;
        axis.total_distance_dip += axis.pending_reversal_dip;
        axis.pending_reversal_dip = 0.0;
        axis.reversals += 1;
        axis.last_active_ms = timestamp_ms;

        Self::check_triggered(axis, timestamp_ms, threshold, min_distance_dip)
    }

    fn check_triggered(
        axis: &AxisTracker,
        timestamp_ms: i64,
        threshold: i32,
        min_distance_dip: f32,
    ) -> bool {
        if axis.reversals < threshold || axis.total_distance_dip < min_distance_dip {
            return false;
        }
        let elapsed_ms = timestamp_ms.saturating_sub(axis.window_start_ms);
        if elapsed_ms > Self::MAX_BURST_WINDOW_MS {
            return false;
        }
        if elapsed_ms >= Self::MIN_SPEED_EVAL_WINDOW_MS {
            let avg_speed = (axis.total_distance_dip * 1000.0) / (elapsed_ms as f32);
            if avg_speed < Self::MIN_AVERAGE_SPEED_DIP_PER_SEC {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_horizontal_shake_triggers_while_micro_jitter_slow_move_pause_and_drag_do_not() {
        let cfg = MouseShakeConfig::default();

        // 1. 合法快速水平来回摇晃：每步 120 DIP，间隔 40ms -> 5 段共 600 DIP / 200ms = 3000 DIP/s，4 次折返
        let mut det = MouseShakeDetector::new();
        let points = [(0, 100), (120, 100), (0, 100), (120, 100), (0, 100), (120, 100)];
        let mut triggered = false;
        for (idx, &(x, y)) in points.iter().enumerate() {
            if det.feed(x, y, 1000 + (idx as i64) * 40, 1.0, false, &cfg) {
                triggered = true;
            }
        }
        assert!(triggered, "fast horizontal shake should trigger");

        // 2. 小于 32 DIP 死区的微抖动：永不触发
        let mut jitter = MouseShakeDetector::new();
        for i in 0..20 {
            let x = if i % 2 == 0 { 0 } else { 20 };
            assert!(!jitter.feed(x, 100, 1000 + i * 20, 1.0, false, &cfg));
        }

        // 3. 停顿超过 220ms 断链重置：不触发
        let mut paused = MouseShakeDetector::new();
        let mut t = 1000i64;
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 3 {
                t += 260;
            } else {
                t += 40;
            }
            assert!(!paused.feed(x, y, t, 1.0, false, &cfg));
        }

        // 4. 慢速移动（< 700 DIP/s 或超时 > 750ms）：不触发
        let mut slow = MouseShakeDetector::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            assert!(!slow.feed(x, y, 1000 + (i as i64) * 200, 1.0, false, &cfg));
        }

        // 5. 按键按住拖拽期间 100% 静默
        let mut dragging = MouseShakeDetector::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            assert!(!dragging.feed(x, y, 1000 + (i as i64) * 40, 1.0, true, &cfg));
        }
    }

    #[test]
    fn diagonal_straight_line_and_vertical_shake_respect_independent_axes() {
        let cfg = MouseShakeConfig::default();

        // 45 度斜线直线滑动绝不触发
        let mut diag = MouseShakeDetector::new();
        for i in 0..20 {
            assert!(!diag.feed(i * 40, i * 40, 1000 + i64::from(i) * 20, 1.0, false, &cfg));
        }

        // 垂直 Y 轴独立快速摇晃应正常触发
        let mut vert = MouseShakeDetector::new();
        let y_pts = [(100, 0), (100, 120), (100, 0), (100, 120), (100, 0), (100, 120)];
        let mut hit = false;
        for (i, &(x, y)) in y_pts.iter().enumerate() {
            if vert.feed(x, y, 1000 + (i as i64) * 40, 1.0, false, &cfg) {
                hit = true;
            }
        }
        assert!(hit, "fast vertical shake on independent Y axis should trigger");
    }
}
