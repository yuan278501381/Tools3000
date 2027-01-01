//! `#501` DirectComposition 多屏硬件管线策略、宿主抽象、局部脏区规划与 1000Hz 指针合批引擎。
//!
//! 关键不变量（100% 对齐 `CaptureMultiMonitorPolicy.h` 与 `CaptureRendererMultiMonitor.cpp`）：
//! 1. 每物理屏独立 `HWND(WS_EX_NOREDIRECTIONBITMAP)` + `CreateSwapChainForComposition(FLIP_SEQUENTIAL, ALPHA_MODE_IGNORE)`；
//! 2. `can_use_partial_present1()` 硬门禁：仅当 `SwapEffect == FLIP_SEQUENTIAL && has_presented_once && !full_viewport && !dirty_rects.is_empty()` 才允许传 `pDirtyRects`；
//! 3. DirectComposition 失败软件回退：必须销毁带 `WS_EX_NOREDIRECTIONBITMAP` 的多屏 HWND 并重建**不含 `WS_EX_NOREDIRECTIONBITMAP`** 的单张标准虚拟屏 HWND；
//! 4. 1000Hz 高回报率鼠标步调合批 (`PointerCoalescer`) + `EndDraw()` 后二次采集与上一帧并集补绘副屏。

use serde::{Deserialize, Serialize};
use t3k_system::{MonitorWorkArea, RectF, RectI};

/// 单块物理显示器完整拓扑描述符（严格拆分真实物理 `physical_dpi_scale` 与有效 UI `effective_ui_scale`，
/// 且同时保留完整 `monitor_rect (rcMonitor)` 与工作区 `work_rect (rcWork)` 以杜绝任务栏区跨屏传送）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalMonitorArea {
    /// 完整物理显示器屏幕矩形 (`rcMonitor`，含任务栏区，兼容负坐标副屏)。
    pub monitor_rect: RectI,
    /// 可用工作区矩形 (`rcWork`，剔除任务栏)。
    pub work_rect: RectF,
    /// 显示器真实物理 DPI 缩放倍率 (`GetDpiForMonitor / 96.0`)：`dp` 尺寸换算的唯一真相源！
    pub physical_dpi_scale: f32,
    /// 有效 UI 视觉缩放倍率 (`physical_dpi_scale * max(displayAutoScale, textScale)` 或用户缩放)。
    pub effective_ui_scale: f32,
    pub is_primary: bool,
}

impl PhysicalMonitorArea {
    #[inline]
    pub fn new(
        monitor_rect: RectI,
        work_rect: RectF,
        physical_dpi_scale: f32,
        effective_ui_scale: f32,
        is_primary: bool,
    ) -> Self {
        Self {
            monitor_rect,
            work_rect,
            physical_dpi_scale: physical_dpi_scale.clamp(1.0, 5.0),
            effective_ui_scale: effective_ui_scale.clamp(0.85, 6.0),
            is_primary,
        }
    }

    /// 导出供 HUD 排版/避让引擎使用的工作区（携带 `effective_ui_scale`）。
    #[inline]
    pub const fn to_work_area_effective(&self) -> MonitorWorkArea {
        MonitorWorkArea::new(self.work_rect, self.effective_ui_scale)
    }

    /// 导出携带真实物理 DPI 缩放的工作区视图。
    #[inline]
    pub const fn to_work_area_physical(&self) -> MonitorWorkArea {
        MonitorWorkArea::new(self.work_rect, self.physical_dpi_scale)
    }

    /// 1:1 对齐 `main:CaptureRendererSizeHud.cpp:54-60`：`dp` 严格除以显示器真实物理 `physical_dpi_scale`。
    #[inline]
    pub fn px_to_dp(&self, px: i32) -> i32 {
        let denom = if self.physical_dpi_scale > 0.0 {
            self.physical_dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        ((px as f32) / denom).round().max(1.0) as i32
    }
}

/// 严格按完整物理显示器矩形 (`rcMonitor`，含任务栏区) 锁定屏幕坐标点所属物理显示器，彻底杜绝任务栏区跨屏传送。
pub fn select_monitor_for_point_physical(
    pt: (i32, i32),
    monitors: &[PhysicalMonitorArea],
) -> Option<&PhysicalMonitorArea> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(hit) = monitors.iter().find(|m| {
        pt.0 >= m.monitor_rect.left
            && pt.0 < m.monitor_rect.right
            && pt.1 >= m.monitor_rect.top
            && pt.1 < m.monitor_rect.bottom
    }) {
        return Some(hit);
    }
    let mut best_idx = 0usize;
    let mut best_dist_sq = i64::MAX;
    for (i, m) in monitors.iter().enumerate() {
        let cx = pt.0.clamp(m.monitor_rect.left, m.monitor_rect.right - 1);
        let cy = pt.1.clamp(m.monitor_rect.top, m.monitor_rect.bottom - 1);
        let dx = (pt.0 - cx) as i64;
        let dy = (pt.1 - cy) as i64;
        let d2 = dx * dx + dy * dy;
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_idx = i;
        }
    }
    monitors.get(best_idx)
}

/// 严格按完整物理显示器矩形 (`rcMonitor`) 最大重叠面积（次选最近边界距离）锁定锚点矩形所属物理显示器。
pub fn select_monitor_for_rect_physical(
    anchor: RectF,
    monitors: &[PhysicalMonitorArea],
) -> Option<&PhysicalMonitorArea> {
    if monitors.is_empty() {
        return None;
    }
    let mut best_overlap: Option<(usize, f32)> = None;
    for (i, m) in monitors.iter().enumerate() {
        let area = anchor.intersection_area(m.monitor_rect.to_rect_f());
        if area > 0.0 && best_overlap.is_none_or(|(_, ba)| area > ba) {
            best_overlap = Some((i, area));
        }
    }
    if let Some((idx, _)) = best_overlap {
        return monitors.get(idx);
    }
    let center = anchor.center();
    select_monitor_for_point_physical((center.x.round() as i32, center.y.round() as i32), monitors)
}

/// 先按完整 `monitor_rects (rcMonitor)` 锁定物理显示器，再返回对应 `monitors[idx]` 工作区 (`rcWork`)。
pub fn resolve_monitor_work_for_point_with_rects(
    pt: (i32, i32),
    monitor_rects: &[RectI],
    monitors: &[MonitorWorkArea],
) -> Option<MonitorWorkArea> {
    if monitors.is_empty() || monitor_rects.len() != monitors.len() {
        return None;
    }
    if let Some(idx) = monitor_rects.iter().position(|r| {
        pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom
    }) {
        return Some(monitors[idx]);
    }
    let mut best_idx = 0usize;
    let mut best_d2 = i64::MAX;
    for (i, r) in monitor_rects.iter().enumerate() {
        let cx = pt.0.clamp(r.left, r.right.saturating_sub(1).max(r.left));
        let cy = pt.1.clamp(r.top, r.bottom.saturating_sub(1).max(r.top));
        let dx = (pt.0 - cx) as i64;
        let dy = (pt.1 - cy) as i64;
        let d2 = dx * dx + dy * dy;
        if d2 < best_d2 {
            best_d2 = d2;
            best_idx = i;
        }
    }
    Some(monitors[best_idx])
}

/// 先按完整 `monitor_rects (rcMonitor)` 最大重叠面积锁定物理显示器，再返回对应 `monitors[idx]` 工作区 (`rcWork`)。
pub fn resolve_monitor_work_for_rect_with_rects(
    anchor: RectF,
    monitor_rects: &[RectI],
    monitors: &[MonitorWorkArea],
) -> Option<MonitorWorkArea> {
    if monitors.is_empty() || monitor_rects.len() != monitors.len() {
        return None;
    }
    let mut best_overlap: Option<(usize, f32)> = None;
    for (i, r) in monitor_rects.iter().enumerate() {
        let area = anchor.intersection_area(r.to_rect_f());
        if area > 0.0 && best_overlap.is_none_or(|(_, ba)| area > ba) {
            best_overlap = Some((i, area));
        }
    }
    if let Some((idx, _)) = best_overlap {
        return Some(monitors[idx]);
    }
    let c = anchor.center();
    resolve_monitor_work_for_point_with_rects(
        (c.x.round() as i32, c.y.round() as i32),
        monitor_rects,
        monitors,
    )
}

#[cfg(feature = "full")]
use crate::dirty_bounds::{CaptureOverlaySceneState, collect_dynamic_hud_bounds, merge_visual_bounds};
#[cfg(feature = "full")]
use crate::traits::{OverlayRenderOutput, OverlaySceneContext, OverlaySceneRenderer};

pub const WS_EX_TOPMOST_FLAG: u32 = 0x0000_0008;
pub const WS_EX_TOOLWINDOW_FLAG: u32 = 0x0000_0080;
pub const WS_EX_LAYERED_FLAG: u32 = 0x0008_0000;
pub const WS_EX_NOREDIRECTIONBITMAP_FLAG: u32 = 0x0020_0000;

pub const CAPTURE_OVERLAY_RENDERER_CONFIG_KEY: &str = "/capture/overlayRenderer";
pub const MAX_DIRTY_RECT_MERGE_COUNT: usize = 8;
pub const DIRTY_RECT_INFLATE_PX: f32 = 6.0;
pub const MIN_PRESENT_INTERVAL_MS_FALLBACK: u32 = 4;
pub const CAPTURE_ELEMENT_REFINED_MSG: u32 = 0x8000 + 76; // WM_APP + 76

/// 截图覆盖层呈现引擎偏好。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureOverlayRendererPreference {
    #[default]
    Auto,
    DirectComposition,
    Software,
}

impl CaptureOverlayRendererPreference {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dcomp" | "directcomp" | "directcomposition" => Self::DirectComposition,
            "software" | "software_d2d" | "sw" => Self::Software,
            _ => Self::Auto,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::DirectComposition => "dcomp",
            Self::Software => "software",
        }
    }
}

/// DXGI 交换链翻转模式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwapEffectKind {
    FlipSequential,
    FlipDiscard,
    Sequential,
    Discard,
}

impl SwapEffectKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FlipSequential => "flip_sequential",
            Self::FlipDiscard => "flip_discard",
            Self::Sequential => "sequential",
            Self::Discard => "discard",
        }
    }
}

/// DXGI / Direct2D 表面 Alpha 模式枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaModeKind {
    Ignore,
    Premultiplied,
}

/// `CreateSwapChainForComposition` 创建参数规格 SSOT。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionSwapChainSpec {
    pub width: u32,
    pub height: u32,
    pub buffer_count: u32,
    pub swap_effect: SwapEffectKind,
    pub dxgi_alpha_mode: AlphaModeKind,
    pub d2d_alpha_mode: AlphaModeKind,
    pub frame_latency_waitable: bool,
}

/// 构建 `#501` `CreateSwapChainForComposition` 参数规格（不透明截屏强制 `FLIP_SEQUENTIAL + ALPHA_MODE_IGNORE`）。
pub const fn build_dcomp_swap_chain_spec(
    width: u32,
    height: u32,
    transparent_per_pixel: bool,
) -> CompositionSwapChainSpec {
    let alpha = if transparent_per_pixel {
        AlphaModeKind::Premultiplied
    } else {
        AlphaModeKind::Ignore
    };
    CompositionSwapChainSpec {
        width: if width == 0 { 1 } else { width },
        height: if height == 0 { 1 } else { height },
        buffer_count: 2,
        swap_effect: SwapEffectKind::FlipSequential,
        dxgi_alpha_mode: alpha,
        d2d_alpha_mode: resolve_d2d_alpha_mode_for_swap_chain(alpha),
        frame_latency_waitable: true,
    }
}

#[inline]
pub const fn resolve_d2d_alpha_mode_for_swap_chain(dxgi_alpha_mode: AlphaModeKind) -> AlphaModeKind {
    dxgi_alpha_mode
}

/// 单块物理显示器覆盖层视口几何规格。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMonitorViewportSpec {
    pub screen_rect: RectI,
    pub logical_offset_x: i32,
    pub logical_offset_y: i32,
    pub width: i32,
    pub height: i32,
    pub ui_scale: f32,
    pub is_primary_host: bool,
}

impl CaptureMonitorViewportSpec {
    pub fn logical_rect_f(&self) -> RectF {
        RectF::new(
            self.logical_offset_x as f32,
            self.logical_offset_y as f32,
            (self.logical_offset_x + self.width) as f32,
            (self.logical_offset_y + self.height) as f32,
        )
    }
}

/// 完整多屏覆盖层拓扑规划结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMultiMonitorPlan {
    pub virtual_origin: (i32, i32),
    pub logical_canvas_size: (i32, i32),
    pub viewports: Vec<CaptureMonitorViewportSpec>,
    pub primary_host_index: usize,
    pub use_per_monitor_windows: bool,
}

impl CaptureMultiMonitorPlan {
    pub fn is_valid(&self) -> bool {
        !self.viewports.is_empty() && self.logical_canvas_size.0 > 0 && self.logical_canvas_size.1 > 0
    }

    pub fn primary_viewport(&self) -> Option<&CaptureMonitorViewportSpec> {
        self.viewports
            .get(self.primary_host_index.min(self.viewports.len().saturating_sub(1)))
    }
}

/// 物理屏冻屏切片描述（跳过异构多屏拼接空气死区）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureFreezeMonitorSlice {
    pub screen_x: i32,
    pub screen_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub width: i32,
    pub height: i32,
}

/// 单帧动态视觉影响包络（统一逻辑画布坐标系 `[0..vw, 0..vh]`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CaptureFrameVisualBounds {
    pub full_redraw_all_monitors: bool,
    pub active_rects: Vec<RectF>,
}

/// 单个物理视口的增量渲染与 `Present1` 局部脏矩形计划。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureViewportDirtyPlan {
    pub dirty: bool,
    pub full_viewport: bool,
    pub present_dirty_rects: Vec<RectI>,
}

/// 覆盖层 HWND 扩展样式求解（不透明硬件合成默认强制 `WS_EX_NOREDIRECTIONBITMAP`）。
#[inline]
pub const fn resolve_capture_overlay_ex_style(
    layered_per_pixel_alpha: bool,
    use_direct_composition: bool,
) -> u32 {
    if layered_per_pixel_alpha {
        return WS_EX_TOPMOST_FLAG | WS_EX_TOOLWINDOW_FLAG | WS_EX_LAYERED_FLAG;
    }
    if use_direct_composition {
        WS_EX_TOPMOST_FLAG | WS_EX_TOOLWINDOW_FLAG | WS_EX_NOREDIRECTIONBITMAP_FLAG
    } else {
        WS_EX_TOPMOST_FLAG | WS_EX_TOOLWINDOW_FLAG
    }
}

/// 非模态逐像素透明覆盖层扩展样式求解。
#[inline]
pub const fn resolve_transparent_overlay_ex_style(use_direct_composition: bool) -> u32 {
    if use_direct_composition {
        WS_EX_TOPMOST_FLAG | WS_EX_TOOLWINDOW_FLAG | WS_EX_NOREDIRECTIONBITMAP_FLAG
    } else {
        WS_EX_TOPMOST_FLAG | WS_EX_TOOLWINDOW_FLAG | WS_EX_LAYERED_FLAG
    }
}

/// `#501` DXGI 规范硬门禁：仅 `FLIP_SEQUENTIAL && has_presented_once && !full_viewport && !dirty_rects.is_empty()` 才允许局部 `Present1`。
#[inline]
pub fn can_use_partial_present1(
    swap_effect: SwapEffectKind,
    has_presented_once: bool,
    dirty_plan: &CaptureViewportDirtyPlan,
) -> bool {
    swap_effect == SwapEffectKind::FlipSequential
        && has_presented_once
        && !dirty_plan.full_viewport
        && !dirty_plan.present_dirty_rects.is_empty()
}

/// `#501` DirectComposition 不可用时的软件回退重建指令。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftwareFallbackRebuildPlan {
    pub must_destroy_existing_windows: bool,
    pub rebuilt_ex_style: u32,
    pub use_single_virtual_desktop_window: bool,
    pub target_bounds: RectI,
}

/// 当 DirectComposition 初始化失败时，生成标准虚拟屏软件回退窗口重建计划：
/// - 只要当前窗口带有 `WS_EX_NOREDIRECTIONBITMAP`，就必须销毁并重建不含 `WS_EX_NOREDIRECTIONBITMAP` 的标准窗，
///   确保 `ID2D1HwndRenderTarget` Software D2D 100% 正常可见（彻底杜绝黑屏/透明不可见）。
pub const fn plan_dcomp_software_fallback_rebuild(
    existing_ex_style: u32,
    transparent_per_pixel: bool,
    virtual_bounds: RectI,
) -> SoftwareFallbackRebuildPlan {
    let has_no_redirection = (existing_ex_style & WS_EX_NOREDIRECTIONBITMAP_FLAG) != 0;
    let rebuilt_ex_style = if transparent_per_pixel {
        resolve_transparent_overlay_ex_style(false)
    } else {
        resolve_capture_overlay_ex_style(false, false)
    };
    SoftwareFallbackRebuildPlan {
        must_destroy_existing_windows: has_no_redirection,
        rebuilt_ex_style,
        use_single_virtual_desktop_window: true,
        target_bounds: virtual_bounds,
    }
}

/// 根据虚拟桌面外接矩形与真实物理显示器列表，构建 Per-Monitor 独立覆盖层拓扑计划。
pub fn build_capture_monitor_viewports(
    virtual_bounds: RectI,
    raw_monitors: &[RectI],
    cursor_screen: (i32, i32),
    monitor_scales: &[f32],
    allow_per_monitor: bool,
) -> CaptureMultiMonitorPlan {
    let vw = virtual_bounds.width().max(1);
    let vh = virtual_bounds.height().max(1);
    let mut plan = CaptureMultiMonitorPlan {
        virtual_origin: (virtual_bounds.left, virtual_bounds.top),
        logical_canvas_size: (vw, vh),
        viewports: Vec::new(),
        primary_host_index: 0,
        use_per_monitor_windows: false,
    };

    let mut sanitized: Vec<CaptureMonitorViewportSpec> = Vec::with_capacity(raw_monitors.len());
    if allow_per_monitor {
        for (i, raw) in raw_monitors.iter().enumerate() {
            let clipped = RectI::new(
                virtual_bounds.left.max(raw.left),
                virtual_bounds.top.max(raw.top),
                virtual_bounds.right.min(raw.right),
                virtual_bounds.bottom.min(raw.bottom),
            );
            let mw = clipped.width();
            let mh = clipped.height();
            if mw < 64 || mh < 64 {
                continue;
            }
            if sanitized.iter().any(|e| e.screen_rect == clipped) {
                continue;
            }
            let scale = monitor_scales
                .get(i)
                .copied()
                .filter(|s| *s > 0.1)
                .map(|s| s.clamp(1.0, 5.0))
                .unwrap_or(1.0);
            sanitized.push(CaptureMonitorViewportSpec {
                screen_rect: clipped,
                logical_offset_x: clipped.left - virtual_bounds.left,
                logical_offset_y: clipped.top - virtual_bounds.top,
                width: mw,
                height: mh,
                ui_scale: scale,
                is_primary_host: false,
            });
        }
    }

    if sanitized.len() >= 2 {
        let mut primary_idx = 0usize;
        if let Some(idx) = sanitized.iter().position(|vp| {
            cursor_screen.0 >= vp.screen_rect.left
                && cursor_screen.0 < vp.screen_rect.right
                && cursor_screen.1 >= vp.screen_rect.top
                && cursor_screen.1 < vp.screen_rect.bottom
        }) {
            primary_idx = idx;
        } else if let Some(idx) = sanitized.iter().position(|vp| {
            0 >= vp.screen_rect.left
                && 0 < vp.screen_rect.right
                && 0 >= vp.screen_rect.top
                && 0 < vp.screen_rect.bottom
        }) {
            primary_idx = idx;
        }
        sanitized[primary_idx].is_primary_host = true;
        plan.viewports = sanitized;
        plan.primary_host_index = primary_idx;
        plan.use_per_monitor_windows = true;
        return plan;
    }

    let scale = monitor_scales
        .first()
        .copied()
        .filter(|s| *s > 0.1)
        .map(|s| s.clamp(1.0, 5.0))
        .unwrap_or(1.0);
    plan.viewports.push(CaptureMonitorViewportSpec {
        screen_rect: virtual_bounds,
        logical_offset_x: 0,
        logical_offset_y: 0,
        width: vw,
        height: vh,
        ui_scale: scale,
        is_primary_host: true,
    });
    plan
}

/// 生成物理屏抓屏切片集合（跳过负坐标拼接中的空气死区）。
pub fn build_freeze_capture_slices(
    virtual_bounds: RectI,
    raw_monitors: &[RectI],
) -> Vec<CaptureFreezeMonitorSlice> {
    let vw = virtual_bounds.width();
    let vh = virtual_bounds.height();
    if vw <= 0 || vh <= 0 {
        return Vec::new();
    }
    let mut slices = Vec::with_capacity(raw_monitors.len().max(1));
    for raw in raw_monitors {
        let l = virtual_bounds.left.max(raw.left);
        let t = virtual_bounds.top.max(raw.top);
        let r = virtual_bounds.right.min(raw.right);
        let b = virtual_bounds.bottom.min(raw.bottom);
        if r <= l || b <= t {
            continue;
        }
        slices.push(CaptureFreezeMonitorSlice {
            screen_x: l,
            screen_y: t,
            dst_x: l - virtual_bounds.left,
            dst_y: t - virtual_bounds.top,
            width: r - l,
            height: b - t,
        });
    }
    if slices.is_empty() {
        slices.push(CaptureFreezeMonitorSlice {
            screen_x: virtual_bounds.left,
            screen_y: virtual_bounds.top,
            dst_x: 0,
            dst_y: 0,
            width: vw,
            height: vh,
        });
    }
    slices
}

pub fn compute_dead_void_ratio(
    virtual_bounds: RectI,
    viewports: &[CaptureMonitorViewportSpec],
) -> f64 {
    let total = (virtual_bounds.width().max(0) as f64) * (virtual_bounds.height().max(0) as f64);
    if total <= 1.0 {
        return 0.0;
    }
    let active: f64 = viewports
        .iter()
        .map(|vp| (vp.width.max(0) as f64) * (vp.height.max(0) as f64))
        .sum();
    (1.0 - active / total).clamp(0.0, 1.0)
}

#[inline]
pub const fn translate_viewport_client_to_logical(
    client_pt: (i32, i32),
    vp: &CaptureMonitorViewportSpec,
) -> (i32, i32) {
    (
        client_pt.0 + vp.logical_offset_x,
        client_pt.1 + vp.logical_offset_y,
    )
}

#[inline]
pub const fn translate_logical_to_screen(
    logical_pt: (i32, i32),
    virtual_origin: (i32, i32),
) -> (i32, i32) {
    (
        logical_pt.0 + virtual_origin.0,
        logical_pt.1 + virtual_origin.1,
    )
}

#[inline]
pub const fn translate_screen_to_logical(
    screen_pt: (i32, i32),
    virtual_origin: (i32, i32),
) -> (i32, i32) {
    (
        screen_pt.0 - virtual_origin.0,
        screen_pt.1 - virtual_origin.1,
    )
}

/// 按物理显示器计算本帧脏视口与 `Present1` 局部脏矩形集合（无关副屏 `dirty == false`, 0 绘制 0 Present）。
pub fn compute_per_monitor_dirty_plans(
    viewports: &[CaptureMonitorViewportSpec],
    prev_frame: &CaptureFrameVisualBounds,
    curr_frame: &CaptureFrameVisualBounds,
    force_all_dirty: bool,
) -> Vec<CaptureViewportDirtyPlan> {
    let mut plans = vec![CaptureViewportDirtyPlan::default(); viewports.len()];
    if viewports.is_empty() {
        return plans;
    }

    if force_all_dirty || prev_frame.full_redraw_all_monitors || curr_frame.full_redraw_all_monitors
    {
        for p in &mut plans {
            p.dirty = true;
            p.full_viewport = true;
        }
        return plans;
    }

    let mut accumulate = |rects: &[RectF]| {
        for raw in rects {
            if raw.right <= raw.left + 0.01 || raw.bottom <= raw.top + 0.01 {
                continue;
            }
            let padded = raw.expand(DIRTY_RECT_INFLATE_PX, DIRTY_RECT_INFLATE_PX);
            for (i, vp) in viewports.iter().enumerate() {
                let vp_log = vp.logical_rect_f();
                if !padded.intersects(vp_log) {
                    continue;
                }
                let lx0 = ((padded.left.max(vp_log.left) - vp_log.left).floor() as i32)
                    .clamp(0, vp.width);
                let ly0 = ((padded.top.max(vp_log.top) - vp_log.top).floor() as i32)
                    .clamp(0, vp.height);
                let lx1 = ((padded.right.min(vp_log.right) - vp_log.left).ceil() as i32)
                    .clamp(lx0, vp.width);
                let ly1 = ((padded.bottom.min(vp_log.bottom) - vp_log.top).ceil() as i32)
                    .clamp(ly0, vp.height);
                if lx1 <= lx0 || ly1 <= ly0 {
                    continue;
                }
                plans[i].dirty = true;
                plans[i]
                    .present_dirty_rects
                    .push(RectI::new(lx0, ly0, lx1, ly1));
            }
        }
    };

    accumulate(&prev_frame.active_rects);
    accumulate(&curr_frame.active_rects);

    for (i, plan) in plans.iter_mut().enumerate() {
        if !plan.dirty {
            continue;
        }
        if plan.present_dirty_rects.is_empty() {
            plan.full_viewport = true;
            continue;
        }
        let mut union_rc = plan.present_dirty_rects[0];
        for r in &plan.present_dirty_rects[1..] {
            union_rc.left = union_rc.left.min(r.left);
            union_rc.top = union_rc.top.min(r.top);
            union_rc.right = union_rc.right.max(r.right);
            union_rc.bottom = union_rc.bottom.max(r.bottom);
        }
        let vp_area = (viewports[i].width as f64) * (viewports[i].height as f64);
        let union_area = (union_rc.width() as f64) * (union_rc.height() as f64);
        if vp_area > 0.0 && (union_area / vp_area) >= 0.75 {
            plan.full_viewport = true;
            plan.present_dirty_rects.clear();
        } else if plan.present_dirty_rects.len() > MAX_DIRTY_RECT_MERGE_COUNT {
            plan.present_dirty_rects.clear();
            plan.present_dirty_rects.push(union_rc);
        }
    }
    plans
}

/// 刷新率自适应帧步调窗口（55% 单帧周期，范围 `1.5..=12.0 ms`）。
pub fn resolve_frame_pacing_interval_ms(display_refresh_hz: u32) -> f64 {
    let hz = if display_refresh_hz == 0 {
        60
    } else {
        display_refresh_hz.clamp(30, 360)
    };
    ((1000.0 / (hz as f64)) * 0.55).clamp(1.5, 12.0)
}

#[inline]
pub fn should_defer_invalidate_for_pacing(
    elapsed_since_last_present_ms: f64,
    pacing_interval_ms: f64,
    urgent_full_sync: bool,
) -> bool {
    if urgent_full_sync || pacing_interval_ms <= 0.0 {
        return false;
    }
    elapsed_since_last_present_ms >= 0.0 && elapsed_since_last_present_ms < pacing_interval_ms
}

#[inline]
pub fn resolve_remaining_pacing_delay_ms(
    elapsed_since_last_present_ms: f64,
    pacing_interval_ms: f64,
) -> u32 {
    if pacing_interval_ms <= 0.0 {
        return 1;
    }
    let elapsed = elapsed_since_last_present_ms.max(0.0);
    let remaining = (pacing_interval_ms - elapsed).clamp(1.0, pacing_interval_ms.max(1.0));
    (remaining.ceil() as u32).max(1)
}

/// DXGI `FrameLatencyWaitableObject` 1:1 配对守卫（仅对本帧标脏且即将 Present 的视口等待）。
#[inline]
pub const fn should_wait_for_frame_latency_before_present(
    has_waitable_object: bool,
    viewport_dirty: bool,
    swap_chain_ready: bool,
) -> bool {
    has_waitable_object && viewport_dirty && swap_chain_ready
}

/// 1000Hz 高回报率指针合批器（挡住 1000~4000Hz 鼠标灌爆 DWM/WARP 呈现队列，停手立即提交尾帧）。
#[derive(Debug, Clone)]
pub struct PointerCoalescer {
    pacing_interval_ms: f64,
    last_present_ms: Option<f64>,
    pending_point: Option<(i32, i32)>,
    coalesced_drop_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerCoalesceDecision {
    PresentNow { point: (i32, i32) },
    DeferTailTimer { delay_ms: u32 },
}

impl PointerCoalescer {
    pub fn new(display_refresh_hz: u32) -> Self {
        Self {
            pacing_interval_ms: resolve_frame_pacing_interval_ms(display_refresh_hz),
            last_present_ms: None,
            pending_point: None,
            coalesced_drop_count: 0,
        }
    }

    pub fn pacing_interval_ms(&self) -> f64 {
        self.pacing_interval_ms
    }

    pub fn coalesced_drop_count(&self) -> u64 {
        self.coalesced_drop_count
    }

    pub fn push_pointer_sample(
        &mut self,
        point: (i32, i32),
        now_ms: f64,
        urgent_full_sync: bool,
    ) -> PointerCoalesceDecision {
        let elapsed = match self.last_present_ms {
            Some(prev) if now_ms >= prev => now_ms - prev,
            _ => f64::INFINITY,
        };
        if should_defer_invalidate_for_pacing(elapsed, self.pacing_interval_ms, urgent_full_sync) {
            if self.pending_point.is_some() {
                self.coalesced_drop_count += 1;
            }
            self.pending_point = Some(point);
            return PointerCoalesceDecision::DeferTailTimer {
                delay_ms: resolve_remaining_pacing_delay_ms(elapsed, self.pacing_interval_ms),
            };
        }
        self.pending_point = None;
        self.last_present_ms = Some(now_ms);
        PointerCoalesceDecision::PresentNow { point }
    }

    /// 步调尾帧定时器到期时吐出最后一次合批坐标。
    pub fn flush_pending_tail(&mut self, now_ms: f64) -> Option<(i32, i32)> {
        let pt = self.pending_point.take()?;
        self.last_present_ms = Some(now_ms);
        Some(pt)
    }
}

/// 单块物理视口运行时状态。
#[cfg(feature = "full")]
#[derive(Debug, Clone)]
pub struct MultiMonitorViewportRuntime {
    pub spec: CaptureMonitorViewportSpec,
    pub ex_style: u32,
    pub swap_chain: Option<CompositionSwapChainSpec>,
    pub has_presented_once: bool,
    pub dirty: bool,
    pub partial_present_count: u64,
    pub full_present_count: u64,
}

/// 单帧呈现审计报告（验证无关副屏 0 Present、局部 `Present1` 与 `EndDraw()` 二次采集并集）。
#[cfg(feature = "full")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostFramePresentReport {
    pub rendered_viewports: Vec<usize>,
    pub used_partial_present: Vec<bool>,
    pub spillover_viewports: Vec<usize>,
    pub submitted_dirty_rects: Vec<Vec<RectI>>,
}

/// `#501` 多屏 DirectComposition / Software 回退统一宿主控制器。
#[cfg(feature = "full")]
#[derive(Debug, Clone)]
pub struct MultiMonitorOverlayHost {
    plan: CaptureMultiMonitorPlan,
    preference: CaptureOverlayRendererPreference,
    using_dcomp: bool,
    transparent_per_pixel: bool,
    viewports: Vec<MultiMonitorViewportRuntime>,
    prev_frame_bounds: CaptureFrameVisualBounds,
    has_prev_frame_bounds: bool,
    all_viewports_dirty: bool,
    fallback_rebuild_plan: Option<SoftwareFallbackRebuildPlan>,
}

#[cfg(feature = "full")]
impl MultiMonitorOverlayHost {
    pub fn new(
        plan: CaptureMultiMonitorPlan,
        preference: CaptureOverlayRendererPreference,
        dcomp_available: bool,
        transparent_per_pixel: bool,
    ) -> Self {
        let want_dcomp = preference != CaptureOverlayRendererPreference::Software;
        let using_dcomp = want_dcomp && dcomp_available;
        let ex_style = if transparent_per_pixel {
            resolve_transparent_overlay_ex_style(using_dcomp)
        } else {
            resolve_capture_overlay_ex_style(false, using_dcomp)
        };

        let mut viewports = Vec::with_capacity(plan.viewports.len());
        for spec in &plan.viewports {
            let swap_chain = if using_dcomp {
                Some(build_dcomp_swap_chain_spec(
                    spec.width.max(1) as u32,
                    spec.height.max(1) as u32,
                    transparent_per_pixel,
                ))
            } else {
                None
            };
            viewports.push(MultiMonitorViewportRuntime {
                spec: *spec,
                ex_style,
                swap_chain,
                has_presented_once: false,
                dirty: true,
                partial_present_count: 0,
                full_present_count: 0,
            });
        }

        let fallback_rebuild_plan = if want_dcomp && !dcomp_available {
            let virtual_rect = RectI::from_xywh(
                plan.virtual_origin.0,
                plan.virtual_origin.1,
                plan.logical_canvas_size.0,
                plan.logical_canvas_size.1,
            );
            Some(plan_dcomp_software_fallback_rebuild(
                resolve_capture_overlay_ex_style(false, true),
                transparent_per_pixel,
                virtual_rect,
            ))
        } else {
            None
        };

        Self {
            plan,
            preference,
            using_dcomp,
            transparent_per_pixel,
            viewports,
            prev_frame_bounds: CaptureFrameVisualBounds::default(),
            has_prev_frame_bounds: false,
            all_viewports_dirty: true,
            fallback_rebuild_plan,
        }
    }

    pub fn using_dcomp(&self) -> bool {
        self.using_dcomp
    }

    pub fn preference(&self) -> CaptureOverlayRendererPreference {
        self.preference
    }

    pub fn viewports(&self) -> &[MultiMonitorViewportRuntime] {
        &self.viewports
    }

    pub fn fallback_rebuild_plan(&self) -> Option<SoftwareFallbackRebuildPlan> {
        self.fallback_rebuild_plan
    }

    /// 触发运行时 DComp 失败回退：重建单张不含 `WS_EX_NOREDIRECTIONBITMAP` 的标准虚拟屏视口。
    pub fn apply_software_fallback_rebuild(&mut self) -> SoftwareFallbackRebuildPlan {
        let virtual_rect = RectI::from_xywh(
            self.plan.virtual_origin.0,
            self.plan.virtual_origin.1,
            self.plan.logical_canvas_size.0,
            self.plan.logical_canvas_size.1,
        );
        let existing_ex = self
            .viewports
            .first()
            .map(|v| v.ex_style)
            .unwrap_or(resolve_capture_overlay_ex_style(false, true));
        let rebuild = plan_dcomp_software_fallback_rebuild(
            existing_ex,
            self.transparent_per_pixel,
            virtual_rect,
        );
        self.using_dcomp = false;
        self.fallback_rebuild_plan = Some(rebuild);
        self.viewports = vec![MultiMonitorViewportRuntime {
            spec: CaptureMonitorViewportSpec {
                screen_rect: virtual_rect,
                logical_offset_x: 0,
                logical_offset_y: 0,
                width: virtual_rect.width(),
                height: virtual_rect.height(),
                ui_scale: self.viewports.first().map(|v| v.spec.ui_scale).unwrap_or(1.0),
                is_primary_host: true,
            },
            ex_style: rebuild.rebuilt_ex_style,
            swap_chain: None,
            has_presented_once: false,
            dirty: true,
            partial_present_count: 0,
            full_present_count: 0,
        }];
        self.all_viewports_dirty = true;
        self.has_prev_frame_bounds = false;
        rebuild
    }

    /// 执行单逻辑帧渲染并模拟 `EndDraw()` 后二次采集与上一帧脏区并集、跨屏溢出补绘与 `Present1` 提交。
    pub fn render_and_present_frame(
        &mut self,
        pre_state: &CaptureOverlaySceneState,
        post_state: &CaptureOverlaySceneState,
        cursor_monitor_rect: RectF,
        cursor_work_rect: RectF,
        renderer: &mut dyn OverlaySceneRenderer,
        frozen_frame: Option<&crate::backend::FrozenFrameLease>,
    ) -> HostFramePresentReport {
        let specs: Vec<CaptureMonitorViewportSpec> =
            self.viewports.iter().map(|v| v.spec).collect();
        let canvas_size = (
            self.plan.logical_canvas_size.0 as f32,
            self.plan.logical_canvas_size.1 as f32,
        );
        let pre_bounds =
            collect_dynamic_hud_bounds(pre_state, canvas_size, cursor_monitor_rect, cursor_work_rect);
        let force_all = self.all_viewports_dirty || !self.has_prev_frame_bounds;
        let mut dirty_plans = compute_per_monitor_dirty_plans(
            &specs,
            &self.prev_frame_bounds,
            &pre_bounds,
            force_all,
        );
        for (i, vp) in self.viewports.iter().enumerate() {
            if vp.dirty || !vp.has_presented_once {
                dirty_plans[i].dirty = true;
                dirty_plans[i].full_viewport = true;
            }
        }

        let mut report = HostFramePresentReport {
            rendered_viewports: Vec::new(),
            used_partial_present: vec![false; self.viewports.len()],
            spillover_viewports: Vec::new(),
            submitted_dirty_rects: vec![Vec::new(); self.viewports.len()],
        };
        let mut rendered = vec![false; self.viewports.len()];

        // 1. 渲染本帧脏视口，并在 EndDraw() 提交前合并渲染后二次采集的新弹层/Tooltip 包络
        let mut post_bounds = collect_dynamic_hud_bounds(
            post_state,
            canvas_size,
            cursor_monitor_rect,
            cursor_work_rect,
        );
        for i in 0..self.viewports.len() {
            if !dirty_plans[i].dirty {
                continue;
            }
            let ctx = OverlaySceneContext {
                viewport: &self.viewports[i].spec,
                logical_canvas_width: self.plan.logical_canvas_size.0,
                logical_canvas_height: self.plan.logical_canvas_size.1,
                dpi_scale: post_state.dpi_scale,
                selection_rect: post_state.selection_rect(),
                is_dragging_toolbar: post_state.is_dragging_toolbar,
                fast_glass_mode: !self.using_dcomp,
                active_popups: &post_state.active_popups,
                frozen_frame,
            };
            let out: OverlayRenderOutput = renderer.render_scene(&ctx);
            for r in out.extra_dirty_rects {
                post_bounds.active_rects.push(r);
            }
            for r in renderer.collect_extra_dirty_rects() {
                post_bounds.active_rects.push(r);
            }

            let mut final_plan = dirty_plans[i].clone();
            if !final_plan.full_viewport {
                let merged = merge_visual_bounds(&pre_bounds, &post_bounds);
                let refined = compute_per_monitor_dirty_plans(
                    &specs,
                    &self.prev_frame_bounds,
                    &merged,
                    force_all,
                );
                if let Some(rp) = refined.get(i) {
                    final_plan = rp.clone();
                }
                if self.viewports[i].dirty || !self.viewports[i].has_presented_once {
                    final_plan.dirty = true;
                    final_plan.full_viewport = true;
                }
            }

            let partial = self.viewports[i].swap_chain.is_some_and(|sc| {
                can_use_partial_present1(sc.swap_effect, self.viewports[i].has_presented_once, &final_plan)
            });
            if partial {
                self.viewports[i].partial_present_count += 1;
                report.submitted_dirty_rects[i] = final_plan.present_dirty_rects.clone();
            } else {
                self.viewports[i].full_present_count += 1;
            }
            self.viewports[i].has_presented_once = true;
            self.viewports[i].dirty = false;
            report.rendered_viewports.push(i);
            report.used_partial_present[i] = partial;
            rendered[i] = true;
        }

        // 2. EndDraw() 后若新展开的弹层/拖动工具栏跨入未标脏副屏，立即补绘并 Present 该副屏
        let post_plans = compute_per_monitor_dirty_plans(
            &specs,
            &self.prev_frame_bounds,
            &post_bounds,
            force_all,
        );
        for (j, plan) in post_plans.iter().enumerate() {
            if rendered[j] || !plan.dirty {
                continue;
            }
            let partial = self.viewports[j].swap_chain.is_some_and(|sc| {
                can_use_partial_present1(sc.swap_effect, self.viewports[j].has_presented_once, plan)
            });
            if partial {
                self.viewports[j].partial_present_count += 1;
                report.submitted_dirty_rects[j] = plan.present_dirty_rects.clone();
            } else {
                self.viewports[j].full_present_count += 1;
            }
            self.viewports[j].has_presented_once = true;
            self.viewports[j].dirty = false;
            report.rendered_viewports.push(j);
            report.spillover_viewports.push(j);
            report.used_partial_present[j] = partial;
        }

        self.prev_frame_bounds = post_bounds;
        self.has_prev_frame_bounds = true;
        self.all_viewports_dirty = false;
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "full")]
    use crate::dirty_bounds::OverlayLifecycleState;
    #[cfg(feature = "full")]
    use crate::traits::NoopOverlaySceneRenderer;

    #[cfg(feature = "full")]
    #[test]
    fn issue_501_can_use_partial_present1_hard_lock_and_software_fallback() {
        let partial_plan = CaptureViewportDirtyPlan {
            dirty: true,
            full_viewport: false,
            present_dirty_rects: vec![RectI::new(10, 10, 200, 120)],
        };
        // 首帧未 Present -> 严禁 Partial Present1
        assert!(!can_use_partial_present1(
            SwapEffectKind::FlipSequential,
            false,
            &partial_plan
        ));
        // FLIP_DISCARD -> 严禁 Partial Present1
        assert!(!can_use_partial_present1(
            SwapEffectKind::FlipDiscard,
            true,
            &partial_plan
        ));
        // 仅 FLIP_SEQUENTIAL && has_presented_once && !full_viewport && !dirty_rects.is_empty()
        assert!(can_use_partial_present1(
            SwapEffectKind::FlipSequential,
            true,
            &partial_plan
        ));

        let dcomp_ex = resolve_capture_overlay_ex_style(false, true);
        assert_ne!(dcomp_ex & WS_EX_NOREDIRECTIONBITMAP_FLAG, 0);

        let virt = RectI::new(-1920, 0, 1920, 1080);
        let plan = build_capture_monitor_viewports(
            virt,
            &[RectI::new(-1920, 0, 0, 1080), RectI::new(0, 0, 1920, 1080)],
            (500, 500),
            &[1.0, 1.5],
            true,
        );
        let mut host = MultiMonitorOverlayHost::new(
            plan,
            CaptureOverlayRendererPreference::Auto,
            true,
            false,
        );
        assert!(host.using_dcomp());
        assert_eq!(host.viewports().len(), 2);
        assert_eq!(
            host.viewports()[0].swap_chain.unwrap().swap_effect,
            SwapEffectKind::FlipSequential
        );
        assert_eq!(
            host.viewports()[0].swap_chain.unwrap().dxgi_alpha_mode,
            AlphaModeKind::Ignore
        );

        // 触发软件回退：必须销毁 WS_EX_NOREDIRECTIONBITMAP 多屏窗并重建不含 WS_EX_NOREDIRECTIONBITMAP 的单张标准虚拟屏 HWND
        let rebuild = host.apply_software_fallback_rebuild();
        assert!(rebuild.must_destroy_existing_windows);
        assert!(rebuild.use_single_virtual_desktop_window);
        assert_eq!(rebuild.rebuilt_ex_style & WS_EX_NOREDIRECTIONBITMAP_FLAG, 0);
        assert!(!host.using_dcomp());
        assert_eq!(host.viewports().len(), 1);
        assert_eq!(host.viewports()[0].ex_style & WS_EX_NOREDIRECTIONBITMAP_FLAG, 0);
    }

    #[cfg(feature = "full")]
    #[test]
    fn post_end_draw_spillover_and_1000hz_pointer_coalescing() {
        let virt = RectI::new(0, 0, 3840, 1080);
        let plan = build_capture_monitor_viewports(
            virt,
            &[RectI::new(0, 0, 1920, 1080), RectI::new(1920, 0, 3840, 1080)],
            (400, 400),
            &[1.0, 1.0],
            true,
        );
        let mut host = MultiMonitorOverlayHost::new(
            plan,
            CaptureOverlayRendererPreference::DirectComposition,
            true,
            false,
        );
        let mut renderer = NoopOverlaySceneRenderer;

        let mut base_state = CaptureOverlaySceneState {
            lifecycle: OverlayLifecycleState::Selected,
            drag_start: (200, 200),
            drag_end: (600, 500),
            dpi_scale: 1.0,
            primary_toolbar_rect: RectF::new(200.0, 510.0, 600.0, 554.0),
            ..Default::default()
        };
        // 第 1 帧全量提交建立基线
        let first = host.render_and_present_frame(
            &base_state,
            &base_state,
            RectF::new(0.0, 0.0, 1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1040.0),
            &mut renderer,
            None,
        );
        assert_eq!(first.rendered_viewports, vec![0, 1]);
        assert_eq!(first.used_partial_present, vec![false, false]);

        // 第 2 帧：仅在左屏展开下拉菜单 -> 仅左屏走局部 Present1，右屏 0 Present；
        // 且若 EndDraw 后出现溢出右屏的 Tooltip，自动触发右屏补绘！
        let mut post_state = base_state.clone();
        post_state.active_popups.dropdown_menu_rect = Some(RectF::new(220.0, 560.0, 420.0, 720.0));
        post_state.active_popups.last_tooltip_rect = Some(RectF::new(1950.0, 560.0, 2100.0, 590.0));
        let second = host.render_and_present_frame(
            &base_state,
            &post_state,
            RectF::new(0.0, 0.0, 1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1040.0),
            &mut renderer,
            None,
        );
        assert!(second.used_partial_present[0]);
        assert_eq!(second.spillover_viewports, vec![1]);
        // 第 3 帧：右屏 Tooltip 消失 -> 上一帧并集自动把右屏标脏擦除残影（rendered_viewports == [0, 1]）
        base_state.active_popups.dropdown_menu_rect = Some(RectF::new(220.0, 560.0, 420.0, 720.0));
        let mut third_post = base_state.clone();
        third_post.active_popups.dropdown_menu_rect = Some(RectF::new(240.0, 560.0, 440.0, 720.0));
        let third = host.render_and_present_frame(
            &base_state,
            &third_post,
            RectF::new(0.0, 0.0, 1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1040.0),
            &mut renderer,
            None,
        );
        assert_eq!(third.rendered_viewports, vec![0, 1]);

        // 第 4 帧：右屏已擦净且无新增变更，仅左屏菜单位移 -> 严格仅左屏 Present，右屏 0 绘制！
        let mut fourth_post = third_post.clone();
        fourth_post.active_popups.dropdown_menu_rect = Some(RectF::new(260.0, 560.0, 460.0, 720.0));
        let fourth = host.render_and_present_frame(
            &third_post,
            &fourth_post,
            RectF::new(0.0, 0.0, 1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1040.0),
            &mut renderer,
            None,
        );
        assert_eq!(fourth.rendered_viewports, vec![0]);
        assert!(fourth.used_partial_present[0]);
        assert!(!fourth.used_partial_present[1]);

        // 1000Hz 指针合批验证
        let mut coal = PointerCoalescer::new(60);
        assert_eq!(
            coal.push_pointer_sample((100, 100), 10.0, false),
            PointerCoalesceDecision::PresentNow { point: (100, 100) }
        );
        assert!(matches!(
            coal.push_pointer_sample((101, 100), 11.0, false),
            PointerCoalesceDecision::DeferTailTimer { .. }
        ));
        assert!(matches!(
            coal.push_pointer_sample((105, 102), 12.0, false),
            PointerCoalesceDecision::DeferTailTimer { .. }
        ));
        assert_eq!(coal.coalesced_drop_count(), 1);
        assert_eq!(coal.flush_pending_tail(20.0), Some((105, 102)));
    }

    #[test]
    fn taskbar_region_stays_locked_to_physical_monitor_and_dp_uses_physical_dpi() {
        // 上下堆叠异构双屏：
        // 上屏 4K@150% (phys_dpi=1.5, eff_ui=1.68): rcMonitor=[0..3840, 0..2160], rcWork=[0..3840, 0..2088] (底部 72px 任务栏)
        // 下屏 1080p@100% (phys_dpi=1.0, eff_ui=1.0): rcMonitor=[0..1920, 2160..3240], rcWork=[0..1920, 2160..3200]
        let top_mon = PhysicalMonitorArea::new(
            RectI::new(0, 0, 3840, 2160),
            RectF::new(0.0, 0.0, 3840.0, 2088.0),
            1.5,
            1.68,
            true,
        );
        let bottom_mon = PhysicalMonitorArea::new(
            RectI::new(0, 2160, 1920, 3240),
            RectF::new(0.0, 2160.0, 1920.0, 3200.0),
            1.0,
            1.0,
            false,
        );
        let monitors = [top_mon, bottom_mon];

        // 光标移到上屏任务栏最底端 (900, 2150)：距离下屏 rcWork(2160) 仅 10px、距离上屏 rcWork(2088) 达 62px，
        // 旧算法按 rcWork 最近距离会瞬间传送到下屏！新算法先锁 rcMonitor，必须稳稳留在上屏！
        let picked = select_monitor_for_point_physical((900, 2150), &monitors).unwrap();
        assert_eq!(picked.monitor_rect, top_mon.monitor_rect);
        assert_eq!(picked.work_rect, top_mon.work_rect);
        assert!((picked.physical_dpi_scale - 1.5).abs() < 1e-4);
        assert!((picked.effective_ui_scale - 1.68).abs() < 1e-4);

        // 1500px 在 4K@150% (phys=1.5, eff=1.68) 下 dp 必须精确等于 1000dp（绝非误除 1.68 得到的 893dp！）
        assert_eq!(picked.px_to_dp(1500), 1000);

        // 光标越过边界进入下屏 (900, 2165) -> 立即归属下屏
        let picked_bottom = select_monitor_for_point_physical((900, 2165), &monitors).unwrap();
        assert_eq!(picked_bottom.monitor_rect, bottom_mon.monitor_rect);
        assert_eq!(picked_bottom.px_to_dp(1500), 1500);
    }
}
