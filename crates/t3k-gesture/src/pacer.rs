//! 1000Hz–8000Hz 鼠标热路径零堆分配采样步调控制与物理刷新率感知 QPC 节拍器。
//!
//! 严格对照原 C++ `src/gesture/GesturePacer.{h,cpp}` 与性能红线：
//! - 热路径 **100% 零堆分配**（固定栈数组 `[MonitorCacheSlot; 8]` 与 `[HighRateSample; 256]`）；
//! - **绝不调用 `trimWorkingSet`**；
//! - 三态状态机 `Idle` (0% CPU) / `Active` (锁步 60Hz–360Hz) / `Fadeout` + 漂移补偿防帧爆发。

use crate::constants::{
    DEFAULT_DISPLAY_REFRESH_HZ, DEFAULT_MICRO_SPIN_BUDGET_US, HIGH_RATE_SAMPLE_RING_CAP,
    MAX_CACHED_MONITORS, MAX_DISPLAY_REFRESH_HZ, MIN_DISPLAY_REFRESH_HZ,
};
use crate::geometry::{ScreenRect, TrackPoint};

/// 渲染节拍器三态状态机。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GesturePacerState {
    #[default]
    Idle = 0,
    Active = 1,
    Fadeout = 2,
}

/// 单块显示器硬件节拍元数据。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayPacingInfo {
    pub monitor_id: usize,
    pub rc_monitor: ScreenRect,
    pub rc_work: ScreenRect,
    pub refresh_rate_hz: u32,
    pub frame_period_ticks: u64,
    pub frame_period_ms: f64,
    pub dpi_scale: f32,
}

impl Default for DisplayPacingInfo {
    fn default() -> Self {
        Self {
            monitor_id: 0,
            rc_monitor: ScreenRect::default(),
            rc_work: ScreenRect::default(),
            refresh_rate_hz: DEFAULT_DISPLAY_REFRESH_HZ,
            frame_period_ticks: 0,
            frame_period_ms: 1000.0 / DEFAULT_DISPLAY_REFRESH_HZ as f64,
            dpi_scale: 1.0,
        }
    }
}

/// 节拍器帧呈现指标与遥测统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GesturePacerStats {
    pub target_deadline_qpc: u64,
    pub actual_present_qpc: u64,
    pub phase_jitter_us: i64,
    pub active_refresh_rate_hz: u32,
    pub dropped_or_hitched_frames: u32,
    pub ingested_high_rate_samples: u64,
    pub coalesced_high_rate_samples: u64,
}

/// 热路径高频采样点（Copy + 无堆分配）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HighRateSample {
    pub pt: TrackPoint,
    pub timestamp_qpc: u64,
}

/// 1000Hz–8000Hz 热路径零堆分配步调与显示器刷新率节拍控制器。
pub struct GesturePacer {
    cache: [Option<DisplayPacingInfo>; MAX_CACHED_MONITORS],
    cache_count: usize,
    active_pacing: Option<DisplayPacingInfo>,
    state: GesturePacerState,
    refresh_rate_hz: u32,
    qpc_freq: u64,
    frame_period_ticks: u64,
    frame_period_us: f64,
    frame_period_ms: f64,
    spin_budget_ticks: u64,
    target_deadline_qpc: u64,
    first_frame_of_stroke: bool,
    stats: GesturePacerStats,
    /// 固定 256 槽栈上采样环，吸收 8000Hz 电竞鼠输入风暴并实现零堆分配步调合并。
    sample_ring: [HighRateSample; HIGH_RATE_SAMPLE_RING_CAP],
    ring_head: usize,
    ring_tail: usize,
    last_accepted_sample: Option<HighRateSample>,
    min_sample_interval_ticks: u64,
    min_sample_dist_sq: i64,
}

impl Default for GesturePacer {
    fn default() -> Self {
        Self::new(10_000_000)
    }
}

impl GesturePacer {
    /// 以指定 QPC 频率构造节拍器（生产可传入真实 `QueryPerformanceFrequency`，默认 10MHz）。
    pub fn new(qpc_freq: u64) -> Self {
        let safe_freq = qpc_freq.max(1_000);
        let mut pacer = Self {
            cache: [None; MAX_CACHED_MONITORS],
            cache_count: 0,
            active_pacing: None,
            state: GesturePacerState::Idle,
            refresh_rate_hz: 144,
            qpc_freq: safe_freq,
            frame_period_ticks: 0,
            frame_period_us: 0.0,
            frame_period_ms: 0.0,
            spin_budget_ticks: 0,
            target_deadline_qpc: 0,
            first_frame_of_stroke: true,
            stats: GesturePacerStats::default(),
            sample_ring: [HighRateSample::default(); HIGH_RATE_SAMPLE_RING_CAP],
            ring_head: 0,
            ring_tail: 0,
            last_accepted_sample: None,
            min_sample_interval_ticks: safe_freq / 1000, // 8000Hz 下合并至 <= 1000Hz 有效视觉步调
            min_sample_dist_sq: 4,                       // 2px 最小步长平方
        };
        pacer.set_refresh_rate(144);
        pacer.set_micro_spin_budget_us(DEFAULT_MICRO_SPIN_BUDGET_US);
        pacer
    }

    /// 获取当前硬件单调 QPC 计数值。
    pub fn query_qpc_now() -> u64 {
        #[cfg(windows)]
        {
            use windows::Win32::System::Performance::QueryPerformanceCounter;
            let mut val = 0i64;
            // SAFETY: 传入有效堆栈指针调用标准 Win32 QPC 查询。
            let _ = unsafe { QueryPerformanceCounter(&mut val) };
            val.max(0) as u64
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// 注册或刷新一块显示器到 L2 静态缓存槽（0 堆分配）。
    pub fn upsert_monitor_cache(&mut self, mut info: DisplayPacingInfo) {
        let clamped_hz = info
            .refresh_rate_hz
            .clamp(MIN_DISPLAY_REFRESH_HZ, MAX_DISPLAY_REFRESH_HZ);
        info.refresh_rate_hz = clamped_hz;
        info.frame_period_ticks = (self.qpc_freq / clamped_hz as u64).max(1);
        info.frame_period_ms = 1000.0 / clamped_hz as f64;

        for slot in self.cache.iter_mut().take(self.cache_count) {
            if let Some(existing) = slot
                && existing.monitor_id == info.monitor_id
            {
                *existing = info;
                return;
            }
        }
        if self.cache_count < MAX_CACHED_MONITORS {
            self.cache[self.cache_count] = Some(info);
            self.cache_count += 1;
        }
    }

    /// L1 活跃屏幕包围盒命中（<1ns）-> L2 静态快表命中，绝不触发堆分配。
    pub fn get_pacing_for_point(&mut self, pt: TrackPoint) -> Option<DisplayPacingInfo> {
        if let Some(active) = self.active_pacing
            && active.rc_monitor.contains(pt)
        {
            return Some(active);
        }
        for slot in self.cache.iter().take(self.cache_count) {
            if let Some(info) = *slot
                && info.rc_monitor.contains(pt)
            {
                self.active_pacing = Some(info);
                self.set_refresh_rate(info.refresh_rate_hz);
                return Some(info);
            }
        }
        None
    }

    /// 收到 `WM_DISPLAYCHANGE` 时失效全部缓存。
    pub fn invalidate_cache(&mut self) {
        self.cache = [None; MAX_CACHED_MONITORS];
        self.cache_count = 0;
        self.active_pacing = None;
    }

    pub fn set_refresh_rate(&mut self, refresh_rate_hz: u32) {
        let clamped = refresh_rate_hz.clamp(MIN_DISPLAY_REFRESH_HZ, MAX_DISPLAY_REFRESH_HZ);
        self.refresh_rate_hz = clamped;
        self.frame_period_ticks = (self.qpc_freq / clamped as u64).max(1);
        self.frame_period_ms = 1000.0 / clamped as f64;
        self.frame_period_us = self.frame_period_ms * 1000.0;
        self.stats.active_refresh_rate_hz = clamped;
    }

    pub fn set_micro_spin_budget_us(&mut self, budget_us: u32) {
        self.spin_budget_ticks = self.microseconds_to_ticks(budget_us.clamp(50, 2000) as i64) as u64;
    }

    pub const fn state(&self) -> GesturePacerState {
        self.state
    }

    pub const fn refresh_rate(&self) -> u32 {
        self.refresh_rate_hz
    }

    pub const fn frame_period_ticks(&self) -> u64 {
        self.frame_period_ticks
    }

    pub const fn frame_period_ms(&self) -> f64 {
        self.frame_period_ms
    }

    pub const fn stats(&self) -> &GesturePacerStats {
        &self.stats
    }

    pub const fn ticks_to_microseconds(&self, ticks: i64) -> i64 {
        ((ticks as i128 * 1_000_000) / self.qpc_freq as i128) as i64
    }

    pub const fn microseconds_to_ticks(&self, us: i64) -> i64 {
        ((us as i128 * self.qpc_freq as i128) / 1_000_000) as i64
    }

    /// 开始新一笔手势：进入 Active 态，首帧 0ms 即刻呈现，清空高频缓冲环。
    pub fn begin_stroke(&mut self, now_qpc: u64) {
        self.state = GesturePacerState::Active;
        self.first_frame_of_stroke = true;
        self.target_deadline_qpc = now_qpc;
        self.ring_head = 0;
        self.ring_tail = 0;
        self.last_accepted_sample = None;
    }

    /// 结束绘制进入硬件淡出阶段。
    pub fn begin_fadeout(&mut self, now_qpc: u64, target_hz: u32) {
        if target_hz > 0 {
            self.set_refresh_rate(target_hz);
        }
        self.state = GesturePacerState::Fadeout;
        self.first_frame_of_stroke = false;
        self.target_deadline_qpc = now_qpc.saturating_add(self.frame_period_ticks);
    }

    /// 归零休眠：Idle 态 0% CPU。
    pub fn set_idle(&mut self) {
        self.state = GesturePacerState::Idle;
        self.first_frame_of_stroke = true;
        self.target_deadline_qpc = 0;
        self.ring_head = 0;
        self.ring_tail = 0;
        self.last_accepted_sample = None;
    }

    /// 1000Hz–8000Hz 热路径零堆分配输入吸收：
    /// 若与上一采样点位移不足或时间间隔小于步调窗口，执行原位合并（Coalesce）避免下游拥堵；
    /// 环满时覆写最旧槽位保持常数内存与零分配。
    pub fn ingest_high_rate_point(&mut self, pt: TrackPoint, timestamp_qpc: u64) -> bool {
        self.stats.ingested_high_rate_samples += 1;
        if let Some(prev) = self.last_accepted_sample {
            let dx = (pt.x - prev.pt.x) as i64;
            let dy = (pt.y - prev.pt.y) as i64;
            let dist_sq = dx * dx + dy * dy;
            let dt = timestamp_qpc.saturating_sub(prev.timestamp_qpc);
            if dist_sq < self.min_sample_dist_sq && dt < self.min_sample_interval_ticks {
                self.stats.coalesced_high_rate_samples += 1;
                return false;
            }
        }
        let sample = HighRateSample { pt, timestamp_qpc };
        self.last_accepted_sample = Some(sample);
        self.sample_ring[self.ring_tail] = sample;
        self.ring_tail = (self.ring_tail + 1) & (HIGH_RATE_SAMPLE_RING_CAP - 1);
        if self.ring_tail == self.ring_head {
            self.ring_head = (self.ring_head + 1) & (HIGH_RATE_SAMPLE_RING_CAP - 1);
        }
        true
    }

    /// 从固定环弹出一个已步调化的采样点（0 堆分配）。
    pub fn pop_paced_sample(&mut self) -> Option<HighRateSample> {
        if self.ring_head == self.ring_tail {
            return None;
        }
        let item = self.sample_ring[self.ring_head];
        self.ring_head = (self.ring_head + 1) & (HIGH_RATE_SAMPLE_RING_CAP - 1);
        Some(item)
    }

    /// 判断在给定 QPC 时刻是否应立即提交帧；若滞后超过 2 帧自动重锚定防帧爆发。
    pub fn evaluate_frame_present(&mut self, now_qpc: u64) -> bool {
        if self.state == GesturePacerState::Idle {
            return false;
        }
        if self.first_frame_of_stroke {
            self.first_frame_of_stroke = false;
            self.stats.target_deadline_qpc = now_qpc;
            self.stats.actual_present_qpc = now_qpc;
            self.stats.phase_jitter_us = 0;
            self.target_deadline_qpc = now_qpc.saturating_add(self.frame_period_ticks);
            return true;
        }
        if now_qpc < self.target_deadline_qpc {
            return false;
        }
        let jitter_ticks = (now_qpc - self.target_deadline_qpc) as i64;
        self.stats.target_deadline_qpc = self.target_deadline_qpc;
        self.stats.actual_present_qpc = now_qpc;
        self.stats.phase_jitter_us = self.ticks_to_microseconds(jitter_ticks);

        // 防帧爆发（Anti-Bursting）：若因调度毛刺落后 >= 2 帧周期，重锚定到 now + period
        if now_qpc.saturating_sub(self.target_deadline_qpc) >= self.frame_period_ticks * 2 {
            self.stats.dropped_or_hitched_frames += 1;
            self.target_deadline_qpc = now_qpc.saturating_add(self.frame_period_ticks);
        } else {
            self.target_deadline_qpc = self
                .target_deadline_qpc
                .saturating_add(self.frame_period_ticks);
        }
        true
    }

    /// 计算距离下一帧截止点还需等待的毫秒数（0 表示应进入微自旋或立即提交）。
    pub fn compute_wait_ms(&self, now_qpc: u64) -> u32 {
        if self.state == GesturePacerState::Idle || self.first_frame_of_stroke {
            return 0;
        }
        if now_qpc >= self.target_deadline_qpc {
            return 0;
        }
        let rem_ticks = self.target_deadline_qpc - now_qpc;
        if rem_ticks <= self.spin_budget_ticks {
            return 0;
        }
        let sleep_ticks = rem_ticks - self.spin_budget_ticks;
        let ms = (self.ticks_to_microseconds(sleep_ticks as i64) / 1000).max(0);
        ms as u32
    }
}
