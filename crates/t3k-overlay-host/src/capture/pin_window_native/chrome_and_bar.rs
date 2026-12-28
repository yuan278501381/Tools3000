//! 贴图聚焦边框、纯矢量悬浮工具条与折叠悬停偷窥窗 (`pin_window_native/chrome_and_bar.rs`)。
//!
//! 涵盖：
//! - `Tools3000_PinBorderChromeWindow`：外扩柔光边框 + 主题色/高对比度描边 + `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`；
//! - `Tools3000_PinFloatingBarWindow`：`FloatingGlassBar` + 100% 纯矢量 `VectorIconId` 按钮组 + 16 语种 Tooltip + RTL 镜像；
//! - `Tools3000_PinFoldPeekWindow`：悬停折叠胶囊 >120ms 在工作区安全位置弹出的高清局部偷窥预览窗（`WS_EX_NOACTIVATE`）。

use t3k_capture_pin::compute_fold_peek_placement;
use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, LoadCursorW,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetWindowPos, ShowWindow, WM_CLOSE,
    WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETCURSOR,
};

use super::{
    CLASS_PIN_BORDER_CHROME, CLASS_PIN_FLOATING_BAR, CLASS_PIN_FOLD_PEEK,
    draw_image_buf_high_quality_d2d, lookup_pin_id_by_hwnd, register_hwnd_pin_id,
    unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinHostInstance, close_pin_window, copy_pin_ocr_or_image, handle_pin_edit_shortcut,
    handle_pin_f2_shortcut, pin_registry, query_work_area_for_rect, start_pin_text_replace,
    toggle_pin_click_through, toggle_pin_fold, toggle_pin_lock, toggle_pin_ocr_mode,
    toggle_pin_translate_bar, update_pin_fold_peek_hover,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window, present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

#[derive(Clone, Copy)]
struct FloatingBtnSpec {
    icon: VectorIconId,
    is_danger: bool,
}

const FLOATING_BTNS: [FloatingBtnSpec; 10] = [
    FloatingBtnSpec { icon: VectorIconId::ActionCopy, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionAnnotator, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionExtractText, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionTranslate, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::TextReplaceEdit, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionNote, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionLock, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionClickThrough, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionFold, is_danger: false },
    FloatingBtnSpec { icon: VectorIconId::ActionClose, is_danger: true },
];

fn floating_btn_tooltip(idx: usize) -> String {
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

fn compute_floating_bar_button_rects(
    total_w: f32,
    bar_h: f32,
    scale: f32,
    rtl: bool,
) -> (Vec<RectF>, f32) {
    let pad_x = (6.0 * scale).round();
    let btn_sz = (28.0 * scale).round();
    let gap = (3.0 * scale).round();
    let sep_w = (9.0 * scale).round();
    let btn_y = ((bar_h - btn_sz) * 0.5).max(2.0);
    let mut rects = Vec::with_capacity(FLOATING_BTNS.len());

    let mut x = pad_x;
    let mut sep_x = 0.0f32;
    for i in 0..FLOATING_BTNS.len() {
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
pub(crate) fn draw_pin_border_chrome_scene_d2d(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
) {
    let base_col = if palette.is_high_contrast {
        palette.primary_text
    } else {
        palette.accent
    };
    // 外层柔和光晕 + 内层锐利强调描边
    for (inset, alpha, stroke, rad) in [
        (1.5f32, 0.16f32, 3.0f32, 11.0f32),
        (3.0f32, 0.32f32, 2.0f32, 9.5f32),
        (4.8f32, 0.92f32, 1.75f32, 8.5f32),
    ] {
        let col = ColorF::rgba(base_col.r, base_col.g, base_col.b, alpha);
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
            let rr = rounded_rect(rect_f(inset, inset, w - inset, h - inset), rad);
            unsafe {
                rt.DrawRoundedRectangle(&rr, &br, stroke, None);
            }
        }
    }
}

/// 同步外扩柔光聚焦边框窗 `Tools3000_PinBorderChromeWindow`（`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`）。
pub fn sync_pin_border_chrome(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.border_chrome.visible || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_border_{}", inst.pin_id),
            inst.border_chrome.hwnd_raw,
        );
        return Ok(());
    }
    let pad = 6i32;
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
        true, // WDA_EXCLUDEFROMCAPTURE：对齐 main:PinBorderChromeWindow.cpp:420 截屏硬件隐身
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);
    let res = present_layered_d2d_window(
        &format!("pin_border_{}", inst.pin_id),
        hwnd,
        b_rect,
        12,
        245,
        true,
        None,
        |_gfx, rt, palette, _| {
            let w = b_rect.width().max(1) as f32;
            let h = b_rect.height().max(1) as f32;
            draw_pin_border_chrome_scene_d2d(rt, palette, w, h);
        },
    );
    // 锚定于宿主贴图紧下方，确保永不盖住贴图本体/外置浮条/右键菜单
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

pub(crate) fn compute_floating_bar_dimensions(ui_scale: f32) -> (i32, i32) {
    let pad_x = (6.0 * ui_scale).round();
    let btn_sz = (28.0 * ui_scale).round();
    let gap = (3.0 * ui_scale).round();
    let sep_w = (9.0 * ui_scale).round();
    let bar_w = (pad_x * 2.0 + btn_sz * (FLOATING_BTNS.len() as f32) + gap * 9.0 + sep_w)
        .round() as i32;
    let bar_h = (38.0 * ui_scale).round() as i32;
    (bar_w, bar_h)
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

    let (btn_rects, sep_x) = compute_floating_bar_button_rects(bw, bh, ui_scale, rtl);
    draw_separator(
        rt,
        sep_x,
        bar_local_top + 8.0 * ui_scale,
        bar_local_top + bh - 8.0 * ui_scale,
        0.9,
        palette.is_dark,
    );

    for (idx, (spec, rc)) in FLOATING_BTNS.iter().zip(btn_rects.iter()).enumerate() {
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
        let tip = floating_btn_tooltip(hi);
        if !tip.is_empty() {
            let tip_w = ((tip.chars().count() as f32) * 8.5 * ui_scale + 20.0 * ui_scale)
                .clamp(76.0 * ui_scale, bw);
            let btn_cx = (btn_rc.left + btn_rc.right) * 0.5;
            let tip_x = (btn_cx - tip_w * 0.5).clamp(2.0, (bw - tip_w - 2.0).max(2.0));
            let tip_y = if tip_at_top {
                0.0
            } else {
                bar_local_top + bh + 3.0
            };
            let tip_rc = RectF::new(tip_x, tip_y, tip_x + tip_w, tip_y + tooltip_h as f32);
            if let Ok(br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
                && let Ok(bd) = unsafe {
                    rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None)
                }
            {
                let rr = rounded_rect(rect_f(tip_rc.left, tip_rc.top, tip_rc.right, tip_rc.bottom), 6.0 * ui_scale);
                unsafe {
                    rt.FillRoundedRectangle(&rr, &br);
                    rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
                }
            }
            draw_themed_text_d2d(
                gfx,
                rt,
                &tip,
                tip_rc,
                palette.primary_text,
                12.0,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
            );
        }
    }
}

/// 同步贴图纯矢量悬浮操作条 `Tools3000_PinFloatingBarWindow`。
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
    let (bar_w, bar_h) = compute_floating_bar_dimensions(ui_scale);

    let work = query_work_area_for_rect(inst.rect);
    let x = (inst.rect.left + (inst.rect.width() - bar_w) / 2)
        .clamp(work.left + 4, (work.right - bar_w - 4).max(work.left + 4));
    let above_y = inst.rect.top - bar_h - 8;
    let below_y = inst.rect.bottom + 8;
    let y = if above_y >= work.top + 4 {
        above_y
    } else if below_y + bar_h <= work.bottom - 4 {
        below_y
    } else {
        (work.top + 8).min((work.bottom - bar_h - 4).max(work.top + 4))
    };

    let bar_rect = RectI::from_xywh(x, y, bar_w, bar_h);
    inst.floating_bar.anchor_rect = bar_rect;

    let hover_idx = inst.floating_bar.hover_index;
    let tooltip_h = if hover_idx.is_some() {
        (24.0 * ui_scale).round() as i32
    } else {
        0
    };
    let win_rect = if let Some(_hi) = hover_idx {
        if above_y >= work.top + tooltip_h + 10 {
            RectI::new(x, y - tooltip_h - 4, x + bar_w, y + bar_h)
        } else {
            RectI::new(x, y, x + bar_w, y + bar_h + tooltip_h + 4)
        }
    } else {
        bar_rect
    };

    let hwnd = ensure_layered_popup_window(
        &mut inst.floating_bar.hwnd_raw,
        CLASS_PIN_FLOATING_BAR,
        "Tools3000 Pin Floating Bar",
        Some(pin_floating_bar_wnd_proc),
        IDC_HAND,
        win_rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(bar_rect, &snap);
    let locked = inst.locked;
    let click_through = inst.click_through;
    let ocr_active = inst.ocr_selection_mode;
    let tr_active = inst.translate_bar.visible;
    let replace_active = inst.text_replace_mode;
    let rtl = OverlayI18n::global().is_rtl();

    let bar_local_top = (bar_rect.top - win_rect.top) as f32;
    let tip_at_top = bar_rect.top > win_rect.top;

    present_layered_glass_d2d_window(
        &format!("pin_bar_{}", inst.pin_id),
        hwnd,
        win_rect,
        10,
        250,
        true,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_floating_bar_scene_d2d(
                gfx,
                rt,
                palette,
                style,
                crate::theme_sync::to_graphics_material(snap.surface_material),
                snap.capabilities.transparency_enabled,
                bg_ctx,
                bar_w as f32,
                bar_h as f32,
                bar_local_top,
                ui_scale,
                rtl,
                hover_idx,
                tooltip_h,
                tip_at_top,
                ocr_active,
                tr_active,
                replace_active,
                locked,
                click_through,
            );
        },
    )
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
        let badge_rc = RectF::new(pad + 4.0, pad + draw_h - badge_h - 4.0, pad + draw_w - 4.0, pad + draw_h - 4.0);
        if let Ok(br) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
        {
            let rr = rounded_rect(rect_f(badge_rc.left, badge_rc.top, badge_rc.right, badge_rc.bottom), 5.0);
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
            12.0,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

/// 同步贴图折叠悬停高清局部偷窥窗 `Tools3000_PinFoldPeekWindow`（仅悬停 >120ms 时弹出，`WS_EX_NOACTIVATE`）。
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
        true, // WDA_EXCLUDEFROMCAPTURE：对齐 main:PinFoldPeekWindow.cpp:198 截屏隐身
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

unsafe extern "system" fn pin_floating_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let mut cur_id = IDC_ARROW;
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() } {
                let mut rc = RECT::default();
                let mut wr = RECT::default();
                if unsafe { GetClientRect(hwnd, &mut rc).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() } {
                    let x = (pt.x - wr.left) as f32;
                    let y = (pt.y - wr.top) as f32;
                    let bw = (rc.right - rc.left).max(1) as f32;
                    let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                    let bar_h = (38.0 * ui_scale).round();
                    let rtl = OverlayI18n::global().is_rtl();
                    let (btn_rects, _) = compute_floating_bar_button_rects(bw, bar_h, ui_scale, rtl);
                    if btn_rects.iter().any(|r| x >= r.left && x <= r.right && y >= 0.0 && y <= (rc.bottom - rc.top) as f32) {
                        cur_id = IDC_HAND;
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
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                let bw = (rc.right - rc.left).max(1) as f32;
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let bar_h = (38.0 * ui_scale).round();
                let rtl = OverlayI18n::global().is_rtl();
                let (btn_rects, _) = compute_floating_bar_button_rects(bw, bar_h, ui_scale, rtl);

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let bar_top_local = (inst.floating_bar.anchor_rect.top
                        - (inst.floating_bar.anchor_rect.top.min(0))) as f32;
                    let _ = bar_top_local;
                    let hit = btn_rects
                        .iter()
                        .position(|r| x >= r.left && x <= r.right && y >= 0.0 && y <= (rc.bottom - rc.top) as f32);
                    if inst.floating_bar.hover_index != hit {
                        inst.floating_bar.hover_index = hit;
                        let _ = sync_pin_floating_bar(inst);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id)
                    && inst.floating_bar.hover_index.is_some()
                {
                    inst.floating_bar.hover_index = None;
                    let _ = sync_pin_floating_bar(inst);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                let bw = (rc.right - rc.left).max(1) as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let bar_h = (38.0 * ui_scale).round();
                let rtl = OverlayI18n::global().is_rtl();
                let (btn_rects, _) = compute_floating_bar_button_rects(bw, bar_h, ui_scale, rtl);
                let hit = btn_rects
                    .iter()
                    .position(|r| x >= r.left && x <= r.right)
                    .unwrap_or(0);
                match hit {
                    0 => {
                        let _ = copy_pin_ocr_or_image(pin_id);
                    }
                    1 => handle_pin_edit_shortcut(pin_id),
                    2 => toggle_pin_ocr_mode(pin_id),
                    3 => toggle_pin_translate_bar(pin_id),
                    4 => start_pin_text_replace(pin_id),
                    5 => handle_pin_f2_shortcut(pin_id),
                    6 => toggle_pin_lock(pin_id),
                    7 => toggle_pin_click_through(pin_id),
                    8 => toggle_pin_fold(pin_id),
                    9 => {
                        let _ = close_pin_window(pin_id);
                    }
                    _ => {}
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

pub(crate) unsafe extern "system" fn passive_layered_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
