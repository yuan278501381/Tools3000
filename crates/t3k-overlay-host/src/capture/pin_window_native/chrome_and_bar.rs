//! 贴图 4 风格聚焦边框、三态纯矢量悬浮工具条与折叠悬停偷窥窗 (`pin_window_native/chrome_and_bar.rs`)。
//!
//! 1:1 复刻 `main:PinBorderChromeWindow.cpp` 与 `main:PinFloatingBarWindow.cpp`：
//! - `Tools3000_PinBorderChromeWindow`：4 种边框风格 (`SoftGlow` / `VividGlow` / `ShadowOnly` / `None`) +
//!   穿透青色科技边 + 分组色联动 + `WDA_EXCLUDEFROMCAPTURE`；
//! - `Tools3000_PinFloatingBarWindow`：三态切换（常规工具栏 / OCR 选字工坊栏 / 原位改字精调栏）、
//!   四向智能停靠、安全桥接走廊防闪烁、严格 `(x, y)` 按钮命中（点击空隙或 Tooltip 绝不误触复制！）；
//! - `Tools3000_PinFoldPeekWindow`：悬停折叠胶囊 >120ms 在工作区安全位置弹出的高清局部偷窥预览窗。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use t3k_capture_markup::{PointI, TextReplaceBgMode};
use t3k_capture_pin::{
    GROUP_PALETTE_HEXES, PinBorderStyle, PinFloatingBarKind, compute_floating_bar_dock_rect,
    compute_fold_peek_placement, compute_pin_effective_corner_radius_px,
    has_exceeded_right_drag_out_threshold,
};
use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
    parse_hex_color,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, LoadCursorW, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetWindowPos, ShowWindow, WM_CANCELMODE,
    WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_SETCURSOR,
};

use super::{
    CLASS_PIN_BORDER_CHROME, CLASS_PIN_FLOATING_BAR, CLASS_PIN_FOLD_PEEK,
    arm_pin_hover_bridge_timer, draw_image_buf_high_quality_d2d, filter_pin_window_sys_help,
    lookup_pin_id_by_hwnd, register_hwnd_pin_id, unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinHostInstance, adjust_pin_text_replace_font_delta, annotate_pin_selected_text,
    cancel_pin_text_replace, close_pin_window, commit_active_pin_text_replace,
    copy_pin_ocr_or_image, cycle_pin_text_replace_bg_mode, cycle_pin_text_replace_weight,
    handle_pin_edit_shortcut, handle_pin_f2_shortcut, pin_registry, query_work_area_for_rect,
    rotate_pin_ccw, rotate_pin_cw, save_pin_image_with_dialog, select_all_pin_ocr_text,
    start_pin_inplace_translate, start_pin_ole_file_drag, start_pin_text_replace,
    toggle_pin_click_through, toggle_pin_fold, toggle_pin_gif_playback, toggle_pin_invert,
    toggle_pin_lock, toggle_pin_ocr_mode, toggle_pin_translate_bar, undo_pin_markup,
    update_pin_fold_peek_hover,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window, present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::studio_ocr::glass_tooltip::{
    draw_glass_tooltip_bubble, measure_glass_tooltip, measure_glass_tooltip_global,
    measure_themed_text_width_global,
};
use crate::theme_sync::OverlayThemeHub;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FloatingBarCmd {
    Divider,
    StaticLabel,
    // 常规工具栏 (HoverToolbar)
    GroupBadge,
    Note,
    GifPlayPause,
    Fold,
    Rotate,
    Invert,
    Annotate,
    Ocr,
    Translate,
    TextReplace,
    Copy,
    Save,
    DragOut,
    Lock,
    ClickThrough,
    Close,
    // OCR 选字工坊栏 (SelectedTextWorkshop)
    WorkshopCopySelected,
    WorkshopSelectAll,
    WorkshopHighlight,
    WorkshopWavy,
    WorkshopUnderline,
    WorkshopTextReplace,
    WorkshopTranslate,
    WorkshopUndo,
    WorkshopExit,
    // 原位改字精调栏 (TextReplaceControls)
    TrFontDec,
    TrFontInc,
    TrWeight,
    TrBgMode,
    TrApply,
    TrCancel,
}

#[derive(Clone, Debug)]
pub(crate) struct FloatingBarItemLayout {
    pub cmd: FloatingBarCmd,
    pub icon: Option<VectorIconId>,
    pub label: String,
    pub tooltip: String,
    pub dot_color: Option<ColorF>,
    pub is_active: bool,
    pub is_danger: bool,
    pub is_confirm: bool,
    pub rect: RectF,
}

impl FloatingBarItemLayout {
    #[inline]
    pub fn is_clickable(&self) -> bool {
        !matches!(self.cmd, FloatingBarCmd::Divider | FloatingBarCmd::StaticLabel)
    }
}

#[derive(Clone, Copy)]
struct FloatingBarPressInfo {
    idx: usize,
    cmd: FloatingBarCmd,
    down_screen: PointI,
    drag_out_started: bool,
}

fn floating_pressed_map() -> &'static Mutex<HashMap<isize, Option<FloatingBarPressInfo>>> {
    static MAP: OnceLock<Mutex<HashMap<isize, Option<FloatingBarPressInfo>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

// ── 向后兼容 visual_snapshot.rs 签名 ──────────────────────────────────────────

#[derive(Clone, Copy)]
struct LegacyFloatingBtnSpec {
    icon: VectorIconId,
    is_danger: bool,
}

const LEGACY_FLOATING_BTNS: [LegacyFloatingBtnSpec; 10] = [
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionCopy, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionAnnotator, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionExtractText, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionTranslate, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::TextReplaceEdit, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionNote, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionLock, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionClickThrough, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionFold, is_danger: false },
    LegacyFloatingBtnSpec { icon: VectorIconId::ActionClose, is_danger: true },
];

fn legacy_floating_btn_tooltip(idx: usize) -> String {
    let i18n = OverlayI18n::global();
    match idx {
        0 => i18n.tr("复制贴图 (Ctrl+C)", "Copy Pin (Ctrl+C)"),
        1 => i18n.tr("二次标注 (E)", "Annotate (E)"),
        2 => i18n.tr("提取文字", "Extract Text (OCR)"),
        3 => i18n.tr("原位翻译", "Translate In-Place"),
        4 => i18n.tr("原位改字", "In-Place Text Edit"),
        5 => i18n.tr("贴图备注 (F2)", "Pin Note (F2)"),
        6 => i18n.tr("锁定位置与缩放", "Lock Position & Zoom"),
        7 => i18n.tr("鼠标穿透 (幽灵模式)", "Click-Through (Ghost)"),
        8 => i18n.tr("折叠胶囊 (M)", "Fold Capsule (M)"),
        9 => i18n.tr("关闭贴图 (Esc)", "Close Pin (Esc)"),
        _ => String::new(),
    }
}

pub(crate) fn compute_floating_bar_dimensions(ui_scale: f32) -> (i32, i32) {
    let pad_x = (6.0 * ui_scale).round();
    let btn_sz = (24.0 * ui_scale).round();
    let gap = (3.0 * ui_scale).round();
    let sep_w = (9.0 * ui_scale).round();
    let bar_w = (pad_x * 2.0 + btn_sz * (LEGACY_FLOATING_BTNS.len() as f32) + gap * 9.0 + sep_w)
        .round() as i32;
    let bar_h = (32.0 * ui_scale).round() as i32;
    (bar_w, bar_h)
}

fn compute_legacy_button_rects(total_w: f32, bar_h: f32, scale: f32, rtl: bool) -> (Vec<RectF>, f32) {
    let pad_x = (6.0 * scale).round();
    let btn_sz = (24.0 * scale).round();
    let gap = (3.0 * scale).round();
    let sep_w = (9.0 * scale).round();
    let btn_y = ((bar_h - btn_sz) * 0.5).max(2.0);
    let mut rects = Vec::with_capacity(LEGACY_FLOATING_BTNS.len());

    let mut x = pad_x;
    let mut sep_x = 0.0f32;
    for i in 0..LEGACY_FLOATING_BTNS.len() {
        if i == 6 {
            sep_x = x + sep_w * 0.5;
            x += sep_w;
        }
        rects.push(RectF::new(x, btn_y, x + btn_sz, btn_y + btn_sz));
        x += btn_sz + gap;
    }

    if rtl {
        let mirrored: Vec<RectF> = rects
            .into_iter()
            .map(|r| RectF::new(total_w - r.right, r.top, total_w - r.left, r.bottom))
            .collect();
        return (mirrored, total_w - sep_x);
    }
    (rects, sep_x)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_floating_bar_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    material: t3k_graphics::SurfaceMaterial,
    transparency_enabled: bool,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    bw: f32,
    bh: f32,
    bar_local_top: f32,
    ui_scale: f32,
    rtl: bool,
    hover_idx: Option<usize>,
    tooltip_h: i32,
    tip_at_top: bool,
    ocr_active: bool,
    tr_active: bool,
    replace_active: bool,
    locked: bool,
    click_through: bool,
) {
    if tooltip_h == 0 && bar_local_top <= 0.5 {
        draw_themed_card_with_backdrop_d2d(rt, bw, bh, 10.0 * ui_scale, palette, style, bg_ctx);
    } else {
        let card_rect = RectF::new(0.0, bar_local_top, bw, bar_local_top + bh);
        t3k_graphics::draw_glass_panel(
            rt,
            card_rect,
            10.0 * ui_scale,
            &t3k_graphics::GlassPanelStyle {
                overlay_style: style,
                material,
                is_dark: palette.is_dark,
                shadow_scale: ui_scale,
                fast_interactive_mode: false,
            },
            palette,
            bg_ctx,
            transparency_enabled,
        );
    }

    let (btn_rects, sep_x) = compute_legacy_button_rects(bw, bh, ui_scale, rtl);
    draw_separator(
        rt,
        sep_x,
        bar_local_top + 8.0 * ui_scale,
        bar_local_top + bh - 8.0 * ui_scale,
        0.9,
        palette.is_dark,
    );

    for (idx, (spec, rc)) in LEGACY_FLOATING_BTNS.iter().zip(btn_rects.iter()).enumerate() {
        let shifted = RectF::new(
            rc.left,
            rc.top + bar_local_top,
            rc.right,
            rc.bottom + bar_local_top,
        );
        let is_hovered = hover_idx == Some(idx);
        let is_active = match idx {
            2 => ocr_active,
            3 => tr_active,
            4 => replace_active,
            6 => locked,
            7 => click_through,
            _ => false,
        };
        draw_button_pill(
            rt,
            shifted,
            7.5 * ui_scale,
            &ButtonPillState {
                is_hovered,
                is_active,
                is_danger: spec.is_danger,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let icon_col = if spec.is_danger && is_hovered {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else if is_active {
            palette.accent
        } else {
            palette.primary_text
        };
        render_vector_icon_d2d(gfx, rt, spec.icon, shifted, icon_col, Some(1.65 * ui_scale));
    }

    if let Some(hi) = hover_idx
        && let Some(btn_rc) = btn_rects.get(hi)
    {
        let tip = legacy_floating_btn_tooltip(hi);
        draw_floating_bar_tooltip(
            gfx,
            rt,
            palette,
            style,
            material,
            transparency_enabled,
            bw,
            bh,
            bar_local_top,
            ui_scale,
            tooltip_h,
            tip_at_top,
            *btn_rc,
            &tip,
        );
    }
}

// ── 1:1 复刻 PinBorderChromeWindow 4 风格光学渲染 ────────────────────────────

/// 向后兼容 `visual_snapshot.rs` 的默认 SoftGlow 边框绘制入口。
pub(crate) fn draw_pin_border_chrome_scene_d2d(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
) {
    draw_pin_border_chrome_scene_ex_d2d(
        rt,
        palette,
        w,
        h,
        1.0,
        PinBorderStyle::SoftGlow,
        true,
        true,
        true,
        false,
        false,
        None,
    );
}

/// 1:1 复刻 `PinBorderChromeWindow` 4 种边框风格（`SoftGlow` / `VividGlow` / `ShadowOnly` / `None`）+ 穿透青色边 + 分组色。
/// 所有 96 DPI 几何与圆角均显式乘 `* ui_scale`，与贴图本体 `compute_pin_effective_corner_radius_px` 同心零漏角对齐。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_border_chrome_scene_ex_d2d(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    ui_scale: f32,
    style: PinBorderStyle,
    show_border: bool,
    show_shadow: bool,
    focused: bool,
    hovered: bool,
    click_through: bool,
    group_accent: Option<ColorF>,
) {
    let s = if ui_scale.is_finite() {
        ui_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let active = focused || hovered;

    // 1. 底层 360° 悬浮光学柔影（ShadowOnly / SoftGlow / VividGlow 均在 show_shadow==true 时呈现）
    if show_shadow && (style != PinBorderStyle::None || click_through) {
        let shadow_strength = match style {
            PinBorderStyle::ShadowOnly => {
                if palette.is_dark {
                    if active { 0.44 } else { 0.34 }
                } else if active {
                    0.28
                } else {
                    0.20
                }
            }
            _ => {
                if palette.is_dark {
                    if active { 0.34 } else { 0.24 }
                } else if active {
                    0.20
                } else {
                    0.14
                }
            }
        };
        for (inset, mul, stroke, rad) in [
            (0.8f32 * s, 0.28f32, 4.0f32 * s, 12.5f32 * s),
            (2.2f32 * s, 0.55f32, 3.0f32 * s, 11.0f32 * s),
            (3.8f32 * s, 0.85f32, 2.2f32 * s, 9.5f32 * s),
        ] {
            let col = ColorF::rgba(0.0, 0.0, 0.0, shadow_strength * mul);
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
                let rr = rounded_rect(rect_f(inset, inset, w - inset, h - inset), rad);
                unsafe {
                    rt.DrawRoundedRectangle(&rr, &br, stroke, None);
                }
            }
        }
    }

    // 2. ShadowOnly 严格 0px 彩色描边、0px 外发光；None 在非穿透态亦 0px 描边
    if !click_through && (!show_border || matches!(style, PinBorderStyle::ShadowOnly | PinBorderStyle::None))
    {
        return;
    }

    let base_col = if click_through {
        ColorF::from_hex(0x06B6D4, 1.0) // 穿透青色科技边
    } else if palette.is_high_contrast {
        palette.primary_text
    } else {
        group_accent.unwrap_or(palette.accent)
    };

    let rings: &[(f32, f32, f32, f32)] = if click_through {
        &[
            (1.5, 0.24, 3.2, 11.0),
            (3.2, 0.48, 2.2, 9.5),
            (5.0, 0.94, 2.0, 8.5),
        ]
    } else {
        match style {
            PinBorderStyle::VividGlow => {
                if active {
                    &[
                        (1.2, 0.28, 3.8, 11.5),
                        (2.8, 0.54, 2.6, 10.0),
                        (4.8, 0.96, 2.2, 8.5),
                    ]
                } else {
                    &[
                        (1.6, 0.20, 3.0, 11.0),
                        (3.2, 0.38, 2.0, 9.5),
                        (4.9, 0.76, 1.7, 8.5),
                    ]
                }
            }
            PinBorderStyle::SoftGlow => {
                if active {
                    &[
                        (1.8, 0.18, 2.8, 11.0),
                        (3.3, 0.36, 2.0, 9.5),
                        (4.9, 0.92, 1.8, 8.5),
                    ]
                } else {
                    // 静止态：1px 淡主题/分组微光细边
                    &[(4.9, 0.42, 1.15, 8.5)]
                }
            }
            PinBorderStyle::ShadowOnly | PinBorderStyle::None => &[],
        }
    };

    for &(inset_dip, alpha, stroke_dip, rad_dip) in rings {
        let inset = inset_dip * s;
        let stroke = stroke_dip * s;
        let rad = rad_dip * s;
        let col = ColorF::rgba(base_col.r, base_col.g, base_col.b, alpha);
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
            let rr = rounded_rect(rect_f(inset, inset, w - inset, h - inset), rad);
            unsafe {
                rt.DrawRoundedRectangle(&rr, &br, stroke, None);
            }
        }
    }
}

/// 同步外扩柔光聚焦边框窗 `Tools3000_PinBorderChromeWindow`（4 风格 + `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE`）。
pub fn sync_pin_border_chrome(inst: &mut PinHostInstance) -> Result<(), String> {
    let eff_style = t3k_capture_pin::PinAutoFitPolicy::resolve_effective_border_style(
        inst.border_chrome.style,
        inst.border_chrome.show_border,
        inst.border_chrome.force_border_override,
    );
    let has_any_chrome = inst.click_through
        || inst.border_chrome.show_shadow
        || (inst.border_chrome.show_border && eff_style != PinBorderStyle::None);
    if !inst.border_chrome.visible || !has_any_chrome || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_border_{}", inst.pin_id),
            inst.border_chrome.hwnd_raw,
        );
        return Ok(());
    }
    let ui_scale =
        compute_effective_ui_scale_for_point((inst.rect.left, inst.rect.top)).clamp(1.0, 3.0);
    let pad = (6.0 * ui_scale).round() as i32;
    let inner_r = compute_pin_effective_corner_radius_px(
        false,
        inst.border_chrome.show_border,
        inst.border_chrome.show_shadow,
        eff_style,
        inst.click_through,
        ui_scale,
        inst.rect.width().max(1),
        inst.rect.height().max(1),
    );
    let b_rect = RectI::new(
        inst.rect.left - pad,
        inst.rect.top - pad,
        inst.rect.right + pad,
        inst.rect.bottom + pad,
    );
    inst.border_chrome.rect = b_rect;
    let hwnd = ensure_layered_popup_window(
        &mut inst.border_chrome.hwnd_raw,
        CLASS_PIN_BORDER_CHROME,
        "Tools3000 Pin Border",
        Some(passive_layered_wnd_proc),
        IDC_ARROW,
        b_rect,
        true,
        true,
        true, // WDA_EXCLUDEFROMCAPTURE
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let group_accent = inst
        .group_id
        .parse::<i32>()
        .ok()
        .filter(|&g| g >= 1)
        .and_then(|g| {
            pin_registry()
                .try_lock()
                .ok()
                .map(|r| r.group_manager.group_accent_hex(g))
                .and_then(|hex| parse_hex_color(&hex))
                .or_else(|| {
                    parse_hex_color(GROUP_PALETTE_HEXES[((g - 1) as usize) % GROUP_PALETTE_HEXES.len()])
                })
        });
    let show_border = inst.border_chrome.show_border;
    let show_shadow = inst.border_chrome.show_shadow;
    let focused = inst.border_chrome.focused;
    let hovered = inst.border_chrome.hovered;
    let click_through = inst.click_through;
    let alpha = (inst.opacity.clamp(0.15, 1.0) * 248.0).round() as u8;
    let outer_rad_px = (inner_r + (pad as f32)).round() as i32;

    let res = present_layered_d2d_window(
        &format!("pin_border_{}", inst.pin_id),
        hwnd,
        b_rect,
        outer_rad_px.max(10),
        alpha,
        true,
        None,
        |_gfx, rt, palette, _| {
            let w = b_rect.width().max(1) as f32;
            let h = b_rect.height().max(1) as f32;
            draw_pin_border_chrome_scene_ex_d2d(
                rt,
                palette,
                w,
                h,
                ui_scale,
                eff_style,
                show_border,
                show_shadow,
                focused,
                hovered,
                click_through,
                group_accent,
            );
        },
    );
    if !cfg!(test) && inst.hwnd_raw != 0 {
        let owner = HWND(inst.hwnd_raw as *mut std::ffi::c_void);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(owner),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    res
}

// ── 三态纯矢量悬浮操作栏构建、精确命中（空隙吞噬）与绘制 ────────────────────────

pub(crate) fn build_floating_bar_items(
    inst: &PinHostInstance,
    scale: f32,
    rtl: bool,
) -> (Vec<FloatingBarItemLayout>, i32, i32) {
    let i18n = OverlayI18n::global();
    let mode = inst.resolve_floating_bar_mode();
    let pad_x = (6.0 * scale).round();
    let btn_sz = (24.0 * scale).round();
    let gap = (3.0 * scale).round();
    let sep_w = (9.0 * scale).round();
    let bar_h = (32.0 * scale).round();
    let btn_y = ((bar_h - btn_sz) * 0.5).max(2.0);

    let mut raw_items: Vec<(FloatingBarItemLayout, f32)> = Vec::new();
    let measure_pill = |txt: &str, min_dip: f32| -> f32 {
        let measured = measure_themed_text_width_global(
            txt,
            12.0 * scale,
            TextWeight::Medium,
            None,
            true,
            true,
        );
        (measured + 16.0 * scale).max(min_dip * scale).round()
    };

    let push_icon = |list: &mut Vec<(FloatingBarItemLayout, f32)>,
                     cmd: FloatingBarCmd,
                     icon: VectorIconId,
                     tooltip: String,
                     is_active: bool,
                     is_danger: bool| {
        list.push((
            FloatingBarItemLayout {
                cmd,
                icon: Some(icon),
                label: String::new(),
                tooltip,
                dot_color: None,
                is_active,
                is_danger,
                is_confirm: false,
                rect: RectF::default(),
            },
            btn_sz,
        ));
    };
    let push_div = |list: &mut Vec<(FloatingBarItemLayout, f32)>| {
        list.push((
            FloatingBarItemLayout {
                cmd: FloatingBarCmd::Divider,
                icon: None,
                label: String::new(),
                tooltip: String::new(),
                dot_color: None,
                is_active: false,
                is_danger: false,
                is_confirm: false,
                rect: RectF::default(),
            },
            sep_w,
        ));
    };
    let push_text = |list: &mut Vec<(FloatingBarItemLayout, f32)>,
                     cmd: FloatingBarCmd,
                     icon: Option<VectorIconId>,
                     label: String,
                     tooltip: String,
                     min_dip: f32,
                     is_active: bool,
                     is_confirm: bool,
                     is_danger: bool| {
        let icon_extra = if icon.is_some() { 16.0 * scale } else { 0.0 };
        let w = (measure_pill(&label, min_dip) + icon_extra).round();
        list.push((
            FloatingBarItemLayout {
                cmd,
                icon,
                label,
                tooltip,
                dot_color: None,
                is_active,
                is_danger,
                is_confirm,
                rect: RectF::default(),
            },
            w,
        ));
    };

    match mode {
        PinFloatingBarKind::HoverToolbar => {
            if let Ok(gid) = inst.group_id.parse::<usize>()
                && gid >= 1
            {
                let col = parse_hex_color(GROUP_PALETTE_HEXES[(gid - 1) % GROUP_PALETTE_HEXES.len()]);
                raw_items.push((
                    FloatingBarItemLayout {
                        cmd: FloatingBarCmd::GroupBadge,
                        icon: None,
                        label: format!("{gid}"),
                        tooltip: i18n.tr("贴图分组", "Pin Group"),
                        dot_color: col,
                        is_active: true,
                        is_danger: false,
                        is_confirm: false,
                        rect: RectF::default(),
                    },
                    (38.0 * scale).round(),
                ));
                push_div(&mut raw_items);
            }
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Note,
                VectorIconId::ActionNote,
                i18n.tr("贴图备注 (F2)", "Pin Note (F2)"),
                !inst.note_caption.caption.trim().is_empty(),
                false,
            );
            if inst.is_animated_gif() {
                let playing = inst.is_gif_playing();
                push_icon(
                    &mut raw_items,
                    FloatingBarCmd::GifPlayPause,
                    if playing {
                        VectorIconId::ActionRecordPause
                    } else {
                        VectorIconId::ActionRecordStart
                    },
                    if playing {
                        i18n.tr("暂停动图 (Space)", "Pause Animation (Space)")
                    } else {
                        i18n.tr("继续播放 (Space)", "Resume Animation (Space)")
                    },
                    playing,
                    false,
                );
            }
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Fold,
                VectorIconId::ActionFold,
                i18n.tr("折叠胶囊 (M)", "Fold Capsule (M)"),
                inst.collapsed,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Rotate,
                VectorIconId::ActionRotateCw,
                i18n.tr("旋转 90° (R / Shift+点击逆旋)", "Rotate 90° (R / Shift+Click CCW)"),
                inst.rotation_deg != 0,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Invert,
                VectorIconId::ActionInvert,
                i18n.tr("色彩反转 (I)", "Invert Colors (I)"),
                inst.inverted,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Annotate,
                VectorIconId::ActionAnnotator,
                i18n.tr("二次标注 (E)", "Annotate (E)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Ocr,
                if inst.is_text_card && !inst.pinned_source_text.is_empty() {
                    VectorIconId::ToolText
                } else {
                    VectorIconId::ActionExtractText
                },
                if inst.is_text_card && !inst.pinned_source_text.is_empty() {
                    i18n.tr("划选原文 (Ctrl+T)", "Select Text (Ctrl+T)")
                } else {
                    i18n.tr("提取文字 (Ctrl+T)", "Extract Text (Ctrl+T)")
                },
                inst.ocr_selection_mode,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Translate,
                VectorIconId::ActionTranslate,
                i18n.tr("原位翻译 (Ctrl+Shift+T)", "Translate In-Place (Ctrl+Shift+T)"),
                inst.translate_bar.visible,
                false,
            );
            if !inst.is_text_card {
                push_icon(
                    &mut raw_items,
                    FloatingBarCmd::TextReplace,
                    VectorIconId::TextReplaceEdit,
                    i18n.tr("原位改字", "In-Place Text Edit"),
                    inst.text_replace_mode,
                    false,
                );
            }
            push_div(&mut raw_items);
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Copy,
                VectorIconId::ActionCopy,
                if inst.is_text_card
                    && !inst.pinned_source_text.is_empty()
                    && inst.markup_elements.is_empty()
                    && !inst.translate_bar.showing_translation
                {
                    i18n.tr("复制原文 (Ctrl+C)", "Copy Text (Ctrl+C)")
                } else {
                    i18n.tr("复制贴图 (Ctrl+C)", "Copy Pin (Ctrl+C)")
                },
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Save,
                VectorIconId::ActionSave,
                i18n.tr("保存图片 (Ctrl+S)", "Save Image (Ctrl+S)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::DragOut,
                VectorIconId::ActionOpenLink,
                i18n.tr("拖出图片文件", "Drag Out Image File"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Lock,
                VectorIconId::ActionLock,
                i18n.tr("锁定位置与缩放", "Lock Position & Zoom"),
                inst.locked,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::ClickThrough,
                VectorIconId::ActionClickThrough,
                i18n.tr("鼠标穿透 (T / F4)", "Click-Through (T / F4)"),
                inst.click_through,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Close,
                VectorIconId::ActionClose,
                i18n.tr("关闭贴图 (Esc)", "Close Pin (Esc)"),
                false,
                true,
            );
        }
        PinFloatingBarKind::SelectedTextWorkshop => {
            push_text(
                &mut raw_items,
                FloatingBarCmd::WorkshopCopySelected,
                Some(VectorIconId::ActionCopy),
                i18n.tr("复制", "Copy"),
                i18n.tr("复制所选文字 (Ctrl+C)", "Copy Selected Text (Ctrl+C)"),
                44.0,
                false,
                true,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopSelectAll,
                VectorIconId::ActionExtractText,
                i18n.tr("全选贴图文字 (Ctrl+A)", "Select All Text (Ctrl+A)"),
                false,
                false,
            );
            push_div(&mut raw_items);
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopHighlight,
                VectorIconId::TextMarkupHighlight,
                i18n.tr("荧光笔高亮 (H)", "Highlight (H)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopWavy,
                VectorIconId::TextMarkupWavy,
                i18n.tr("波浪下划线 (W)", "Wavy Underline (W)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopUnderline,
                VectorIconId::TextMarkupUnderline,
                i18n.tr("直线下划线 (U)", "Straight Underline (U)"),
                false,
                false,
            );
            push_div(&mut raw_items);
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopTextReplace,
                VectorIconId::TextReplaceEdit,
                i18n.tr("原位改字", "In-Place Text Edit"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopTranslate,
                VectorIconId::ActionTranslate,
                i18n.tr("翻译所选文字", "Translate Selection"),
                false,
                false,
            );
            if !inst.undo_stack.is_empty() {
                push_icon(
                    &mut raw_items,
                    FloatingBarCmd::WorkshopUndo,
                    VectorIconId::ActionUndo,
                    i18n.tr("撤销批注 (Ctrl+Z)", "Undo Markup (Ctrl+Z)"),
                    false,
                    false,
                );
            }
            push_icon(
                &mut raw_items,
                FloatingBarCmd::WorkshopExit,
                VectorIconId::ActionClose,
                i18n.tr("退出选字模式 (Esc)", "Exit Text Mode (Esc)"),
                false,
                true,
            );
        }
        PinFloatingBarKind::TextReplaceControls => {
            push_text(
                &mut raw_items,
                FloatingBarCmd::TrFontDec,
                None,
                "A-".to_string(),
                i18n.tr("减小字号", "Decrease Font Size"),
                28.0,
                false,
                false,
                false,
            );
            let delta_i = inst.text_replace_font_delta.round() as i32;
            let sz_lbl = if delta_i == 0 {
                i18n.tr("自动", "Auto")
            } else if delta_i > 0 {
                format!("+{delta_i}")
            } else {
                format!("{delta_i}")
            };
            push_text(
                &mut raw_items,
                FloatingBarCmd::StaticLabel,
                None,
                sz_lbl,
                String::new(),
                36.0,
                false,
                false,
                false,
            );
            push_text(
                &mut raw_items,
                FloatingBarCmd::TrFontInc,
                None,
                "A+".to_string(),
                i18n.tr("增大字号", "Increase Font Size"),
                28.0,
                false,
                false,
                false,
            );
            push_div(&mut raw_items);
            let w_lbl = match inst.text_replace_font_weight {
                w if w >= 700 => i18n.tr("粗体", "Bold"),
                w if w >= 600 => i18n.tr("中粗", "Semi"),
                w if w >= 500 => i18n.tr("中等", "Med"),
                _ => i18n.tr("常规", "Reg"),
            };
            push_text(
                &mut raw_items,
                FloatingBarCmd::TrWeight,
                None,
                w_lbl,
                i18n.tr("切换字重", "Cycle Font Weight"),
                42.0,
                false,
                false,
                false,
            );
            let bg_lbl = match inst.text_replace_bg_mode {
                TextReplaceBgMode::Auto => i18n.tr("自动底", "Auto BG"),
                TextReplaceBgMode::CleanPlane => i18n.tr("纯色底", "Solid BG"),
                TextReplaceBgMode::AiInpaint => i18n.tr("无痕底", "Inpaint"),
            };
            push_text(
                &mut raw_items,
                FloatingBarCmd::TrBgMode,
                None,
                bg_lbl,
                i18n.tr("切换擦底模式", "Cycle Background Mode"),
                52.0,
                false,
                false,
                false,
            );
            push_div(&mut raw_items);
            push_text(
                &mut raw_items,
                FloatingBarCmd::TrApply,
                Some(VectorIconId::ActionCheck),
                i18n.tr("完成", "Done"),
                i18n.tr("应用原位改字 (Enter)", "Apply Text Replace (Enter)"),
                44.0,
                false,
                true,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::TrCancel,
                VectorIconId::ActionClose,
                i18n.tr("取消改字 (Esc)", "Cancel Text Replace (Esc)"),
                false,
                true,
            );
        }
        PinFloatingBarKind::InlineAnnotationToolbar => {
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Annotate,
                VectorIconId::ActionAnnotator,
                i18n.tr("二次标注 (E)", "Annotate (E)"),
                true,
                false,
            );
            push_div(&mut raw_items);
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Copy,
                VectorIconId::ActionCopy,
                i18n.tr("复制贴图 (Ctrl+C)", "Copy Pin (Ctrl+C)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Save,
                VectorIconId::ActionSave,
                i18n.tr("保存图片 (Ctrl+S)", "Save Image (Ctrl+S)"),
                false,
                false,
            );
            push_icon(
                &mut raw_items,
                FloatingBarCmd::Close,
                VectorIconId::ActionClose,
                i18n.tr("关闭贴图 (Esc)", "Close Pin (Esc)"),
                false,
                true,
            );
        }
    }

    let mut x = pad_x;
    let mut items = Vec::with_capacity(raw_items.len());
    for (mut it, w) in raw_items {
        it.rect = RectF::new(x, btn_y, x + w, btn_y + btn_sz);
        x += w + gap;
        items.push(it);
    }
    let total_w = ((x - gap + pad_x).max(64.0)).round() as i32;
    if rtl {
        let fw = total_w as f32;
        for it in &mut items {
            it.rect = RectF::new(fw - it.rect.right, it.rect.top, fw - it.rect.left, it.rect.bottom);
        }
    }
    (items, total_w, bar_h.round() as i32)
}

/// 严格纯几何按钮命中测试：仅命中实际可点击按钮矩形内部返回 `Some(idx)`，
/// 点击分隔线、静态标签、按钮间空隙或 Tooltip 气泡一律返回 `None`（彻底杜绝 `.unwrap_or(0)` 误触发复制！）。
pub(crate) fn hit_test_floating_bar_items(
    items: &[FloatingBarItemLayout],
    bar_local_top: f32,
    client_x: f32,
    client_y: f32,
) -> Option<usize> {
    items.iter().position(|it| {
        it.is_clickable()
            && client_x >= it.rect.left
            && client_x <= it.rect.right
            && client_y >= (it.rect.top + bar_local_top)
            && client_y <= (it.rect.bottom + bar_local_top)
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_floating_bar_tooltip(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    material: t3k_graphics::SurfaceMaterial,
    transparency_enabled: bool,
    bw: f32,
    bh: f32,
    bar_local_top: f32,
    ui_scale: f32,
    tooltip_h: i32,
    tip_at_top: bool,
    btn_rc: RectF,
    tip: &str,
) {
    if tip.is_empty() || tooltip_h <= 0 {
        return;
    }
    let metrics = measure_glass_tooltip(gfx, tip, ui_scale, true);
    let tip_w = metrics.total_w.min((bw - 4.0).max(48.0 * ui_scale));
    let tip_h = (tooltip_h as f32).max(metrics.total_h);
    let btn_cx = (btn_rc.left + btn_rc.right) * 0.5;
    let tip_x = (btn_cx - tip_w * 0.5).clamp(2.0, (bw - tip_w - 2.0).max(2.0));
    let tip_y = if tip_at_top {
        (bar_local_top - tip_h - (5.0 * ui_scale).round()).max(1.0)
    } else {
        bar_local_top + bh + (5.0 * ui_scale).round()
    };
    let tip_rc = RectF::new(tip_x, tip_y, tip_x + tip_w, tip_y + tip_h);
    draw_glass_tooltip_bubble(
        gfx,
        rt,
        tip_rc,
        tip,
        ui_scale,
        palette,
        style,
        material,
        transparency_enabled,
        None,
        true,
    );
}

/// 同步贴图三态纯矢量悬浮操作条 `Tools3000_PinFloatingBarWindow`。
pub fn sync_pin_floating_bar(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.floating_bar.visible || inst.note_popup.open || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_bar_{}", inst.pin_id),
            inst.floating_bar.hwnd_raw,
        );
        return Ok(());
    }

    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.top,
    ))
    .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    inst.floating_bar.mode = inst.resolve_floating_bar_mode();
    let (items, bar_w, bar_h) = build_floating_bar_items(inst, ui_scale, rtl);

    let work = query_work_area_for_rect(inst.rect);
    let dock = compute_floating_bar_dock_rect(inst.rect, bar_w, bar_h, ui_scale, work, true);
    let bar_rect = dock.bar_rect;
    inst.floating_bar.anchor_rect = bar_rect;

    let hover_idx = inst
        .floating_bar
        .hover_index
        .filter(|&i| items.get(i).is_some_and(|it| !it.tooltip.is_empty()));

    // 1:1 对齐 main:PinFloatingBarWindow.cpp：
    // 独立按真实 DirectWrite 测量 Tooltip 屏幕矩形（朝远离贴图方向展开、不按工具栏宽度截断、不溢出工作区），
    // 再合并主面板与 Tooltip 包围盒并预留柔和阴影边距，确保弹出 Tooltip 时主面板像素坐标 100% 纹丝不动！
    let tip_scr_rect = hover_idx.and_then(|hi| {
        let item = items.get(hi)?;
        if item.tooltip.is_empty() {
            return None;
        }
        let metrics = measure_glass_tooltip_global(&item.tooltip, ui_scale, true);
        let tip_gap = (6.0 * ui_scale).round() as i32;
        let edge_pad = (4.0 * ui_scale).round() as i32;
        let wa_l = work.left + edge_pad;
        let wa_r = (work.right - edge_pad).max(wa_l + 64);
        let wa_t = work.top + edge_pad;
        let wa_b = (work.bottom - edge_pad).max(wa_t + 32);

        let max_w = (wa_r - wa_l).max(64);
        let tip_w = (metrics.total_w.ceil() as i32).min(max_w);
        let tip_h = metrics.total_h.ceil() as i32;

        let anchor_cx = bar_rect.left + ((item.rect.left + item.rect.right) * 0.5).round() as i32;
        let tip_l = (anchor_cx - tip_w / 2).clamp(wa_l, (wa_r - tip_w).max(wa_l));

        let prefer_above = bar_rect.bottom <= inst.rect.top;
        let mut tip_t = if prefer_above {
            bar_rect.top - tip_gap - tip_h
        } else {
            bar_rect.bottom + tip_gap
        };
        if prefer_above && tip_t < wa_t {
            tip_t = bar_rect.bottom + tip_gap;
        } else if !prefer_above && tip_t + tip_h > wa_b && bar_rect.top - tip_gap - tip_h >= wa_t {
            tip_t = bar_rect.top - tip_gap - tip_h;
        }
        tip_t = tip_t.clamp(wa_t, (wa_b - tip_h).max(wa_t));
        Some(RectI::from_xywh(tip_l, tip_t, tip_w, tip_h))
    });

    let shadow_pad = if tip_scr_rect.is_some() {
        (10.0 * ui_scale).ceil() as i32
    } else {
        0
    };
    let win_rect = if let Some(tr) = tip_scr_rect {
        let u_l = bar_rect.left.min(tr.left) - shadow_pad;
        let u_t = bar_rect.top.min(tr.top) - shadow_pad;
        let u_r = bar_rect.right.max(tr.right) + shadow_pad;
        let u_b = bar_rect.bottom.max(tr.bottom) + shadow_pad;
        RectI::new(u_l, u_t, u_r, u_b)
    } else {
        bar_rect
    };
    inst.floating_bar.win_rect = win_rect;

    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut inst.floating_bar.hwnd_raw,
        CLASS_PIN_FLOATING_BAR,
        "Tools3000 Pin Floating Bar",
        Some(pin_floating_bar_wnd_proc),
        IDC_ARROW,
        win_rect,
        false,
        true,
        hide_assist,
        inst.pin_id as isize,
    )?;
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(bar_rect, &snap);
    let bar_local_left = (bar_rect.left - win_rect.left) as f32;
    let bar_local_top = (bar_rect.top - win_rect.top) as f32;
    let tip_local_rect = tip_scr_rect.map(|tr| {
        RectF::new(
            (tr.left - win_rect.left) as f32,
            (tr.top - win_rect.top) as f32,
            (tr.right - win_rect.left) as f32,
            (tr.bottom - win_rect.top) as f32,
        )
    });
    let material = crate::theme_sync::to_graphics_material(snap.surface_material);
    let transparency_enabled = snap.capabilities.transparency_enabled;

    let res = crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        &format!("pin_bar_{}", inst.pin_id),
        hwnd,
        win_rect,
        10,
        250,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            let bw = bar_w as f32;
            let bh = bar_h as f32;
            if tip_local_rect.is_none() && bar_local_left <= 0.5 && bar_local_top <= 0.5 {
                draw_themed_card_with_backdrop_d2d(
                    rt,
                    bw,
                    bh,
                    10.0 * ui_scale,
                    palette,
                    style,
                    bg_ctx,
                );
            } else {
                let card_rect = RectF::new(
                    bar_local_left,
                    bar_local_top,
                    bar_local_left + bw,
                    bar_local_top + bh,
                );
                t3k_graphics::draw_glass_panel(
                    rt,
                    card_rect,
                    10.0 * ui_scale,
                    &t3k_graphics::GlassPanelStyle {
                        overlay_style: style,
                        material,
                        is_dark: palette.is_dark,
                        shadow_scale: ui_scale,
                        fast_interactive_mode: false,
                    },
                    palette,
                    bg_ctx,
                    transparency_enabled,
                );
            }

            for (idx, it) in items.iter().enumerate() {
                if matches!(it.cmd, FloatingBarCmd::Divider) {
                    let sx = bar_local_left + (it.rect.left + it.rect.right) * 0.5;
                    draw_separator(
                        rt,
                        sx,
                        bar_local_top + 8.0 * ui_scale,
                        bar_local_top + bh - 8.0 * ui_scale,
                        0.9,
                        palette.is_dark,
                    );
                    continue;
                }
                let shifted = RectF::new(
                    it.rect.left + bar_local_left,
                    it.rect.top + bar_local_top,
                    it.rect.right + bar_local_left,
                    it.rect.bottom + bar_local_top,
                );
                let is_hov = hover_idx == Some(idx);
                if it.is_clickable() {
                    draw_button_pill(
                        rt,
                        shifted,
                        7.5 * ui_scale,
                        &ButtonPillState {
                            is_hovered: is_hov,
                            is_active: it.is_active,
                            is_danger: it.is_danger,
                            is_confirm: it.is_confirm,
                            alpha: 1.0,
                        },
                        palette,
                    );
                }
                let fg = if it.is_confirm {
                    palette.on_accent
                } else if it.is_danger && is_hov {
                    ColorF::rgb_u8(244, 63, 94, 1.0)
                } else if it.is_active {
                    palette.accent
                } else if !it.is_clickable() {
                    palette.secondary_text
                } else {
                    palette.primary_text
                };

                if let Some(dot) = it.dot_color {
                    let cx = shifted.left + 10.0 * ui_scale;
                    let cy = (shifted.top + shifted.bottom) * 0.5;
                    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot), None) } {
                        let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: windows_numerics::Vector2 { x: cx, y: cy },
                            radiusX: 4.5 * ui_scale,
                            radiusY: 4.5 * ui_scale,
                        };
                        unsafe {
                            rt.FillEllipse(&ell, &br);
                        }
                    }
                    let txt_rc = RectF::new(
                        shifted.left + 16.0 * ui_scale,
                        shifted.top,
                        shifted.right - 4.0 * ui_scale,
                        shifted.bottom,
                    );
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &it.label,
                        txt_rc,
                        fg,
                        12.0 * ui_scale,
                        TextWeight::SemiBold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                } else if let Some(icon) = it.icon
                    && it.label.is_empty()
                {
                    render_vector_icon_d2d(gfx, rt, icon, shifted, fg, Some(1.65 * ui_scale));
                } else if let Some(icon) = it.icon {
                    let isz = 15.0 * ui_scale;
                    let icon_rc = RectF::new(
                        shifted.left + 6.0 * ui_scale,
                        (shifted.top + shifted.bottom - isz) * 0.5,
                        shifted.left + 6.0 * ui_scale + isz,
                        (shifted.top + shifted.bottom + isz) * 0.5,
                    );
                    render_vector_icon_d2d(gfx, rt, icon, icon_rc, fg, Some(1.6 * ui_scale));
                    let lbl_rc = RectF::new(
                        icon_rc.right + 2.0 * ui_scale,
                        shifted.top,
                        shifted.right - 4.0 * ui_scale,
                        shifted.bottom,
                    );
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &it.label,
                        lbl_rc,
                        fg,
                        12.0 * ui_scale,
                        TextWeight::Medium,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                } else {
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &it.label,
                        shifted,
                        fg,
                        12.0 * ui_scale,
                        TextWeight::Medium,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                }
            }

            if let (Some(hi), Some(tip_rc)) = (hover_idx, tip_local_rect)
                && let Some(item) = items.get(hi)
            {
                draw_glass_tooltip_bubble(
                    gfx,
                    rt,
                    tip_rc,
                    &item.tooltip,
                    ui_scale,
                    palette,
                    style,
                    material,
                    transparency_enabled,
                    None,
                    true,
                );
            }
        },
    );

    // 若贴图翻译条已展开且与常规悬浮工具栏屏幕矩形相交，立即重新避让翻译条，彻底消除两栏重叠重影
    if inst.translate_bar.visible
        && !inst.collapsed
        && !inst.all_hidden
        && inst.translate_bar.rect.width() > 0
        && inst.translate_bar.rect.height() > 0
        && (bar_rect.intersects(inst.translate_bar.rect)
            || win_rect.intersects(inst.translate_bar.rect))
    {
        let _ = super::translate_bar::sync_pin_translate_bar_window_ex(inst, false);
    }

    res
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_fold_peek_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    card_w: f32,
    card_h: f32,
    pad: f32,
    draw_w: f32,
    draw_h: f32,
    ui_scale: f32,
    img: &t3k_graphics::ImageBuf,
    note: &str,
) {
    draw_themed_card_with_backdrop_d2d(
        rt,
        card_w,
        card_h,
        10.0 * ui_scale,
        palette,
        style,
        bg_ctx,
    );
    draw_image_buf_high_quality_d2d(
        rt,
        img,
        RectF::new(pad, pad, pad + draw_w, pad + draw_h),
        1.0,
    );
    if !note.trim().is_empty() {
        let badge_h = 20.0 * ui_scale;
        let badge_rc = RectF::new(
            pad + 4.0 * ui_scale,
            pad + draw_h - badge_h - 4.0 * ui_scale,
            pad + draw_w - 4.0 * ui_scale,
            pad + draw_h - 4.0 * ui_scale,
        );
        if let Ok(br) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
        {
            let rr = rounded_rect(
                rect_f(badge_rc.left, badge_rc.top, badge_rc.right, badge_rc.bottom),
                5.0 * ui_scale,
            );
            unsafe {
                rt.FillRoundedRectangle(&rr, &br);
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            note,
            badge_rc,
            palette.primary_text,
            12.0 * ui_scale,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

/// 同步贴图折叠悬停高清局部偷窥窗 `Tools3000_PinFoldPeekWindow`。
pub fn sync_pin_fold_peek_window(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.collapsed || !inst.fold_peek.visible || inst.all_hidden {
        hide_native_window(
            &format!("pin_fold_{}", inst.pin_id),
            inst.fold_peek.hwnd_raw,
        );
        return Ok(());
    }
    let work = query_work_area_for_rect(inst.rect);
    let ui_scale =
        compute_effective_ui_scale_for_point((inst.rect.left, inst.rect.top)).clamp(1.0, 2.5);
    let img = inst.active_render_image();
    let placement = compute_fold_peek_placement(
        inst.rect,
        work,
        img.width().max(1) as i32,
        img.height().max(1) as i32,
        ui_scale,
    );
    let rect = placement.card_rect;
    inst.fold_peek.peek_rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.fold_peek.hwnd_raw,
        CLASS_PIN_FOLD_PEEK,
        "Tools3000 Pin Fold Peek",
        Some(passive_layered_wnd_proc),
        IDC_ARROW,
        rect,
        true,
        true,
        true,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let pad = placement.frame_pad_px as f32;
    let draw_w = placement.image_draw_w as f32;
    let draw_h = placement.image_draw_h as f32;
    let card_w = rect.width().max(1) as f32;
    let card_h = rect.height().max(1) as f32;
    let note = inst.note_caption.caption.clone();

    present_layered_glass_d2d_window(
        &format!("pin_fold_{}", inst.pin_id),
        hwnd,
        rect,
        10,
        250,
        true,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_fold_peek_scene_d2d(
                gfx, rt, palette, style, bg_ctx, card_w, card_h, pad, draw_w, draw_h, ui_scale,
                &img, &note,
            );
        },
    )
}

fn dispatch_floating_bar_cmd(pin_id: u64, cmd: FloatingBarCmd, shift_held: bool, anchor: (i32, i32)) {
    match cmd {
        FloatingBarCmd::Divider | FloatingBarCmd::StaticLabel => {}
        FloatingBarCmd::GroupBadge => {
            super::context_menu::open_pin_standalone_submenu(
                pin_id,
                crate::capture::pin_windows::PinSubmenuKind::Group,
                anchor.0,
                anchor.1,
            );
        }
        FloatingBarCmd::Note => handle_pin_f2_shortcut(pin_id),
        FloatingBarCmd::GifPlayPause => {
            let _ = toggle_pin_gif_playback(pin_id);
        }
        FloatingBarCmd::Fold => toggle_pin_fold(pin_id),
        FloatingBarCmd::Rotate => {
            if shift_held {
                rotate_pin_ccw(pin_id);
            } else {
                rotate_pin_cw(pin_id);
            }
        }
        FloatingBarCmd::Invert => toggle_pin_invert(pin_id),
        FloatingBarCmd::Annotate => handle_pin_edit_shortcut(pin_id),
        FloatingBarCmd::Ocr => toggle_pin_ocr_mode(pin_id),
        FloatingBarCmd::Translate => toggle_pin_translate_bar(pin_id),
        FloatingBarCmd::TextReplace => start_pin_text_replace(pin_id),
        FloatingBarCmd::Copy => {
            let _ = copy_pin_ocr_or_image(pin_id);
        }
        FloatingBarCmd::Save => save_pin_image_with_dialog(pin_id),
        FloatingBarCmd::DragOut => {
            let i18n = OverlayI18n::global();
            crate::capture::pin_windows::show_pin_toast(&i18n.tr(
                "按住并拖动此手柄（或右键/Ctrl+拖动画布）可将图片拖入微信/文件夹",
                "Hold and drag this handle (or Right/Ctrl+drag pin) to drop image into apps/folders",
            ));
        }
        FloatingBarCmd::Lock => toggle_pin_lock(pin_id),
        FloatingBarCmd::ClickThrough => toggle_pin_click_through(pin_id),
        FloatingBarCmd::Close => {
            let _ = close_pin_window(pin_id);
        }
        // OCR 选字工坊栏
        FloatingBarCmd::WorkshopCopySelected => {
            let _ = copy_pin_ocr_or_image(pin_id);
        }
        FloatingBarCmd::WorkshopSelectAll => select_all_pin_ocr_text(pin_id),
        FloatingBarCmd::WorkshopHighlight => annotate_pin_selected_text(pin_id, "highlight"),
        FloatingBarCmd::WorkshopWavy => annotate_pin_selected_text(pin_id, "wavy"),
        FloatingBarCmd::WorkshopUnderline => annotate_pin_selected_text(pin_id, "underline"),
        FloatingBarCmd::WorkshopTextReplace => start_pin_text_replace(pin_id),
        FloatingBarCmd::WorkshopTranslate => start_pin_inplace_translate(pin_id, None),
        FloatingBarCmd::WorkshopUndo => undo_pin_markup(pin_id),
        FloatingBarCmd::WorkshopExit => toggle_pin_ocr_mode(pin_id),
        // 原位改字精调栏
        FloatingBarCmd::TrFontDec => adjust_pin_text_replace_font_delta(pin_id, -1.0),
        FloatingBarCmd::TrFontInc => adjust_pin_text_replace_font_delta(pin_id, 1.0),
        FloatingBarCmd::TrWeight => cycle_pin_text_replace_weight(pin_id),
        FloatingBarCmd::TrBgMode => cycle_pin_text_replace_bg_mode(pin_id),
        FloatingBarCmd::TrApply => {
            let _ = commit_active_pin_text_replace(pin_id, None);
        }
        FloatingBarCmd::TrCancel => cancel_pin_text_replace(pin_id),
    }
}

unsafe extern "system" fn pin_floating_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_SETCURSOR => {
            let mut cur_id = IDC_ARROW;
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let mut wr = RECT::default();
                if unsafe { GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() } {
                    let x = (pt.x - wr.left) as f32;
                    let y = (pt.y - wr.top) as f32;
                    let ui_scale =
                        compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                    let rtl = OverlayI18n::global().is_rtl();
                    if let Ok(reg) = pin_registry().try_lock()
                        && let Some(inst) = reg.instances.get(&pin_id)
                    {
                        let bar_local_left =
                            (inst.floating_bar.anchor_rect.left - inst.floating_bar.win_rect.left)
                                as f32;
                        let bar_local_top =
                            (inst.floating_bar.anchor_rect.top - inst.floating_bar.win_rect.top)
                                as f32;
                        let (items, _, _) = build_floating_bar_items(inst, ui_scale, rtl);
                        if hit_test_floating_bar_items(
                            &items,
                            bar_local_top,
                            x - bar_local_left,
                            y,
                        )
                        .is_some()
                        {
                            cur_id = IDC_HAND;
                        }
                    }
                }
            }
            if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                // 按住 DragOut 手柄拖动超阈值 -> 立即在按下态启动原生 OLE 文件拖出！
                let start_handle_drag = floating_pressed_map().lock().ok().and_then(|mut pm| {
                    let info = pm.get_mut(&(hwnd.0 as isize))?.as_mut()?;
                    if info.cmd == FloatingBarCmd::DragOut
                        && !info.drag_out_started
                        && has_exceeded_right_drag_out_threshold(
                            info.down_screen,
                            PointI::new(pt.x, pt.y),
                            ui_scale,
                        )
                    {
                        info.drag_out_started = true;
                        Some(pin_id)
                    } else {
                        None
                    }
                });
                if let Some(pid) = start_handle_drag {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let _ = start_pin_ole_file_drag(pid, false);
                    return LRESULT(0);
                }

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    inst.floating_bar.hover_outside_since_ms = 0;
                    let bar_local_left =
                        (inst.floating_bar.anchor_rect.left - inst.floating_bar.win_rect.left)
                            as f32;
                    let bar_local_top =
                        (inst.floating_bar.anchor_rect.top - inst.floating_bar.win_rect.top) as f32;
                    let (items, _, _) = build_floating_bar_items(inst, ui_scale, rtl);
                    let hit =
                        hit_test_floating_bar_items(&items, bar_local_top, x - bar_local_left, y);
                    if inst.floating_bar.hover_index != hit {
                        inst.floating_bar.hover_index = hit;
                        let _ = sync_pin_floating_bar(inst);
                    }
                    arm_pin_hover_bridge_timer(inst.hwnd_raw);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    if inst.floating_bar.hover_index.is_some() {
                        inst.floating_bar.hover_index = None;
                        let _ = sync_pin_floating_bar(inst);
                    }
                    arm_pin_hover_bridge_timer(inst.hwnd_raw);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();
                let hit_info = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let bar_local_left =
                            (inst.floating_bar.anchor_rect.left - inst.floating_bar.win_rect.left)
                                as f32;
                        let bar_local_top =
                            (inst.floating_bar.anchor_rect.top - inst.floating_bar.win_rect.top)
                                as f32;
                        let (items, _, _) = build_floating_bar_items(inst, ui_scale, rtl);
                        let idx = hit_test_floating_bar_items(
                            &items,
                            bar_local_top,
                            x - bar_local_left,
                            y,
                        )?;
                        let cmd = items.get(idx)?.cmd;
                        Some(FloatingBarPressInfo {
                            idx,
                            cmd,
                            down_screen: PointI::new(pt.x, pt.y),
                            drag_out_started: false,
                        })
                    })
                };
                if let Ok(mut pm) = floating_pressed_map().lock() {
                    pm.insert(hwnd.0 as isize, hit_info);
                }
                if hit_info.is_some() {
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // 先取出按压态再调 ReleaseCapture()，避免同步 WM_CAPTURECHANGED 抢先清空 pressed 导致按钮失灵
            let pressed = floating_pressed_map()
                .lock()
                .ok()
                .and_then(|mut pm| pm.remove(&(hwnd.0 as isize)).flatten());
            unsafe {
                let _ = ReleaseCapture();
            }
            if let (Some(pin_id), Some(pressed_info)) = (lookup_pin_id_by_hwnd(hwnd), pressed) {
                if pressed_info.drag_out_started {
                    return LRESULT(0);
                }
                let pressed_idx = pressed_info.idx;
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                let matched = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let bar_local_left =
                            (inst.floating_bar.anchor_rect.left - inst.floating_bar.win_rect.left)
                                as f32;
                        let bar_local_top =
                            (inst.floating_bar.anchor_rect.top - inst.floating_bar.win_rect.top)
                                as f32;
                        let (items, _, _) = build_floating_bar_items(inst, ui_scale, rtl);
                        let hit = hit_test_floating_bar_items(
                            &items,
                            bar_local_top,
                            x - bar_local_left,
                            y,
                        )?;
                        if hit == pressed_idx {
                            let it = items.get(hit)?;
                            let anchor_x = inst.floating_bar.anchor_rect.left
                                + ((it.rect.left + it.rect.right) * 0.5).round() as i32;
                            let anchor_y = inst.floating_bar.anchor_rect.bottom;
                            Some((it.cmd, (anchor_x, anchor_y)))
                        } else {
                            None
                        }
                    })
                };
                // 未命中任何有效按钮（点在空隙或 Tooltip 上）直接吞噬，绝不误触发复制！
                if let Some((cmd, anchor)) = matched {
                    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                    dispatch_floating_bar_cmd(pin_id, cmd, shift, anchor);
                }
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            if let Ok(mut pm) = floating_pressed_map().lock() {
                pm.remove(&(hwnd.0 as isize));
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
            if let Ok(mut pm) = floating_pressed_map().lock() {
                pm.remove(&(hwnd.0 as isize));
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(crate) unsafe extern "system" fn passive_layered_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_MOUSEMOVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get(&pin_id)
                    && inst.fold_peek.hwnd_raw == hwnd.0 as usize
                {
                    drop(reg);
                    update_pin_fold_peek_hover(pin_id, true);
                }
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
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[allow(dead_code)]
pub(crate) fn clear_fold_peek_hwnd_raw(hwnd: HWND) {
    let _ = hwnd.0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::build_pin_host_instance;
    use t3k_graphics::{ImageBuf, PixelFormat};

    #[test]
    fn floating_bar_gap_and_tooltip_clicks_return_none_never_copy() {
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let inst = build_pin_host_instance(
            1,
            RectI::from_xywh(200, 200, 240, 160),
            96,
            1.0,
            1.0,
            false,
            false,
            false,
            String::new(),
            String::new(),
            String::new(),
            img,
            OverlayThemeHub::global().current_floating_style(),
        );
        let (items, bar_w, _bar_h) = build_floating_bar_items(&inst, 1.0, false);
        let bar_local_top = 28.0f32; // 上方有 Tooltip 区

        // 1) 点在 Tooltip 区域（y=10 < bar_local_top）必须返回 None
        assert_eq!(hit_test_floating_bar_items(&items, bar_local_top, 40.0, 10.0), None);
        // 2) 点在最左侧边距空隙（x=2）必须返回 None
        assert_eq!(hit_test_floating_bar_items(&items, bar_local_top, 2.0, bar_local_top + 16.0), None);
        // 3) 点在两个按钮之间的空隙或分隔线上必须返回 None
        let div = items.iter().find(|it| matches!(it.cmd, FloatingBarCmd::Divider)).unwrap();
        let div_cx = (div.rect.left + div.rect.right) * 0.5;
        assert_eq!(
            hit_test_floating_bar_items(&items, bar_local_top, div_cx, bar_local_top + 16.0),
            None
        );
        // 4) 点在最右侧空白必须返回 None
        assert_eq!(
            hit_test_floating_bar_items(&items, bar_local_top, bar_w as f32 - 1.0, bar_local_top + 16.0),
            None
        );
        // 5) 精确落在第 0 个有效按钮内部必须命中 Some(0)
        let b0 = &items[0];
        let b0_cx = (b0.rect.left + b0.rect.right) * 0.5;
        let b0_cy = (b0.rect.top + b0.rect.bottom) * 0.5 + bar_local_top;
        assert_eq!(hit_test_floating_bar_items(&items, bar_local_top, b0_cx, b0_cy), Some(0));
    }

    #[test]
    fn floating_bar_switches_across_three_states() {
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let mut inst = build_pin_host_instance(
            2,
            RectI::from_xywh(100, 100, 200, 120),
            96,
            1.0,
            1.0,
            false,
            false,
            false,
            String::new(),
            String::new(),
            String::new(),
            img,
            OverlayThemeHub::global().current_floating_style(),
        );
        // 态 1：常规工具栏
        assert_eq!(inst.resolve_floating_bar_mode(), PinFloatingBarKind::HoverToolbar);
        let (items1, _, _) = build_floating_bar_items(&inst, 1.0, false);
        assert!(items1.iter().any(|i| i.cmd == FloatingBarCmd::Copy));
        assert!(items1.iter().any(|i| i.cmd == FloatingBarCmd::Close));

        // 态 2：OCR 选字工坊栏
        inst.ocr_selection_mode = true;
        assert_eq!(inst.resolve_floating_bar_mode(), PinFloatingBarKind::SelectedTextWorkshop);
        let (items2, _, _) = build_floating_bar_items(&inst, 1.0, false);
        assert!(items2.iter().any(|i| i.cmd == FloatingBarCmd::WorkshopHighlight));
        assert!(items2.iter().any(|i| i.cmd == FloatingBarCmd::WorkshopWavy));
        assert!(items2.iter().any(|i| i.cmd == FloatingBarCmd::WorkshopUnderline));

        // 态 3：原位改字精调栏
        inst.text_replace_mode = true;
        assert_eq!(inst.resolve_floating_bar_mode(), PinFloatingBarKind::TextReplaceControls);
        let (items3, _, _) = build_floating_bar_items(&inst, 1.0, false);
        assert!(items3.iter().any(|i| i.cmd == FloatingBarCmd::TrFontDec));
        assert!(items3.iter().any(|i| i.cmd == FloatingBarCmd::TrFontInc));
        assert!(items3.iter().any(|i| i.cmd == FloatingBarCmd::TrBgMode));
        assert!(items3.iter().any(|i| i.cmd == FloatingBarCmd::TrApply));
    }
}
