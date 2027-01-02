//! `Tools3000_ScrollCaptureControlBar`、`Tools3000_ScrollPopover` 与 `Tools3000_ScrollTooltip`
//!
//! 严格对齐 E2E 与像素级设计契约：
//! - 紧凑微晶悬浮控制栏 (`~448x40 @ 1.0x`) + `[Grip + 状态点 + 等宽 W×H]` + 9 个纯矢量按钮；
//! - `WM_QUERY_SCROLL_CTRL_BTN_CENTER (0x8052)` 返回相对于 `GetWindowRect` 左上角的窗口像素中心坐标；
//! - `Tools3000_ScrollPopover` 严禁外扩阴影内边距：方向 Popover 窗口高度严格等于 `102 * dpi_scale`。

use std::sync::RwLock;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI, ThemePalette,
    draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1Brush, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    IDC_HAND, IDC_SIZEALL, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE,
    SWP_NOSIZE, SetCursor, SetWindowPos, WM_CAPTURECHANGED, WM_CLOSE, WM_HELP, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_glass_window,
};
use crate::native_win::{
    TextDrawOptions, apply_display_affinity, color_to_d2d, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, draw_themed_text_with_options_d2d, hide_native_window,
    make_backdrop_query, now_epoch_ms,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::render::frame_pacer::coalesce_pending_mouse_moves;
use crate::studio_ocr::glass_tooltip::{
    draw_glass_tooltip_bubble, measure_glass_tooltip_global, measure_themed_text_width_global,
};
use crate::theme_sync::OverlayThemeHub;

use super::{
    CLASS_SCROLL_CONTROL_BAR, CLASS_SCROLL_POPOVER, CLASS_SCROLL_TOOLTIP, ScrollCaptureOverlay,
    ScrollFinishAction, ScrollOverlayMode, ScrollRuntimeState, ScrollSpeedPreset,
    WM_QUERY_SCROLL_CTRL_BTN_CENTER, stop_scroll_capture_live,
};

pub const CTRL_SHADOW_PAD_X_DIP: f32 = 18.0;
pub const CTRL_SHADOW_PAD_TOP_DIP: f32 = 10.0;
pub const CTRL_SHADOW_PAD_BOT_DIP: f32 = 24.0;
const POPOVER_PAD_X_DIP: f32 = 6.0;
const POPOVER_PAD_Y_DIP: f32 = 6.0;
const POPOVER_ROW_H_DIP: f32 = 30.0;
const POPOVER_SEP_H_DIP: f32 = 9.0;

#[derive(Debug, Clone, Copy)]
struct ControlBarHitBounds {
    pad_x: i32,
    pad_top: i32,
    bar_width: i32,
    bar_height: i32,
    btn_centers_win: [(i32, i32); 9],
    valid: bool,
}

static CONTROL_BAR_HIT_BOUNDS: RwLock<ControlBarHitBounds> = RwLock::new(ControlBarHitBounds {
    pad_x: 0,
    pad_top: 0,
    bar_width: 0,
    bar_height: 0,
    btn_centers_win: [(0, 0); 9],
    valid: false,
});

pub fn sync_control_bar_hit_bounds(layout: &ControlBarLayout) {
    let mut centers = [(0, 0); 9];
    for (i, r) in layout.button_rects_win.iter().enumerate() {
        centers[i] = (
            ((r.left + r.right) * 0.5).round() as i32,
            ((r.top + r.bottom) * 0.5).round() as i32,
        );
    }
    if let Ok(mut b) = CONTROL_BAR_HIT_BOUNDS.write() {
        *b = ControlBarHitBounds {
            pad_x: layout.pad_x,
            pad_top: layout.pad_top,
            bar_width: layout.bar_width,
            bar_height: layout.bar_height,
            btn_centers_win: centers,
            valid: layout.valid,
        };
    }
}

pub fn clear_control_bar_hit_bounds() {
    if let Ok(mut b) = CONTROL_BAR_HIT_BOUNDS.write() {
        b.valid = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopoverKind {
    #[default]
    None,
    Direction,
    Speed,
    More,
}

#[derive(Debug, Clone)]
pub struct PopoverItem {
    pub id: i32,
    pub label: String,
    pub hint: String,
    pub checked: bool,
    pub enabled: bool,
    pub is_separator: bool,
    pub icon_kind: u8,
}

#[derive(Debug, Clone)]
pub struct ControlBarLayout {
    pub bar_width: i32,
    pub bar_height: i32,
    pub pad_x: i32,
    pub pad_top: i32,
    pub pad_bot: i32,
    pub divider1_x: f32,
    pub divider2_x: f32,
    pub grip_rect: RectF,
    pub status_rect: RectF,
    pub button_rects: [RectF; 9],
    pub button_rects_win: [RectF; 9],
    pub dir_label: String,
    pub tooltips: [String; 9],
    pub valid: bool,
}

impl Default for ControlBarLayout {
    fn default() -> Self {
        Self {
            bar_width: 448,
            bar_height: 40,
            pad_x: 18,
            pad_top: 10,
            pad_bot: 24,
            divider1_x: 112.0,
            divider2_x: 230.0,
            grip_rect: RectF::default(),
            status_rect: RectF::default(),
            button_rects: [RectF::default(); 9],
            button_rects_win: [RectF::default(); 9],
            dir_label: String::new(),
            tooltips: std::array::from_fn(|_| String::new()),
            valid: false,
        }
    }
}

pub fn short_direction_label(mode: ScrollOverlayMode) -> String {
    let i18n = OverlayI18n::global();
    match mode {
        ScrollOverlayMode::Vertical1D => i18n.tr("纵向", "Vert"),
        ScrollOverlayMode::Horizontal1D => i18n.tr("横向", "Horiz"),
        ScrollOverlayMode::PanCanvas2D => i18n.tr("全向", "Omni"),
    }
}

pub fn build_control_bar_layout(
    dpi_scale: f32,
    work_width: i32,
    metrics_text: &str,
    mode: ScrollOverlayMode,
    is_auto_scrolling: bool,
) -> ControlBarLayout {
    let s = dpi_scale.max(1.0);
    let pad_x = (CTRL_SHADOW_PAD_X_DIP * s).ceil() as i32;
    let pad_top = (CTRL_SHADOW_PAD_TOP_DIP * s).ceil() as i32;
    let pad_bot = (CTRL_SHADOW_PAD_BOT_DIP * s).ceil() as i32;
    let bar_h = (40.0 * s).round() as i32;

    let pad_outer = 6.0 * s;
    let grip_w = 10.0 * s;
    let grip_gap = 4.0 * s;
    let dot_r = 3.5 * s;
    let dot_gap = 5.0 * s;

    let measured_metrics_w = measure_themed_text_width_global(
        metrics_text,
        12.0 * s,
        TextWeight::SemiBold,
        Some("Consolas"),
        false,
        true,
    );
    let mut metrics_w = (measured_metrics_w + 6.0 * s).clamp(74.0 * s, 128.0 * s);
    let dir_lbl = short_direction_label(mode);
    let measured_dir_w = measure_themed_text_width_global(
        &dir_lbl,
        12.0 * s,
        TextWeight::SemiBold,
        None,
        true,
        true,
    );
    let dir_text_w = measured_dir_w.clamp(24.0 * s, 72.0 * s);

    let mut sep_gap = 6.0 * s;
    let mut btn_gap = 3.0 * s;
    let mut icon_btn_w = 26.0 * s;
    let mut auto_btn_w = 28.0 * s;
    let mut confirm_btn_w = 32.0 * s;
    let mut show_dir_lbl = true;

    let calc = |metrics_w: f32,
                sep_gap: f32,
                btn_gap: f32,
                icon_btn_w: f32,
                auto_btn_w: f32,
                confirm_btn_w: f32,
                show_dir_lbl: bool| {
        let status_left = pad_outer + grip_w + grip_gap;
        let status_right = status_left + dot_r * 2.0 + dot_gap + metrics_w;
        let div1 = status_right + sep_gap;
        let dir_w = if show_dir_lbl {
            (7.0 * s + 13.0 * s + 4.0 * s + dir_text_w + 3.0 * s + 8.0 * s + 6.0 * s).ceil()
        } else {
            (6.0 * s + 13.0 * s + 2.0 * s + 7.0 * s + 5.0 * s).ceil()
        };
        let div2 = div1 + 1.0 + sep_gap + dir_w + btn_gap + auto_btn_w + sep_gap;
        let deliv_w = icon_btn_w * 6.0 + confirm_btn_w + btn_gap * 6.0;
        let total_w = (div2 + 1.0 + sep_gap + deliv_w + pad_outer).ceil() as i32;
        (total_w, div1, div2, dir_w)
    };

    let (mut total_w, mut div1, mut div2, mut dir_w) = calc(
        metrics_w,
        sep_gap,
        btn_gap,
        icon_btn_w,
        auto_btn_w,
        confirm_btn_w,
        show_dir_lbl,
    );

    if work_width > 0 {
        let max_w = (work_width - (20.0 * s).round() as i32).max((240.0 * s).round() as i32);
        if total_w > max_w {
            show_dir_lbl = false;
            sep_gap = 4.0 * s;
            btn_gap = 2.0 * s;
            (total_w, div1, div2, dir_w) = calc(
                metrics_w,
                sep_gap,
                btn_gap,
                icon_btn_w,
                auto_btn_w,
                confirm_btn_w,
                show_dir_lbl,
            );
        }
        if total_w > max_w {
            icon_btn_w = 22.0 * s;
            auto_btn_w = 24.0 * s;
            confirm_btn_w = 26.0 * s;
            metrics_w = (metrics_w - (total_w - max_w) as f32).max(52.0 * s);
            (total_w, div1, div2, dir_w) = calc(
                metrics_w,
                sep_gap,
                btn_gap,
                icon_btn_w,
                auto_btn_w,
                confirm_btn_w,
                show_dir_lbl,
            );
        }
    }

    let btn_top = 6.0 * s;
    let btn_bot = (bar_h as f32) - 6.0 * s;
    let grip_rect = RectF::new(pad_outer, btn_top, pad_outer + grip_w, btn_bot);
    let status_rect = RectF::new(pad_outer + grip_w + grip_gap, btn_top, div1 - sep_gap, btn_bot);

    let mut rects = [RectF::default(); 9];
    let mut cur_x = div1 + 1.0 + sep_gap;
    rects[0] = RectF::new(cur_x, btn_top, cur_x + dir_w, btn_bot);
    cur_x += dir_w + btn_gap;
    rects[1] = RectF::new(cur_x, btn_top, cur_x + auto_btn_w, btn_bot);

    cur_x = div2 + 1.0 + sep_gap;
    let deliv_widths = [
        icon_btn_w,
        icon_btn_w,
        icon_btn_w,
        icon_btn_w,
        icon_btn_w,
        confirm_btn_w,
        icon_btn_w,
    ];
    for (i, w) in deliv_widths.iter().enumerate() {
        rects[2 + i] = RectF::new(cur_x, btn_top, cur_x + *w, btn_bot);
        cur_x += *w + btn_gap;
    }

    let mut win_rects = [RectF::default(); 9];
    for i in 0..9 {
        win_rects[i] = RectF::new(
            rects[i].left + pad_x as f32,
            rects[i].top + pad_top as f32,
            rects[i].right + pad_x as f32,
            rects[i].bottom + pad_top as f32,
        );
    }

    let i18n = OverlayI18n::global();
    let auto_tip = if mode == ScrollOverlayMode::PanCanvas2D {
        i18n.tr(
            "全向模式请直接拖拽或滚轮自由平移，自动滚动适用于纵向 / 横向",
            "Pan freely with drag or wheel in Omni mode; Auto-Scroll supports Vertical / Horizontal",
        )
    } else if is_auto_scrolling {
        i18n.tr("暂停自动滚动 (Space)", "Pause Auto-Scroll (Space)")
    } else {
        i18n.tr("开启自动滚动 (Space)", "Start Auto-Scroll (Space)")
    };

    let tooltips = [
        i18n.tr(
            "切换滚动方向（纵向 / 横向 / 全向）",
            "Switch direction (Vertical / Horizontal / Omni)",
        ),
        auto_tip,
        i18n.tr("标注与精修", "Annotate & Edit"),
        i18n.tr("OCR 识别文本", "OCR Text Recognition"),
        i18n.tr("贴图置顶 (Ctrl+T)", "Pin to Screen (Ctrl+T)"),
        i18n.tr("另存为 (Ctrl+S)", "Save As (Ctrl+S)"),
        i18n.tr("取消并还原 (Esc)", "Cancel and restore (Esc)"),
        i18n.tr("完成长截图 (Enter)", "Confirm Capture (Enter)"),
        i18n.tr("滚动速度与快捷键设置", "Scroll speed & shortcuts"),
    ];

    ControlBarLayout {
        bar_width: total_w,
        bar_height: bar_h,
        pad_x,
        pad_top,
        pad_bot,
        divider1_x: div1,
        divider2_x: div2,
        grip_rect,
        status_rect,
        button_rects: rects,
        button_rects_win: win_rects,
        dir_label: if show_dir_lbl { dir_lbl } else { String::new() },
        tooltips,
        valid: true,
    }
}

pub fn compute_control_bar_placement(
    ov: &mut ScrollCaptureOverlay,
    layout: &ControlBarLayout,
) -> RectI {
    let s = ov.dpi_scale.max(1.0);
    let work = super::auto_scroll::query_work_area_for_rect(ov.capture_frame_rect);
    let bw = layout.bar_width.max(240);
    let bh = layout.bar_height.max(32);

    if ov.control_user_dragged {
        let x = ov
            .control_custom_pos
            .0
            .clamp(work.left + 4, (work.right - bw - 4).max(work.left + 4));
        let y = ov
            .control_custom_pos
            .1
            .clamp(work.top + 4, (work.bottom - bh - 4).max(work.top + 4));
        return RectI::from_xywh(x, y, bw, bh);
    }

    let cap = ov.capture_frame_rect;
    let gap = (10.0 * s).round() as i32;
    let edge = (10.0 * s).round() as i32;
    let center_x = (cap.left + cap.right - bw) / 2;

    let clamp_work = |x: i32, y: i32| -> RectI {
        let cx = x.clamp(work.left + edge, (work.right - bw - edge).max(work.left + edge));
        let cy = y.clamp(work.top + edge, (work.bottom - bh - edge).max(work.top + edge));
        RectI::from_xywh(cx, cy, bw, bh)
    };

    let candidates = [
        clamp_work(center_x, cap.bottom + gap),
        clamp_work(cap.right - bw, cap.bottom + gap),
        clamp_work(center_x, cap.top - bh - gap),
        clamp_work(cap.right + gap, cap.bottom - bh),
        clamp_work(cap.left - bw - gap, cap.bottom - bh),
        clamp_work(work.right - bw - edge, work.bottom - bh - edge),
    ];

    let dock_rect = if ov.stitched_frames > 0 && ov.thumbnail_rect.width() > 0 {
        Some(ov.thumbnail_rect)
    } else {
        None
    };

    let overlaps = |a: RectI, b: RectI, pad: i32| -> bool {
        a.left - pad < b.right
            && a.right + pad > b.left
            && a.top - pad < b.bottom
            && a.bottom + pad > b.top
    };

    let pad = (3.0 * s).round() as i32;
    for cand in candidates {
        let hit_cap = overlaps(cand, cap, pad);
        let hit_dock = dock_rect.is_some_and(|d| overlaps(cand, d, pad));
        if !hit_cap && !hit_dock {
            return cand;
        }
    }
    candidates[0]
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn draw_direction_vector_icon(
    rt: &ID2D1RenderTarget,
    stroke: Option<&ID2D1StrokeStyle>,
    mode: ScrollOverlayMode,
    box_rc: RectF,
    br: &ID2D1Brush,
    s: f32,
) {
    let cx = (box_rc.left + box_rc.right) * 0.5;
    let cy = (box_rc.top + box_rc.bottom) * 0.5;
    let r = box_rc.width().min(box_rc.height()) * 0.42;
    let sw = (1.45 * s).max(1.35);
    let head = r * 0.42;
    unsafe {
        match mode {
            ScrollOverlayMode::Vertical1D => {
                rt.DrawLine(pt(cx, cy - r), pt(cx, cy + r), br, sw, stroke);
                rt.DrawLine(pt(cx - head, cy - r + head), pt(cx, cy - r), br, sw, stroke);
                rt.DrawLine(pt(cx + head, cy - r + head), pt(cx, cy - r), br, sw, stroke);
                rt.DrawLine(pt(cx - head, cy + r - head), pt(cx, cy + r), br, sw, stroke);
                rt.DrawLine(pt(cx + head, cy + r - head), pt(cx, cy + r), br, sw, stroke);
            }
            ScrollOverlayMode::Horizontal1D => {
                rt.DrawLine(pt(cx - r, cy), pt(cx + r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx - r + head, cy - head), pt(cx - r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx - r + head, cy + head), pt(cx - r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx + r - head, cy - head), pt(cx + r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx + r - head, cy + head), pt(cx + r, cy), br, sw, stroke);
            }
            ScrollOverlayMode::PanCanvas2D => {
                let h4 = r * 0.34;
                rt.DrawLine(pt(cx, cy - r), pt(cx, cy + r), br, sw, stroke);
                rt.DrawLine(pt(cx - r, cy), pt(cx + r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx - h4, cy - r + h4), pt(cx, cy - r), br, sw, stroke);
                rt.DrawLine(pt(cx + h4, cy - r + h4), pt(cx, cy - r), br, sw, stroke);
                rt.DrawLine(pt(cx - h4, cy + r - h4), pt(cx, cy + r), br, sw, stroke);
                rt.DrawLine(pt(cx + h4, cy + r - h4), pt(cx, cy + r), br, sw, stroke);
                rt.DrawLine(pt(cx - r + h4, cy - h4), pt(cx - r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx - r + h4, cy + h4), pt(cx - r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx + r - h4, cy - h4), pt(cx + r, cy), br, sw, stroke);
                rt.DrawLine(pt(cx + r - h4, cy + h4), pt(cx + r, cy), br, sw, stroke);
            }
        }
    }
}

fn draw_auto_scroll_icon(
    rt: &ID2D1RenderTarget,
    stroke: Option<&ID2D1StrokeStyle>,
    mode: ScrollOverlayMode,
    active: bool,
    box_rc: RectF,
    br: &ID2D1Brush,
    s: f32,
) {
    let cx = (box_rc.left + box_rc.right) * 0.5;
    let cy = (box_rc.top + box_rc.bottom) * 0.5;
    let r = box_rc.width().min(box_rc.height()) * 0.44;
    let sw = (1.45 * s).max(1.3);
    unsafe {
        if active {
            // 清晰双竖暂停柱
            let bw = (2.4 * s).max(2.0);
            let bh = r * 1.15;
            let gap = 2.6 * s;
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(cx - gap - bw, cy - bh * 0.5, cx - gap, cy + bh * 0.5), 1.0 * s),
                br,
            );
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(cx + gap, cy - bh * 0.5, cx + gap + bw, cy + bh * 0.5), 1.0 * s),
                br,
            );
        } else if mode == ScrollOverlayMode::Horizontal1D {
            // 鼠标轮廓 + 右向双箭头
            let mw = r * 0.9;
            let mh = r * 1.25;
            rt.DrawRoundedRectangle(
                &rounded_rect(rect_f(cx - mw * 0.72, cy - mh * 0.5, cx + mw * 0.36, cy + mh * 0.5), mw * 0.45),
                br,
                sw,
                stroke,
            );
            rt.DrawLine(pt(cx - mw * 0.18, cy - mh * 0.24), pt(cx - mw * 0.18, cy - mh * 0.02), br, sw, stroke);
            rt.DrawLine(pt(cx + r * 0.48, cy), pt(cx + r * 0.95, cy), br, sw, stroke);
            rt.DrawLine(pt(cx + r * 0.68, cy - r * 0.28), pt(cx + r * 0.95, cy), br, sw, stroke);
            rt.DrawLine(pt(cx + r * 0.68, cy + r * 0.28), pt(cx + r * 0.95, cy), br, sw, stroke);
        } else {
            // 鼠标轮廓 + 向下滚动箭头
            let mw = r * 0.88;
            let mh = r * 1.24;
            rt.DrawRoundedRectangle(
                &rounded_rect(rect_f(cx - mw * 0.5, cy - mh * 0.66, cx + mw * 0.5, cy + mh * 0.34), mw * 0.45),
                br,
                sw,
                stroke,
            );
            rt.DrawLine(pt(cx, cy - mh * 0.42), pt(cx, cy - mh * 0.18), br, sw, stroke);
            rt.DrawLine(pt(cx, cy + r * 0.42), pt(cx, cy + r * 0.92), br, sw, stroke);
            rt.DrawLine(pt(cx - r * 0.30, cy + r * 0.64), pt(cx, cy + r * 0.92), br, sw, stroke);
            rt.DrawLine(pt(cx + r * 0.30, cy + r * 0.64), pt(cx, cy + r * 0.92), br, sw, stroke);
        }
    }
}

fn draw_cluster_icon(
    rt: &ID2D1RenderTarget,
    stroke: Option<&ID2D1StrokeStyle>,
    slot: usize,
    box_rc: RectF,
    br: &ID2D1Brush,
    s: f32,
) {
    let cx = (box_rc.left + box_rc.right) * 0.5;
    let cy = (box_rc.top + box_rc.bottom) * 0.5;
    let r = box_rc.width().min(box_rc.height()) * 0.42;
    let sw = (1.45 * s).max(1.3);
    unsafe {
        match slot {
            2 => {
                // Annotate: 铅笔
                rt.DrawLine(pt(cx - r * 0.72, cy + r * 0.72), pt(cx + r * 0.45, cy - r * 0.45), br, sw, stroke);
                rt.DrawLine(pt(cx + r * 0.45, cy - r * 0.45), pt(cx + r * 0.75, cy - r * 0.15), br, sw, stroke);
                rt.DrawLine(pt(cx + r * 0.75, cy - r * 0.15), pt(cx - r * 0.42, cy + r * 0.75), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.72, cy + r * 0.72), pt(cx - r * 0.42, cy + r * 0.75), br, sw, stroke);
            }
            3 => {
                // OCR: 四角扫描框 + 三条文本扫描线
                let b = r * 0.80;
                let c = r * 0.34;
                rt.DrawLine(pt(cx - b, cy - b + c), pt(cx - b, cy - b), br, sw, stroke);
                rt.DrawLine(pt(cx - b, cy - b), pt(cx - b + c, cy - b), br, sw, stroke);
                rt.DrawLine(pt(cx + b - c, cy - b), pt(cx + b, cy - b), br, sw, stroke);
                rt.DrawLine(pt(cx + b, cy - b), pt(cx + b, cy - b + c), br, sw, stroke);
                rt.DrawLine(pt(cx - b, cy + b - c), pt(cx - b, cy + b), br, sw, stroke);
                rt.DrawLine(pt(cx - b, cy + b), pt(cx - b + c, cy + b), br, sw, stroke);
                rt.DrawLine(pt(cx + b - c, cy + b), pt(cx + b, cy + b), br, sw, stroke);
                rt.DrawLine(pt(cx + b, cy + b), pt(cx + b, cy + b - c), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.42, cy - r * 0.26), pt(cx + r * 0.42, cy - r * 0.26), br, sw * 0.9, stroke);
                rt.DrawLine(pt(cx - r * 0.42, cy + r * 0.04), pt(cx + r * 0.42, cy + r * 0.04), br, sw * 0.9, stroke);
                rt.DrawLine(pt(cx - r * 0.42, cy + r * 0.34), pt(cx + r * 0.16, cy + r * 0.34), br, sw * 0.9, stroke);
            }
            4 => {
                // Pin: 图钉
                rt.DrawLine(pt(cx - r * 0.62, cy - r * 0.72), pt(cx + r * 0.62, cy - r * 0.72), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.40, cy - r * 0.72), pt(cx - r * 0.56, cy + r * 0.12), br, sw, stroke);
                rt.DrawLine(pt(cx + r * 0.40, cy - r * 0.72), pt(cx + r * 0.56, cy + r * 0.12), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.78, cy + r * 0.12), pt(cx + r * 0.78, cy + r * 0.12), br, sw, stroke);
                rt.DrawLine(pt(cx, cy + r * 0.12), pt(cx, cy + r * 0.90), br, sw, stroke);
            }
            5 => {
                // SaveAs: 下载托盘
                rt.DrawLine(pt(cx, cy - r * 0.80), pt(cx, cy + r * 0.28), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.46, cy - r * 0.14), pt(cx, cy + r * 0.32), br, sw, stroke);
                rt.DrawLine(pt(cx + r * 0.46, cy - r * 0.14), pt(cx, cy + r * 0.32), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.78, cy + r * 0.50), pt(cx - r * 0.78, cy + r * 0.80), br, sw, stroke);
                rt.DrawLine(pt(cx - r * 0.78, cy + r * 0.80), pt(cx + r * 0.78, cy + r * 0.80), br, sw, stroke);
                rt.DrawLine(pt(cx + r * 0.78, cy + r * 0.50), pt(cx + r * 0.78, cy + r * 0.80), br, sw, stroke);
            }
            6 => {
                // Cancel: X
                let d = r * 0.62;
                rt.DrawLine(pt(cx - d, cy - d), pt(cx + d, cy + d), br, sw, stroke);
                rt.DrawLine(pt(cx + d, cy - d), pt(cx - d, cy + d), br, sw, stroke);
            }
            7 => {
                // Confirm: Checkmark
                rt.DrawLine(pt(cx - r * 0.68, cy + r * 0.04), pt(cx - r * 0.16, cy + r * 0.58), br, sw * 1.15, stroke);
                rt.DrawLine(pt(cx - r * 0.16, cy + r * 0.58), pt(cx + r * 0.76, cy - r * 0.54), br, sw * 1.15, stroke);
            }
            8 => {
                // More ···
                for k in -1..=1 {
                    let ell = D2D1_ELLIPSE {
                        point: pt(cx + (k as f32) * 4.4 * s, cy),
                        radiusX: 1.3 * s,
                        radiusY: 1.3 * s,
                    };
                    rt.FillEllipse(&ell, br);
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_scroll_control_bar_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_x: f32,
    origin_y: f32,
    layout: &ControlBarLayout,
    metrics_text: &str,
    mode: ScrollOverlayMode,
    runtime_state: ScrollRuntimeState,
    resync_alert: bool,
    hovered_btn: Option<usize>,
    pressed_btn: Option<usize>,
    hovered_grip: bool,
    dpi_scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
) {
    let s = dpi_scale.max(1.0);
    let w = layout.bar_width.max(1) as f32;
    let h = layout.bar_height.max(1) as f32;
    let snap = OverlayThemeHub::global().snapshot();
    let gp_style = t3k_graphics::GlassPanelStyle {
        overlay_style: floating_style,
        material: crate::theme_sync::to_graphics_material(snap.surface_material),
        is_dark: palette.is_dark,
        shadow_scale: 1.0,
        fast_interactive_mode: false,
    };
    draw_glass_panel(
        rt,
        RectF::new(origin_x, origin_y, origin_x + w, origin_y + h),
        12.0 * s,
        &gp_style,
        palette,
        backdrop,
        snap.capabilities.transparency_enabled,
    );

    let stroke = gfx.get_or_create_round_stroke_style();
    let shift_rect = |r: RectF| RectF::new(r.left + origin_x, r.top + origin_y, r.right + origin_x, r.bottom + origin_y);

    // 1. 左侧 6 点拖拽把手
    let grip_rc = shift_rect(layout.grip_rect);
    let grip_col = if hovered_grip {
        palette.primary_text
    } else {
        palette.muted_text
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(grip_col), None) } {
        let gx = (grip_rc.left + grip_rc.right) * 0.5;
        let gy = (grip_rc.top + grip_rc.bottom) * 0.5;
        for row in -1..=1 {
            for col in 0..2 {
                let px = gx + if col == 0 { -2.0 * s } else { 2.0 * s };
                let py = gy + (row as f32) * 4.2 * s;
                let ell = D2D1_ELLIPSE {
                    point: pt(px, py),
                    radiusX: 1.15 * s,
                    radiusY: 1.15 * s,
                };
                unsafe {
                    rt.FillEllipse(&ell, &br);
                }
            }
        }
    }

    // 2. 状态指示点 + 等宽 W x H
    let st_rc = shift_rect(layout.status_rect);
    let dot_col = if resync_alert || runtime_state == ScrollRuntimeState::HoldAtBottom {
        ColorF::rgba(0.96, 0.62, 0.04, 1.0)
    } else if runtime_state == ScrollRuntimeState::AutoScrolling && mode != ScrollOverlayMode::PanCanvas2D {
        ColorF::rgba(0.13, 0.80, 0.44, 1.0)
    } else {
        ColorF::rgba(0.22, 0.74, 0.97, 1.0)
    };
    let dot_cx = st_rc.left + 4.0 * s;
    let dot_cy = (st_rc.top + st_rc.bottom) * 0.5;
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
        let ell = D2D1_ELLIPSE {
            point: pt(dot_cx, dot_cy),
            radiusX: 3.5 * s,
            radiusY: 3.5 * s,
        };
        unsafe {
            rt.FillEllipse(&ell, &br);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        metrics_text,
        RectF::new(dot_cx + 7.0 * s, st_rc.top, st_rc.right, st_rc.bottom),
        palette.primary_text,
        12.0 * s,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            font_family: Some("Consolas"),
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );

    // 3. 分隔线
    if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) } {
        unsafe {
            rt.DrawLine(
                pt(origin_x + layout.divider1_x, origin_y + 9.0 * s),
                pt(origin_x + layout.divider1_x, origin_y + h - 9.0 * s),
                &div_br,
                1.0,
                None,
            );
            rt.DrawLine(
                pt(origin_x + layout.divider2_x, origin_y + 9.0 * s),
                pt(origin_x + layout.divider2_x, origin_y + h - 9.0 * s),
                &div_br,
                1.0,
                None,
            );
        }
    }

    // 4. 9 槽全矢量按钮
    let is_auto = runtime_state == ScrollRuntimeState::AutoScrolling && mode != ScrollOverlayMode::PanCanvas2D;
    for i in 0..9 {
        let rc = shift_rect(layout.button_rects[i]);
        let is_hov = hovered_btn == Some(i);
        let is_prs = pressed_btn == Some(i);
        let is_disabled = i == 1 && mode == ScrollOverlayMode::PanCanvas2D;

        let pill_bg = if i == 7 {
            if is_hov || is_prs {
                ColorF::rgba(
                    (palette.accent.r * 0.88).clamp(0.0, 1.0),
                    (palette.accent.g * 0.88).clamp(0.0, 1.0),
                    (palette.accent.b * 0.88).clamp(0.0, 1.0),
                    1.0,
                )
            } else {
                palette.accent
            }
        } else if i == 1 && is_auto {
            ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.22)
        } else if i == 6 && (is_hov || is_prs) {
            ColorF::rgba(0.92, 0.26, 0.26, 0.18)
        } else if is_prs {
            palette.press_bg
        } else if is_hov {
            palette.hover_bg
        } else {
            // 保证 UpdateLayeredWindow 中每个按钮区域中心均有 alpha > 0，绝不穿透命中下层窗
            ColorF::rgba(palette.chip_bg.r, palette.chip_bg.g, palette.chip_bg.b, 0.06)
        };

        if pill_bg.a > 0.01
            && let Ok(bg_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(pill_bg), None) }
        {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f(rc.left, rc.top, rc.right, rc.bottom),
                radiusX: 7.0 * s,
                radiusY: 7.0 * s,
            };
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg_br);
            }
        }

        let fg_col = if i == 7 {
            palette.accent_text
        } else if is_disabled {
            ColorF::rgba(palette.muted_text.r, palette.muted_text.g, palette.muted_text.b, 0.42)
        } else if i == 6 && (is_hov || is_prs) {
            ColorF::rgba(0.95, 0.30, 0.30, 1.0)
        } else if i == 1 && is_auto {
            palette.accent
        } else {
            palette.primary_text
        };

        if let Ok(fg_solid) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fg_col), None) }
            && let Ok(fg_br) = fg_solid.cast::<ID2D1Brush>()
        {
            if i == 0 {
                // [0] Direction: icon + optional label + chevron down
                let icon_box = RectF::new(rc.left + 5.0 * s, rc.top + 6.0 * s, rc.left + 19.0 * s, rc.bottom - 6.0 * s);
                draw_direction_vector_icon(rt, stroke.as_ref(), mode, icon_box, &fg_br, s);
                if !layout.dir_label.is_empty() {
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &layout.dir_label,
                        RectF::new(rc.left + 21.0 * s, rc.top, rc.right - 13.0 * s, rc.bottom),
                        fg_col,
                        12.0 * s,
                        TextWeight::SemiBold,
                        TextAlign::Leading,
                        TextParaAlign::Center,
                    );
                }
                let chev_x = rc.right - 8.5 * s;
                let chev_y = (rc.top + rc.bottom) * 0.5;
                let sw = (1.25 * s).max(1.2);
                unsafe {
                    rt.DrawLine(pt(chev_x - 3.2 * s, chev_y - 1.6 * s), pt(chev_x, chev_y + 1.8 * s), &fg_br, sw, stroke.as_ref());
                    rt.DrawLine(pt(chev_x, chev_y + 1.8 * s), pt(chev_x + 3.2 * s, chev_y - 1.6 * s), &fg_br, sw, stroke.as_ref());
                }
            } else if i == 1 {
                let icon_box = RectF::new(rc.left + 4.0 * s, rc.top + 4.0 * s, rc.right - 4.0 * s, rc.bottom - 4.0 * s);
                draw_auto_scroll_icon(rt, stroke.as_ref(), mode, is_auto, icon_box, &fg_br, s);
            } else {
                let pad_i = 5.5 * s;
                let icon_box = RectF::new(rc.left + pad_i, rc.top + pad_i, rc.right - pad_i, rc.bottom - pad_i);
                draw_cluster_icon(rt, stroke.as_ref(), i, icon_box, &fg_br, s);
            }
        }
    }
}

pub fn render_control_bar_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    let s = ov.dpi_scale.max(1.0);
    let work = super::auto_scroll::query_work_area_for_rect(ov.capture_frame_rect);
    let (cw, ch) = ov.effective_cropped_output_dimensions();
    let metrics_text = format!("{cw} × {ch}");
    let is_auto = ov.runtime_state == ScrollRuntimeState::AutoScrolling
        && ov.mode != ScrollOverlayMode::PanCanvas2D;
    let layout = build_control_bar_layout(s, work.width(), &metrics_text, ov.mode, is_auto);
    let panel_rect = compute_control_bar_placement(ov, &layout);
    ov.control_bar_rect = panel_rect;
    ov.control_layout = layout.clone();
    sync_control_bar_hit_bounds(&layout);

    let win_rect = RectI::new(
        panel_rect.left - layout.pad_x,
        panel_rect.top - layout.pad_top,
        panel_rect.right + layout.pad_x,
        panel_rect.bottom + layout.pad_bot,
    );
    let bar_hwnd = ensure_dcomp_popup_window(
        &mut ov.control_bar_hwnd_raw,
        CLASS_SCROLL_CONTROL_BAR,
        "Tools3000 Scroll Bar",
        Some(scroll_bar_wnd_proc),
        IDC_HAND,
        win_rect,
        false,
        true,
        true,
        0,
    )?;
    apply_display_affinity(bar_hwnd, true);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(panel_rect, &snap);
    let mode = ov.mode;
    let rstate = ov.runtime_state;
    let alert = now_epoch_ms() < ov.resync_alert_until_ms;
    let hov = ov.control_hovered_btn;
    let prs = ov.control_pressed_btn;
    let hgrip = ov.control_hovered_grip;
    let pad_x = layout.pad_x as f32;
    let pad_top = layout.pad_top as f32;

    present_dcomp_or_layered_glass_window(
        OverlaySurfaceTier::StaticSurface,
        "scroll_capture_control_bar",
        bar_hwnd,
        win_rect,
        12,
        252,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_scroll_control_bar_scene_d2d(
                gfx,
                rt,
                pad_x,
                pad_top,
                &layout,
                &metrics_text,
                mode,
                rstate,
                alert,
                hov,
                prs,
                hgrip,
                s,
                palette,
                style,
                bg_ctx,
            );
        },
    )?;

    render_tooltip_window(ov)?;
    super::enforce_scroll_z_order(ov);
    Ok(())
}

pub fn open_popover(ov: &mut ScrollCaptureOverlay, kind: PopoverKind, anchor_panel_rc: RectF) -> Result<(), String> {
    let i18n = OverlayI18n::global();
    let mut items = Vec::new();
    match kind {
        PopoverKind::Direction => {
            items.push(PopoverItem {
                id: 10,
                label: i18n.tr("纵向", "Vertical"),
                hint: i18n.tr("滚轮 / 自动向下", "Vertical scroll"),
                checked: ov.mode == ScrollOverlayMode::Vertical1D,
                enabled: true,
                is_separator: false,
                icon_kind: 1,
            });
            items.push(PopoverItem {
                id: 11,
                label: i18n.tr("横向", "Horizontal"),
                hint: i18n.tr("宽表 / 自动向右", "Wide tables"),
                checked: ov.mode == ScrollOverlayMode::Horizontal1D,
                enabled: true,
                is_separator: false,
                icon_kind: 2,
            });
            items.push(PopoverItem {
                id: 12,
                label: i18n.tr("全向", "Omni"),
                hint: i18n.tr("自由二维平移", "2D free pan"),
                checked: ov.mode == ScrollOverlayMode::PanCanvas2D,
                enabled: true,
                is_separator: false,
                icon_kind: 3,
            });
        }
        PopoverKind::Speed => {
            items.push(PopoverItem {
                id: 20,
                label: i18n.tr("慢速滚动", "Slow Speed"),
                hint: i18n.tr("懒加载网页", "Lazy-load"),
                checked: ov.speed_preset == ScrollSpeedPreset::Slow,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 21,
                label: i18n.tr("标准滚动", "Normal Speed"),
                hint: i18n.tr("推荐", "Recommended"),
                checked: ov.speed_preset == ScrollSpeedPreset::Normal,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 22,
                label: i18n.tr("快速滚动", "Fast Speed"),
                hint: i18n.tr("纯文档扫屏", "Fast scan"),
                checked: ov.speed_preset == ScrollSpeedPreset::Fast,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
        }
        PopoverKind::More => {
            items.push(PopoverItem {
                id: 20,
                label: i18n.tr("慢速滚动", "Slow Speed"),
                hint: String::new(),
                checked: ov.speed_preset == ScrollSpeedPreset::Slow,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 21,
                label: i18n.tr("标准滚动", "Normal Speed"),
                hint: String::new(),
                checked: ov.speed_preset == ScrollSpeedPreset::Normal,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 22,
                label: i18n.tr("快速滚动", "Fast Speed"),
                hint: String::new(),
                checked: ov.speed_preset == ScrollSpeedPreset::Fast,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 0,
                label: String::new(),
                hint: String::new(),
                checked: false,
                enabled: false,
                is_separator: true,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 30,
                label: i18n.tr("撤回上一段", "Undo Last Segment"),
                hint: "Ctrl+Z".to_string(),
                checked: false,
                enabled: ov.can_undo_last_segment(),
                is_separator: false,
                icon_kind: 4,
            });
            items.push(PopoverItem {
                id: 31,
                label: i18n.tr("重置裁切", "Reset Crop"),
                hint: String::new(),
                checked: false,
                enabled: ov.crop_modified,
                is_separator: false,
                icon_kind: 5,
            });
            items.push(PopoverItem {
                id: 0,
                label: String::new(),
                hint: String::new(),
                checked: false,
                enabled: false,
                is_separator: true,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 32,
                label: i18n.tr("长图精修工作台", "Scroll Editor Workbench"),
                hint: String::new(),
                checked: false,
                enabled: ov.stitched_frames > 0,
                is_separator: false,
                icon_kind: 0,
            });
            items.push(PopoverItem {
                id: 33,
                label: i18n.tr("快捷键说明与提示", "Shortcut Guide"),
                hint: "F1".to_string(),
                checked: ov.shortcut_hint_shown,
                enabled: true,
                is_separator: false,
                icon_kind: 0,
            });
        }
        PopoverKind::None => {
            close_popover(ov);
            return Ok(());
        }
    }

    let s = ov.dpi_scale.max(1.0);
    let pad_x = POPOVER_PAD_X_DIP * s;
    let pad_y = POPOVER_PAD_Y_DIP * s;
    let row_h = POPOVER_ROW_H_DIP * s;
    let sep_h = POPOVER_SEP_H_DIP * s;
    let mut max_w = 188.0 * s;
    let mut total_h = pad_y * 2.0;

    for it in &items {
        if it.is_separator {
            total_h += sep_h;
        } else {
            total_h += row_h;
            let lbl_w = it.label.chars().count() as f32 * 12.0 * s;
            let hint_w = if it.hint.is_empty() {
                0.0
            } else {
                it.hint.chars().count() as f32 * 9.0 * s + 12.0 * s
            };
            max_w = max_w.max(pad_x * 2.0 + 24.0 * s + lbl_w + hint_w + 22.0 * s);
        }
    }
    let pop_w = max_w.ceil() as i32;
    // Direction Popover 高度严格锁定 102 * s（0 外扩阴影内边距）
    let pop_h = if kind == PopoverKind::Direction {
        (102.0 * s).round() as i32
    } else {
        total_h.ceil() as i32
    };

    let mut item_rects = Vec::with_capacity(items.len());
    let mut cy = pad_y;
    for it in &items {
        if it.is_separator {
            item_rects.push(RectF::new(pad_x + 6.0 * s, cy, (pop_w as f32) - pad_x - 6.0 * s, cy + sep_h));
            cy += sep_h;
        } else {
            item_rects.push(RectF::new(pad_x, cy, (pop_w as f32) - pad_x, cy + row_h));
            cy += row_h;
        }
    }

    let ctrl = ov.control_bar_rect;
    let work = super::auto_scroll::query_work_area_for_rect(ov.capture_frame_rect);
    let margin = (8.0 * s).round() as i32;
    let gap = (6.0 * s).round() as i32;
    let anchor_l = ctrl.left + anchor_panel_rc.left.round() as i32;
    let anchor_r = ctrl.left + anchor_panel_rc.right.round() as i32;
    let mut px = if kind == PopoverKind::More {
        anchor_r - pop_w
    } else {
        anchor_l
    };
    px = px.clamp(work.left + margin, (work.right - pop_w - margin).max(work.left + margin));
    let mut py = ctrl.top - gap - pop_h;
    if py < work.top + margin {
        py = ctrl.bottom + gap;
    }
    py = py.clamp(work.top + margin, (work.bottom - pop_h - margin).max(work.top + margin));

    ov.popover_visible = true;
    ov.popover_kind = kind;
    ov.popover_rect = RectI::from_xywh(px, py, pop_w, pop_h);
    ov.popover_items = items;
    ov.popover_item_rects = item_rects;
    ov.popover_hovered = None;
    ov.popover_pressed = None;
    render_popover_window(ov)
}

pub fn render_popover_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    if !ov.popover_visible {
        if ov.popover_hwnd_raw != 0 {
            hide_native_window("scroll_capture_popover", ov.popover_hwnd_raw);
        }
        return Ok(());
    }
    let pop_rect = ov.popover_rect;
    let pop_hwnd = ensure_dcomp_popup_window(
        &mut ov.popover_hwnd_raw,
        CLASS_SCROLL_POPOVER,
        "Tools3000 Scroll Popover",
        Some(scroll_popover_wnd_proc),
        IDC_HAND,
        pop_rect,
        false,
        true,
        true,
        0,
    )?;
    apply_display_affinity(pop_hwnd, true);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(pop_rect, &snap);
    let items = ov.popover_items.clone();
    let rects = ov.popover_item_rects.clone();
    let hovered = ov.popover_hovered;
    let s = ov.dpi_scale.max(1.0);

    present_dcomp_or_layered_glass_window(
        OverlaySurfaceTier::StaticSurface,
        "scroll_capture_popover",
        pop_hwnd,
        pop_rect,
        10,
        250,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            let pw = pop_rect.width().max(1) as f32;
            let ph = pop_rect.height().max(1) as f32;
            draw_themed_card_with_backdrop_d2d(rt, pw, ph, 10.0 * s, palette, style, bg_ctx);
            let stroke = gfx.get_or_create_round_stroke_style();
            for (idx, (item, rc)) in items.iter().zip(rects.iter()).enumerate() {
                if item.is_separator {
                    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) } {
                        let y = (rc.top + rc.bottom) * 0.5;
                        unsafe {
                            rt.DrawLine(pt(rc.left, y), pt(rc.right, y), &br, 1.0, None);
                        }
                    }
                    continue;
                }
                if hovered == Some(idx) && item.enabled
                    && let Ok(hbr) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f(rc.left, rc.top, rc.right, rc.bottom), 6.0 * s), &hbr);
                    }
                }
                let fg = if !item.enabled {
                    ColorF::rgba(palette.muted_text.r, palette.muted_text.g, palette.muted_text.b, 0.45)
                } else if item.checked {
                    palette.accent
                } else {
                    palette.primary_text
                };
                if matches!(item.icon_kind, 1..=3)
                    && let Ok(solid) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fg), None) }
                    && let Ok(br) = solid.cast::<ID2D1Brush>()
                {
                    let m = match item.icon_kind {
                        1 => ScrollOverlayMode::Vertical1D,
                        2 => ScrollOverlayMode::Horizontal1D,
                        _ => ScrollOverlayMode::PanCanvas2D,
                    };
                    let ibox = RectF::new(rc.left + 6.0 * s, rc.top + 8.0 * s, rc.left + 20.0 * s, rc.bottom - 8.0 * s);
                    draw_direction_vector_icon(rt, stroke.as_ref(), m, ibox, &br, s);
                }
                let text_l = if item.icon_kind > 0 { rc.left + 24.0 * s } else { rc.left + 10.0 * s };
                let text_r = rc.right - 22.0 * s;
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &item.label,
                    RectF::new(text_l, rc.top, text_r, rc.bottom),
                    fg,
                    12.2 * s,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                if !item.hint.is_empty() {
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &item.hint,
                        RectF::new(text_l + 48.0 * s, rc.top, text_r, rc.bottom),
                        palette.muted_text,
                        11.8 * s,
                        TextWeight::Medium,
                        TextAlign::Trailing,
                        TextParaAlign::Center,
                    );
                }
                if item.checked
                    && let Ok(cbr) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let cx = rc.right - 12.0 * s;
                    let cy = (rc.top + rc.bottom) * 0.5;
                    let r = 4.5 * s;
                    unsafe {
                        rt.DrawLine(pt(cx - r * 0.65, cy + r * 0.05), pt(cx - r * 0.15, cy + r * 0.55), &cbr, 1.5 * s, stroke.as_ref());
                        rt.DrawLine(pt(cx - r * 0.15, cy + r * 0.55), pt(cx + r * 0.7, cy - r * 0.5), &cbr, 1.5 * s, stroke.as_ref());
                    }
                }
            }
        },
    )?;
    super::enforce_scroll_z_order(ov);
    Ok(())
}

pub fn close_popover(ov: &mut ScrollCaptureOverlay) {
    if ov.popover_visible {
        ov.last_popover_rect = ov.popover_rect;
        ov.last_popover_closed_ms = now_epoch_ms();
    }
    ov.popover_visible = false;
    ov.popover_kind = PopoverKind::None;
    ov.popover_hovered = None;
    ov.popover_pressed = None;
    if ov.popover_hwnd_raw != 0 {
        hide_native_window("scroll_capture_popover", ov.popover_hwnd_raw);
    }
}

fn render_tooltip_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    if ov.popover_visible || ov.control_dragging || ov.control_pressed_btn.is_some() {
        hide_tooltip(ov);
        return Ok(());
    }
    let tip_text = if let Some(idx) = ov.control_hovered_btn {
        ov.control_layout.tooltips.get(idx).cloned().unwrap_or_default()
    } else if ov.control_hovered_grip {
        OverlayI18n::global().tr("拖拽移动控制栏", "Drag to move toolbar")
    } else if ov.control_hovered_status {
        let i18n = OverlayI18n::global();
        let st_txt = match ov.runtime_state {
            ScrollRuntimeState::AutoScrolling => i18n.tr("正在自动滚动", "Auto-scrolling"),
            ScrollRuntimeState::HoldAtBottom => {
                i18n.tr("已触底驻留 · 可手滚补截", "Reached end · Wheel ready")
            }
            _ => i18n.tr("手动就绪 · 滚轮或方向键平移", "Manual ready · Scroll or pan freely"),
        };
        let frames_str = i18n.tr_fmt(
            "{0} 帧",
            "{0} f",
            &[&ov.stitched_frames.max(1).to_string()],
        );
        let (cw, ch) = ov.effective_cropped_output_dimensions();
        format!("{st_txt} · {frames_str} · {cw} × {ch} px")
    } else {
        String::new()
    };
    if tip_text.is_empty() {
        hide_tooltip(ov);
        return Ok(());
    }
    let s = ov.dpi_scale.max(1.0);
    let anchor = if let Some(idx) = ov.control_hovered_btn {
        ov.control_layout.button_rects[idx]
    } else if ov.control_hovered_status {
        ov.control_layout.status_rect
    } else {
        ov.control_layout.grip_rect
    };
    let ctrl = ov.control_bar_rect;
    let work = super::auto_scroll::query_work_area_for_rect(ov.capture_frame_rect);

    // 1:1 对齐 main：使用真实 DirectWrite 精确度量微晶玻璃 Tooltip 与快捷键键帽，并外扩阴影留白防裁切
    let metrics = measure_glass_tooltip_global(&tip_text, s, true);
    let max_tip_w = (work.width() - (24.0 * s).round() as i32).max((180.0 * s).round() as i32);
    let tw = (metrics.total_w.ceil() as i32).clamp((64.0 * s).round() as i32, max_tip_w);
    let th = (metrics.total_h.ceil() as i32).max((26.0 * s).round() as i32);

    let margin = (8.0 * s).round() as i32;
    let gap = (6.0 * s).round() as i32;
    let ax = ctrl.left + ((anchor.left + anchor.right) * 0.5).round() as i32;
    let tx = (ax - tw / 2).clamp(work.left + margin, (work.right - tw - margin).max(work.left + margin));
    let mut ty = ctrl.top - th - gap;
    if ty < work.top + margin {
        ty = ctrl.bottom + gap;
    }
    if ty + th > ctrl.top && ty < ctrl.bottom {
        hide_tooltip(ov);
        return Ok(());
    }
    let panel_rect = RectI::from_xywh(tx, ty, tw, th);
    let sh_x = (10.0 * s).ceil() as i32;
    let sh_top = (8.0 * s).ceil() as i32;
    let sh_bot = (12.0 * s).ceil() as i32;
    let win_rect = RectI::new(
        panel_rect.left - sh_x,
        panel_rect.top - sh_top,
        panel_rect.right + sh_x,
        panel_rect.bottom + sh_bot,
    );

    ov.tooltip_visible = true;
    ov.tooltip_text = tip_text.clone();
    ov.tooltip_rect = panel_rect;

    let hwnd = ensure_dcomp_popup_window(
        &mut ov.tooltip_hwnd_raw,
        CLASS_SCROLL_TOOLTIP,
        "Tools3000 Scroll Tooltip",
        Some(scroll_tooltip_wnd_proc),
        IDC_ARROW,
        win_rect,
        true,
        true,
        true,
        0,
    )?;
    apply_display_affinity(hwnd, true);
    let snap = OverlayThemeHub::global().snapshot();
    let material = crate::theme_sync::to_graphics_material(snap.surface_material);
    let transparency_enabled = snap.capabilities.transparency_enabled;
    let bq = make_backdrop_query(panel_rect, &snap);
    let local_tip_rc = RectF::new(
        sh_x as f32,
        sh_top as f32,
        (sh_x + tw) as f32,
        (sh_top + th) as f32,
    );

    present_dcomp_or_layered_glass_window(
        OverlaySurfaceTier::StaticSurface,
        "scroll_tooltip",
        hwnd,
        win_rect,
        (8.0 * s).round() as i32,
        255,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_glass_tooltip_bubble(
                gfx,
                rt,
                local_tip_rc,
                &tip_text,
                s,
                palette,
                style,
                material,
                transparency_enabled,
                bg_ctx,
                true,
            );
        },
    )
}

pub fn hide_tooltip(ov: &mut ScrollCaptureOverlay) {
    ov.tooltip_visible = false;
    ov.tooltip_text.clear();
    if ov.tooltip_hwnd_raw != 0 {
        hide_native_window("scroll_tooltip", ov.tooltip_hwnd_raw);
    }
}

fn hit_test_control_button(layout: &ControlBarLayout, win_x: f32, win_y: f32) -> Option<usize> {
    if !layout.valid {
        return None;
    }
    for (i, r) in layout.button_rects_win.iter().enumerate() {
        if win_x >= r.left && win_x <= r.right && win_y >= r.top && win_y <= r.bottom {
            return Some(i);
        }
    }
    None
}

fn execute_control_slot(ov: &mut ScrollCaptureOverlay, slot: usize) {
    match slot {
        0 => {
            if ov.popover_visible && ov.popover_kind == PopoverKind::Direction {
                close_popover(ov);
            } else {
                let anchor = ov.control_layout.button_rects[0];
                let _ = open_popover(ov, PopoverKind::Direction, anchor);
            }
        }
        1 => {
            if ov.mode != ScrollOverlayMode::PanCanvas2D {
                close_popover(ov);
                ov.toggle_pause();
            }
        }
        2 => {
            close_popover(ov);
            ov.finish_with_action(ScrollFinishAction::Annotate);
        }
        3 => {
            close_popover(ov);
            ov.finish_with_action(ScrollFinishAction::Ocr);
        }
        4 => {
            close_popover(ov);
            ov.finish_with_action(ScrollFinishAction::Pin);
        }
        5 => {
            close_popover(ov);
            ov.finish_with_action(ScrollFinishAction::SaveAs);
        }
        6 => {
            close_popover(ov);
            ov.close();
        }
        7 => {
            close_popover(ov);
            ov.finish_with_action(ScrollFinishAction::Confirm);
        }
        8 => {
            if ov.popover_visible && ov.popover_kind == PopoverKind::More {
                close_popover(ov);
            } else {
                let anchor = ov.control_layout.button_rects[8];
                let _ = open_popover(ov, PopoverKind::More, anchor);
            }
        }
        _ => {}
    }
}

fn execute_popover_item(ov: &mut ScrollCaptureOverlay, id: i32) {
    close_popover(ov);
    match id {
        10 => ov.switch_mode(ScrollOverlayMode::Vertical1D),
        11 => ov.switch_mode(ScrollOverlayMode::Horizontal1D),
        12 => ov.switch_mode(ScrollOverlayMode::PanCanvas2D),
        20 => ov.set_speed_preset(ScrollSpeedPreset::Slow),
        21 => ov.set_speed_preset(ScrollSpeedPreset::Normal),
        22 => ov.set_speed_preset(ScrollSpeedPreset::Fast),
        30 => {
            let _ = ov.undo_last_segment();
        }
        31 => ov.reset_crop(),
        32 => ov.finish_with_action(ScrollFinishAction::Annotate),
        33 => ov.toggle_shortcut_guide(),
        _ => {}
    }
}

pub fn resolve_scroll_control_bar_cursor(
    ov: &ScrollCaptureOverlay,
    x: f32,
    y: f32,
) -> windows::core::PCWSTR {
    if ov.control_dragging {
        return IDC_SIZEALL;
    }
    if let Some(idx) = hit_test_control_button(&ov.control_layout, x, y) {
        if idx == 1 && ov.mode == ScrollOverlayMode::PanCanvas2D {
            return IDC_ARROW;
        }
        return IDC_HAND;
    }
    let gx = x - ov.control_layout.pad_x as f32;
    let gy = y - ov.control_layout.pad_top as f32;
    if gx >= 0.0
        && gx <= ov.control_layout.bar_width as f32
        && gy >= 0.0
        && gy <= ov.control_layout.bar_height as f32
    {
        return IDC_SIZEALL;
    }
    IDC_ARROW
}

pub unsafe extern "system" fn scroll_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = ScrollCaptureOverlay::global().try_lock()
            {
                let cid = resolve_scroll_control_bar_cursor(&g, pt.x as f32, pt.y as f32);
                if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() }
                && let Ok(b) = CONTROL_BAR_HIT_BOUNDS.read()
                && b.valid
            {
                let cx = sx - wr.left;
                let cy = sy - wr.top;
                let px = cx - b.pad_x;
                let py = cy - b.pad_top;
                if px >= -2 && px <= b.bar_width + 2 && py >= -2 && py <= b.bar_height + 2 {
                    return LRESULT(HTCLIENT as isize);
                }
            }
            LRESULT(HTTRANSPARENT as isize)
        }
        WM_QUERY_SCROLL_CTRL_BTN_CENTER => {
            let idx = wparam.0;
            if idx < 9
                && let Ok(b) = CONTROL_BAR_HIT_BOUNDS.read()
                && b.valid
            {
                let (cx, cy) = b.btn_centers_win[idx];
                return LRESULT((((cy & 0xFFFF) << 16) | (cx & 0xFFFF)) as isize);
            }
            if let Ok(g) = ScrollCaptureOverlay::global().lock()
                && g.control_layout.valid
                && idx < 9
            {
                let r = g.control_layout.button_rects_win[idx];
                let cx = ((r.left + r.right) * 0.5).round() as i32;
                let cy = ((r.top + r.bottom) * 0.5).round() as i32;
                return LRESULT((((cy & 0xFFFF) << 16) | (cx & 0xFFFF)) as isize);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let need_capture = if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                if let Some(idx) = hit_test_control_button(&g.control_layout, x, y) {
                    g.control_pressed_btn = Some(idx);
                    let _ = render_control_bar_window(&mut g);
                    true
                } else {
                    let mut cur = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut cur) };
                    g.control_dragging = true;
                    g.control_drag_offset =
                        (cur.x - g.control_bar_rect.left, cur.y - g.control_bar_rect.top);
                    true
                }
            } else {
                false
            };
            if need_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_, lparam) = coalesce_pending_mouse_moves(hwnd, wparam, lparam, 32);
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                if g.control_dragging {
                    let mut cur = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut cur) };
                    let nx = cur.x - g.control_drag_offset.0;
                    let ny = cur.y - g.control_drag_offset.1;
                    g.control_user_dragged = true;
                    g.control_custom_pos = (nx, ny);
                    let win_x = nx - g.control_layout.pad_x;
                    let win_y = ny - g.control_layout.pad_top;
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            win_x,
                            win_y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                    let bw = g.control_bar_rect.width();
                    let bh = g.control_bar_rect.height();
                    g.control_bar_rect = RectI::from_xywh(nx, ny, bw, bh);
                    return LRESULT(0);
                }
                let next_hov = hit_test_control_button(&g.control_layout, x, y);
                let grip = g.control_layout.grip_rect;
                let st_rc = g.control_layout.status_rect;
                let gx = x - g.control_layout.pad_x as f32;
                let gy = y - g.control_layout.pad_top as f32;
                let next_grip = next_hov.is_none()
                    && gx >= grip.left - 4.0
                    && gx <= grip.right + 4.0
                    && gy >= grip.top
                    && gy <= grip.bottom;
                let next_status = next_hov.is_none()
                    && !next_grip
                    && gx >= st_rc.left
                    && gx <= st_rc.right
                    && gy >= st_rc.top
                    && gy <= st_rc.bottom;
                if next_hov != g.control_hovered_btn
                    || next_grip != g.control_hovered_grip
                    || next_status != g.control_hovered_status
                {
                    g.control_hovered_btn = next_hov;
                    g.control_hovered_grip = next_grip;
                    g.control_hovered_status = next_status;
                    let _ = render_control_bar_window(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.control_hovered_btn = None;
                g.control_hovered_grip = false;
                g.control_hovered_status = false;
                hide_tooltip(&mut g);
                if g.visible {
                    let _ = render_control_bar_window(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().try_lock()
                && (g.control_dragging || g.control_pressed_btn.is_some())
            {
                g.control_dragging = false;
                g.control_pressed_btn = None;
                if g.visible {
                    let _ = render_control_bar_window(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            // 严禁在读取 control_pressed_btn / control_dragging 前调 ReleaseCapture()：
            // Win32 ReleaseCapture() 会同步派发 WM_CAPTURECHANGED 抢先清空按压态，导致全部控制栏按钮点击失灵！
            let release_state = ScrollCaptureOverlay::global().lock().ok().map(|mut g| {
                let was_dragging = std::mem::take(&mut g.control_dragging);
                let pressed = g.control_pressed_btn.take();
                let released = hit_test_control_button(&g.control_layout, x, y);
                (was_dragging, pressed, released)
            });
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some((was_dragging, pressed, released)) = release_state {
                if was_dragging {
                    return LRESULT(0);
                }
                if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                    if let (Some(p), Some(r)) = (pressed, released)
                        && p == r
                    {
                        execute_control_slot(&mut g, r);
                    } else if g.visible {
                        let _ = render_control_bar_window(&mut g);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.control_user_dragged = false;
                let _ = render_control_bar_window(&mut g);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
                && hit_test_control_button(&g.control_layout, x, y) == Some(1)
            {
                let anchor = g.control_layout.button_rects[1];
                let _ = open_popover(&mut g, PopoverKind::Speed, anchor);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if super::handle_scroll_transient_keydown(wparam.0 as u16) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            stop_scroll_capture_live();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub unsafe extern "system" fn scroll_popover_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(3),
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = ScrollCaptureOverlay::global().try_lock()
            {
                let fx = pt.x as f32;
                let fy = pt.y as f32;
                let over_item = g.popover_item_rects.iter().enumerate().any(|(idx, r)| {
                    !g.popover_items[idx].is_separator
                        && g.popover_items[idx].enabled
                        && fx >= r.left
                        && fx <= r.right
                        && fy >= r.top
                        && fy <= r.bottom
                });
                let cid = if over_item { IDC_HAND } else { IDC_ARROW };
                if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let (_, lparam) = coalesce_pending_mouse_moves(hwnd, wparam, lparam, 32);
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                let next_hov = g
                    .popover_item_rects
                    .iter()
                    .enumerate()
                    .find(|(idx, r)| {
                        !g.popover_items[*idx].is_separator
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    })
                    .map(|(idx, _)| idx);
                if next_hov != g.popover_hovered {
                    g.popover_hovered = next_hov;
                    let _ = render_popover_window(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
                && g.popover_hovered.is_some()
            {
                g.popover_hovered = None;
                let _ = render_popover_window(&mut g);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.popover_pressed = g
                    .popover_item_rects
                    .iter()
                    .enumerate()
                    .find(|(idx, r)| {
                        !g.popover_items[*idx].is_separator
                            && g.popover_items[*idx].enabled
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    })
                    .map(|(idx, _)| idx);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                let pressed = g.popover_pressed.take();
                let released = g
                    .popover_item_rects
                    .iter()
                    .enumerate()
                    .find(|(idx, r)| {
                        !g.popover_items[*idx].is_separator
                            && g.popover_items[*idx].enabled
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    })
                    .map(|(idx, _)| idx);
                if let (Some(p), Some(r)) = (pressed, released)
                    && p == r
                    && let Some(item) = g.popover_items.get(r)
                {
                    let id = item.id;
                    execute_popover_item(&mut g, id);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                close_popover(&mut g);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn scroll_tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let _ = RECT::default();
    let _ = GetWindowRect;
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bar_cursor_respects_grip_disabled_auto_scroll_and_buttons() {
        let mut ov = ScrollCaptureOverlay {
            control_layout: build_control_bar_layout(
                1.0,
                1920,
                "1495 × 1264",
                ScrollOverlayMode::Vertical1D,
                false,
            ),
            ..Default::default()
        };
        let confirm_c = ov.control_layout.button_rects_win[7].center();
        assert_eq!(resolve_scroll_control_bar_cursor(&ov, confirm_c.x, confirm_c.y), IDC_HAND);

        let grip_x = ov.control_layout.pad_x as f32 + ov.control_layout.grip_rect.center().x;
        let grip_y = ov.control_layout.pad_top as f32 + ov.control_layout.grip_rect.center().y;
        assert_eq!(resolve_scroll_control_bar_cursor(&ov, grip_x, grip_y), IDC_SIZEALL);

        ov.mode = ScrollOverlayMode::PanCanvas2D;
        let auto_c = ov.control_layout.button_rects_win[1].center();
        assert_eq!(resolve_scroll_control_bar_cursor(&ov, auto_c.x, auto_c.y), IDC_ARROW);
    }
}
