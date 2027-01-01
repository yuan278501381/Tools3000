//! 演播室 Direct2D 渲染三级容错策略、设备丢失自愈与关闭逃生门 (SSOT)。
//!
//! 三级退避契约：
//! 1. 第 1 次 `EndDraw` 失败：丢弃设备资源并在当前后端重建重试；
//! 2. 第 2 次连续 `EndDraw` 失败：自动切换至软件 D2D 渲染目标 (`SoftwareFallback`) 重建重试；
//! 3. 第 3 次连续 `EndDraw` 失败：立即触发熔断安全退场，联动关闭逃生门旁路不可见自绘弹窗，
//!    100% 保留原始 MP4 录屏文件。

use serde::{Deserialize, Serialize};

use crate::constants::{
    HRESULT_D2DERR_RECREATE_TARGET, HRESULT_DXGI_ERROR_DEVICE_REMOVED,
    HRESULT_DXGI_ERROR_DEVICE_RESET, STUDIO_MAX_CONSECUTIVE_RENDER_FAILURES,
    STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX, STUDIO_PREVIEW_MAX_LONG_EDGE_PX,
    STUDIO_PREVIEW_MIN_LONG_EDGE_PX, STUDIO_PREVIEW_MIN_SIDE_PX,
};

/// Direct2D 渲染目标后端档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioRenderTargetBackend {
    #[default]
    DefaultHardware = 0,
    SoftwareFallback = 1,
}

/// 创建渲染目标失败后的降级决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudioRenderTargetFallbackPlan {
    pub try_software_fallback: bool,
    pub mark_unavailable: bool,
}

/// 单次 `EndDraw()` 失败后的统一裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudioEndDrawDecision {
    pub succeeded: bool,
    pub device_lost: bool,
    pub should_discard_and_retry: bool,
    pub should_switch_to_software: bool,
    pub should_abort_session: bool,
    pub next_consecutive_failures: u32,
}

/// 安全预览合成画布尺寸（偶数对齐且防竖屏过度放大）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudioPreviewCanvasDimensions {
    pub width: u32,
    pub height: u32,
}

/// 判定 Win32 `HRESULT` 是否成功（非负）。
#[inline]
pub const fn hresult_succeeded(hr: i32) -> bool {
    hr >= 0
}

/// 判定 `HRESULT` 是否属于 Direct2D / DXGI 设备丢失或目标重建类错误。
#[inline]
pub const fn is_device_lost_render_error(hr: i32) -> bool {
    hr == HRESULT_D2DERR_RECREATE_TARGET
        || hr == HRESULT_DXGI_ERROR_DEVICE_REMOVED
        || hr == HRESULT_DXGI_ERROR_DEVICE_RESET
}

/// 判定 `HRESULT` 是否属于需要丢弃设备资源并触发自愈重建的可恢复渲染错误。
#[inline]
pub const fn is_recoverable_render_error(hr: i32) -> bool {
    !hresult_succeeded(hr)
}

/// 评估创建渲染目标失败后的回退方案。
#[inline]
pub const fn evaluate_render_target_creation_failure(
    failed_backend: StudioRenderTargetBackend,
    hr: i32,
) -> StudioRenderTargetFallbackPlan {
    if hresult_succeeded(hr) {
        return StudioRenderTargetFallbackPlan {
            try_software_fallback: false,
            mark_unavailable: false,
        };
    }
    match failed_backend {
        StudioRenderTargetBackend::DefaultHardware => StudioRenderTargetFallbackPlan {
            try_software_fallback: true,
            mark_unavailable: false,
        },
        StudioRenderTargetBackend::SoftwareFallback => StudioRenderTargetFallbackPlan {
            try_software_fallback: false,
            mark_unavailable: true,
        },
    }
}

/// 判定连续渲染失败次数是否已达到安全退场熔断阈值。
#[inline]
pub const fn should_abort_studio_on_render_failure(
    consecutive_failures: u32,
    max_consecutive_failures: u32,
) -> bool {
    let safe_limit = if max_consecutive_failures > 0 {
        max_consecutive_failures
    } else {
        1
    };
    consecutive_failures >= safe_limit
}

/// 判定连续 `EndDraw` 失败后，下一次重建是否应优先切换为软件 D2D 渲染目标（第 2 次触发）。
#[inline]
pub const fn should_prefer_software_after_end_draw_failure(
    next_consecutive_failures: u32,
    currently_using_software: bool,
    max_consecutive_failures: u32,
) -> bool {
    let safe_limit = if max_consecutive_failures > 0 {
        max_consecutive_failures
    } else {
        1
    };
    !currently_using_software
        && next_consecutive_failures >= 2
        && next_consecutive_failures < safe_limit
}

/// 评估单次 `EndDraw()` 返回结果，输出三级退避完整决策。
#[inline]
pub const fn evaluate_end_draw_failure(
    hr: i32,
    current_consecutive_failures: u32,
    currently_using_software: bool,
    max_consecutive_failures: u32,
) -> StudioEndDrawDecision {
    if hresult_succeeded(hr) {
        return StudioEndDrawDecision {
            succeeded: true,
            device_lost: false,
            should_discard_and_retry: false,
            should_switch_to_software: false,
            should_abort_session: false,
            next_consecutive_failures: 0,
        };
    }
    let next_failures = current_consecutive_failures.saturating_add(1);
    let device_lost = is_device_lost_render_error(hr);
    let abort_now = should_abort_studio_on_render_failure(next_failures, max_consecutive_failures);
    let switch_sw = !abort_now
        && should_prefer_software_after_end_draw_failure(
            next_failures,
            currently_using_software,
            max_consecutive_failures,
        );
    StudioEndDrawDecision {
        succeeded: false,
        device_lost,
        should_discard_and_retry: !abort_now,
        should_switch_to_software: switch_sw,
        should_abort_session: abort_now,
        next_consecutive_failures: next_failures,
    }
}

/// 关闭逃生门策略：
/// 当无可用渲染目标、已判定渲染不可用或仍处于准备遮罩态时，严禁弹出不可见的自绘 D2D 确认弹窗，
/// 必须直接旁路弹窗、100% 保留原始 MP4 录屏文件并安全关闭演播室窗口。
#[inline]
pub const fn should_bypass_in_canvas_close_confirm(
    has_render_target: bool,
    render_target_unavailable: bool,
    preparing_session: bool,
) -> bool {
    !has_render_target || render_target_unavailable || preparing_session
}

/// 有状态三级渲染恢复策略状态机（驱动演播室预览窗口实时容错与安全退场）。
#[derive(Debug, Clone)]
pub struct StudioRenderRecoveryPolicy {
    backend: StudioRenderTargetBackend,
    consecutive_failures: u32,
    max_consecutive_failures: u32,
    render_target_available: bool,
    aborted: bool,
    preserve_raw_media_on_abort: bool,
}

impl Default for StudioRenderRecoveryPolicy {
    fn default() -> Self {
        Self::new(STUDIO_MAX_CONSECUTIVE_RENDER_FAILURES)
    }
}

impl StudioRenderRecoveryPolicy {
    pub const fn new(max_consecutive_failures: u32) -> Self {
        let limit = if max_consecutive_failures > 0 {
            max_consecutive_failures
        } else {
            STUDIO_MAX_CONSECUTIVE_RENDER_FAILURES
        };
        Self {
            backend: StudioRenderTargetBackend::DefaultHardware,
            consecutive_failures: 0,
            max_consecutive_failures: limit,
            render_target_available: true,
            aborted: false,
            preserve_raw_media_on_abort: true,
        }
    }

    pub const fn active_backend(&self) -> StudioRenderTargetBackend {
        self.backend
    }

    pub const fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    pub const fn is_aborted(&self) -> bool {
        self.aborted
    }

    pub const fn is_render_target_available(&self) -> bool {
        self.render_target_available
    }

    pub const fn preserve_raw_media_on_abort(&self) -> bool {
        self.preserve_raw_media_on_abort
    }

    /// 报告一次 `EndDraw()` 结果并推进三级状态机：
    /// - 第 1 次失败：保持硬件后端并重建重试；
    /// - 第 2 次失败：切换至软件 D2D (`SoftwareFallback`) 并重建重试；
    /// - 第 3 次失败：触发熔断、标记目标不可用并启用旁路弹窗退场，同时保留原片。
    pub fn record_end_draw_result(&mut self, hr: i32) -> StudioEndDrawDecision {
        let decision = evaluate_end_draw_failure(
            hr,
            self.consecutive_failures,
            self.backend == StudioRenderTargetBackend::SoftwareFallback,
            self.max_consecutive_failures,
        );
        self.consecutive_failures = decision.next_consecutive_failures;
        if decision.succeeded {
            self.render_target_available = true;
            return decision;
        }
        if decision.should_switch_to_software {
            self.backend = StudioRenderTargetBackend::SoftwareFallback;
        }
        if decision.should_abort_session {
            self.render_target_available = false;
            self.aborted = true;
            self.preserve_raw_media_on_abort = true;
        }
        decision
    }

    /// 报告渲染目标创建失败并推进后端降级。
    pub fn record_target_creation_failure(&mut self, hr: i32) -> StudioRenderTargetFallbackPlan {
        let plan = evaluate_render_target_creation_failure(self.backend, hr);
        if plan.try_software_fallback {
            self.backend = StudioRenderTargetBackend::SoftwareFallback;
        }
        if plan.mark_unavailable {
            self.render_target_available = false;
            self.aborted = true;
            self.preserve_raw_media_on_abort = true;
        }
        plan
    }

    /// 结合当前状态机与准备态判定是否应旁路画布内关闭确认弹窗并保留原片退场。
    pub const fn should_bypass_close_confirm(&self, preparing_session: bool) -> bool {
        should_bypass_in_canvas_close_confirm(
            self.render_target_available,
            self.aborted || !self.render_target_available,
            preparing_session,
        )
    }
}

/// 根据源视频尺寸与舞台物理视口计算安全的预览合成画布尺寸：
/// - 同步按视口宽/高完整适配并以长边封顶，彻底修复竖屏强行拉宽导致高度暴涨的问题；
/// - 保证输出宽高为偶数且处于安全像素边界内。
pub fn compute_safe_preview_canvas_size(
    ref_orig_w: u32,
    ref_orig_h: u32,
    viewport_phys_w: u32,
    viewport_phys_h: u32,
    fast_interactive: bool,
) -> StudioPreviewCanvasDimensions {
    let safe_orig_w = ref_orig_w.max(1);
    let safe_orig_h = ref_orig_h.max(1);
    let safe_vp_w = viewport_phys_w.max(STUDIO_PREVIEW_MIN_SIDE_PX);
    let safe_vp_h = viewport_phys_h.max(STUDIO_PREVIEW_MIN_SIDE_PX);

    let src_aspect = (safe_orig_w as f64) / (safe_orig_h as f64);
    let orig_long_edge = safe_orig_w.max(safe_orig_h);
    let vp_long_edge = safe_vp_w.max(safe_vp_h);
    let max_long_edge = if fast_interactive {
        STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX
    } else {
        orig_long_edge
            .max(vp_long_edge)
            .clamp(STUDIO_PREVIEW_MIN_LONG_EDGE_PX, STUDIO_PREVIEW_MAX_LONG_EDGE_PX)
    };

    let mut fit_w = safe_vp_w as f64;
    let mut fit_h = fit_w / src_aspect;
    if fit_h > (safe_vp_h as f64) {
        fit_h = safe_vp_h as f64;
        fit_w = fit_h * src_aspect;
    }

    let fit_long_edge = fit_w.max(fit_h);
    let desired_min_long_edge = max_long_edge.min(orig_long_edge.min(vp_long_edge).max(960)) as f64;
    if fit_long_edge > 0.0 && fit_long_edge < desired_min_long_edge {
        let up_scale = desired_min_long_edge / fit_long_edge;
        fit_w *= up_scale;
        fit_h *= up_scale;
    }

    let cur_long_edge = fit_w.max(fit_h);
    if cur_long_edge > (max_long_edge as f64) {
        let down_scale = (max_long_edge as f64) / cur_long_edge;
        fit_w *= down_scale;
        fit_h *= down_scale;
    }

    let mut out_w = (fit_w.round() as u32) & !1;
    let mut out_h = (fit_h.round() as u32) & !1;
    out_w = out_w.max(64);
    out_h = out_h.max(64);

    if out_w.max(out_h) < STUDIO_PREVIEW_MIN_SIDE_PX {
        if safe_orig_w >= safe_orig_h {
            out_w = STUDIO_PREVIEW_MIN_SIDE_PX;
            out_h = (((out_w as f64) / src_aspect).round() as u32 & !1).max(64);
        } else {
            out_h = STUDIO_PREVIEW_MIN_SIDE_PX;
            out_w = (((out_h as f64) * src_aspect).round() as u32 & !1).max(64);
        }
    }
    StudioPreviewCanvasDimensions {
        width: out_w,
        height: out_h,
    }
}
