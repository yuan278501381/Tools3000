//! 窗口与现代控件分层捕捉引擎 (`WindowElementDetector`) + **纯 Rust 零 OpenCV 边缘吸附与视觉卡片检测**。
//!
//! 关键工程红线：
//! 1. **纯 Rust 零 OpenCV**：3x3 Sobel + Canny 非极大抑制双阈值滞回 + 3x3 形态学闭运算（位于 `edge_snap.rs`）；
//! 2. **`#488` 窗口外缘施密特滞回整窗吸附**：进入外缘磁性带 `10 DIP` / 退出迟滞带 `16 DIP` + 外侧 `4 DIP` 阴影宽容带；
//! 3. **真实标题栏判定**：仅当实际命中 `UIA_TITLE_BAR (50037)` 或非客户区间隙才启用整窗优先，绝不把 Chrome/Electron 无边框内容区粗框误判为整窗频闪；
//! 4. **`ASYNC_REFINE_AWAIT_FALLBACK_MS = 260` 防缓存毒化**：超时/部分结果 (`is_partial_timeout || elapsed_ms >= 260`) 严禁写入 `FrozenPointDetectionCache`；
//! 5. **多屏覆盖层自排除**：识别并过滤自身 `Tools3000_CaptureOverlay` / `Tools3000_ScrollCaptureOverlay`。

pub mod edge_snap;
pub use edge_snap::*;

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use t3k_graphics::RectI;

/// 截图主/副覆盖层窗口类名（自排除 SSOT）。
pub const CAPTURE_OVERLAY_CLASS_NAME: &str = "Tools3000_CaptureOverlay";
pub const SCROLL_CAPTURE_OVERLAY_CLASS_NAME: &str = "Tools3000_ScrollCaptureOverlay";

/// `#488` 窗口外缘磁性整窗带逻辑 DIP 常量（施密特滞回：进入 10 DIP / 退出 16 DIP）。
pub const WINDOW_FRAME_EDGE_MAGNET_ENTER_DIP: f32 = 10.0;
pub const WINDOW_FRAME_EDGE_MAGNET_EXIT_DIP: f32 = 16.0;
pub const WINDOW_FRAME_OUTER_SLOP_DIP: f32 = 4.0;

/// 同窗等待异步 UIA 精化的兜底宽限毫秒数（超限绝不写入量化点缓存防毒化）。
pub const ASYNC_REFINE_AWAIT_FALLBACK_MS: u32 = 260;
pub const ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS: u32 = 350;

pub const HIERARCHY_MIN_CANDIDATE_EDGE_PX: i32 = 10;
pub const HIERARCHY_NEAR_SAME_EDGE_TOL_PX: i32 = 3;
pub const HIERARCHY_SIGNIFICANT_AREA_GROWTH_RATIO: f64 = 1.12;
pub const HIERARCHY_SIGNIFICANT_EDGE_EXPAND_PX: i32 = 8;
pub const HIERARCHY_REDUNDANT_CONTAINER_AREA_RATIO: f64 = 1.15;
pub const HIERARCHY_REDUNDANT_CONTAINER_MAX_EDGE_DELTA: i32 = 10;
pub const HIERARCHY_OVERLAP_IOU_FOR_STEP_DEDUP: f64 = 0.80;
pub const HIERARCHY_STRONG_MERGE_IOU: f64 = 0.94;
pub const HIERARCHY_DISTINCT_BAR_EDGE_DELTA_PX: i32 = 20;
pub const HIERARCHY_DEFAULT_MAX_LAYERS: usize = 10;

pub const STANDARD_MIN_BLOCK_WIDTH_DIP: f32 = 56.0;
pub const STANDARD_MIN_BLOCK_HEIGHT_DIP: f32 = 32.0;
pub const STANDARD_MIN_WIDE_EDIT_WIDTH_DIP: f32 = 96.0;
pub const STANDARD_MIN_WIDE_EDIT_HEIGHT_DIP: f32 = 24.0;
pub const STANDARD_INLINE_TEXT_MAX_WIDTH_DIP: f32 = 140.0;
pub const STANDARD_INLINE_TEXT_MAX_HEIGHT_DIP: f32 = 40.0;
pub const STANDARD_MICRO_ICON_MAX_SIDE_DIP: f32 = 52.0;
pub const STANDARD_MIN_LEAF_AREA_DIP2: f32 = 2016.0;
pub const SPATIAL_DEADZONE_DIP: f32 = 4.0;

/// 标准 UIA ControlTypeId 常量。
pub mod uia_control_type {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const HYPERLINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const LIST: i32 = 50008;
    pub const MENU: i32 = 50009;
    pub const MENU_BAR: i32 = 50010;
    pub const MENU_ITEM: i32 = 50011;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SLIDER: i32 = 50015;
    pub const STATUS_BAR: i32 = 50017;
    pub const TAB: i32 = 50018;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TOOL_BAR: i32 = 50021;
    pub const TREE: i32 = 50023;
    pub const TREE_ITEM: i32 = 50024;
    pub const CUSTOM: i32 = 50025;
    pub const GROUP: i32 = 50026;
    pub const DATA_GRID: i32 = 50028;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const WINDOW: i32 = 50032;
    pub const PANE: i32 = 50033;
    pub const HEADER: i32 = 50034;
    pub const HEADER_ITEM: i32 = 50035;
    pub const TABLE: i32 = 50036;
    pub const TITLE_BAR: i32 = 50037;
    pub const APP_BAR: i32 = 50040;
}

/// 探测候选层级来源类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedCandidateKind {
    VisionRegion = 0,
    UiaElement = 1,
    Win32Child = 2,
    WindowClient = 3,
    #[default]
    WindowFrame = 4,
    MonitorDisplay = 5,
    VirtualDesktop = 6,
}

impl DetectedCandidateKind {
    pub const fn default_priority(self) -> i32 {
        match self {
            Self::UiaElement => 60,
            Self::Win32Child => 50,
            Self::VisionRegion => 40,
            Self::WindowClient => 30,
            Self::WindowFrame => 20,
            Self::MonitorDisplay => 10,
            Self::VirtualDesktop => 5,
        }
    }

    pub const fn is_structural_anchor(self) -> bool {
        matches!(
            self,
            Self::WindowClient | Self::WindowFrame | Self::MonitorDisplay | Self::VirtualDesktop
        )
    }
}

/// 单个归一化探测候选框（局部虚拟画布像素坐标）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DetectedElementCandidate {
    pub rect: RectI,
    pub description: String,
    pub corner_radius: f32,
    pub kind: DetectedCandidateKind,
    pub z_priority: i32,
    pub is_container_fallback: bool,
    pub uia_control_type: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementDetectGranularity {
    #[default]
    Standard,
    Fine,
}

impl ElementDetectGranularity {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("fine") {
            Self::Fine
        } else {
            Self::Standard
        }
    }
}

/// 异步精细探测结果载荷。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsyncRefinedHierarchyResult {
    pub generation: u64,
    pub top_hwnd_token: u64,
    pub query_screen_pt: (i32, i32),
    pub candidates: Vec<DetectedElementCandidate>,
    pub is_partial_timeout: bool,
    pub elapsed_ms: u32,
    pub uia_faulted: bool,
}

/// `#488` 单次默认层级解析快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolvedHierarchyTarget {
    pub index: usize,
    pub prefer_window_frame: bool,
    pub hit_via_outer_slop: bool,
}

/// 多屏覆盖层自排除判定（识别 `Tools3000_CaptureOverlay` / `Tools3000_ScrollCaptureOverlay`）。
pub fn is_self_capture_overlay_class(class_name: &str) -> bool {
    class_name.eq_ignore_ascii_case(CAPTURE_OVERLAY_CLASS_NAME)
        || class_name.eq_ignore_ascii_case(SCROLL_CAPTURE_OVERLAY_CLASS_NAME)
}

/// 顶层窗口快照（供多屏自排除与零阻塞内存命中查询）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopWindowSnapshot {
    pub hwnd_token: u64,
    pub class_name: String,
    pub title: String,
    pub screen_frame_rect: RectI,
    pub local_frame_rect: RectI,
    pub local_client_rect: RectI,
    pub has_distinct_client: bool,
    pub is_visible: bool,
    pub is_taskbar: bool,
    pub is_browser_or_electron: bool,
}

/// 多屏覆盖层自排除过滤：判定某窗口是否属于自身覆盖层（按句柄集合或 `Tools3000_CaptureOverlay` 类名）。
pub fn should_exclude_overlay_window(
    window: &TopWindowSnapshot,
    excluded_overlay_hwnds: &[u64],
) -> bool {
    excluded_overlay_hwnds.contains(&window.hwnd_token)
        || is_self_capture_overlay_class(&window.class_name)
}

// ── #488 窗口外缘 10 DIP 进入 / 16 DIP 退出施密特滞回与真实标题栏判定 ──────────

/// `#488` 施密特滞回：已处于整窗外缘磁吸时放宽至 `16 DIP`，未进入时严格使用 `10 DIP`。
#[inline]
pub const fn resolve_window_frame_edge_magnet_dip(was_window_frame_edge_snapped: bool) -> f32 {
    if was_window_frame_edge_snapped {
        WINDOW_FRAME_EDGE_MAGNET_EXIT_DIP
    } else {
        WINDOW_FRAME_EDGE_MAGNET_ENTER_DIP
    }
}

pub fn scale_window_frame_band_px(dip: f32, dpi_scale: f32) -> i32 {
    if dip <= 0.0 {
        return 0;
    }
    let scale = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    ((dip * scale).round() as i32).max(1)
}

pub fn distance_outside_rect_px(rc: RectI, pt: (i32, i32)) -> i32 {
    if !rc.is_valid() {
        return i32::MAX;
    }
    let dx = if pt.0 < rc.left {
        rc.left - pt.0
    } else if pt.0 >= rc.right {
        pt.0 - (rc.right - 1)
    } else {
        0
    };
    let dy = if pt.1 < rc.top {
        rc.top - pt.1
    } else if pt.1 >= rc.bottom {
        pt.1 - (rc.bottom - 1)
    } else {
        0
    };
    dx.max(dy)
}

/// `#488` 机制 A：光标是否位于顶层窗口 `WindowFrame` 四边内侧 `<= edge_magnet_dip` 的环形磁性带内。
pub fn is_point_in_window_frame_edge_band(
    frame_rect: RectI,
    cursor_local_pt: (i32, i32),
    dpi_scale: f32,
    edge_magnet_dip: f32,
) -> bool {
    if !frame_rect.is_valid() {
        return false;
    }
    if cursor_local_pt.0 < frame_rect.left
        || cursor_local_pt.0 >= frame_rect.right
        || cursor_local_pt.1 < frame_rect.top
        || cursor_local_pt.1 >= frame_rect.bottom
    {
        return false;
    }
    let band_px = scale_window_frame_band_px(edge_magnet_dip, dpi_scale);
    if band_px <= 0 {
        return false;
    }
    let dist_l = cursor_local_pt.0 - frame_rect.left;
    let dist_r = (frame_rect.right - 1) - cursor_local_pt.0;
    let dist_t = cursor_local_pt.1 - frame_rect.top;
    let dist_b = (frame_rect.bottom - 1) - cursor_local_pt.1;
    dist_l.min(dist_r).min(dist_t.min(dist_b)) <= band_px
}

/// `#488` 机制 B：光标是否位于 `WindowFrame` 外侧 `1..=outer_slop_dip` 的极薄边框阴影宽容带。
pub fn is_point_in_window_frame_outer_slop(
    frame_rect: RectI,
    cursor_local_pt: (i32, i32),
    dpi_scale: f32,
    outer_slop_dip: f32,
) -> bool {
    let slop_px = scale_window_frame_band_px(outer_slop_dip, dpi_scale);
    if slop_px <= 0 {
        return false;
    }
    let dist = distance_outside_rect_px(frame_rect, cursor_local_pt);
    dist > 0 && dist <= slop_px
}

pub fn is_eligible_for_window_frame_outer_slop(is_taskbar: bool, class_name: &str) -> bool {
    !is_taskbar
        && !matches!(
            class_name,
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
        )
}

pub fn is_point_in_window_non_client_gap(
    frame_rect: RectI,
    client_rect: RectI,
    cursor_local_pt: (i32, i32),
) -> bool {
    if !frame_rect.is_valid() || !client_rect.is_valid() {
        return false;
    }
    let in_frame = cursor_local_pt.0 >= frame_rect.left
        && cursor_local_pt.0 < frame_rect.right
        && cursor_local_pt.1 >= frame_rect.top
        && cursor_local_pt.1 < frame_rect.bottom;
    if !in_frame {
        return false;
    }
    let in_client = cursor_local_pt.0 >= client_rect.left
        && cursor_local_pt.0 < client_rect.right
        && cursor_local_pt.1 >= client_rect.top
        && cursor_local_pt.1 < client_rect.bottom;
    !in_client
}

pub fn compute_rect_iou(a: RectI, b: RectI) -> f64 {
    let aa = (a.width().max(0) as i64) * (a.height().max(0) as i64);
    let ab = (b.width().max(0) as i64) * (b.height().max(0) as i64);
    if aa <= 0 || ab <= 0 {
        return 0.0;
    }
    let l = a.left.max(b.left);
    let t = a.top.max(b.top);
    let r = a.right.min(b.right);
    let bm = a.bottom.min(b.bottom);
    if r <= l || bm <= t {
        return 0.0;
    }
    let inter = ((r - l) as i64) * ((bm - t) as i64);
    let uni = aa + ab - inter;
    if uni <= 0 {
        0.0
    } else {
        (inter as f64) / (uni as f64)
    }
}

fn max_edge_delta(a: RectI, b: RectI) -> i32 {
    (a.left - b.left)
        .abs()
        .max((a.top - b.top).abs())
        .max((a.right - b.right).abs())
        .max((a.bottom - b.bottom).abs())
}

fn is_window_frame_subordinate_container(c: &DetectedElementCandidate) -> bool {
    c.kind == DetectedCandidateKind::WindowClient
        || (matches!(
            c.kind,
            DetectedCandidateKind::UiaElement | DetectedCandidateKind::Win32Child
        ) && c.is_container_fallback)
}

fn should_merge_redundant_layer(
    a: &DetectedElementCandidate,
    b: &DetectedElementCandidate,
) -> bool {
    let max_delta = max_edge_delta(a.rect, b.rect);
    if max_delta <= HIERARCHY_NEAR_SAME_EDGE_TOL_PX {
        return true;
    }
    let iou = compute_rect_iou(a.rect, b.rect);
    if iou < HIERARCHY_OVERLAP_IOU_FOR_STEP_DEDUP {
        return false;
    }
    let distinct_anchors =
        a.kind.is_structural_anchor() && b.kind.is_structural_anchor() && a.kind != b.kind;
    if distinct_anchors {
        return iou >= HIERARCHY_STRONG_MERGE_IOU
            && max_delta < HIERARCHY_DISTINCT_BAR_EDGE_DELTA_PX;
    }
    if iou >= HIERARCHY_STRONG_MERGE_IOU && max_delta < HIERARCHY_DISTINCT_BAR_EDGE_DELTA_PX {
        return true;
    }
    let aa = (a.rect.width().max(0) as i64) * (a.rect.height().max(0) as i64);
    let ab = (b.rect.width().max(0) as i64) * (b.rect.height().max(0) as i64);
    let min_area = aa.min(ab);
    let max_area = aa.max(ab);
    if min_area <= 0 {
        return false;
    }
    let ratio = (max_area as f64) / (min_area as f64);
    let dw = (b.rect.width() - a.rect.width()).abs();
    let dh = (b.rect.height() - a.rect.height()).abs();
    let involves_wrapper = (a.is_container_fallback && a.kind == DetectedCandidateKind::UiaElement)
        || (b.is_container_fallback && b.kind == DetectedCandidateKind::UiaElement);
    if involves_wrapper
        && ratio < HIERARCHY_REDUNDANT_CONTAINER_AREA_RATIO
        && max_delta < HIERARCHY_REDUNDANT_CONTAINER_MAX_EDGE_DELTA
    {
        return true;
    }
    ratio < HIERARCHY_SIGNIFICANT_AREA_GROWTH_RATIO
        && dw < HIERARCHY_SIGNIFICANT_EDGE_EXPAND_PX
        && dh < HIERARCHY_SIGNIFICANT_EDGE_EXPAND_PX
}

fn should_replace_merged_candidate(
    kept: &DetectedElementCandidate,
    cand: &DetectedElementCandidate,
) -> bool {
    if cand.kind == DetectedCandidateKind::WindowFrame && is_window_frame_subordinate_container(kept)
    {
        return true;
    }
    if kept.kind == DetectedCandidateKind::WindowFrame && is_window_frame_subordinate_container(cand)
    {
        return false;
    }
    if cand.z_priority != kept.z_priority {
        return cand.z_priority > kept.z_priority;
    }
    if cand.is_container_fallback != kept.is_container_fallback {
        return !cand.is_container_fallback;
    }
    false
}

/// 确定性层级归一化、裁剪、严格面积升序、显著几何跃迁去重与对数面积优选裁剪。
pub fn normalize_element_hierarchy_with_policy(
    raw_candidates: Vec<DetectedElementCandidate>,
    screen_width: i32,
    screen_height: i32,
    max_layers: usize,
) -> Vec<DetectedElementCandidate> {
    let mut cleaned = Vec::with_capacity(raw_candidates.len());
    for mut item in raw_candidates {
        if screen_width > 0 && screen_height > 0 {
            item.rect = RectI::new(
                item.rect.left.clamp(0, screen_width),
                item.rect.top.clamp(0, screen_height),
                item.rect.right.clamp(0, screen_width),
                item.rect.bottom.clamp(0, screen_height),
            );
        }
        if item.rect.width() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
            || item.rect.height() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
        {
            continue;
        }
        if item.z_priority == 0 {
            item.z_priority = item.kind.default_priority();
        }
        cleaned.push(item);
    }
    if cleaned.is_empty() {
        return Vec::new();
    }

    let area_of = |c: &DetectedElementCandidate| -> i64 {
        (c.rect.width().max(0) as i64) * (c.rect.height().max(0) as i64)
    };
    cleaned.sort_by(|a, b| {
        area_of(a)
            .cmp(&area_of(b))
            .then_with(|| b.z_priority.cmp(&a.z_priority))
            .then_with(|| a.is_container_fallback.cmp(&b.is_container_fallback))
    });

    let mut deduped: Vec<DetectedElementCandidate> = Vec::with_capacity(cleaned.len());
    for cand in cleaned {
        let mut merged = false;
        for kept in &mut deduped {
            if should_merge_redundant_layer(kept, &cand) {
                if should_replace_merged_candidate(kept, &cand) {
                    *kept = cand.clone();
                }
                merged = true;
                break;
            }
        }
        if !merged {
            deduped.push(cand);
        }
    }

    deduped.sort_by(|a, b| {
        area_of(a)
            .cmp(&area_of(b))
            .then_with(|| b.z_priority.cmp(&a.z_priority))
    });

    if max_layers >= 3 && deduped.len() > max_layers {
        let n = deduped.len();
        let mut keep = vec![false; n];
        keep[0] = true;
        keep[n - 1] = true;
        let mut kept_count = 2usize;

        for (i, item) in deduped.iter().enumerate().take(n - 1).skip(1) {
            if kept_count >= max_layers {
                break;
            }
            if matches!(
                item.kind,
                DetectedCandidateKind::WindowClient
                    | DetectedCandidateKind::WindowFrame
                    | DetectedCandidateKind::MonitorDisplay
            ) {
                keep[i] = true;
                kept_count += 1;
            }
        }

        let log_areas: Vec<f64> = deduped
            .iter()
            .map(|c| (area_of(c).max(1) as f64).ln())
            .collect();
        while kept_count < max_layers {
            let mut best_idx = None;
            let mut best_dist = -1.0f64;
            let mut best_prio = i32::MIN;
            for i in 1..(n - 1) {
                if keep[i] {
                    continue;
                }
                let mut min_dist = f64::MAX;
                for j in 0..n {
                    if keep[j] {
                        min_dist = min_dist.min((log_areas[i] - log_areas[j]).abs());
                    }
                }
                let better = min_dist > best_dist + 1e-6
                    || ((min_dist - best_dist).abs() <= 1e-6
                        && deduped[i].z_priority > best_prio);
                if best_idx.is_none() || better {
                    best_idx = Some(i);
                    best_dist = min_dist;
                    best_prio = deduped[i].z_priority;
                }
            }
            let Some(idx) = best_idx else { break };
            keep[idx] = true;
            kept_count += 1;
        }
        return deduped
            .into_iter()
            .enumerate()
            .filter_map(|(i, c)| keep[i].then_some(c))
            .collect();
    }

    deduped
}

pub fn is_fragment_candidate_for_standard_mode(
    cand: &DetectedElementCandidate,
    dpi_scale: f32,
) -> bool {
    if !matches!(
        cand.kind,
        DetectedCandidateKind::UiaElement | DetectedCandidateKind::Win32Child
    ) {
        return false;
    }
    let s = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let dip_w = (cand.rect.width() as f32) / s;
    let dip_h = (cand.rect.height() as f32) / s;
    if dip_w <= 0.0 || dip_h <= 0.0 {
        return true;
    }
    let ct = cand.uia_control_type;
    if ct == uia_control_type::EDIT
        && dip_w >= STANDARD_MIN_WIDE_EDIT_WIDTH_DIP
        && dip_h >= STANDARD_MIN_WIDE_EDIT_HEIGHT_DIP
    {
        return false;
    }
    if dip_w < STANDARD_MIN_BLOCK_WIDTH_DIP || dip_h < STANDARD_MIN_BLOCK_HEIGHT_DIP {
        return true;
    }
    if matches!(ct, uia_control_type::TEXT | uia_control_type::HYPERLINK)
        && dip_h < STANDARD_INLINE_TEXT_MAX_HEIGHT_DIP
        && dip_w < STANDARD_INLINE_TEXT_MAX_WIDTH_DIP
    {
        return true;
    }
    if !cand.is_container_fallback
        && dip_w <= STANDARD_MICRO_ICON_MAX_SIDE_DIP
        && dip_h <= STANDARD_MICRO_ICON_MAX_SIDE_DIP
    {
        return true;
    }
    !cand.is_container_fallback && (dip_w * dip_h) < STANDARD_MIN_LEAF_AREA_DIP2
}

pub fn resolve_default_hierarchy_index_base(
    candidates: &[DetectedElementCandidate],
    granularity: ElementDetectGranularity,
    dpi_scale: f32,
) -> usize {
    if candidates.is_empty() || granularity == ElementDetectGranularity::Fine {
        return 0;
    }
    let mut fallback_structural: Option<usize> = None;
    for (i, c) in candidates.iter().enumerate() {
        if is_fragment_candidate_for_standard_mode(c, dpi_scale) {
            continue;
        }
        if matches!(
            c.kind,
            DetectedCandidateKind::MonitorDisplay | DetectedCandidateKind::VirtualDesktop
        ) {
            return fallback_structural.unwrap_or(0);
        }
        if matches!(
            c.kind,
            DetectedCandidateKind::WindowClient | DetectedCandidateKind::WindowFrame
        ) {
            if fallback_structural.is_none() {
                fallback_structural = Some(i);
            }
            return fallback_structural.unwrap_or(i);
        }
        return i;
    }
    fallback_structural.unwrap_or(0)
}

/// `#488` 标准区块模式整窗优先判定（含真实标题栏检查，彻底防止 Chrome/Electron 无边框内容区粗框闪整窗）。
pub fn should_prefer_window_frame_by_default(
    candidates: &[DetectedElementCandidate],
    granularity: ElementDetectGranularity,
    cursor_local_pt: (i32, i32),
    dpi_scale: f32,
    optional_window_client_rect: Option<RectI>,
    was_window_frame_edge_snapped: bool,
) -> bool {
    if candidates.is_empty() || granularity != ElementDetectGranularity::Standard {
        return false;
    }
    let Some(frame_idx) = candidates
        .iter()
        .position(|c| c.kind == DetectedCandidateKind::WindowFrame)
    else {
        return false;
    };
    let frame_rect = candidates[frame_idx].rect;
    let effective_dip = resolve_window_frame_edge_magnet_dip(was_window_frame_edge_snapped);
    if is_point_in_window_frame_edge_band(frame_rect, cursor_local_pt, dpi_scale, effective_dip) {
        return true;
    }
    if is_point_in_window_frame_outer_slop(
        frame_rect,
        cursor_local_pt,
        dpi_scale,
        WINDOW_FRAME_OUTER_SLOP_DIP,
    ) {
        return true;
    }
    if let Some(client_rc) = optional_window_client_rect
        && is_point_in_window_non_client_gap(frame_rect, client_rc, cursor_local_pt)
    {
        return true;
    }
    if let Some(client_cand) = candidates
        .iter()
        .find(|c| c.kind == DetectedCandidateKind::WindowClient)
        && is_point_in_window_non_client_gap(frame_rect, client_cand.rect, cursor_local_pt)
    {
        return true;
    }

    // 真实标题栏判定：仅当实际命中 UIA_TITLE_BAR (50037) 时启用整窗优先；
    // 绝不将「同步粗框仅含 WindowFrame 导致 base_idx == frame_idx」误判为标题栏/边缘磁吸！
    let in_frame = cursor_local_pt.0 >= frame_rect.left
        && cursor_local_pt.0 < frame_rect.right
        && cursor_local_pt.1 >= frame_rect.top
        && cursor_local_pt.1 < frame_rect.bottom;
    if in_frame {
        let base_idx = resolve_default_hierarchy_index_base(candidates, granularity, dpi_scale);
        let limit = base_idx.min(candidates.len().saturating_sub(1));
        for cand in &candidates[..=limit] {
            if cand.kind == DetectedCandidateKind::UiaElement
                && cand.uia_control_type == uia_control_type::TITLE_BAR
            {
                return true;
            }
        }
    }
    false
}

/// `#488` 单次默认层级解析快照 SSOT。
pub fn resolve_hierarchy_selection_target(
    candidates: &[DetectedElementCandidate],
    granularity: ElementDetectGranularity,
    dpi_scale: f32,
    cursor_local_pt: (i32, i32),
    optional_window_client_rect: Option<RectI>,
    was_window_frame_edge_snapped: bool,
) -> ResolvedHierarchyTarget {
    if candidates.is_empty() {
        return ResolvedHierarchyTarget::default();
    }
    let frame_idx = candidates
        .iter()
        .position(|c| c.kind == DetectedCandidateKind::WindowFrame);
    let hit_via_outer_slop = frame_idx.is_some_and(|idx| {
        is_point_in_window_frame_outer_slop(
            candidates[idx].rect,
            cursor_local_pt,
            dpi_scale,
            WINDOW_FRAME_OUTER_SLOP_DIP,
        )
    });
    if granularity == ElementDetectGranularity::Fine {
        return ResolvedHierarchyTarget {
            index: 0,
            prefer_window_frame: false,
            hit_via_outer_slop,
        };
    }
    let prefer_frame = should_prefer_window_frame_by_default(
        candidates,
        granularity,
        cursor_local_pt,
        dpi_scale,
        optional_window_client_rect,
        was_window_frame_edge_snapped,
    );
    if prefer_frame && let Some(idx) = frame_idx {
        return ResolvedHierarchyTarget {
            index: idx,
            prefer_window_frame: true,
            hit_via_outer_slop,
        };
    }
    ResolvedHierarchyTarget {
        index: resolve_default_hierarchy_index_base(candidates, granularity, dpi_scale),
        prefer_window_frame: false,
        hit_via_outer_slop,
    }
}

/// 4 DIP 像素空间死区判定（跨越 `#488` 10/16 DIP 边缘磁性带边界时立即破除死区）。
#[allow(clippy::too_many_arguments)]
pub fn is_within_detection_spatial_deadzone(
    current_screen_pt: (i32, i32),
    last_probed_screen_pt: (i32, i32),
    current_client_pt: (i32, i32),
    active_detected_rect: RectI,
    has_detected_hierarchy: bool,
    dpi_scale: f32,
    window_frame_rect: Option<RectI>,
    was_window_frame_edge_snapped: bool,
) -> bool {
    if !has_detected_hierarchy
        || !active_detected_rect.is_valid()
        || current_client_pt.0 < active_detected_rect.left
        || current_client_pt.0 >= active_detected_rect.right
        || current_client_pt.1 < active_detected_rect.top
        || current_client_pt.1 >= active_detected_rect.bottom
    {
        return false;
    }
    if let Some(frame) = window_frame_rect
        && frame.is_valid()
    {
        let last_client_pt = (
            current_client_pt.0 - (current_screen_pt.0 - last_probed_screen_pt.0),
            current_client_pt.1 - (current_screen_pt.1 - last_probed_screen_pt.1),
        );
        let eff_dip = resolve_window_frame_edge_magnet_dip(was_window_frame_edge_snapped);
        let was_in = is_point_in_window_frame_edge_band(frame, last_client_pt, dpi_scale, eff_dip);
        let now_in =
            is_point_in_window_frame_edge_band(frame, current_client_pt, dpi_scale, eff_dip);
        if was_in != now_in {
            return false;
        }
    }
    let scale = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let deadzone_px = (SPATIAL_DEADZONE_DIP * scale) as f64;
    let dx = (current_screen_pt.0 - last_probed_screen_pt.0) as f64;
    let dy = (current_screen_pt.1 - last_probed_screen_pt.1) as f64;
    dx.hypot(dy) < deadzone_px
}

// ── FrozenPointDetectionCache (4x4px 量化 LRU + 260ms 超时严禁写缓存防毒化) ────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrozenPointCacheKey {
    pub top_hwnd_token: u64,
    pub cell_x: i32,
    pub cell_y: i32,
}

#[derive(Debug, Clone)]
pub struct FrozenPointDetectionCache {
    grid_cell_px: i32,
    max_entries: usize,
    order: VecDeque<FrozenPointCacheKey>,
    entries: HashMap<FrozenPointCacheKey, Vec<DetectedElementCandidate>>,
}

impl Default for FrozenPointDetectionCache {
    fn default() -> Self {
        Self::new(4, 256)
    }
}

impl FrozenPointDetectionCache {
    pub fn new(grid_cell_px: i32, max_entries: usize) -> Self {
        Self {
            grid_cell_px: grid_cell_px.max(1),
            max_entries: max_entries.max(1),
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    pub fn make_key(&self, top_hwnd_token: u64, screen_pt: (i32, i32)) -> FrozenPointCacheKey {
        FrozenPointCacheKey {
            top_hwnd_token,
            cell_x: screen_pt.0.div_euclid(self.grid_cell_px),
            cell_y: screen_pt.1.div_euclid(self.grid_cell_px),
        }
    }

    pub fn lookup(
        &mut self,
        top_hwnd_token: u64,
        screen_pt: (i32, i32),
    ) -> Option<Vec<DetectedElementCandidate>> {
        let key = self.make_key(top_hwnd_token, screen_pt);
        let value = self.entries.get(&key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| *k == key) {
            self.order.remove(pos);
        }
        self.order.push_front(key);
        Some(value)
    }

    pub fn put(
        &mut self,
        top_hwnd_token: u64,
        screen_pt: (i32, i32),
        candidates: Vec<DetectedElementCandidate>,
    ) {
        if candidates.is_empty() {
            return;
        }
        let key = self.make_key(top_hwnd_token, screen_pt);
        if self.entries.contains_key(&key) {
            if let Some(pos) = self.order.iter().position(|k| *k == key) {
                self.order.remove(pos);
            }
        } else if self.entries.len() >= self.max_entries
            && let Some(oldest) = self.order.pop_back()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_front(key);
        self.entries.insert(key, candidates);
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 异步 UIA 精化结果能否安全写入量化点缓存门禁：
/// `is_partial_timeout || uia_faulted || elapsed_ms >= ASYNC_REFINE_AWAIT_FALLBACK_MS (260)` 一律严禁写缓存防毒化！
#[inline]
pub fn should_cache_async_refine_result(res: &AsyncRefinedHierarchyResult) -> bool {
    !res.candidates.is_empty()
        && !res.is_partial_timeout
        && !res.uia_faulted
        && res.elapsed_ms < ASYNC_REFINE_AWAIT_FALLBACK_MS
}

/// 会话级窗口与控件分层捕捉器（整合自排除、同步 Z-Order 命中、260ms 防毒化缓存与纯 Rust 边缘吸附）。
#[derive(Debug, Default)]
pub struct WindowElementDetector {
    excluded_overlay_hwnds: Vec<u64>,
    virtual_origin: (i32, i32),
    screen_size: (i32, i32),
    windows: Vec<TopWindowSnapshot>,
    point_cache: FrozenPointDetectionCache,
    generation: u64,
}

impl WindowElementDetector {
    pub fn begin_session(
        &mut self,
        excluded_overlay_hwnds: Vec<u64>,
        virtual_origin: (i32, i32),
        screen_size: (i32, i32),
        raw_windows: Vec<TopWindowSnapshot>,
    ) {
        self.generation += 1;
        self.excluded_overlay_hwnds = excluded_overlay_hwnds;
        self.virtual_origin = virtual_origin;
        self.screen_size = screen_size;
        self.windows = raw_windows
            .into_iter()
            .filter(|w| {
                w.is_visible && !should_exclude_overlay_window(w, &self.excluded_overlay_hwnds)
            })
            .collect();
        self.point_cache.clear();
    }

    pub fn end_session(&mut self) {
        self.generation += 1;
        self.windows.clear();
        self.point_cache.clear();
    }

    pub fn current_generation(&self) -> u64 {
        self.generation
    }

    /// 零阻塞同步 Z-Order 命中查询（已自动排除所有多屏 `Tools3000_CaptureOverlay` 覆盖层窗口）。
    pub fn query_sync(
        &self,
        screen_pt: (i32, i32),
        dpi_scale: f32,
    ) -> (Vec<DetectedElementCandidate>, Option<u64>) {
        let local_pt = (
            screen_pt.0 - self.virtual_origin.0,
            screen_pt.1 - self.virtual_origin.1,
        );
        let mut hit_win: Option<&TopWindowSnapshot> = None;

        // 1. 精确命中窗口外框
        for w in &self.windows {
            if local_pt.0 >= w.local_frame_rect.left
                && local_pt.0 < w.local_frame_rect.right
                && local_pt.1 >= w.local_frame_rect.top
                && local_pt.1 < w.local_frame_rect.bottom
            {
                hit_win = Some(w);
                break;
            }
        }
        // 2. #488 机制 B：未命中精确框时检查普通顶层应用窗口外侧 4 DIP 阴影宽容吸附带
        if hit_win.is_none() {
            for w in &self.windows {
                if is_eligible_for_window_frame_outer_slop(w.is_taskbar, &w.class_name)
                    && is_point_in_window_frame_outer_slop(
                        w.local_frame_rect,
                        local_pt,
                        dpi_scale,
                        WINDOW_FRAME_OUTER_SLOP_DIP,
                    )
                {
                    hit_win = Some(w);
                    break;
                }
            }
        }

        let mut raw = Vec::new();
        let top_hwnd = hit_win.map(|w| w.hwnd_token);
        if let Some(w) = hit_win {
            if w.has_distinct_client && w.local_client_rect.is_valid() {
                raw.push(DetectedElementCandidate {
                    rect: w.local_client_rect,
                    description: format!("{} (Client)", w.title),
                    corner_radius: 0.0,
                    kind: DetectedCandidateKind::WindowClient,
                    z_priority: DetectedCandidateKind::WindowClient.default_priority(),
                    is_container_fallback: true,
                    uia_control_type: 0,
                });
            }
            raw.push(DetectedElementCandidate {
                rect: w.local_frame_rect,
                description: w.title.clone(),
                corner_radius: 8.0,
                kind: DetectedCandidateKind::WindowFrame,
                z_priority: DetectedCandidateKind::WindowFrame.default_priority(),
                is_container_fallback: true,
                uia_control_type: uia_control_type::WINDOW,
            });
        }
        raw.push(DetectedElementCandidate {
            rect: RectI::from_xywh(0, 0, self.screen_size.0, self.screen_size.1),
            description: "Virtual Desktop".to_string(),
            corner_radius: 0.0,
            kind: DetectedCandidateKind::VirtualDesktop,
            z_priority: DetectedCandidateKind::VirtualDesktop.default_priority(),
            is_container_fallback: true,
            uia_control_type: 0,
        });

        let normalized = normalize_element_hierarchy_with_policy(
            raw,
            self.screen_size.0,
            self.screen_size.1,
            HIERARCHY_DEFAULT_MAX_LAYERS,
        );
        (normalized, top_hwnd)
    }

    pub fn lookup_frozen_point_cache(
        &mut self,
        top_hwnd_token: u64,
        screen_pt: (i32, i32),
    ) -> Option<Vec<DetectedElementCandidate>> {
        self.point_cache.lookup(top_hwnd_token, screen_pt)
    }

    /// 吸收异步精细探测结果：严格遵守 `ASYNC_REFINE_AWAIT_FALLBACK_MS = 260` 超时严禁写缓存防毒化！
    /// 返回 `true` 表示结果安全有效且已写入缓存。
    pub fn commit_async_refine_result(&mut self, res: &AsyncRefinedHierarchyResult) -> bool {
        if res.generation != self.generation || !should_cache_async_refine_result(res) {
            return false;
        }
        self.point_cache.put(
            res.top_hwnd_token,
            res.query_screen_pt,
            res.candidates.clone(),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_488_schmitt_hysteresis_10_16_dip_and_real_titlebar_check() {
        let frame = RectI::new(100, 100, 900, 700);
        let chrome_content = DetectedElementCandidate {
            rect: frame,
            kind: DetectedCandidateKind::WindowFrame,
            is_container_fallback: true,
            uia_control_type: uia_control_type::WINDOW,
            ..Default::default()
        };

        // 未进入磁吸态时使用 10 DIP 进入带：距边 12px 不应触发整窗吸附；距边 8px 触发进入
        assert!(!should_prefer_window_frame_by_default(
            std::slice::from_ref(&chrome_content),
            ElementDetectGranularity::Standard,
            (112, 300),
            1.0,
            None,
            false
        ));
        assert!(should_prefer_window_frame_by_default(
            std::slice::from_ref(&chrome_content),
            ElementDetectGranularity::Standard,
            (108, 300),
            1.0,
            None,
            false
        ));
        // 已处于磁吸态时施密特滞回放宽至 16 DIP：距边 14px 保持吸附，距边 18px 退出
        assert!(should_prefer_window_frame_by_default(
            std::slice::from_ref(&chrome_content),
            ElementDetectGranularity::Standard,
            (114, 300),
            1.0,
            None,
            true
        ));
        assert!(!should_prefer_window_frame_by_default(
            std::slice::from_ref(&chrome_content),
            ElementDetectGranularity::Standard,
            (118, 300),
            1.0,
            None,
            true
        ));

        // 真实标题栏控件 (UIA_TITLE_BAR = 50037) 即使位于窗口内部居中也正确触发整窗优先
        let titlebar_stack = vec![
            DetectedElementCandidate {
                rect: RectI::new(100, 100, 900, 130),
                kind: DetectedCandidateKind::UiaElement,
                uia_control_type: uia_control_type::TITLE_BAR,
                is_container_fallback: true,
                ..Default::default()
            },
            chrome_content.clone(),
        ];
        assert!(should_prefer_window_frame_by_default(
            &titlebar_stack,
            ElementDetectGranularity::Standard,
            (400, 120),
            1.0,
            None,
            false
        ));

        // Chrome/Electron 无边框内容区居中仅含 WindowFrame 粗框 -> 绝不误判为整窗磁吸防频闪
        assert!(!should_prefer_window_frame_by_default(
            &[chrome_content],
            ElementDetectGranularity::Standard,
            (450, 400),
            1.0,
            None,
            false
        ));
    }

    #[test]
    fn async_refine_260ms_timeout_forbids_cache_poisoning_and_excludes_self_overlay() {
        let mut det = WindowElementDetector::default();
        det.begin_session(
            vec![0x9999],
            (0, 0),
            (1920, 1080),
            vec![
                TopWindowSnapshot {
                    hwnd_token: 0xAAAA,
                    class_name: CAPTURE_OVERLAY_CLASS_NAME.into(),
                    title: "Overlay Secondary".into(),
                    screen_frame_rect: RectI::new(0, 0, 1920, 1080),
                    local_frame_rect: RectI::new(0, 0, 1920, 1080),
                    local_client_rect: RectI::new(0, 0, 1920, 1080),
                    has_distinct_client: false,
                    is_visible: true,
                    is_taskbar: false,
                    is_browser_or_electron: false,
                },
                TopWindowSnapshot {
                    hwnd_token: 0x2000,
                    class_name: "Chrome_WidgetWin_1".into(),
                    title: "Browser".into(),
                    screen_frame_rect: RectI::new(100, 100, 1200, 800),
                    local_frame_rect: RectI::new(100, 100, 1200, 800),
                    local_client_rect: RectI::new(100, 100, 1200, 800),
                    has_distinct_client: false,
                    is_visible: true,
                    is_taskbar: false,
                    is_browser_or_electron: true,
                },
            ],
        );

        let (cands, top) = det.query_sync((300, 300), 1.0);
        assert_eq!(top, Some(0x2000)); // 自身 Tools3000_CaptureOverlay 被彻底排除
        assert!(!cands.is_empty());

        // 260ms 超时结果严禁写入缓存防毒化
        let timed_out = AsyncRefinedHierarchyResult {
            generation: det.current_generation(),
            top_hwnd_token: 0x2000,
            query_screen_pt: (300, 300),
            candidates: cands.clone(),
            is_partial_timeout: false,
            elapsed_ms: ASYNC_REFINE_AWAIT_FALLBACK_MS,
            uia_faulted: false,
        };
        assert!(!det.commit_async_refine_result(&timed_out));
        assert!(det.lookup_frozen_point_cache(0x2000, (300, 300)).is_none());

        // 正常 <260ms 且非部分超时结果允许写入 4x4px 量化缓存
        let clean = AsyncRefinedHierarchyResult {
            elapsed_ms: 42,
            ..timed_out
        };
        assert!(det.commit_async_refine_result(&clean));
        assert!(det.lookup_frozen_point_cache(0x2000, (302, 301)).is_some());
    }
}
