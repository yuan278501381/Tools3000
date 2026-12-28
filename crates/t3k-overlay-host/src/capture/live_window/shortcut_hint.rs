//! 快捷键微晶提示卡 `Tools3000_ShortcutHintOverlay` (`shortcut_hint.rs`)。
//!
//! 1:1 对照 `ShortcutHintOverlay.cpp` & `ShortcutHintStyle.h`：
//! - 10 种上下文 (`CaptureSelecting`, `CaptureDragging`, `CaptureSelected`, `CaptureMarking`,
//!   `CaptureMarkingNumber`, `CaptureEditingText`, `RecordSelecting`, `ScrollCapture`,
//!   `Recording`, `RecordingPaused`)；
//! - 默认单行曜石墨微晶胶囊 + 右侧 `?` 展开徽章（点击或按 `?`/`F1` 展开双列速查矩阵）；
//! - 支持 Soft/Hard 障碍物避让（避开选区/主副工具栏/尺寸 HUD），光标 `< 24 DIP` 自动幽灵淡化
//!   (`alpha = 30`) 防遮挡底层元素；
//! - 全量键帽与文案接入 `OverlayI18n::global()` 16 语种词典与 RTL 镜像；
//! - 导出 `CLASS_SHORTCUT_HINT_OVERLAY` 并向 `toast_and_queue::ShortcutHintOverlay` 提供统一委托接口。

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    CaptureHudPalette, ColorF, PointF, RectF, RectI, ShortcutHintMetrics,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, HTCLIENT, HTTRANSPARENT, IDC_ARROW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, LWA_ALPHA, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
};

use crate::native_win::{
    color_to_d2d, draw_themed_text_with_options_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_layered_glass_d2d_window,
    rect_f_to_d2d, TextDrawOptions,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = "Tools3000_ShortcutHintOverlay";

const GHOST_FADE_DISTANCE_DIP: f32 = 24.0;
const GHOST_FADE_ALPHA: u8 = 30;
const NORMAL_HINT_ALPHA: u8 = 242;

static HINT_HWND: AtomicIsize = AtomicIsize::new(0);
static HINT_EXPANDED: AtomicBool = AtomicBool::new(false);

/// 快捷键微晶提示卡 10 种上下文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutHintContext {
    CaptureSelecting,
    CaptureDragging,
    CaptureSelected,
    CaptureMarking,
    CaptureMarkingNumber,
    CaptureEditingText,
    RecordSelecting,
    ScrollCapture,
    Recording,
    RecordingPaused,
}

/// 障碍物避让优先级（Soft：可适度让位；Hard：绝不重叠）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAvoidPriority {
    Soft,
    Hard,
}

#[derive(Debug, Clone, Copy)]
pub struct ShortcutObstacle {
    pub rect: RectF,
    pub priority: ShortcutAvoidPriority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutHintItem {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
struct HintRuntimeState {
    context: Option<ShortcutHintContext>,
    custom_override: Option<ShortcutHintItem>,
    work_area: RectI,
    rect: RectI,
    toggle_chip_local: RectF,
    ui_scale: f32,
    ghost_faded: bool,
}

fn hint_state() -> &'static Mutex<HintRuntimeState> {
    static INST: OnceLock<Mutex<HintRuntimeState>> = OnceLock::new();
    INST.get_or_init(|| Mutex::new(HintRuntimeState::default()))
}

pub fn context_supports_expand(ctx: ShortcutHintContext) -> bool {
    !matches!(
        ctx,
        ShortcutHintContext::Recording | ShortcutHintContext::RecordingPaused
    )
}

pub fn header_title_for_context(ctx: ShortcutHintContext) -> String {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => i18n.tr("智能寻窗与像素取色", "Window Snap & Pixel Color"),
        ShortcutHintContext::CaptureDragging => i18n.tr("拖拽框选区域", "Drag Region Selection"),
        ShortcutHintContext::CaptureSelected => i18n.tr("选区微调与快捷标注", "Selection & Quick Markup"),
        ShortcutHintContext::CaptureMarking => i18n.tr("图形绘制与几何约束", "Drawing & Snap Modifiers"),
        ShortcutHintContext::CaptureMarkingNumber => i18n.tr("序号标记与引线模式", "Step Badge & Leader Arrow"),
        ShortcutHintContext::CaptureEditingText => i18n.tr("富文本原地编辑", "Rich Text In-Place Editing"),
        ShortcutHintContext::RecordSelecting => i18n.tr("区域录屏取景", "Screen Recording Region"),
        ShortcutHintContext::ScrollCapture => i18n.tr("智能滚动长截图", "Scrolling Long Capture"),
        ShortcutHintContext::Recording => i18n.tr("屏幕录制进行中", "Recording Active"),
        ShortcutHintContext::RecordingPaused => i18n.tr("屏幕录制已暂停", "Recording Paused"),
    }
}

pub fn compact_items_for_context(ctx: ShortcutHintContext) -> Vec<ShortcutHintItem> {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选", "Select") },
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("选窗口", "Window") },
            ShortcutHintItem { key: "C".into(), label: i18n.tr("取色", "Color") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureDragging => vec![
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("微调", "Nudge") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("对齐", "Snap") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("平移", "Pan") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::CaptureSelected => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("复制并保存", "Copy & save") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 微调", "1px nudge") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("圆角", "Corner Radius") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureMarking => vec![
            ShortcutHintItem { key: i18n.tr("滚轮", "Wheel"), label: i18n.tr("粗细", "Size") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("正圆/45°", "Snap 45°") },
            ShortcutHintItem { key: "Ctrl+Z".into(), label: i18n.tr("撤销", "Undo") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出工具", "Exit tool") },
        ],
        ShortcutHintContext::CaptureMarkingNumber => vec![
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("序号", "Badge") },
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("引线", "Leader") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("增减", "- / +") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureEditingText => vec![
            ShortcutHintItem { key: "Ctrl+Enter".into(), label: i18n.tr("确认", "Confirm") },
            ShortcutHintItem { key: i18n.tr("滚轮", "Wheel"), label: i18n.tr("字号", "Size") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::RecordSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选", "Select") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("录制", "Start") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::ScrollCapture => vec![
            ShortcutHintItem { key: i18n.tr("滚轮", "Wheel"), label: i18n.tr("滚动", "Scroll") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("完成", "Done") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::Recording => vec![
            ShortcutHintItem { key: "Alt+Shift+R".into(), label: i18n.tr("停止并保存", "Stop and save") },
            ShortcutHintItem { key: "Pause".into(), label: i18n.tr("暂停", "Pause") },
        ],
        ShortcutHintContext::RecordingPaused => vec![
            ShortcutHintItem { key: "Pause".into(), label: i18n.tr("继续", "Resume") },
            ShortcutHintItem { key: "Alt+Shift+R".into(), label: i18n.tr("停止并保存", "Stop and save") },
        ],
    }
}

pub fn expanded_items_for_context(ctx: ShortcutHintContext) -> Vec<ShortcutHintItem> {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("拖拽框选区域", "Drag Region Selection") },
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("智能选窗", "Auto window") },
            ShortcutHintItem { key: "Tab / Wheel".into(), label: i18n.tr("元素吸附", "Element Snap") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 微调", "1px nudge") },
            ShortcutHintItem { key: "C".into(), label: i18n.tr("复制", "Copy") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("切换格式", "Fmt") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("平移", "Pan") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureSelected => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("复制并保存", "Copy & save") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 微调", "1px nudge") },
            ShortcutHintItem { key: "Shift+WASD".into(), label: i18n.tr("微调", "Nudge") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("平移", "Pan") },
            ShortcutHintItem { key: "1..9".into(), label: i18n.tr("标注工具", "Annotation Tool") },
            ShortcutHintItem { key: "Ctrl+Z / Y".into(), label: i18n.tr("撤销", "Undo") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("圆角", "Corner Radius") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        _ => compact_items_for_context(ctx),
    }
}

/// 判定光标距离窗口矩形是否小于 24 DIP（触发幽灵淡化 `alpha=30`）。
pub fn is_cursor_near_hint(rect: RectI, cursor: (i32, i32), scale: f32) -> bool {
    let pad = (GHOST_FADE_DISTANCE_DIP * scale.max(1.0)).round() as i32;
    cursor.0 >= rect.left - pad
        && cursor.0 <= rect.right + pad
        && cursor.1 >= rect.top - pad
        && cursor.1 <= rect.bottom + pad
}

fn resolve_avoidant_placement(
    w: i32,
    h: i32,
    work: RectI,
    obstacles: &[ShortcutObstacle],
    scale: f32,
) -> RectI {
    let margin = (ShortcutHintMetrics::BASE_SCREEN_MARGIN * scale).round() as i32;
    let cx = work.left + (work.width() - w) / 2;
    let candidates = [
        // 1. 底部居中（默认最顺手）
        RectI::new(cx, work.bottom - h - margin, cx + w, work.bottom - margin),
        // 2. 左下角
        RectI::new(work.left + margin, work.bottom - h - margin, work.left + margin + w, work.bottom - margin),
        // 3. 右下角
        RectI::new(work.right - w - margin, work.bottom - h - margin, work.right - margin, work.bottom - margin),
        // 4. 顶部居中
        RectI::new(cx, work.top + margin, cx + w, work.top + margin + h),
        // 5. 左上角
        RectI::new(work.left + margin, work.top + margin, work.left + margin + w, work.top + margin + h),
    ];

    let mut best = candidates[0];
    let mut best_penalty = f32::MAX;
    for cand in candidates {
        let cf = cand.to_rect_f();
        let mut penalty = 0.0f32;
        for obs in obstacles {
            let area = cf.intersection_area(obs.rect);
            if area > 0.0 {
                let mult = match obs.priority {
                    ShortcutAvoidPriority::Hard => 100.0,
                    ShortcutAvoidPriority::Soft => 1.0,
                };
                penalty += area * mult;
            }
        }
        if penalty < best_penalty {
            best_penalty = penalty;
            best = cand;
            if penalty <= 0.0 {
                break;
            }
        }
    }
    best
}

fn approx_hint_label_width(label: &str, scale: f32) -> f32 {
    label
        .chars()
        .map(|c| if c.is_ascii() { 7.6 } else { 13.0 })
        .sum::<f32>()
        * scale
        + 4.0 * scale
}

pub(crate) fn measure_compact_size(items: &[ShortcutHintItem], show_toggle: bool, scale: f32) -> (i32, i32) {
    let pad_x = ShortcutHintMetrics::COMPACT_PAD_X * scale;
    let pad_y = ShortcutHintMetrics::COMPACT_PAD_Y * scale;
    let key_h = ShortcutHintMetrics::COMPACT_KEY_HEIGHT * scale;
    let mut total_w = pad_x * 2.0;
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            total_w += ShortcutHintMetrics::COMPACT_ITEM_GAP * scale;
        }
        let kw = ((item.key.chars().count() as f32) * 8.0 + ShortcutHintMetrics::COMPACT_KEY_PAD_X * 2.0)
            .max(ShortcutHintMetrics::COMPACT_KEY_MIN_WIDTH)
            * scale;
        let lw = approx_hint_label_width(&item.label, scale);
        total_w += kw + ShortcutHintMetrics::COMPACT_LABEL_GAP * scale + lw;
    }
    if show_toggle {
        total_w += ShortcutHintMetrics::COMPACT_TOGGLE_GAP * scale + 28.0 * scale;
    }
    let w = (total_w + ShortcutHintMetrics::COMPACT_SHADOW_PADDING * 2.0 * scale).ceil() as i32;
    let h = (key_h + pad_y * 2.0 + ShortcutHintMetrics::COMPACT_SHADOW_PADDING * 2.0 * scale).ceil() as i32;
    (w.max(220), h.max(42))
}

fn measure_expanded_size(items: &[ShortcutHintItem], scale: f32) -> (i32, i32) {
    let cols = if items.len() >= ShortcutHintMetrics::TWO_COLUMN_MIN_ITEMS { 2 } else { 1 };
    let rows = items.len().div_ceil(cols);
    let col_w = 248.0 * scale;
    let row_h = (ShortcutHintMetrics::BASE_KEY_HEIGHT + ShortcutHintMetrics::BASE_ROW_GAP) * scale;
    let pad_x = ShortcutHintMetrics::BASE_HORIZONTAL_PADDING * scale;
    let pad_y = ShortcutHintMetrics::BASE_VERTICAL_PADDING * scale;
    let hdr_h = (ShortcutHintMetrics::BASE_HEADER_HEIGHT + ShortcutHintMetrics::BASE_HEADER_BOTTOM_GAP) * scale;
    let footer_h = 34.0 * scale;
    let w = (pad_x * 2.0
        + (cols as f32) * col_w
        + ((cols - 1) as f32) * ShortcutHintMetrics::BASE_COLUMN_GAP * scale
        + ShortcutHintMetrics::BASE_SHADOW_PADDING * 2.0 * scale)
        .ceil() as i32;
    let h = (pad_y * 2.0
        + hdr_h
        + (rows as f32) * row_h
        + footer_h
        + ShortcutHintMetrics::BASE_SHADOW_PADDING * 2.0 * scale)
        .ceil() as i32;
    (w.max(320), h.max(160))
}

/// 在目标显示器与避让障碍物约束下显示或刷新 `Tools3000_ShortcutHintOverlay`。
pub fn show_shortcut_hint_context(
    ctx: ShortcutHintContext,
    work_area: RectI,
    ui_scale: f32,
    obstacles: &[ShortcutObstacle],
) {
    let scale = ui_scale.clamp(0.85, 6.0);
    let expanded = HINT_EXPANDED.load(Ordering::Acquire) && context_supports_expand(ctx);
    let items = if expanded {
        expanded_items_for_context(ctx)
    } else {
        compact_items_for_context(ctx)
    };
    let (w, h) = if expanded {
        measure_expanded_size(&items, scale)
    } else {
        measure_compact_size(&items, context_supports_expand(ctx), scale)
    };
    let placed = resolve_avoidant_placement(w, h, work_area, obstacles, scale);

    let mut cur_pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut cur_pt) };
    let ghost_faded = is_cursor_near_hint(placed, (cur_pt.x, cur_pt.y), scale);

    if let Ok(mut st) = hint_state().lock() {
        st.context = Some(ctx);
        st.custom_override = None;
        st.work_area = work_area;
        st.rect = placed;
        st.ui_scale = scale;
        st.ghost_faded = ghost_faded;
    }

    let _ = present_hint_window(
        placed,
        scale,
        expanded,
        Some(ctx),
        &items,
        ghost_faded,
    );
}

/// 兼容 `toast_and_queue::ShortcutHintOverlay` 委托接口：显示自定义组合键提示胶囊。
pub fn show_custom_shortcut_hint(combo: &str, description: &str, work_area: RectI) -> (RectI, usize) {
    let scale = crate::native_win::compute_effective_ui_scale_for_point((
        work_area.left + work_area.width() / 2,
        work_area.top + work_area.height() / 2,
    ))
    .clamp(0.85, 6.0);
    let item = ShortcutHintItem {
        key: combo.to_string(),
        label: description.to_string(),
    };
    let items = vec![item.clone()];
    let (w, h) = measure_compact_size(&items, false, scale);
    let placed = resolve_avoidant_placement(w, h, work_area, &[], scale);
    if let Ok(mut st) = hint_state().lock() {
        st.context = None;
        st.custom_override = Some(item);
        st.work_area = work_area;
        st.rect = placed;
        st.ui_scale = scale;
        st.ghost_faded = false;
    }
    let _ = present_hint_window(placed, scale, false, None, &items, false);
    (placed, HINT_HWND.load(Ordering::Acquire) as usize)
}

/// 刷新光标幽灵淡化透明态（< 24 DIP 时平滑降至 `alpha = 30`）。
pub fn update_shortcut_hint_cursor_fade(cursor: (i32, i32)) {
    let raw = HINT_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    let mut changed = None;
    if let Ok(mut st) = hint_state().lock() {
        let near = is_cursor_near_hint(st.rect, cursor, st.ui_scale);
        if near != st.ghost_faded {
            st.ghost_faded = near;
            changed = Some(near);
        }
    }
    if let Some(near) = changed {
        let alpha = if near { GHOST_FADE_ALPHA } else { NORMAL_HINT_ALPHA };
        unsafe {
            let _ = SetLayeredWindowAttributes(HWND(raw as *mut _), Default::default(), alpha, LWA_ALPHA);
        }
    }
}

pub fn toggle_shortcut_hint_expanded() {
    let next = !HINT_EXPANDED.load(Ordering::Acquire);
    HINT_EXPANDED.store(next, Ordering::Release);
    let snapshot = hint_state()
        .lock()
        .ok()
        .and_then(|st| st.context.map(|c| (c, st.work_area, st.ui_scale)));
    if let Some((ctx, work, scale)) = snapshot {
        show_shortcut_hint_context(ctx, work, scale, &[]);
    }
}

pub fn hide_shortcut_hint_window() {
    let raw = HINT_HWND.load(Ordering::Acquire);
    if raw != 0 {
        hide_native_window("shortcut_hint_overlay", raw as usize);
    }
}

pub fn destroy_shortcut_hint_window() {
    let raw = HINT_HWND.swap(0, Ordering::AcqRel);
    if raw != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(raw as *mut _));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_shortcut_hint_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    scale: f32,
    expanded: bool,
    ctx: Option<ShortcutHintContext>,
    items: &[ShortcutHintItem],
) -> RectF {
    let is_rtl = OverlayI18n::global().is_rtl();
    let title = ctx.map(header_title_for_context).unwrap_or_default();
    let show_toggle = ctx.is_some_and(context_supports_expand);
    let i18n = OverlayI18n::global();
    let collapse_lbl = i18n.tr("收起为极简条", "Compact view");
    let mut computed_toggle_rc = RectF::default();

    let pad = if expanded {
        ShortcutHintMetrics::BASE_SHADOW_PADDING
    } else {
        ShortcutHintMetrics::COMPACT_SHADOW_PADDING
    } * scale;
    let card_rc = RectF::new(pad, pad, w - pad, h - pad);
    let card_r = if expanded {
        ShortcutHintMetrics::BASE_CORNER_RADIUS * scale
    } else {
        ShortcutHintMetrics::COMPACT_CORNER_RADIUS * scale
    };

    let (bg_col, bd_col, key_bg, key_bd, key_fg, lbl_fg) = if palette.is_high_contrast {
        (
            palette.panel_bg,
            palette.panel_border,
            palette.chip_bg,
            palette.chip_border,
            palette.chip_text,
            palette.primary_text,
        )
    } else {
        (
            CaptureHudPalette::SHORTCUT_PANEL_BG,
            CaptureHudPalette::SHORTCUT_PANEL_BORDER,
            CaptureHudPalette::SHORTCUT_KEY_BG,
            CaptureHudPalette::SHORTCUT_KEY_BORDER,
            CaptureHudPalette::SHORTCUT_KEY_TEXT,
            CaptureHudPalette::SHORTCUT_LABEL_TEXT,
        )
    };

    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) }
        && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bd_col), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(card_rc), card_r);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
        }
    }

    let opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };

    if !expanded {
        let cy = (card_rc.top + card_rc.bottom) * 0.5;
        let key_h = ShortcutHintMetrics::COMPACT_KEY_HEIGHT * scale;
        let mut x = if is_rtl {
            card_rc.right - ShortcutHintMetrics::COMPACT_PAD_X * scale
        } else {
            card_rc.left + ShortcutHintMetrics::COMPACT_PAD_X * scale
        };

        for (idx, item) in items.iter().enumerate() {
            if idx > 0 {
                let gap = ShortcutHintMetrics::COMPACT_ITEM_GAP * scale;
                x += if is_rtl { -gap } else { gap };
            }
            let kw = ((item.key.chars().count() as f32) * 8.0
                + ShortcutHintMetrics::COMPACT_KEY_PAD_X * 2.0)
                .max(ShortcutHintMetrics::COMPACT_KEY_MIN_WIDTH)
                * scale;
            let lw = approx_hint_label_width(&item.label, scale);

            let key_rc = if is_rtl {
                RectF::new(x - kw, cy - key_h * 0.5, x, cy + key_h * 0.5)
            } else {
                RectF::new(x, cy - key_h * 0.5, x + kw, cy + key_h * 0.5)
            };
            draw_keycap(gfx, rt, &item.key, key_rc, scale, key_bg, key_bd, key_fg);

            let lbl_gap = ShortcutHintMetrics::COMPACT_LABEL_GAP * scale;
            let lbl_rc = if is_rtl {
                RectF::new(key_rc.left - lbl_gap - lw, card_rc.top, key_rc.left - lbl_gap, card_rc.bottom)
            } else {
                RectF::new(key_rc.right + lbl_gap, card_rc.top, key_rc.right + lbl_gap + lw, card_rc.bottom)
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &item.label,
                lbl_rc,
                lbl_fg,
                12.0,
                TextWeight::Medium,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &opts,
            );

            x = if is_rtl { lbl_rc.left } else { lbl_rc.right };
        }

        if show_toggle {
            let chip_sz = ShortcutHintMetrics::COMPACT_CHIP_HEIGHT * scale;
            let toggle_rc = if is_rtl {
                RectF::new(card_rc.left + 10.0 * scale, cy - chip_sz * 0.5, card_rc.left + 10.0 * scale + chip_sz, cy + chip_sz * 0.5)
            } else {
                RectF::new(card_rc.right - 10.0 * scale - chip_sz, cy - chip_sz * 0.5, card_rc.right - 10.0 * scale, cy + chip_sz * 0.5)
            };
            draw_keycap(gfx, rt, "?", toggle_rc, scale, key_bg, key_bd, key_fg);
            computed_toggle_rc = toggle_rc;
        }
    } else {
        let pad_x = ShortcutHintMetrics::BASE_HORIZONTAL_PADDING * scale;
        let pad_y = ShortcutHintMetrics::BASE_VERTICAL_PADDING * scale;
        let hdr_rc = RectF::new(
            card_rc.left + pad_x,
            card_rc.top + pad_y,
            card_rc.right - pad_x,
            card_rc.top + pad_y + ShortcutHintMetrics::BASE_HEADER_HEIGHT * scale,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &title,
            hdr_rc,
            lbl_fg,
            13.5,
            TextWeight::SemiBold,
            if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
            TextParaAlign::Center,
            &opts,
        );

        let cols = if items.len() >= ShortcutHintMetrics::TWO_COLUMN_MIN_ITEMS { 2 } else { 1 };
        let col_w = 248.0 * scale;
        let col_gap = ShortcutHintMetrics::BASE_COLUMN_GAP * scale;
        let row_h = (ShortcutHintMetrics::BASE_KEY_HEIGHT + ShortcutHintMetrics::BASE_ROW_GAP) * scale;
        let key_h = ShortcutHintMetrics::BASE_KEY_HEIGHT * scale;
        let grid_top = hdr_rc.bottom + ShortcutHintMetrics::BASE_HEADER_BOTTOM_GAP * scale;

        for (idx, item) in items.iter().enumerate() {
            let c = idx % cols;
            let r = idx / cols;
            let cy = grid_top + (r as f32) * row_h;
            let key_w = ((item.key.chars().count() as f32) * 8.4 + 22.0)
                .clamp(ShortcutHintMetrics::BASE_KEY_MIN_WIDTH, 118.0)
                * scale;
            if is_rtl {
                let col_right = card_rc.right - pad_x - (c as f32) * (col_w + col_gap);
                let col_left = col_right - col_w;
                let key_rc = RectF::from_xywh(col_right - key_w, cy, key_w, key_h);
                draw_keycap(gfx, rt, &item.key, key_rc, scale, key_bg, key_bd, key_fg);
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &item.label,
                    RectF::new(col_left, cy, key_rc.left - 10.0 * scale, cy + key_h),
                    lbl_fg,
                    12.5,
                    TextWeight::Medium,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                    &opts,
                );
            } else {
                let cx = card_rc.left + pad_x + (c as f32) * (col_w + col_gap);
                let key_rc = RectF::from_xywh(cx, cy, key_w, key_h);
                draw_keycap(gfx, rt, &item.key, key_rc, scale, key_bg, key_bd, key_fg);
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &item.label,
                    RectF::new(key_rc.right + 10.0 * scale, cy, cx + col_w, cy + key_h),
                    lbl_fg,
                    12.5,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &opts,
                );
            }
        }

        let footer_rc = RectF::new(
            card_rc.left + pad_x,
            card_rc.bottom - pad_y - 24.0 * scale,
            card_rc.right - pad_x,
            card_rc.bottom - pad_y,
        );
        let footer_txt = format!("?  {collapse_lbl}");
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &footer_txt,
            footer_rc,
            CaptureHudPalette::LOUPE_SECONDARY_TEXT,
            11.8,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &opts,
        );
        computed_toggle_rc = footer_rc;
    }

    computed_toggle_rc
}

fn present_hint_window(
    rect: RectI,
    scale: f32,
    expanded: bool,
    ctx: Option<ShortcutHintContext>,
    items: &[ShortcutHintItem],
    ghost_faded: bool,
) -> Result<(), String> {
    let mut raw = HINT_HWND.load(Ordering::Acquire) as usize;
    let hwnd = ensure_layered_popup_window(
        &mut raw,
        CLASS_SHORTCUT_HINT_OVERLAY,
        "Tools3000 Shortcut Hint",
        Some(hint_overlay_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        true,
        false, // WDA_NONE: 1:1 对齐 ShortcutHintOverlay.cpp:549-550 零隐私防截策略，杜绝黑框
        0,
    )?;
    HINT_HWND.store(hwnd.0 as isize, Ordering::Release);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let alpha = if ghost_faded {
        GHOST_FADE_ALPHA
    } else {
        NORMAL_HINT_ALPHA
    };

    let mut computed_toggle_rc = RectF::default();
    present_layered_glass_d2d_window(
        "shortcut_hint_overlay",
        hwnd,
        rect,
        12,
        alpha,
        true,
        Some(&bq),
        |gfx, rt, palette, _style, _bg_ctx| {
            let w = rect.width().max(1) as f32;
            let h = rect.height().max(1) as f32;
            computed_toggle_rc = draw_shortcut_hint_scene_d2d(
                gfx, rt, palette, w, h, scale, expanded, ctx, items,
            );
        },
    )?;

    if let Ok(mut st) = hint_state().lock() {
        st.toggle_chip_local = computed_toggle_rc;
    }

    if !cfg!(test) {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.width().max(1),
                rect.height().max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_keycap(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    rect: RectF,
    scale: f32,
    bg: ColorF,
    border: ColorF,
    fg: ColorF,
) {
    if let Ok(b_bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
        && let Ok(b_bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(rect), 6.0 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &b_bg);
            rt.DrawRoundedRectangle(&rr, &b_bd, 0.9, None);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        rect,
        fg,
        11.8,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            allow_rtl: false,
            ..Default::default()
        },
    );
}

unsafe extern "system" fn hint_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let hit_toggle = hint_state()
                .lock()
                .ok()
                .is_some_and(|st| st.toggle_chip_local.contains_point(PointF::new(pt.x as f32, pt.y as f32)));
            if hit_toggle {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                update_shortcut_hint_cursor_fade((pt.x, pt.y));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit_toggle = hint_state()
                .lock()
                .ok()
                .is_some_and(|st| st.toggle_chip_local.contains_point(PointF::new(x, y)));
            if hit_toggle {
                toggle_shortcut_hint_expanded();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            HINT_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_hint_10_contexts_cursor_fade_and_avoidance_work() {
        let all = [
            ShortcutHintContext::CaptureSelecting,
            ShortcutHintContext::CaptureDragging,
            ShortcutHintContext::CaptureSelected,
            ShortcutHintContext::CaptureMarking,
            ShortcutHintContext::CaptureMarkingNumber,
            ShortcutHintContext::CaptureEditingText,
            ShortcutHintContext::RecordSelecting,
            ShortcutHintContext::ScrollCapture,
            ShortcutHintContext::Recording,
            ShortcutHintContext::RecordingPaused,
        ];
        for ctx in all {
            assert!(!header_title_for_context(ctx).is_empty());
            assert!(!compact_items_for_context(ctx).is_empty());
            assert!(!expanded_items_for_context(ctx).is_empty());
        }

        let r = RectI::new(700, 960, 1220, 1010);
        assert!(is_cursor_near_hint(r, (710, 945), 1.0)); // 15px < 24 DIP
        assert!(!is_cursor_near_hint(r, (710, 900), 1.0)); // 60px > 24 DIP

        // 障碍物挡住底部居中时自动切换至避让位置
        let work = RectI::new(0, 0, 1920, 1040);
        let obs = [ShortcutObstacle {
            rect: RectF::new(600.0, 920.0, 1320.0, 1030.0),
            priority: ShortcutAvoidPriority::Hard,
        }];
        let placed = resolve_avoidant_placement(360, 44, work, &obs, 1.0);
        assert_eq!(placed.to_rect_f().intersection_area(obs[0].rect), 0.0);
    }
}
