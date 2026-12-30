//! 截图选区几何与多屏负坐标钳制 (`selection`) + 自定义自动保存文件名模板引擎 (`CaptureFilenameTemplate`)。
//!
//! 100% 承载 `CaptureSelectionGeometry.h` 与 `CaptureFilenameTemplate.h` 全部数学契约与安全清洗红线：
//! - 11 项宽高比预设、光标内切包围拖拽终点解算、8 方向把手等比防压扁调整、`#580` Space 平移门禁；
//! - 原生完整支持多屏负坐标副屏虚拟桌面边界钳制 (`RectI` 任意 `[min_x..max_x, min_y..max_y]`)；
//! - `{date}`/`{time}`/`{datetime}`/`{app}`/`{window}`/`{title}`/`{w}`/`{h}`/`{seq}` 单遍安全展开、
//!   Windows 非法字符与保留设备名 (`CON`/`NUL`/`COM1`..`LPT9`) 清洗、UTF-8 码点安全截断与重名防覆写。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use t3k_graphics::RectI;

/// 选区宽高比预设（11 项零空洞对称排布，对齐 `#478`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectRatioPreset {
    #[default]
    Free,
    Ratio16x9,
    Ratio4x3,
    Ratio1x1,
    RatioGolden,
    Ratio3x2,
    Ratio16x10,
    Ratio21x9,
    Ratio9x16,
    Ratio3x4,
    Ratio2x3,
}

pub const ASPECT_RATIO_POPUP_DISPLAY_ORDER: [AspectRatioPreset; 11] = [
    AspectRatioPreset::Free,
    AspectRatioPreset::Ratio1x1,
    AspectRatioPreset::Ratio4x3,
    AspectRatioPreset::Ratio3x2,
    AspectRatioPreset::Ratio16x9,
    AspectRatioPreset::Ratio16x10,
    AspectRatioPreset::Ratio21x9,
    AspectRatioPreset::RatioGolden,
    AspectRatioPreset::Ratio9x16,
    AspectRatioPreset::Ratio3x4,
    AspectRatioPreset::Ratio2x3,
];

/// 选区 8 方向控制把手与主体命中区。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitArea {
    #[default]
    None,
    Body,
    LT,
    T,
    RT,
    R,
    RB,
    B,
    LB,
    L,
}

#[allow(clippy::approx_constant)]
pub const fn resolve_aspect_ratio_value(preset: AspectRatioPreset) -> f32 {
    match preset {
        AspectRatioPreset::Ratio16x9 => 16.0 / 9.0,
        AspectRatioPreset::Ratio4x3 => 4.0 / 3.0,
        AspectRatioPreset::Ratio1x1 => 1.0,
        AspectRatioPreset::RatioGolden => 1.618_034,
        AspectRatioPreset::Ratio3x2 => 3.0 / 2.0,
        AspectRatioPreset::Ratio16x10 => 16.0 / 10.0,
        AspectRatioPreset::Ratio21x9 => 21.0 / 9.0,
        AspectRatioPreset::Ratio9x16 => 9.0 / 16.0,
        AspectRatioPreset::Ratio3x4 => 3.0 / 4.0,
        AspectRatioPreset::Ratio2x3 => 2.0 / 3.0,
        AspectRatioPreset::Free => 0.0,
    }
}

pub const fn swap_aspect_ratio_preset(preset: AspectRatioPreset) -> AspectRatioPreset {
    match preset {
        AspectRatioPreset::Ratio16x9 => AspectRatioPreset::Ratio9x16,
        AspectRatioPreset::Ratio9x16 => AspectRatioPreset::Ratio16x9,
        AspectRatioPreset::Ratio4x3 => AspectRatioPreset::Ratio3x4,
        AspectRatioPreset::Ratio3x4 => AspectRatioPreset::Ratio4x3,
        AspectRatioPreset::Ratio3x2 => AspectRatioPreset::Ratio2x3,
        AspectRatioPreset::Ratio2x3 => AspectRatioPreset::Ratio3x2,
        other => other,
    }
}

pub const fn aspect_ratio_short_label(preset: AspectRatioPreset, chinese: bool) -> &'static str {
    match preset {
        AspectRatioPreset::Ratio16x9 => "16:9",
        AspectRatioPreset::Ratio4x3 => "4:3",
        AspectRatioPreset::Ratio1x1 => "1:1",
        AspectRatioPreset::RatioGolden => "1.618:1",
        AspectRatioPreset::Ratio3x2 => "3:2",
        AspectRatioPreset::Ratio16x10 => "16:10",
        AspectRatioPreset::Ratio21x9 => "21:9",
        AspectRatioPreset::Ratio9x16 => "9:16",
        AspectRatioPreset::Ratio3x4 => "3:4",
        AspectRatioPreset::Ratio2x3 => "2:3",
        AspectRatioPreset::Free => {
            if chinese {
                "自由比例"
            } else {
                "Free"
            }
        }
    }
}

/// 16 语种本地化选区比例标签：固定比例走数学比值，`Free` 使用外部 i18n 传入译文。
pub fn aspect_ratio_short_label_localized(preset: AspectRatioPreset, free_label: &str) -> String {
    match preset {
        AspectRatioPreset::Free => free_label.to_string(),
        other => aspect_ratio_short_label(other, false).to_string(),
    }
}

/// 将任意屏幕/画布点安全钳制到给定虚拟桌面边界（全支持负坐标副屏）。
#[inline]
pub const fn clamp_point_to_bounds(pt: (i32, i32), bounds: RectI) -> (i32, i32) {
    if !bounds.is_valid() {
        return pt;
    }
    let x = if pt.0 < bounds.left {
        bounds.left
    } else if pt.0 > bounds.right {
        bounds.right
    } else {
        pt.0
    };
    let y = if pt.1 < bounds.top {
        bounds.top
    } else if pt.1 > bounds.bottom {
        bounds.bottom
    } else {
        pt.1
    };
    (x, y)
}

/// 规范化矩形并安全钳制到可能包含负坐标的虚拟桌面边界内。
pub fn clamp_rect_to_virtual_bounds(raw: RectI, virtual_bounds: RectI) -> RectI {
    let l = raw.left.min(raw.right);
    let r = raw.left.max(raw.right);
    let t = raw.top.min(raw.bottom);
    let b = raw.top.max(raw.bottom);
    if !virtual_bounds.is_valid() {
        return RectI::new(l, t, r, b);
    }
    RectI::new(
        l.clamp(virtual_bounds.left, virtual_bounds.right),
        t.clamp(virtual_bounds.top, virtual_bounds.bottom),
        r.clamp(virtual_bounds.left, virtual_bounds.right),
        b.clamp(virtual_bounds.top, virtual_bounds.bottom),
    )
}

/// 拖拽拉框终点解算 SSOT（光标内切包围，原生支持负坐标副屏虚拟桌面边界）。
pub fn resolve_constrained_drag_end(
    drag_start: (i32, i32),
    raw_cursor: (i32, i32),
    preset: AspectRatioPreset,
    bounds: RectI,
) -> (i32, i32) {
    let start = clamp_point_to_bounds(drag_start, bounds);
    let cursor = clamp_point_to_bounds(raw_cursor, bounds);
    let ratio = resolve_aspect_ratio_value(preset);
    if ratio <= 0.0 {
        return cursor;
    }
    let dx = (cursor.0 - start.0) as f32;
    let dy = (cursor.1 - start.1) as f32;
    let abs_w = dx.abs();
    let abs_h = dy.abs();
    if abs_w < 0.5 || abs_h < 0.5 {
        return start;
    }
    let sign_x = if dx >= 0.0 { 1.0 } else { -1.0 };
    let sign_y = if dy >= 0.0 { 1.0 } else { -1.0 };
    let (fit_w, fit_h) = if abs_w / ratio <= abs_h {
        (abs_w, abs_w / ratio)
    } else {
        (abs_h * ratio, abs_h)
    };
    let out = (
        (start.0 as f32 + sign_x * fit_w).round() as i32,
        (start.1 as f32 + sign_y * fit_h).round() as i32,
    );
    clamp_point_to_bounds(out, bounds)
}

/// `#580` Space 空格平移选区门禁：严禁在 0x0 或 `<= 3px` 空选区状态切入 Space 平移。
#[inline]
pub const fn should_pan_selection_during_drag(
    live_space_down: bool,
    drag_start: (i32, i32),
    drag_end: (i32, i32),
    already_panning: bool,
) -> bool {
    if !live_space_down {
        return false;
    }
    already_panning
        || (drag_end.0 - drag_start.0).abs() > 3
        || (drag_end.1 - drag_start.1).abs() > 3
}

/// 整体平移选区并钳制至虚拟桌面边界（保持选区宽高 100% 不变，兼容负坐标多屏）。
pub fn pan_selection_endpoints_clamped(
    drag_start: &mut (i32, i32),
    drag_end: &mut (i32, i32),
    dx: i32,
    dy: i32,
    bounds: RectI,
) {
    let min_x = drag_start.0.min(drag_end.0) + dx;
    let max_x = drag_start.0.max(drag_end.0) + dx;
    let min_y = drag_start.1.min(drag_end.1) + dy;
    let max_y = drag_start.1.max(drag_end.1) + dy;
    let width = max_x - min_x;
    let height = max_y - min_y;

    let mut shift_x = dx;
    let mut shift_y = dy;
    if bounds.is_valid() {
        if width <= bounds.width() {
            if min_x < bounds.left {
                shift_x += bounds.left - min_x;
            } else if max_x > bounds.right {
                shift_x -= max_x - bounds.right;
            }
        }
        if height <= bounds.height() {
            if min_y < bounds.top {
                shift_y += bounds.top - min_y;
            } else if max_y > bounds.bottom {
                shift_y -= max_y - bounds.bottom;
            }
        }
    }
    drag_start.0 += shift_x;
    drag_start.1 += shift_y;
    drag_end.0 += shift_x;
    drag_end.1 += shift_y;
}

/// 中心锚定按指定比例重算选区并严格钳制于可能含负坐标的虚拟边界内（`#478`）。
pub fn compute_selection_rect_for_aspect_ratio(
    current: RectI,
    preset: AspectRatioPreset,
    bounds: RectI,
    min_size: f32,
) -> RectI {
    let l0 = current.left.min(current.right) as f32;
    let r0 = current.left.max(current.right) as f32;
    let t0 = current.top.min(current.bottom) as f32;
    let b0 = current.top.max(current.bottom) as f32;
    let w = r0 - l0;
    let h = b0 - t0;
    let ratio = resolve_aspect_ratio_value(preset);
    if ratio <= 0.0 || w < 1.0 || h < 1.0 {
        return RectI::new(l0.round() as i32, t0.round() as i32, r0.round() as i32, b0.round() as i32);
    }

    let safe_min = min_size.max(1.0);
    let (bl, bt, br, bb) = if bounds.is_valid() {
        (bounds.left as f32, bounds.top as f32, bounds.right as f32, bounds.bottom as f32)
    } else {
        (-1e6, -1e6, 1e6, 1e6)
    };
    let bw = (br - bl).max(1.0);
    let bh = (bb - bt).max(1.0);
    let cx = (l0 + r0) * 0.5;
    let cy = (t0 + b0) * 0.5;

    let (mut nw, mut nh) = if w / h > ratio {
        (h * ratio, h)
    } else {
        (w, w / ratio)
    };
    let min_w = safe_min.max(safe_min * ratio);
    let min_h = safe_min.max(safe_min / ratio);
    if nw < min_w {
        nw = min_w;
        nh = nw / ratio;
    }
    if nh < min_h {
        nh = min_h;
        nw = nh * ratio;
    }
    if nw > bw {
        nw = bw;
        nh = nw / ratio;
    }
    if nh > bh {
        nh = bh;
        nw = nh * ratio;
    }

    let mut l = cx - nw * 0.5;
    let mut r = cx + nw * 0.5;
    if l < bl {
        r += bl - l;
        l = bl;
    }
    if r > br {
        l -= r - br;
        r = br;
        if l < bl {
            l = bl;
        }
    }
    let mut t = cy - nh * 0.5;
    let mut b = cy + nh * 0.5;
    if t < bt {
        b += bt - t;
        t = bt;
    }
    if b > bb {
        t -= b - bb;
        b = bb;
        if t < bt {
            t = bt;
        }
    }
    RectI::new(l.round() as i32, t.round() as i32, r.round() as i32, b.round() as i32)
}

/// 8 方向把手调整 / 整体拖动几何解算（原生兼容负坐标多屏虚拟边界）。
#[allow(clippy::too_many_arguments)]
pub fn resolve_adjusted_selection_rect(
    start_rect: RectI,
    handle: HitArea,
    total_dx: i32,
    total_dy: i32,
    preset: AspectRatioPreset,
    bounds: RectI,
    min_size: f32,
) -> RectI {
    // 统一平移到相对 bounds 左上角 [0..bw, 0..bh] 求解，再还原至绝对虚拟坐标（100% 兼容负坐标）
    let ox = if bounds.is_valid() { bounds.left } else { 0 };
    let oy = if bounds.is_valid() { bounds.top } else { 0 };
    let max_w = if bounds.is_valid() {
        bounds.width() as f32
    } else {
        1e6
    };
    let max_h = if bounds.is_valid() {
        bounds.height() as f32
    } else {
        1e6
    };
    let safe_min = min_size.max(1.0);

    let orig_l = (start_rect.left.min(start_rect.right) - ox) as f32;
    let orig_t = (start_rect.top.min(start_rect.bottom) - oy) as f32;
    let orig_r = (start_rect.left.max(start_rect.right) - ox) as f32;
    let orig_b = (start_rect.top.max(start_rect.bottom) - oy) as f32;

    if handle == HitArea::Body {
        let w = orig_r - orig_l;
        let h = orig_b - orig_t;
        let l = (orig_l + total_dx as f32).clamp(0.0, (max_w - w).max(0.0));
        let t = (orig_t + total_dy as f32).clamp(0.0, (max_h - h).max(0.0));
        return RectI::new(
            ox + l.round() as i32,
            oy + t.round() as i32,
            ox + (l + w).round() as i32,
            oy + (t + h).round() as i32,
        );
    }

    let (mut l, mut t, mut r, mut b) = (orig_l, orig_t, orig_r, orig_b);
    match handle {
        HitArea::LT => {
            l += total_dx as f32;
            t += total_dy as f32;
        }
        HitArea::T => t += total_dy as f32,
        HitArea::RT => {
            r += total_dx as f32;
            t += total_dy as f32;
        }
        HitArea::R => r += total_dx as f32,
        HitArea::RB => {
            r += total_dx as f32;
            b += total_dy as f32;
        }
        HitArea::B => b += total_dy as f32,
        HitArea::LB => {
            l += total_dx as f32;
            b += total_dy as f32;
        }
        HitArea::L => l += total_dx as f32,
        _ => {}
    }

    let ratio = resolve_aspect_ratio_value(preset);
    if ratio > 0.0 {
        let min_w = safe_min.max(safe_min * ratio);
        let min_h = safe_min.max(safe_min / ratio);
        match handle {
            HitArea::L | HitArea::R => {
                let drag_left = handle == HitArea::L;
                let anchor_x = if drag_left { orig_r } else { orig_l };
                let cy = (orig_t + orig_b) * 0.5;
                let max_allowed_w = (if drag_left { anchor_x } else { max_w - anchor_x })
                    .min(max_w.min(max_h * ratio));
                let raw_w = if drag_left { anchor_x - l } else { r - anchor_x };
                let w = raw_w.clamp(min_w.min(max_allowed_w), max_allowed_w);
                let h = (w / ratio).min(max_h);
                if drag_left {
                    r = anchor_x;
                    l = anchor_x - w;
                } else {
                    l = anchor_x;
                    r = anchor_x + w;
                }
                t = (cy - h * 0.5).clamp(0.0, (max_h - h).max(0.0));
                b = (t + h).clamp(0.0, max_h);
            }
            HitArea::T | HitArea::B => {
                let drag_top = handle == HitArea::T;
                let anchor_y = if drag_top { orig_b } else { orig_t };
                let cx = (orig_l + orig_r) * 0.5;
                let max_allowed_h = (if drag_top { anchor_y } else { max_h - anchor_y })
                    .min(max_h.min(max_w / ratio));
                let raw_h = if drag_top { anchor_y - t } else { b - anchor_y };
                let h = raw_h.clamp(min_h.min(max_allowed_h), max_allowed_h);
                let w = (h * ratio).min(max_w);
                if drag_top {
                    b = anchor_y;
                    t = anchor_y - h;
                } else {
                    t = anchor_y;
                    b = anchor_y + h;
                }
                l = (cx - w * 0.5).clamp(0.0, (max_w - w).max(0.0));
                r = (l + w).clamp(0.0, max_w);
            }
            _ => {
                let drag_left = matches!(handle, HitArea::LT | HitArea::LB);
                let drag_top = matches!(handle, HitArea::LT | HitArea::RT);
                let anchor_x = if drag_left { orig_r } else { orig_l };
                let anchor_y = if drag_top { orig_b } else { orig_t };
                let cx = (if drag_left { l } else { r }).clamp(0.0, max_w);
                let cy = (if drag_top { t } else { b }).clamp(0.0, max_h);
                let avail_w = if drag_left { anchor_x } else { max_w - anchor_x };
                let avail_h = if drag_top { anchor_y } else { max_h - anchor_y };
                let max_allowed_w = avail_w.min(avail_h * ratio);
                let raw_w = if drag_left { anchor_x - cx } else { cx - anchor_x };
                let raw_h = if drag_top { anchor_y - cy } else { cy - anchor_y };
                let fit_w = if raw_w / ratio <= raw_h {
                    raw_w
                } else {
                    raw_h * ratio
                }
                .clamp(min_w.min(max_allowed_w), max_allowed_w);
                let fit_h = fit_w / ratio;
                if drag_left {
                    r = anchor_x;
                    l = anchor_x - fit_w;
                } else {
                    l = anchor_x;
                    r = anchor_x + fit_w;
                }
                if drag_top {
                    b = anchor_y;
                    t = anchor_y - fit_h;
                } else {
                    t = anchor_y;
                    b = anchor_y + fit_h;
                }
            }
        }
    } else {
        l = l.clamp(0.0, max_w);
        r = r.clamp(0.0, max_w);
        t = t.clamp(0.0, max_h);
        b = b.clamp(0.0, max_h);
        if r - l < safe_min {
            if matches!(handle, HitArea::L | HitArea::LT | HitArea::LB) {
                l = (r - safe_min).max(0.0);
            } else {
                r = (l + safe_min).min(max_w);
            }
        }
        if b - t < safe_min {
            if matches!(handle, HitArea::T | HitArea::LT | HitArea::RT) {
                t = (b - safe_min).max(0.0);
            } else {
                b = (t + safe_min).min(max_h);
            }
        }
    }

    RectI::new(
        ox + l.round() as i32,
        oy + t.round() as i32,
        ox + r.round() as i32,
        oy + b.round() as i32,
    )
}

/// 命中测试选区 8 向调节把手与主体区域（含负坐标多屏兼容，优先命中四角 -> 四边 -> 主体）。
pub fn hit_test_selection_area(sel: RectI, pt: (i32, i32), handle_radius_px: i32) -> HitArea {
    let l = sel.left.min(sel.right);
    let r = sel.left.max(sel.right);
    let t = sel.top.min(sel.bottom);
    let b = sel.top.max(sel.bottom);
    if r <= l || b <= t {
        return HitArea::None;
    }
    let rad = handle_radius_px.clamp(4, 24);
    let mx = (l + r) / 2;
    let my = (t + b) / 2;
    let near = |hx: i32, hy: i32| -> bool {
        (pt.0 - hx).abs() <= rad && (pt.1 - hy).abs() <= rad
    };

    if near(l, t) {
        return HitArea::LT;
    }
    if near(r, t) {
        return HitArea::RT;
    }
    if near(r, b) {
        return HitArea::RB;
    }
    if near(l, b) {
        return HitArea::LB;
    }
    if near(mx, t) {
        return HitArea::T;
    }
    if near(r, my) {
        return HitArea::R;
    }
    if near(mx, b) {
        return HitArea::B;
    }
    if near(l, my) {
        return HitArea::L;
    }

    // 边缘线带命中
    let edge_tol = (rad / 2).max(4);
    if pt.1 >= t - edge_tol && pt.1 <= b + edge_tol {
        if (pt.0 - l).abs() <= edge_tol {
            return HitArea::L;
        }
        if (pt.0 - r).abs() <= edge_tol {
            return HitArea::R;
        }
    }
    if pt.0 >= l - edge_tol && pt.0 <= r + edge_tol {
        if (pt.1 - t).abs() <= edge_tol {
            return HitArea::T;
        }
        if (pt.1 - b).abs() <= edge_tol {
            return HitArea::B;
        }
    }

    if pt.0 >= l && pt.0 <= r && pt.1 >= t && pt.1 <= b {
        HitArea::Body
    } else {
        HitArea::None
    }
}

// ── CaptureFilenameTemplate（自定义文件名模板与 Windows 非法字符净化） ─────────

pub const DEFAULT_CAPTURE_FILENAME_TEMPLATE: &str = "Tools3000_{datetime}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilenameLocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Default for FilenameLocalTime {
    fn default() -> Self {
        Self {
            year: 2026,
            month: 10,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilenameTemplateContext {
    pub local_time: FilenameLocalTime,
    pub app_name: String,
    pub window_title: String,
    pub sequence_number: u32,
    pub default_prefix: String,
    pub width: u32,
    pub height: u32,
}

impl Default for FilenameTemplateContext {
    fn default() -> Self {
        Self {
            local_time: FilenameLocalTime::default(),
            app_name: String::new(),
            window_title: String::new(),
            sequence_number: 1,
            default_prefix: "Tools3000".to_string(),
            width: 0,
            height: 0,
        }
    }
}

pub struct CaptureFilenameTemplate;

impl CaptureFilenameTemplate {
    fn is_windows_illegal_char(ch: char) -> bool {
        let cp = ch as u32;
        cp < 0x20
            || cp == 0x7F
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }

    pub fn is_windows_reserved_device_name(stem: &str) -> bool {
        let base = stem.split('.').next().unwrap_or(stem).trim_end_matches(' ');
        let upper = base.to_ascii_uppercase();
        if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
            return true;
        }
        let bytes = upper.as_bytes();
        bytes.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && (b'1'..=b'9').contains(&bytes[3])
    }

    fn avoid_reserved_name(mut value: String) -> String {
        if value.is_empty() || !Self::is_windows_reserved_device_name(&value) {
            return value;
        }
        if let Some(dot) = value.find('.') {
            value.insert(dot, '_');
        } else {
            value.push('_');
        }
        value
    }

    fn strip_dot_dot(mut value: String) -> String {
        while let Some(pos) = value.find("..") {
            let mut end = pos + 2;
            while end < value.len() && value.as_bytes()[end] == b'.' {
                end += 1;
            }
            value.replace_range(pos..end, "");
        }
        value
    }

    fn strip_trailing_exe(raw: &str) -> &str {
        let base = raw.rsplit(['\\', '/']).next().unwrap_or(raw);
        if base.len() > 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
            &base[..base.len() - 4]
        } else {
            base
        }
    }

    fn sanitize_extension(ext: &str) -> String {
        let clean: String = ext
            .trim()
            .trim_start_matches('.')
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if clean.is_empty() {
            "png".to_string()
        } else {
            clean
        }
    }

    /// 净化单个文件名令牌（清非法字符、`..`、保留设备名并按 Unicode 标量值安全截断）。
    pub fn sanitize_token(raw: &str, max_chars: usize) -> String {
        if raw.is_empty() {
            return String::new();
        }
        let mut filtered = String::with_capacity(raw.len());
        let mut last_sep = false;
        for ch in raw.chars() {
            if Self::is_windows_illegal_char(ch) {
                continue;
            }
            if ch.is_ascii_whitespace() || ch == '_' {
                if !filtered.is_empty() && !last_sep {
                    filtered.push('_');
                    last_sep = true;
                }
                continue;
            }
            filtered.push(ch);
            last_sep = false;
        }
        filtered = Self::strip_dot_dot(filtered);
        let mut trimmed = filtered
            .trim_matches(|c: char| matches!(c, '.' | ' ' | '_'))
            .to_string();
        if max_chars > 0 {
            trimmed = trimmed
                .chars()
                .take(max_chars)
                .collect::<String>()
                .trim_matches(|c: char| matches!(c, '.' | ' ' | '_'))
                .to_string();
        }
        if trimmed.is_empty() {
            return String::new();
        }
        Self::avoid_reserved_name(trimmed)
    }

    /// 跨日自动归 1 的无锁原子递增序号生成器。
    pub fn next_daily_sequence_number(ymd: u32) -> u32 {
        static DAILY_SEQ_STATE: AtomicU64 = AtomicU64::new(0);
        let mut cur = DAILY_SEQ_STATE.load(Ordering::Relaxed);
        loop {
            let cur_day = (cur >> 32) as u32;
            let cur_seq = (cur & 0xFFFF_FFFF) as u32;
            let next_seq = if cur_day == ymd { cur_seq + 1 } else { 1 };
            let desired = ((ymd as u64) << 32) | (next_seq as u64);
            match DAILY_SEQ_STATE.compare_exchange_weak(
                cur,
                desired,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next_seq,
                Err(actual) => cur = actual,
            }
        }
    }

    /// 单遍安全展开 `{date}`/`{time}`/`{datetime}`/`{app}`/`{window}`/`{title}`/`{w}`/`{h}`/`{seq}` 模板。
    pub fn format_filename(
        template: &str,
        ctx: &FilenameTemplateContext,
        extension: &str,
    ) -> String {
        let lt = &ctx.local_time;
        let date_str = format!("{:04}{:02}{:02}", lt.year, lt.month, lt.day);
        let time_str = format!("{:02}{:02}{:02}", lt.hour, lt.minute, lt.second);
        let datetime_str = format!("{date_str}_{time_str}");

        let app_token = {
            let s = Self::sanitize_token(Self::strip_trailing_exe(&ctx.app_name), 32);
            if s.is_empty() {
                "Desktop".to_string()
            } else {
                s
            }
        };
        let window_token = {
            let s = Self::sanitize_token(&ctx.window_title, 48);
            if s.is_empty() {
                "Screen".to_string()
            } else {
                s
            }
        };
        let seq_str = format!("{:03}", ctx.sequence_number.max(1));
        let w_str = ctx.width.to_string();
        let h_str = ctx.height.to_string();
        let safe_prefix = {
            let p = Self::sanitize_token(&ctx.default_prefix, 32);
            if p.is_empty() {
                "Tools3000".to_string()
            } else {
                p
            }
        };
        let safe_ext = Self::sanitize_extension(extension);

        // 单遍展开（彻底免疫窗口标题包含 `{date}` 触发二次展开）
        let mut expanded = String::with_capacity(template.len() + 64);
        let bytes = template.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'{'
                && let Some(rel_close) = template[i + 1..].find('}')
                && rel_close <= 15
            {
                let token = &template[i + 1..i + 1 + rel_close];
                let replacement: Option<&str> = match token {
                    "date" => Some(&date_str),
                    "time" => Some(&time_str),
                    "datetime" => Some(&datetime_str),
                    "app" => Some(&app_token),
                    "window" | "title" => Some(&window_token),
                    "w" | "width" => Some(&w_str),
                    "h" | "height" => Some(&h_str),
                    "seq" => Some(&seq_str),
                    _ => None,
                };
                if let Some(val) = replacement {
                    expanded.push_str(val);
                    i += rel_close + 2;
                    continue;
                }
            }
            let ch = template[i..].chars().next().unwrap();
            expanded.push(ch);
            i += ch.len_utf8();
        }

        let mut cleaned = String::with_capacity(expanded.len());
        for ch in expanded.chars() {
            if Self::is_windows_illegal_char(ch) {
                continue;
            }
            if ch.is_ascii_whitespace() {
                if !cleaned.is_empty() && !cleaned.ends_with(['_', '-']) {
                    cleaned.push('_');
                }
                continue;
            }
            if ch == '_' {
                if cleaned.ends_with('-') {
                    cleaned.pop();
                    cleaned.push('_');
                } else if !cleaned.is_empty() && !cleaned.ends_with('_') {
                    cleaned.push('_');
                }
                continue;
            }
            if ch == '-' {
                if cleaned.is_empty() || cleaned.ends_with(['-', '_']) {
                    continue;
                }
                cleaned.push('-');
                continue;
            }
            cleaned.push(ch);
        }

        cleaned = Self::strip_dot_dot(cleaned);
        cleaned = cleaned
            .trim_matches(|c: char| matches!(c, '.' | ' ' | '_' | '-'))
            .chars()
            .take(180)
            .collect::<String>()
            .trim_matches(|c: char| matches!(c, '.' | ' ' | '_' | '-'))
            .to_string();

        let dot_ext = format!(".{safe_ext}");
        if cleaned.len() > dot_ext.len()
            && cleaned.as_bytes()[cleaned.len() - dot_ext.len()..]
                .eq_ignore_ascii_case(dot_ext.as_bytes())
        {
            cleaned.truncate(cleaned.len() - dot_ext.len());
            cleaned = cleaned
                .trim_matches(|c: char| matches!(c, '.' | ' ' | '_' | '-'))
                .to_string();
        }
        if cleaned.is_empty() {
            cleaned = format!("{safe_prefix}_{datetime_str}");
        }
        cleaned = Self::avoid_reserved_name(cleaned);
        format!("{cleaned}{dot_ext}")
    }

    pub fn format_save_as_filename(
        configured_save_as_template: &str,
        fallback_auto_save_template: &str,
        ctx: &FilenameTemplateContext,
        extension: &str,
    ) -> String {
        let mut effective = configured_save_as_template.trim().to_string();
        if effective.is_empty() {
            effective = fallback_auto_save_template.trim().to_string();
        }
        if effective.is_empty() || effective == DEFAULT_CAPTURE_FILENAME_TEMPLATE {
            let prefix = if ctx.default_prefix.is_empty() {
                "Tools3000"
            } else {
                ctx.default_prefix.as_str()
            };
            effective = format!("{prefix}_{{datetime}}");
        }
        Self::format_filename(&effective, ctx, extension)
    }

    pub fn resolve_unique_file_path(directory: &Path, desired_file_name: &str) -> PathBuf {
        let base = directory.join(desired_file_name);
        if !base.exists() {
            return base;
        }
        let p = Path::new(desired_file_name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("capture");
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("png");
        for suffix in 2..=9999 {
            let cand = directory.join(format!("{stem}_{suffix}.{ext}"));
            if !cand.exists() {
                return cand;
            }
        }
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_coordinate_secondary_monitor_selection_and_ratio_lock() {
        // 左侧负坐标副屏 [-1920..0, -200..880] + 主屏 [0..1920, 0..1080]
        let virt = RectI::new(-1920, -200, 1920, 1080);

        // 在负坐标副屏按 16:9 光标内切拖拽
        let end = resolve_constrained_drag_end(
            (-1600, -100),
            (-1200, 200),
            AspectRatioPreset::Ratio16x9,
            virt,
        );
        let sel = RectI::new(-1600, -100, end.0, end.1);
        assert!(virt.contains_rect(sel));
        let ratio = (sel.width() as f32) / (sel.height() as f32);
        assert!((ratio - (16.0 / 9.0)).abs() < 0.02);

        // 负坐标平移钳制不越左界 -1920 且保持宽高不变
        let mut s = (-1800, -100);
        let mut e = (-1400, 100);
        pan_selection_endpoints_clamped(&mut s, &mut e, -300, -200, virt);
        assert_eq!(s.0.min(e.0), -1920);
        assert_eq!(s.1.min(e.1), -200);
        assert_eq!((e.0 - s.0).abs(), 400);
        assert_eq!((e.1 - s.1).abs(), 200);

        // #580 空选区严禁 Space 平移
        assert!(!should_pan_selection_during_drag(true, (-1000, 100), (-1002, 101), false));
        assert!(should_pan_selection_during_drag(true, (-1000, 100), (-900, 200), false));
    }

    #[test]
    fn filename_template_sanitizes_illegal_chars_traversal_and_reserved_names() {
        let ctx = FilenameTemplateContext {
            local_time: FilenameLocalTime {
                year: 2026,
                month: 10,
                day: 25,
                hour: 9,
                minute: 5,
                second: 3,
            },
            app_name: r"C:\Program Files\Code.exe".into(),
            window_title: r"../../report:2026?*<{date}>中文标题".into(),
            sequence_number: 7,
            default_prefix: "Tools3000".into(),
            width: 1920,
            height: 1080,
        };
        let name = CaptureFilenameTemplate::format_filename(
            "{app}_{date}_{time}_{w}x{h}_{seq}_{window}",
            &ctx,
            ".PNG",
        );
        assert_eq!(
            name,
            "Code_20261025_090503_1920x1080_007_report2026{date}中文标题.png"
        );
        assert!(!name.contains(".."));
        assert!(!name.contains(':'));
        assert!(!name.contains('/'));

        // Windows 保留设备名 CON / NUL / COM1 必须自动追加下划线避让
        let reserved_ctx = FilenameTemplateContext {
            app_name: "CON.exe".into(),
            ..Default::default()
        };
        let reserved = CaptureFilenameTemplate::format_filename("{app}", &reserved_ctx, "png");
        assert_eq!(reserved, "CON_.png");
    }

    #[test]
    fn selection_8_handle_and_body_hit_test_works_in_negative_coords() {
        let sel = RectI::new(-1600, -200, -1000, 200);
        assert_eq!(hit_test_selection_area(sel, (-1600, -200), 8), HitArea::LT);
        assert_eq!(hit_test_selection_area(sel, (-1300, -200), 8), HitArea::T);
        assert_eq!(hit_test_selection_area(sel, (-1000, -200), 8), HitArea::RT);
        assert_eq!(hit_test_selection_area(sel, (-1000, 0), 8), HitArea::R);
        assert_eq!(hit_test_selection_area(sel, (-1000, 200), 8), HitArea::RB);
        assert_eq!(hit_test_selection_area(sel, (-1300, 200), 8), HitArea::B);
        assert_eq!(hit_test_selection_area(sel, (-1600, 200), 8), HitArea::LB);
        assert_eq!(hit_test_selection_area(sel, (-1600, 0), 8), HitArea::L);
        assert_eq!(hit_test_selection_area(sel, (-1300, 0), 8), HitArea::Body);
        assert_eq!(hit_test_selection_area(sel, (-900, 0), 8), HitArea::None);
        assert_eq!(
            aspect_ratio_short_label_localized(AspectRatioPreset::Free, "حرة"),
            "حرة"
        );
        assert_eq!(
            aspect_ratio_short_label_localized(AspectRatioPreset::Ratio16x9, "حرة"),
            "16:9"
        );
    }
}
