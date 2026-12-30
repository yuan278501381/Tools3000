//! 截图智能选区捕捉防闪烁状态机与物理弹簧原语 (`detection_motion.rs`, SSOT)。
//!
//! 1:1 对齐 `main:src/capture/CaptureDetectionMotion.h`：
//! 1. 临界阻尼弹簧积分器：
//!    - 滚轮/Tab 主动切父子层级：`stiffness = 3200.0`, `damping = 114.0`（~65ms 达 90%+，零过冲）；
//!    - 缝隙确认大面积扩张微过渡：`stiffness = 7200.0`, `damping = 171.0`（~45ms 达 92%+，柔化白光硬闪）；
//!    - 真实 QPC 流逝时间钳制与 `<= 4ms` 子步进保护，彻底杜绝掉帧粘滞与大 dt 数值发散；
//! 2. 第 1 层：非对称缝隙扩张滞后 (`45ms` Gap-Bridge Dwell) + 异步在途粗框推迟 (`350ms`) + 部分超时扩张忽略；
//! 3. 第 2 层：光标速度感知节流 (`2400/1100 px/s` 迟滞门控 + `80ms` 衰减 + `120ms` 测速基线重置)；
//! 4. 第 3 层：`40ms` 悬停防抖 + `12 DIP` 用户层级短距锁定滞回 (`6 DIP` 框容差)；
//! 5. 第 4 层：`150ms` 多层级边界迟滞抗抖滤波器（抑制 A->B->A 嵌套往返闪烁，兄弟卡片与 `#488` 边缘磁吸 0ms 瞬切）。

use t3k_graphics::{RectF, RectI};

use crate::element_detector::{
    ASYNC_REFINE_AWAIT_FALLBACK_MS, ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS, DetectedCandidateKind,
    DetectedElementCandidate, SPATIAL_DEADZONE_DIP,
};

// ── 临界阻尼弹簧常量 ─────────────────────────────────────────────────────────

/// 滚轮/Tab 主动切换父子层级的高刚度临界阻尼弹簧刚度。
pub const HIERARCHY_SPRING_STIFFNESS: f32 = 3200.0;
/// 滚轮/Tab 主动切换父子层级的高刚度临界阻尼弹簧阻尼系数 (`zeta ~= 1.008`)。
pub const HIERARCHY_SPRING_DAMPING: f32 = 114.0;

/// 缝隙停留确认后的大面积扩张极速光学防闪微过渡弹簧刚度。
pub const EXPANSION_SPRING_STIFFNESS: f32 = 7200.0;
/// 缝隙停留确认后的大面积扩张极速光学防闪微过渡弹簧阻尼系数 (`zeta ~= 1.008`)。
pub const EXPANSION_SPRING_DAMPING: f32 = 171.0;

pub const SPRING_MIN_DT_SECONDS: f32 = 0.001;
pub const SPRING_MAX_DT_SECONDS: f32 = 0.050;
pub const SPRING_DEFAULT_FIRST_FRAME_DT_SECONDS: f32 = 0.016;
pub const SPRING_MAX_SUB_STEP_SECONDS: f32 = 0.004;
pub const SPRING_POSITION_EPSILON: f32 = 0.6;
pub const SPRING_VELOCITY_EPSILON: f32 = 18.0;

/// 跨入新顶层窗口且同步探测仅返回整窗/任务栏粗框时的异步 UIA 极短宽限时间（毫秒）。
pub const CROSS_WINDOW_COARSE_DEFER_MS: u32 = 14;

// ── 第 1 层：非对称缝隙扩张滞后 (Gap-Bridge Hysteresis) ───────────────────────

pub const EXPANSION_DWELL_MS: u32 = 45;
pub const MOTION_ASYNC_REFINE_AWAIT_FALLBACK_MS: u32 = ASYNC_REFINE_AWAIT_FALLBACK_MS;
pub const MOTION_ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS: u32 = ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS;
pub const EXPANSION_DWELL_RECHECK_MS: u32 = 20;
pub const EXPANSION_AREA_RATIO_THRESHOLD: f64 = 2.6;
pub const EXPANSION_MIN_TARGET_AREA_PX2: i64 = 19_200; // 160x120
pub const EXPANSION_CONTAINMENT_THRESHOLD: f64 = 0.68;
pub const DWELL_COMMIT_MAX_SPEED_PX_PER_SEC: f32 = 650.0;
pub const DWELL_IDLE_COMMIT_MS: f64 = 30.0;

// ── 第 2 层：光标速度感知节流 (Velocity-Aware Motion Gate) ───────────────────

pub const FAST_SWEEP_ENTER_SPEED_PX_PER_SEC: f32 = 2400.0;
pub const FAST_SWEEP_EXIT_SPEED_PX_PER_SEC: f32 = 1100.0;
pub const FAST_SWEEP_SETTLE_MS: u32 = 20;
pub const FAST_SWEEP_IDLE_SETTLE_MS: f64 = 20.0;
pub const VELOCITY_DECAY_WINDOW_MS: f64 = 80.0;
pub const VELOCITY_RESET_GAP_MS: f64 = 120.0;

// ── 第 3 层：温和悬停防抖 + 12 DIP 滚轮层级短距锁定滞回 ──────────────────────

pub const HOVER_PROBE_DEBOUNCE_MS: u32 = 40;
pub const HOVER_DEBOUNCE_SPEED_DIP_PER_SEC: f32 = 420.0;
pub const HOVER_MICRO_JITTER_DIP: f32 = SPATIAL_DEADZONE_DIP;
pub const HIERARCHY_UNLOCK_DISTANCE_DIP: f32 = 12.0;
pub const HIERARCHY_LOCK_GUARD_MARGIN_DIP: i32 = 6;

// ── 第 4 层：150ms 多层级边界迟滞抗抖滤波器 ──────────────────────────────────

pub const OSCILLATION_GUARD_WINDOW_MS: f64 = 150.0;
pub const OSCILLATION_NEAR_COINCIDENT_IOU: f64 = 0.85;
pub const OSCILLATION_NESTED_CONTAINMENT_THRESHOLD: f64 = 0.85;
pub const OSCILLATION_SIBLING_DISJOINT_IOU: f64 = 0.25;
pub const OSCILLATION_PREV_MATCH_IOU: f64 = 0.85;
pub const OSCILLATION_BOUNDARY_MARGIN_DIP: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorDetectionAction {
    ApplySyncImmediately,
    KeepActiveAwaitAsync,
    DeferCrossWindowCoarse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefinedCandidateDecision {
    ApplyImmediately,
    DeferExpansionDwell,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CursorDetectionContext {
    pub allow_async_refine: bool,
    pub has_valid_overlay_hwnd: bool,
    pub has_top_window: bool,
    pub same_top_window: bool,
    pub has_active_visual_rect: bool,
    pub has_async_refined_active: bool,
    pub sync_only_coarse_window: bool,
}

/// 判定候选栈是否仅包含窗口/显示器级粗框（不含 Win32Child / UiaElement / VisionRegion）。
#[inline]
pub fn is_coarse_window_only_candidates(candidates: &[DetectedElementCandidate]) -> bool {
    let Some(first) = candidates.first() else {
        return true;
    };
    !matches!(
        first.kind,
        DetectedCandidateKind::Win32Child
            | DetectedCandidateKind::UiaElement
            | DetectedCandidateKind::VisionRegion
    )
}

/// 决定同步粗框探测的视觉过渡动作：同顶层窗等待异步 UIA、跨窗短时宽限，绝不 0ms 瞬闪整窗。
#[inline]
pub const fn decide_cursor_detection_transition(
    ctx: &CursorDetectionContext,
) -> CursorDetectionAction {
    if !ctx.allow_async_refine
        || !ctx.has_valid_overlay_hwnd
        || !ctx.has_top_window
        || !ctx.has_active_visual_rect
        || !ctx.sync_only_coarse_window
    {
        return CursorDetectionAction::ApplySyncImmediately;
    }
    if ctx.same_top_window {
        CursorDetectionAction::KeepActiveAwaitAsync
    } else {
        CursorDetectionAction::DeferCrossWindowCoarse
    }
}

/// 轻量纯值光标速率追踪器（外部提供单调毫秒时钟，零 Win32 全局依赖，100% 可单测）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CursorVelocityTracker {
    pub has_sample: bool,
    pub last_pt: (i32, i32),
    pub last_sample_ms: f64,
    pub smoothed_speed_px_per_sec: f32,
    pub fast_sweeping: bool,
}

impl CursorVelocityTracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, screen_pt: (i32, i32), now_ms: f64) -> f32 {
        if !self.has_sample || now_ms < self.last_sample_ms {
            self.has_sample = true;
            self.last_pt = screen_pt;
            self.last_sample_ms = now_ms;
            self.smoothed_speed_px_per_sec = 0.0;
            self.fast_sweeping = false;
            return 0.0;
        }

        let dt_ms = now_ms - self.last_sample_ms;
        if dt_ms <= 0.0 {
            return self.smoothed_speed_px_per_sec;
        }

        let dx = (screen_pt.0 - self.last_pt.0) as f64;
        let dy = (screen_pt.1 - self.last_pt.1) as f64;
        let dist = dx.hypot(dy);

        self.last_pt = screen_pt;
        self.last_sample_ms = now_ms;

        if dt_ms >= VELOCITY_RESET_GAP_MS {
            self.smoothed_speed_px_per_sec = (dist * 1000.0 / dt_ms) as f32;
        } else {
            let safe_dt_ms = dt_ms.max(2.0);
            let inst_speed = (dist * 1000.0 / safe_dt_ms) as f32;
            const EMA_ALPHA: f32 = 0.55;
            self.smoothed_speed_px_per_sec =
                self.smoothed_speed_px_per_sec * (1.0 - EMA_ALPHA) + inst_speed * EMA_ALPHA;
        }

        if !self.fast_sweeping && self.smoothed_speed_px_per_sec >= FAST_SWEEP_ENTER_SPEED_PX_PER_SEC
        {
            self.fast_sweeping = true;
        } else if self.fast_sweeping
            && self.smoothed_speed_px_per_sec <= FAST_SWEEP_EXIT_SPEED_PX_PER_SEC
        {
            self.fast_sweeping = false;
        }
        self.smoothed_speed_px_per_sec
    }

    #[inline]
    pub fn idle_duration_ms(&self, now_ms: f64) -> f64 {
        if !self.has_sample || now_ms <= self.last_sample_ms {
            return 0.0;
        }
        now_ms - self.last_sample_ms
    }

    #[inline]
    pub fn decayed_speed(&self, now_ms: f64) -> f32 {
        if !self.has_sample {
            return 0.0;
        }
        let idle = self.idle_duration_ms(now_ms);
        if idle >= VELOCITY_DECAY_WINDOW_MS {
            return 0.0;
        }
        let factor = (1.0 - idle / VELOCITY_DECAY_WINDOW_MS) as f32;
        self.smoothed_speed_px_per_sec * factor
    }
}

/// 判定新候选是否为「精细控件划过缝隙跌落至外层大容器」的大幅面积扩张。
pub fn is_significant_expansion_fallback(
    current_rect: RectI,
    next_candidate: &DetectedElementCandidate,
) -> bool {
    let cur_w = (current_rect.right as i64) - (current_rect.left as i64);
    let cur_h = (current_rect.bottom as i64) - (current_rect.top as i64);
    let next_w = (next_candidate.rect.right as i64) - (next_candidate.rect.left as i64);
    let next_h = (next_candidate.rect.bottom as i64) - (next_candidate.rect.top as i64);
    if cur_w <= 0 || cur_h <= 0 || next_w <= 0 || next_h <= 0 {
        return false;
    }

    let cur_area = cur_w * cur_h;
    let next_area = next_w * next_h;
    if next_area < EXPANSION_MIN_TARGET_AREA_PX2 {
        return false;
    }
    if (next_area as f64) < (cur_area as f64) * EXPANSION_AREA_RATIO_THRESHOLD {
        return false;
    }

    let inter_l = current_rect.left.max(next_candidate.rect.left) as i64;
    let inter_t = current_rect.top.max(next_candidate.rect.top) as i64;
    let inter_r = current_rect.right.min(next_candidate.rect.right) as i64;
    let inter_b = current_rect.bottom.min(next_candidate.rect.bottom) as i64;
    let inter_area = if inter_r > inter_l && inter_b > inter_t {
        (inter_r - inter_l) * (inter_b - inter_t)
    } else {
        0
    };
    let contained_ratio = (inter_area as f64) / (cur_area as f64);

    let is_coarse_or_container = next_candidate.is_container_fallback
        || matches!(
            next_candidate.kind,
            DetectedCandidateKind::WindowClient
                | DetectedCandidateKind::WindowFrame
                | DetectedCandidateKind::MonitorDisplay
                | DetectedCandidateKind::VirtualDesktop
        );

    contained_ratio >= EXPANSION_CONTAINMENT_THRESHOLD || is_coarse_or_container
}

/// 仲裁单次候选提交：同顶层窗大幅扩张回退外层容器走 `45ms` 缝隙滞后，其余 0ms 瞬切。
pub fn decide_refined_candidate_commit(
    same_top_window: bool,
    current_rect: RectI,
    next_candidates: &[DetectedElementCandidate],
    selected_index: usize,
    bypass_expansion_dwell: bool,
) -> RefinedCandidateDecision {
    if bypass_expansion_dwell || !same_top_window || next_candidates.is_empty() {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    if !current_rect.is_valid() {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    let idx = if selected_index < next_candidates.len() {
        selected_index
    } else {
        0
    };
    let chosen = &next_candidates[idx];
    let next_rect = chosen.rect;
    let same_rect = (current_rect.left - next_rect.left).abs() <= 2
        && (current_rect.top - next_rect.top).abs() <= 2
        && (current_rect.right - next_rect.right).abs() <= 2
        && (current_rect.bottom - next_rect.bottom).abs() <= 2;
    if same_rect {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    if is_significant_expansion_fallback(current_rect, chosen) {
        RefinedCandidateDecision::DeferExpansionDwell
    } else {
        RefinedCandidateDecision::ApplyImmediately
    }
}

/// 缝隙扩张滞后定时器到期仲裁：满 `required_dwell_ms` 且光标停稳或减速后提交。
#[inline]
pub fn should_commit_deferred_expansion(
    now_ms: f64,
    dwell_started_ms: f64,
    tracker: &CursorVelocityTracker,
    required_dwell_ms: u32,
) -> bool {
    if now_ms - dwell_started_ms < required_dwell_ms as f64 {
        return false;
    }
    tracker.idle_duration_ms(now_ms) >= DWELL_IDLE_COMMIT_MS
        || tracker.decayed_speed(now_ms) <= DWELL_COMMIT_MAX_SPEED_PX_PER_SEC
}

/// 判定扩张滞后到期时是否因同窗异步 UIA 在途而推迟粗框回退（上限 `350ms`）。
#[inline]
pub fn should_defer_coarse_fallback_while_async_in_flight(
    pending_async_refine_gen: u64,
    has_async_refined_active: bool,
    pending_candidates: &[DetectedElementCandidate],
    now_ms: f64,
    dwell_started_ms: f64,
) -> bool {
    if pending_async_refine_gen == 0 || !has_async_refined_active {
        return false;
    }
    if !is_coarse_window_only_candidates(pending_candidates) {
        return false;
    }
    (now_ms - dwell_started_ms) < MOTION_ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS as f64
}

/// 判定部分超时 DFS 返回的大幅扩张半成品是否应忽略，保持当前稳定精细框。
pub fn should_ignore_partial_timeout_expansion(
    is_partial_timeout: bool,
    same_top_window: bool,
    has_async_refined_active: bool,
    prefer_window_frame: bool,
    current_rect: RectI,
    candidates: &[DetectedElementCandidate],
    selected_index: usize,
) -> bool {
    if !is_partial_timeout
        || !same_top_window
        || !has_async_refined_active
        || prefer_window_frame
        || candidates.is_empty()
    {
        return false;
    }
    let idx = if selected_index < candidates.len() {
        selected_index
    } else {
        0
    };
    is_significant_expansion_fallback(current_rect, &candidates[idx])
}

/// 基于真实 QPC 计数差计算并安全钳制单帧步长 `dt`（秒）。
#[inline]
pub fn compute_clamped_qpc_dt_seconds(now_qpc: i64, prev_qpc: i64, freq_qpc: i64) -> f32 {
    if prev_qpc <= 0 || freq_qpc <= 0 || now_qpc <= prev_qpc {
        return SPRING_DEFAULT_FIRST_FRAME_DT_SECONDS;
    }
    let raw_dt = (now_qpc - prev_qpc) as f64 / freq_qpc as f64;
    raw_dt.clamp(SPRING_MIN_DT_SECONDS as f64, SPRING_MAX_DT_SECONDS as f64) as f32
}

/// 单轴临界阻尼弹簧步进（支持自定义刚度/阻尼 + `<= 4ms` 子步切分防发散）。
pub fn step_selection_spring_axis_with_params(
    pos: &mut f32,
    target: f32,
    vel: &mut f32,
    dt_seconds: f32,
    stiffness: f32,
    damping: f32,
) -> bool {
    let clamped_dt = dt_seconds.clamp(SPRING_MIN_DT_SECONDS, SPRING_MAX_DT_SECONDS);
    let sub_steps = ((clamped_dt / SPRING_MAX_SUB_STEP_SECONDS).ceil() as i32).max(1);
    let h = clamped_dt / (sub_steps as f32);

    for _ in 0..sub_steps {
        let force = -stiffness * (*pos - target) - damping * (*vel);
        *vel += force * h;
        *pos += *vel * h;
    }

    if (*pos - target).abs() < SPRING_POSITION_EPSILON && vel.abs() < SPRING_VELOCITY_EPSILON {
        *pos = target;
        *vel = 0.0;
        true
    } else {
        false
    }
}

/// 单轴临界阻尼弹簧步进（默认采用滚轮层级切换刚度 `3200` / 阻尼 `114`）。
#[inline]
pub fn step_selection_spring_axis(
    pos: &mut f32,
    target: f32,
    vel: &mut f32,
    dt_seconds: f32,
) -> bool {
    step_selection_spring_axis_with_params(
        pos,
        target,
        vel,
        dt_seconds,
        HIERARCHY_SPRING_STIFFNESS,
        HIERARCHY_SPRING_DAMPING,
    )
}

/// 四边矩形临界阻尼弹簧步进（自定义刚度/阻尼）；四边全部收敛落位返回 `true`。
pub fn step_selection_spring_rect_with_params(
    current: &mut RectF,
    target: RectF,
    velocity: &mut RectF,
    dt_seconds: f32,
    stiffness: f32,
    damping: f32,
) -> bool {
    let l_ok = step_selection_spring_axis_with_params(
        &mut current.left,
        target.left,
        &mut velocity.left,
        dt_seconds,
        stiffness,
        damping,
    );
    let t_ok = step_selection_spring_axis_with_params(
        &mut current.top,
        target.top,
        &mut velocity.top,
        dt_seconds,
        stiffness,
        damping,
    );
    let r_ok = step_selection_spring_axis_with_params(
        &mut current.right,
        target.right,
        &mut velocity.right,
        dt_seconds,
        stiffness,
        damping,
    );
    let b_ok = step_selection_spring_axis_with_params(
        &mut current.bottom,
        target.bottom,
        &mut velocity.bottom,
        dt_seconds,
        stiffness,
        damping,
    );
    if l_ok && t_ok && r_ok && b_ok {
        *current = target;
        *velocity = RectF::default();
        true
    } else {
        false
    }
}

/// 四边矩形临界阻尼弹簧步进（默认采用层级切换参数 `3200/114`）。
#[inline]
pub fn step_selection_spring_rect(
    current: &mut RectF,
    target: RectF,
    velocity: &mut RectF,
    dt_seconds: f32,
) -> bool {
    step_selection_spring_rect_with_params(
        current,
        target,
        velocity,
        dt_seconds,
        HIERARCHY_SPRING_STIFFNESS,
        HIERARCHY_SPRING_DAMPING,
    )
}

/// 高层临界阻尼矩形弹簧动画器（供 `live_window` 渲染循环一键接线）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionSpringAnimator {
    pub current: RectF,
    pub target: RectF,
    pub velocity: RectF,
    pub stiffness: f32,
    pub damping: f32,
    pub active: bool,
    pub initialized: bool,
}

impl Default for SelectionSpringAnimator {
    fn default() -> Self {
        Self {
            current: RectF::default(),
            target: RectF::default(),
            velocity: RectF::default(),
            stiffness: HIERARCHY_SPRING_STIFFNESS,
            damping: HIERARCHY_SPRING_DAMPING,
            active: false,
            initialized: false,
        }
    }
}

impl SelectionSpringAnimator {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 0ms 瞬切到目标矩形（无拖尾，适用于常规跟手移动与跨窗/兄弟卡片切换）。
    pub fn snap_to(&mut self, target: RectF) {
        self.current = target;
        self.target = target;
        self.velocity = RectF::default();
        self.active = false;
        self.initialized = true;
    }

    /// 启动滚轮/Tab 父子层级临界阻尼微动效 (`3200 / 114`)。
    pub fn animate_hierarchy_to(&mut self, target: RectF) {
        if !self.initialized {
            self.snap_to(target);
            return;
        }
        self.target = target;
        self.stiffness = HIERARCHY_SPRING_STIFFNESS;
        self.damping = HIERARCHY_SPRING_DAMPING;
        self.active = true;
    }

    /// 启动缝隙滞后确认大面积扩张防闪微过渡 (`7200 / 171`)。
    pub fn animate_expansion_to(&mut self, target: RectF) {
        if !self.initialized {
            self.snap_to(target);
            return;
        }
        self.target = target;
        self.stiffness = EXPANSION_SPRING_STIFFNESS;
        self.damping = EXPANSION_SPRING_DAMPING;
        self.active = true;
    }

    /// 步进单帧；返回 `true` 表示仍在动画中（需继续驱动 `RENDER_TIMER_ID`），`false` 表示已收口可停表。
    pub fn step(&mut self, dt_seconds: f32) -> bool {
        if !self.active {
            return false;
        }
        let settled = step_selection_spring_rect_with_params(
            &mut self.current,
            self.target,
            &mut self.velocity,
            dt_seconds,
            self.stiffness,
            self.damping,
        );
        if settled {
            self.active = false;
        }
        self.active
    }
}

/// 第 3 层：判定是否命中 `#403` `40ms` 温和悬停防抖。
#[inline]
pub fn should_debounce_hover_probe(
    speed_px_per_sec: f32,
    dpi_scale: f32,
    has_active_visual_rect: bool,
    ms_since_last_probe: f64,
) -> bool {
    if !has_active_visual_rect {
        return false;
    }
    let scale = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    if speed_px_per_sec >= HOVER_DEBOUNCE_SPEED_DIP_PER_SEC * scale {
        return true;
    }
    ms_since_last_probe >= 0.0 && ms_since_last_probe < HOVER_PROBE_DEBOUNCE_MS as f64
}

/// 第 3 层：判定用户滚轮/Tab 手动锁定的层级在当前光标位是否仍应保持短距滞回锁定 (`12 DIP` + `6 DIP` 框容差)。
pub fn should_preserve_user_locked_hierarchy(
    user_locked: bool,
    cursor_client_pt: (i32, i32),
    locked_rect: RectI,
    cursor_screen_pt: (i32, i32),
    lock_anchor_screen_pt: Option<(i32, i32)>,
    dpi_scale: f32,
) -> bool {
    if !user_locked {
        return false;
    }
    let scale = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let unlock_dist_px = (HIERARCHY_UNLOCK_DISTANCE_DIP * scale) as f64;
    if let Some(anchor) = lock_anchor_screen_pt {
        let dx = (cursor_screen_pt.0 - anchor.0) as f64;
        let dy = (cursor_screen_pt.1 - anchor.1) as f64;
        if dx.hypot(dy) < unlock_dist_px {
            return true;
        }
    }
    if locked_rect.is_valid() {
        let margin = ((HIERARCHY_LOCK_GUARD_MARGIN_DIP as f32) * scale).round() as i32;
        let gx0 = locked_rect.left - margin;
        let gy0 = locked_rect.top - margin;
        let gx1 = locked_rect.right + margin;
        let gy1 = locked_rect.bottom + margin;
        if cursor_client_pt.0 >= gx0
            && cursor_client_pt.0 < gx1
            && cursor_client_pt.1 >= gy0
            && cursor_client_pt.1 < gy1
        {
            return true;
        }
    }
    false
}

// ── 第 4 层：150ms 多层级边界迟滞抗抖状态机 ──────────────────────────────────

#[inline]
fn rect_area_i64(r: RectI) -> i64 {
    if r.right <= r.left || r.bottom <= r.top {
        0
    } else {
        (r.right as i64 - r.left as i64) * (r.bottom as i64 - r.top as i64)
    }
}

#[inline]
fn max_edge_diff(a: RectI, b: RectI) -> i32 {
    (a.left - b.left)
        .abs()
        .max((a.top - b.top).abs())
        .max((a.right - b.right).abs())
        .max((a.bottom - b.bottom).abs())
}

#[inline]
fn intersect_area_i64(a: RectI, b: RectI) -> i64 {
    let l = a.left.max(b.left);
    let t = a.top.max(b.top);
    let r = a.right.min(b.right);
    let bm = a.bottom.min(b.bottom);
    if r <= l || bm <= t {
        0
    } else {
        (r as i64 - l as i64) * (bm as i64 - t as i64)
    }
}

#[inline]
fn iou_i64(a: RectI, b: RectI) -> f64 {
    let aa = rect_area_i64(a);
    let ab = rect_area_i64(b);
    if aa <= 0 || ab <= 0 {
        return 0.0;
    }
    let inter = intersect_area_i64(a, b);
    if inter <= 0 {
        return 0.0;
    }
    let uni = aa + ab - inter;
    if uni > 0 {
        (inter as f64) / (uni as f64)
    } else {
        0.0
    }
}

#[inline]
fn min_containment_i64(a: RectI, b: RectI) -> f64 {
    let aa = rect_area_i64(a);
    let ab = rect_area_i64(b);
    let min_a = aa.min(ab);
    if min_a <= 0 {
        return 0.0;
    }
    (intersect_area_i64(a, b) as f64) / (min_a as f64)
}

#[inline]
fn pt_in_rect(r: RectI, pt: (i32, i32)) -> bool {
    pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OscillationFilterDecision {
    Accept,
    HoldCurrent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OscillationFilterInput {
    pub top_hwnd_key: u64,
    pub candidate_rect: RectI,
    pub cursor_client_pt: (i32, i32),
    pub cursor_screen_pt: (i32, i32),
    pub dpi_scale: f32,
    pub now_ms: f64,
    pub is_user_hierarchy_switch: bool,
    pub is_window_frame_edge_snap: bool,
}

/// 第 4 层 (`#476`)：150ms 多层级边界迟滞抗抖状态机。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DetectionOscillationFilter {
    pub has_current: bool,
    pub current_rect: RectI,
    pub has_prev: bool,
    pub prev_rect: RectI,
    pub last_switch_ms: f64,
    pub last_switch_screen_pt: Option<(i32, i32)>,
    pub last_top_hwnd_key: u64,
    pub last_commit_was_window_frame_edge_snap: bool,
}

impl DetectionOscillationFilter {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn evaluate(&self, input: &OscillationFilterInput) -> OscillationFilterDecision {
        // #488 边缘整窗磁吸进入或平稳退回窗口内部区块 -> 0ms 瞬切，绝不被嵌套保护窗吞掉
        if input.is_user_hierarchy_switch
            || input.is_window_frame_edge_snap
            || (self.last_commit_was_window_frame_edge_snap && !input.is_window_frame_edge_snap)
            || !self.has_current
        {
            return OscillationFilterDecision::Accept;
        }
        if rect_area_i64(self.current_rect) <= 0 || rect_area_i64(input.candidate_rect) <= 0 {
            return OscillationFilterDecision::Accept;
        }
        if input.top_hwnd_key != self.last_top_hwnd_key {
            return OscillationFilterDecision::Accept;
        }
        if !pt_in_rect(self.current_rect, input.cursor_client_pt) {
            return OscillationFilterDecision::Accept;
        }
        if max_edge_diff(self.current_rect, input.candidate_rect) == 0 {
            return OscillationFilterDecision::Accept;
        }

        let iou = iou_i64(self.current_rect, input.candidate_rect);
        let containment = min_containment_i64(self.current_rect, input.candidate_rect);

        // 独立兄弟卡片 -> 0ms 瞬切
        if iou <= OSCILLATION_SIBLING_DISJOINT_IOU
            && containment < OSCILLATION_NESTED_CONTAINMENT_THRESHOLD
        {
            return OscillationFilterDecision::Accept;
        }

        let elapsed_ms = if input.now_ms >= self.last_switch_ms {
            input.now_ms - self.last_switch_ms
        } else {
            0.0
        };
        let within_guard_window =
            self.last_switch_ms > 0.0 && elapsed_ms < OSCILLATION_GUARD_WINDOW_MS;

        // 规则 A：A -> B -> A 往返振荡抑制
        if within_guard_window && self.has_prev {
            let returns_to_prev = iou_i64(input.candidate_rect, self.prev_rect)
                >= OSCILLATION_PREV_MATCH_IOU
                || max_edge_diff(input.candidate_rect, self.prev_rect) <= 4;
            let prev_overlapped_cur = iou_i64(self.current_rect, self.prev_rect) >= 0.45
                || min_containment_i64(self.current_rect, self.prev_rect)
                    >= OSCILLATION_NESTED_CONTAINMENT_THRESHOLD;
            if returns_to_prev && prev_overlapped_cur {
                return OscillationFilterDecision::HoldCurrent;
            }
        }

        // 规则 B：近重合叠层 (IoU > 0.85) 窄边界微移保持稳定
        let scale = if input.dpi_scale > 0.0 {
            input.dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let margin_px = (OSCILLATION_BOUNDARY_MARGIN_DIP * scale) as f64;
        if iou > OSCILLATION_NEAR_COINCIDENT_IOU {
            let small_move = self.last_switch_screen_pt.is_some_and(|prev| {
                let dx = (input.cursor_screen_pt.0 - prev.0) as f64;
                let dy = (input.cursor_screen_pt.1 - prev.1) as f64;
                dx.hypot(dy) <= margin_px
            });
            let inside_both = pt_in_rect(input.candidate_rect, input.cursor_client_pt);
            if within_guard_window || small_move || inside_both {
                return OscillationFilterDecision::HoldCurrent;
            }
        }

        // 规则 C：强包含嵌套层在 150ms 保护窗内连续跳变 -> 保持当前框
        if within_guard_window && containment >= OSCILLATION_NESTED_CONTAINMENT_THRESHOLD {
            return OscillationFilterDecision::HoldCurrent;
        }

        OscillationFilterDecision::Accept
    }

    pub fn record_commit(
        &mut self,
        top_hwnd_key: u64,
        committed_rect: RectI,
        screen_pt: (i32, i32),
        now_ms: f64,
        reset_history: bool,
        is_window_frame_edge_snap: bool,
    ) {
        if reset_history || !self.has_current || top_hwnd_key != self.last_top_hwnd_key {
            self.has_prev = false;
            self.prev_rect = RectI::default();
        } else if max_edge_diff(self.current_rect, committed_rect) > 2 {
            self.prev_rect = self.current_rect;
            self.has_prev = true;
        }
        self.current_rect = committed_rect;
        self.has_current = rect_area_i64(committed_rect) > 0;
        self.last_top_hwnd_key = top_hwnd_key;
        self.last_switch_ms = now_ms;
        self.last_switch_screen_pt = Some(screen_pt);
        self.last_commit_was_window_frame_edge_snap = is_window_frame_edge_snap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_damping_springs_converge_without_overshoot() {
        // 1. 层级弹簧 3200/114：从 0 推向 500 必须单调无过冲并在 ~250ms 内完全收口
        let mut pos = 0.0f32;
        let mut vel = 0.0f32;
        let mut settled = false;
        let mut max_pos = 0.0f32;
        for _ in 0..25 {
            settled = step_selection_spring_axis(&mut pos, 500.0, &mut vel, 0.016);
            max_pos = max_pos.max(pos);
            if settled {
                break;
            }
        }
        assert!(settled, "hierarchy spring must settle cleanly");
        assert_eq!(pos, 500.0);
        assert_eq!(vel, 0.0);
        assert!(max_pos <= 500.5, "critical damping must not overshoot: {max_pos}");

        // 2. 扩张微过渡弹簧 7200/171：更快收口（<= 140ms）且无过冲
        let mut anim = SelectionSpringAnimator::default();
        anim.snap_to(RectF::new(100.0, 100.0, 260.0, 220.0));
        anim.animate_expansion_to(RectF::new(50.0, 50.0, 900.0, 700.0));
        let mut frames = 0;
        while anim.step(0.016) && frames < 30 {
            assert!(anim.current.right <= 900.5);
            frames += 1;
        }
        assert!(!anim.active);
        assert!(frames <= 12, "expansion spring should settle fast, took {frames} frames");
        assert_eq!(anim.current, RectF::new(50.0, 50.0, 900.0, 700.0));
    }

    #[test]
    fn four_layer_anti_flicker_dwell_velocity_lock_and_oscillation_filter() {
        // 第 1 层：缝隙扩张 45ms 滞后
        let small = RectI::new(100, 100, 220, 180);
        let big_container = DetectedElementCandidate {
            rect: RectI::new(40, 40, 840, 640),
            kind: DetectedCandidateKind::UiaElement,
            is_container_fallback: true,
            ..Default::default()
        };
        assert_eq!(
            decide_refined_candidate_commit(true, small, std::slice::from_ref(&big_container), 0, false),
            RefinedCandidateDecision::DeferExpansionDwell
        );
        // 跨顶层窗口必须 0ms 立即提交
        assert_eq!(
            decide_refined_candidate_commit(false, small, std::slice::from_ref(&big_container), 0, false),
            RefinedCandidateDecision::ApplyImmediately
        );

        // 第 2 层：速度门控 2400 进入 / 1100 退出
        let mut tracker = CursorVelocityTracker::default();
        tracker.update((0, 0), 100.0);
        let spd = tracker.update((100, 0), 110.0); // 10000 px/s -> EMA = 5500 >= 2400
        assert!(spd >= FAST_SWEEP_ENTER_SPEED_PX_PER_SEC);
        assert!(tracker.fast_sweeping);
        // 持续高速移动至 140ms：在 146ms (dwell=46ms>=45ms 但 idle=6ms<30ms 且速率仍高) 时拒绝提交
        tracker.update((200, 0), 140.0);
        assert!(!should_commit_deferred_expansion(
            146.0,
            100.0,
            &tracker,
            EXPANSION_DWELL_MS
        ));
        // 停稳 40ms 至 180ms (idle=40ms>=30ms) 后允许平滑提交
        assert!(should_commit_deferred_expansion(
            180.0,
            100.0,
            &tracker,
            EXPANSION_DWELL_MS
        ));
        // 低速退出滞回
        tracker.update((201, 0), 320.0);
        assert!(!tracker.fast_sweeping);

        // 第 3 层：12 DIP 短距层级锁定滞回
        let locked = RectI::new(200, 200, 400, 360);
        assert!(should_preserve_user_locked_hierarchy(
            true,
            (205, 205),
            locked,
            (205, 205),
            Some((200, 200)),
            1.0
        ));
        assert!(!should_preserve_user_locked_hierarchy(
            true,
            (500, 500),
            locked,
            (500, 500),
            Some((200, 200)),
            1.0
        ));

        // 第 4 层：150ms A->B->A 往返振荡拦截 & 独立兄弟卡片 0ms 瞬切
        let mut osc = DetectionOscillationFilter::default();
        let card_a = RectI::new(100, 100, 400, 340);
        let cover_b = RectI::new(106, 106, 394, 280);
        let sibling_c = RectI::new(430, 100, 730, 340);

        osc.record_commit(0x100, card_a, (200, 200), 1000.0, false, false);
        osc.record_commit(0x100, cover_b, (205, 200), 1050.0, false, false);

        // 40ms 后在同点附近试图弹回 card_a (A->B->A) -> 拦截 HoldCurrent
        let back_to_a = OscillationFilterInput {
            top_hwnd_key: 0x100,
            candidate_rect: card_a,
            cursor_client_pt: (206, 200),
            cursor_screen_pt: (206, 200),
            dpi_scale: 1.0,
            now_ms: 1090.0,
            is_user_hierarchy_switch: false,
            is_window_frame_edge_snap: false,
        };
        assert_eq!(osc.evaluate(&back_to_a), OscillationFilterDecision::HoldCurrent);

        // 光标移出当前框进入兄弟卡片 sibling_c -> 0ms 立即 Accept
        let to_sibling = OscillationFilterInput {
            top_hwnd_key: 0x100,
            candidate_rect: sibling_c,
            cursor_client_pt: (450, 200),
            cursor_screen_pt: (450, 200),
            dpi_scale: 1.0,
            now_ms: 1095.0,
            is_user_hierarchy_switch: false,
            is_window_frame_edge_snap: false,
        };
        assert_eq!(osc.evaluate(&to_sibling), OscillationFilterDecision::Accept);
    }
}
