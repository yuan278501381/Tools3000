//! OCR 结果工作台共享 D2D 渲染管线与标准化宿主窗口管理：
//! - `WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` + `WS_EX_APPWINDOW` 标准可调大小无边框宿主窗；
//! - 动态加载 `dwmapi.dll` (`DwmExtendFrameIntoClientArea`)、`DwmBackdropCache` 5 档材质、4 参数通用圆角；
//! - 顶栏 44px（视图/版面胶囊 + OCR 引擎语种状态徽章 + 右上角纯矢量三连控 + 置顶开关 + 自适应功能胶囊）；
//! - 实机 `HwndRenderSurface` 与离线 `render_ocr_workbench_snapshot_to_d2d` 共用同一份 `draw_ocr_workbench_scene_d2d` 管线。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, ThemePalette, draw_glass_panel,
};
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{
    OcrInPlaceStyle, OcrResultViewMath, OcrViewMode, WindowChromeButton,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ROUNDED_RECT, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, GetClientRect, IDC_ARROW, IsWindow,
    IsWindowVisible, LoadCursorW, RegisterClassExW, SW_HIDE, SW_MAXIMIZE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos, ShowWindow, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
    WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, PCSTR, PCWSTR};
use windows_numerics::Matrix3x2;

use super::{
    CLASS_OCR_RESULT, FOOTER_HEIGHT_BASE, FooterButton, HEADER_HEIGHT_BASE, HeaderAction,
    HeaderHitItem, OcrResultWindow, canvas_view, input, workbench_pane,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale, draw_themed_text_d2d,
    draw_themed_text_with_options_d2d, now_epoch_ms, to_wide_null, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    HwndRenderSurface, SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rgba,
};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::surface_host::mark_window_visible;
use crate::theme_sync::{
    DwmBackdropCache, MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, apply_overlay_rounded_corners,
    to_graphics_material,
};

thread_local! {
    static OCR_RENDER_SURFACES: RefCell<HashMap<isize, HwndRenderSurface>> = RefCell::new(HashMap::new());
    static OCR_ICON_CACHE: RefCell<IconCache> = RefCell::new(IconCache::new());
}

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
}

pub fn release_surface_for_hwnd(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let key = hwnd.0 as isize;
    OCR_RENDER_SURFACES.with(|map| {
        if let Some(mut s) = map.borrow_mut().remove(&key) {
            s.release();
        }
    });
}

pub(crate) fn release_ocr_thread_local_caches() {
    OCR_RENDER_SURFACES.with(|map| {
        for surf in map.borrow_mut().values_mut() {
            surf.release();
        }
        map.borrow_mut().clear();
    });
    OCR_ICON_CACHE.with(|ic| ic.borrow().clear());
}

type FnDwmExtendFrame = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;

fn dynamic_dwm_extend_frame(hwnd: HWND) {
    static PROC: OnceLock<Option<FnDwmExtendFrame>> = OnceLock::new();
    let func_opt = *PROC.get_or_init(|| unsafe {
        let dll = to_wide_null("dwmapi.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll.as_ptr())))
            .ok()?;
        let p = GetProcAddress(hmod, PCSTR(c"DwmExtendFrameIntoClientArea".as_ptr().cast()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmExtendFrame>(p))
    });
    if let Some(f) = func_opt {
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        unsafe {
            let _ = f(hwnd, &margins);
        }
    }
}

fn ensure_class_registered() {
    static CLASS_REG: OnceLock<()> = OnceLock::new();
    CLASS_REG.get_or_init(|| unsafe {
        let class_w = to_wide_null(CLASS_OCR_RESULT);
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(input::ocr_result_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

pub fn ensure_ocr_host_window(win: &mut OcrResultWindow) -> Result<HWND, String> {
    if win.hwnd_raw != 0 {
        let existing = HWND(win.hwnd_raw as *mut c_void);
        if unsafe { IsWindow(Some(existing)).as_bool() } {
            return Ok(existing);
        }
        win.hwnd_raw = 0;
    }

    ensure_class_registered();
    let class_w = to_wide_null(CLASS_OCR_RESULT);
    let title_w = to_wide_null(
        &OverlayI18n::global().tr("Tools3000 OCR 工作台", "Tools3000 OCR Workbench"),
    );
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
    let ex_style = if win.always_on_top {
        WS_EX_APPWINDOW | WS_EX_TOPMOST
    } else {
        WS_EX_APPWINDOW
    };
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            win.window_rect.x,
            win.window_rect.y,
            win.window_rect.width.max(480),
            win.window_rect.height.max(320),
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW(OcrResultWindow) failed: {e}"))?;

    win.hwnd_raw = hwnd.0 as usize;
    unsafe {
        DragAcceptFiles(hwnd, true);
    }
    dynamic_dwm_extend_frame(hwnd);

    win.dpi_scale = compute_effective_ui_scale(Some(hwnd));
    let radius = (10.0 * win.dpi_scale).round() as i32;
    let _ = apply_overlay_rounded_corners(
        hwnd,
        win.window_rect.width,
        win.window_rect.height,
        if win.is_window_zoomed_or_maximized() { 0 } else { radius },
    );

    Ok(hwnd)
}

/// 实机宿主窗口渲染入口。
pub fn render_live_window(win: &mut OcrResultWindow) -> Result<(), String> {
    if !win.visible {
        return Ok(());
    }
    let hwnd = ensure_ocr_host_window(win)?;

    if cfg!(test) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return Ok(());
    }

    let eff_scale = compute_effective_ui_scale(Some(hwnd));
    win.dpi_scale = eff_scale;

    let snap = OverlayThemeHub::global().snapshot();
    let _ = DwmBackdropCache::global().sync_window(hwnd, &snap);

    let mut cr = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut cr) };
    let pw = (cr.right - cr.left).max(1) as u32;
    let ph = (cr.bottom - cr.top).max(1) as u32;
    if !win.maximized {
        win.window_rect.width = pw as i32;
        win.window_rect.height = ph as i32;
    }

    let radius = if win.is_window_zoomed_or_maximized() {
        0
    } else {
        (10.0 * eff_scale).round() as i32
    };

    let was_visible = unsafe { IsWindowVisible(hwnd).as_bool() };
    if !was_visible {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                win.window_rect.x,
                win.window_rect.y,
                win.window_rect.width.max(480),
                win.window_rect.height.max(320),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(hwnd, if win.maximized { SW_MAXIMIZE } else { SW_SHOW });
        }
        mark_window_visible(
            "ocr_result_window",
            hwnd,
            pw as i32,
            ph as i32,
            radius,
            now_epoch_ms(),
        );
    } else {
        let _ = apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
    }

    let palette = OverlayThemeHub::global().current_palette();
    let key = hwnd.0 as isize;
    let rendered = with_overlay_gfx(|gfx| {
        OCR_RENDER_SURFACES.with(|map| {
            let mut map = map.borrow_mut();
            let surf = map
                .entry(key)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, pw, ph, 96));
            surf.resize(pw, ph, 96);
            OCR_ICON_CACHE.with(|ic| {
                let mut icons = ic.borrow_mut();
                surf.render(gfx, eff_scale, |rt, brush, _| {
                    draw_ocr_workbench_scene_d2d(
                        gfx,
                        rt,
                        brush,
                        &mut icons,
                        pw as f32,
                        ph as f32,
                        win,
                        &palette,
                    );
                })
            })
        })
    });
    match rendered {
        Some(res) => res,
        None => Err("SharedGraphics unavailable for OcrResultWindow".to_string()),
    }
}

/// M4 `--snapshot-phase3` 离线 D2D 快照与单测共享渲染入口。
pub fn render_ocr_workbench_snapshot_to_d2d_impl(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    win: &mut OcrResultWindow,
    palette: &ThemePalette,
) {
    let w = rect.width().max(320.0);
    let h = rect.height().max(240.0);
    let prev_rect = win.window_rect;
    win.window_rect.width = w.round() as i32;
    win.window_rect.height = h.round() as i32;

    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else {
        win.window_rect = prev_rect;
        return;
    };

    let mut prev_xf = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut prev_xf);
        let shift = Matrix3x2::translation(rect.left, rect.top);
        rt.SetTransform(&(shift * prev_xf));
    }

    OCR_ICON_CACHE.with(|ic| {
        let mut icons = ic.borrow_mut();
        draw_ocr_workbench_scene_d2d(gfx, rt, &brush, &mut icons, w, h, win, palette);
    });

    unsafe {
        rt.SetTransform(&prev_xf);
    }
    win.window_rect = prev_rect;
}

/// 实机窗与离线快照共用的纯 Direct2D 场景绘制。
#[allow(clippy::too_many_arguments)]
pub fn draw_ocr_workbench_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    total_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
) {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);

    // 1. 整体窗口底色 + WCAG AAA 外框描边
    unsafe {
        rt.Clear(Some(&color_to_d2d(pal.panel_bg)));
        brush.SetColor(&color_to_d2d(pal.panel_outer_border));
        rt.DrawRectangle(&rect_f(0.5, 0.5, total_w - 0.5, total_h - 0.5), brush, 1.0, None);
    }

    // 2. 顶部 44px 标题与主工具栏
    draw_header_bar(gfx, rt, brush, icons, total_w, win, pal, s);

    // 3. 左画布与右工作台区
    let canvas_pane = canvas_view::canvas_pane_rect_for_size(win, total_w, total_h);
    let wb_pane = workbench_pane::workbench_pane_rect_for_size(win, total_w, total_h);

    if canvas_pane.is_valid() {
        canvas_view::draw_canvas_pane(gfx, rt, brush, icons, canvas_pane, win, pal, s);
    }
    if win.view_mode == OcrViewMode::Split && canvas_pane.is_valid() && wb_pane.is_valid() {
        let mid_x = if OverlayI18n::global().is_rtl() {
            (wb_pane.right + canvas_pane.left) * 0.5
        } else {
            (canvas_pane.right + wb_pane.left) * 0.5
        };
        let div_h = ((canvas_pane.height() * 0.18).min(88.0 * s)).max(32.0 * s);
        let mid_y = (canvas_pane.top + canvas_pane.bottom) * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.65)));
            rt.FillRoundedRectangle(
                &rr(
                    mid_x - 1.5 * s,
                    mid_y - div_h * 0.5,
                    mid_x + 1.5 * s,
                    mid_y + div_h * 0.5,
                    1.5 * s,
                ),
                brush,
            );
        }
    }
    if wb_pane.is_valid() {
        workbench_pane::draw_workbench_pane(gfx, rt, brush, icons, wb_pane, win, pal, s);
    }

    // 4. 底部状态栏与快捷主操作
    draw_footer_bar(gfx, rt, brush, icons, total_w, total_h, win, pal, s);
}

#[allow(clippy::too_many_arguments)]
fn draw_header_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    win.cached_header_items.clear();
    let i18n = OverlayI18n::global();
    let header_h = HEADER_HEIGHT_BASE * s;

    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg));
        rt.FillRectangle(&rect_f(0.0, 0.0, total_w, header_h), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.60)));
        rt.FillRectangle(&rect_f(0.0, header_h - 1.0, total_w, header_h), brush);
    }

    let y0 = 7.0 * s;
    let bh = (header_h - 14.0 * s).max(26.0 * s);
    let mut lx = 12.0 * s;

    // 1:1 顶栏左端 `[历史 (N)]` 下拉菜单按钮（最近 20 条识别快照）
    if !win.history_entries.is_empty() {
        let hist_lbl = i18n.tr_fmt(
            "历史 ({0})",
            "History ({0})",
            &[&win.history_entries.len().to_string()],
        );
        let hw = estimate_pill_width(&hist_lbl, false, s).max(64.0 * s);
        let hr = FloatRect::new(lx, y0, lx + hw, y0 + bh);
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            hr,
            &hist_lbl,
            None,
            false,
            win.hover_header_action == Some(HeaderAction::HistoryMenu),
            true,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::HistoryMenu,
            rect: hr,
            label: hist_lbl,
            active: false,
            enabled: true,
        });
        lx = hr.right + 8.0 * s;
    }

    // 左端三视图切换胶囊：[原位 | 对照 | 文本]
    let view_specs = [
        (HeaderAction::ViewInPlace, i18n.tr("原位", "In-Place"), win.view_mode == OcrViewMode::InPlace),
        (HeaderAction::ViewSplit, i18n.tr("对照", "Split"), win.view_mode == OcrViewMode::Split),
        (HeaderAction::ViewText, i18n.tr("文本", "Text"), win.view_mode == OcrViewMode::Text),
    ];
    let group_start = lx;
    let mut seg_rects = Vec::with_capacity(3);
    for (_, label, _) in &view_specs {
        let w = estimate_pill_width(label, false, s).max(46.0 * s);
        seg_rects.push(FloatRect::new(lx, y0, lx + w, y0 + bh));
        lx += w + 2.0 * s;
    }
    let group_end = lx - 2.0 * s;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg));
        rt.FillRoundedRectangle(
            &rr(group_start - 2.0 * s, y0 - 1.0 * s, group_end + 2.0 * s, y0 + bh + 1.0 * s, 8.0 * s),
            brush,
        );
    }
    for (idx, (act, label, active)) in view_specs.into_iter().enumerate() {
        let r = seg_rects[idx];
        let hov = win.hover_header_action == Some(act);
        if active || hov {
            unsafe {
                brush.SetColor(&color_to_d2d(if active {
                    pal.accent_soft_bg
                } else {
                    pal.hover_bg
                }));
                rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.5 * s), brush);
                if active {
                    brush.SetColor(&color_to_d2d(pal.accent_border));
                    rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.5 * s), brush, 1.0 * s, None);
                }
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &label,
            RectF::new(r.left, r.top, r.right, r.bottom),
            if active { pal.accent_text } else { pal.primary_text },
            (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            if active { TextWeight::SemiBold } else { TextWeight::Medium },
            TextAlign::Center,
            TextParaAlign::Center,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label,
            active,
            enabled: true,
        });
    }
    lx = group_end + 8.0 * s;

    if win.view_mode != OcrViewMode::Text {
        let style_label = match win.inplace_style {
            OcrInPlaceStyle::Overlay => i18n.tr("底图", "Image"),
            OcrInPlaceStyle::CleanLayout => i18n.tr("版面", "Layout"),
        };
        let sw = estimate_pill_width(&style_label, true, s).max(58.0 * s);
        let sr = FloatRect::new(lx, y0, lx + sw, y0 + bh);
        let active = win.inplace_style == OcrInPlaceStyle::CleanLayout;
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            sr,
            &style_label,
            Some(LucideIcon::Layers),
            active,
            win.hover_header_action == Some(HeaderAction::ToggleInPlaceStyle),
            true,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::ToggleInPlaceStyle,
            rect: sr,
            label: style_label,
            active,
            enabled: true,
        });
        lx = sr.right + 8.0 * s;
    }

    let engine_label = format_engine_badge(win);
    let badge_w = estimate_pill_width(&engine_label, false, s).min(190.0 * s);
    let chrome = OcrResultViewMath::compute_window_chrome_buttons(total_w, 0.0, header_h, s);

    // 右端原生三连控矢量按钮
    let chrome_btns = [
        (HeaderAction::Close, chrome.close_rect, WindowChromeButton::Close, LucideIcon::Close, true),
        (
            HeaderAction::MaximizeRestore,
            chrome.maximize_rect,
            WindowChromeButton::MaximizeRestore,
            if win.is_window_zoomed_or_maximized() {
                LucideIcon::Restore
            } else {
                LucideIcon::Maximize
            },
            false,
        ),
        (HeaderAction::Minimize, chrome.minimize_rect, WindowChromeButton::Minimize, LucideIcon::Minus, false),
    ];
    for (act, r, _, ic, is_close) in chrome_btns {
        let hov = win.hover_header_action == Some(act);
        if hov {
            unsafe {
                brush.SetColor(&color_to_d2d(if is_close {
                    ColorF::from_hex(0xE11D48, 0.92)
                } else {
                    pal.hover_bg
                }));
                rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.0 * s), brush);
            }
        }
        let isz = 13.0 * s;
        let fg = if hov && is_close {
            ColorF::WHITE
        } else {
            pal.icon_default
        };
        icons.draw_icon(
            gfx,
            rt,
            brush,
            ic,
            (r.left + r.right - isz) * 0.5,
            (r.top + r.bottom - isz) * 0.5,
            isz,
            color_to_d2d(fg),
            1.5 * s,
            false,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label: String::new(),
            active: false,
            enabled: true,
        });
    }

    // 置顶开关
    let mut rx = chrome.minimize_rect.left - 8.0 * s;
    let pin_w = 28.0 * s;
    let pin_top_rect = FloatRect::new(rx - pin_w, y0, rx, y0 + bh);
    let pin_hov = win.hover_header_action == Some(HeaderAction::PinTop);
    if win.always_on_top || pin_hov {
        unsafe {
            brush.SetColor(&color_to_d2d(if win.always_on_top {
                pal.accent_soft_bg
            } else {
                pal.hover_bg
            }));
            rt.FillRoundedRectangle(
                &rr(pin_top_rect.left, pin_top_rect.top, pin_top_rect.right, pin_top_rect.bottom, 7.0 * s),
                brush,
            );
        }
    }
    let pin_isz = 13.0 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Pin,
        (pin_top_rect.left + pin_top_rect.right - pin_isz) * 0.5,
        (pin_top_rect.top + pin_top_rect.bottom - pin_isz) * 0.5,
        pin_isz,
        color_to_d2d(if win.always_on_top { pal.accent_text } else { pal.secondary_text }),
        1.5 * s,
        win.always_on_top,
    );
    win.cached_header_items.push(HeaderHitItem {
        action: HeaderAction::PinTop,
        rect: pin_top_rect,
        label: i18n.tr("窗口置顶", "Always on Top").to_string(),
        active: win.always_on_top,
        enabled: true,
    });
    rx = pin_top_rect.left - 8.0 * s;

    let badge_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: false,
        respect_text_scale: false,
        ..Default::default()
    };
    if rx - (lx + 12.0 * s) > badge_w + 18.0 * s {
        let br = FloatRect::new(lx, y0 + 2.0 * s, lx + badge_w, y0 + bh - 2.0 * s);
        unsafe {
            brush.SetColor(&color_to_d2d(pal.chip_bg));
            rt.FillRoundedRectangle(&rr(br.left, br.top, br.right, br.bottom, 6.0 * s), brush);
            brush.SetColor(&color_to_d2d(pal.chip_border));
            rt.DrawRoundedRectangle(&rr(br.left, br.top, br.right, br.bottom, 6.0 * s), brush, 0.8 * s, None);
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &engine_label,
            RectF::new(br.left + 6.0 * s, br.top, br.right - 6.0 * s, br.bottom),
            pal.secondary_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &badge_opts,
        );
        lx = br.right + 10.0 * s;
    }

    let is_text_mode = win.view_mode == OcrViewMode::Text || win.cached_source_bgra.is_none();
    let tr_label = if win.translate_in_flight || win.document.translation_pane.in_flight {
        i18n.tr("正在翻译...", "Translating...")
    } else if is_text_mode {
        if win.document.translation_pane.showing_translated {
            i18n.tr("显示原文", "Show Original")
        } else {
            i18n.tr("翻译文本", "Translate Text")
        }
    } else if win.showing_translated {
        i18n.tr("还原原文", "Reset")
    } else {
        i18n.tr("原位翻译", "Translate")
    };
    let pin_label = if is_text_mode {
        i18n.tr("贴为文本", "Pin Text")
    } else {
        i18n.tr("贴图", "Pin")
    };
    let copy_label = if !canvas_view::selected_canvas_text(win).is_empty()
        || !workbench_pane::selected_text_or_rows_utf8(win).is_empty()
    {
        i18n.tr("复制选区", "Copy Selected")
    } else if win.showing_translated || win.document.translation_pane.showing_translated {
        i18n.tr("复制译文", "Copy Trans.")
    } else {
        i18n.tr("复制全文", "Copy All")
    };

    let can_translate = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        !win.ocr_line_boxes.is_empty()
    };
    let can_pin = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        win.cached_source_bgra.is_some()
    };

    let mut action_pills: Vec<(HeaderAction, String, Option<LucideIcon>, bool, bool)> = vec![
        (HeaderAction::CopyAll, copy_label, Some(LucideIcon::Copy), false, true),
        (HeaderAction::ExportMd, i18n.tr("导出", "Export"), None, false, true),
        (HeaderAction::Pin, pin_label, Some(LucideIcon::Pin), false, can_pin),
        (HeaderAction::MergeLines, i18n.tr("合并段落", "Merge Lines"), None, win.merge_paragraphs, true),
        (
            HeaderAction::Translate,
            tr_label,
            None,
            win.showing_translated
                || win.translate_in_flight
                || win.document.translation_pane.showing_translated
                || win.document.translation_pane.in_flight,
            can_translate,
        ),
        (HeaderAction::ToggleFindReplace, i18n.tr("查找替换", "Find & Replace"), Some(LucideIcon::Search), win.show_find_bar, true),
    ];
    if win.document.has_table() {
        action_pills.insert(
            2,
            (
                HeaderAction::ToggleTable,
                i18n.tr("表格预览", "Table View"),
                Some(LucideIcon::Layers),
                win.table_preview_mode,
                true,
            ),
        );
    }

    for (act, label, icon, active, enabled) in action_pills {
        let w = estimate_pill_width(&label, icon.is_some(), s);
        if rx - w < lx + 28.0 * s {
            break;
        }
        let r = FloatRect::new(rx - w, y0, rx, y0 + bh);
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            r,
            &label,
            icon,
            active,
            win.hover_header_action == Some(act),
            enabled,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label,
            active,
            enabled,
        });
        rx = r.left - 6.0 * s;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_header_pill_btn(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    r: FloatRect,
    label: &str,
    icon: Option<LucideIcon>,
    active: bool,
    hovered: bool,
    enabled: bool,
    pal: &ThemePalette,
    s: f32,
) {
    let fill = if active {
        pal.accent_soft_bg
    } else if hovered && enabled {
        pal.chip_hover_bg
    } else {
        pal.chip_bg
    };
    let border = if active {
        pal.accent_border
    } else if hovered && enabled {
        pal.chip_hover_border
    } else {
        pal.chip_border
    };
    unsafe {
        brush.SetColor(&color_to_d2d(fill));
        rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 7.0 * s), brush);
        brush.SetColor(&color_to_d2d(border));
        rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 7.0 * s), brush, 1.0 * s, None);
    }

    let fg = if !enabled {
        pal.muted_text.with_alpha(0.45)
    } else if active {
        pal.accent_text
    } else {
        pal.chip_text
    };
    let mut tx = r.left + 7.0 * s;
    if let Some(ic) = icon {
        let isz = 12.5 * s;
        icons.draw_icon(
            gfx,
            rt,
            brush,
            ic,
            tx,
            r.top + (r.height() - isz) * 0.5,
            isz,
            color_to_d2d(fg),
            1.5 * s,
            false,
        );
        tx += isz + 4.0 * s;
    }
    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        label,
        RectF::new(tx, r.top, r.right - 6.0 * s, r.bottom),
        fg,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        if active { TextWeight::SemiBold } else { TextWeight::Medium },
        TextAlign::Center,
        TextParaAlign::Center,
        &opts,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_footer_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    total_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let snap = OverlayThemeHub::global().snapshot();
    let fh = FOOTER_HEIGHT_BASE * s;
    let fy0 = total_h - fh;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, total_h), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.60)));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, fy0 + 1.0), brush);
    }

    let full_text = win.document.text_utf8();
    let char_cnt = full_text.chars().count();
    let line_cnt = win.document.rows().len();
    let stats_str = i18n.tr_fmt(
        "{0} 字符  |  {1} 行",
        "{0} chars  |  {1} lines",
        &[&char_cnt.to_string(), &line_cnt.to_string()],
    );

    let now_ms = now_epoch_ms();
    let has_notice = !win.transient_notice.is_empty() && now_ms < win.transient_notice_until_ms;

    let close_w = 66.0 * s;
    let md_w = 82.0 * s;
    let copy_w = 96.0 * s;
    let by0 = fy0 + 7.0 * s;
    let by1 = total_h - 7.0 * s;
    let close_r = FloatRect::new(total_w - 12.0 * s - close_w, by0, total_w - 12.0 * s, by1);
    let md_r = FloatRect::new(close_r.left - 8.0 * s - md_w, by0, close_r.left - 8.0 * s, by1);
    let copy_r = FloatRect::new(md_r.left - 8.0 * s - copy_w, by0, md_r.left - 8.0 * s, by1);
    win.cached_footer_close_rect = close_r;
    win.cached_footer_md_rect = md_r;
    win.cached_footer_copy_rect = copy_r;
    win.cached_footer_guide_rect = FloatRect::default();

    let mut status_right = (copy_r.left - 12.0 * s).max(160.0 * s);
    // 低精度引擎（windows_ocr）且宽度充足时展示「高精度离线 OCR」一键引导胶囊
    if (win.active_engine.is_empty() || win.active_engine == "windows_ocr")
        && status_right > 340.0 * s
    {
        let guide_lbl = i18n.tr("升级高精度离线 OCR", "Upgrade Offline OCR");
        let gw = estimate_pill_width(&guide_lbl, false, s).min(168.0 * s);
        let gr = FloatRect::new(status_right - gw, by0, status_right, by1);
        win.cached_footer_guide_rect = gr;
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            gr,
            &guide_lbl,
            None,
            false,
            win.hover_footer_btn == FooterButton::OfflineGuide,
            true,
            pal,
            s,
        );
        status_right = gr.left - 10.0 * s;
    }

    let status_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    let status_text = if win.loading_busy {
        i18n.tr("正在识别处理中...", "Processing OCR...")
    } else if has_notice {
        win.transient_notice.clone()
    } else if !win.status_detail.trim().is_empty() {
        format!("{stats_str}  ·  {}", win.status_detail.trim())
    } else {
        stats_str
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &status_text,
        RectF::new(14.0 * s, fy0, status_right.max(120.0 * s), total_h),
        if win.loading_busy || has_notice {
            pal.accent_text
        } else {
            pal.secondary_text
        },
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        if win.loading_busy || has_notice {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        },
        TextAlign::Leading,
        TextParaAlign::Center,
        &status_opts,
    );

    let gp = GlassPanelStyle {
        is_dark: pal.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
        overlay_style: FloatingOverlayStyle::Frosted,
        material: to_graphics_material(snap.surface_material),
    };
    draw_glass_panel(
        rt,
        RectF::new(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom),
        7.0 * s,
        &gp,
        pal,
        None,
        snap.capabilities.transparency_enabled,
    );
    let copy_bg = if win.hover_footer_btn == FooterButton::CopyAll {
        pal.accent.with_alpha(0.86)
    } else {
        pal.accent
    };
    unsafe {
        brush.SetColor(&color_to_d2d(copy_bg));
        rt.FillRoundedRectangle(&rr(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom, 7.0 * s), brush);
    }
    let isz = 12.5 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Copy,
        copy_r.left + 9.0 * s,
        (copy_r.top + copy_r.bottom - isz) * 0.5,
        isz,
        D2D1_COLOR_F {
            r: pal.on_accent.r,
            g: pal.on_accent.g,
            b: pal.on_accent.b,
            a: pal.on_accent.a,
        },
        1.6 * s,
        false,
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &i18n.tr("复制全文", "Copy All"),
        RectF::new(copy_r.left + 22.0 * s, copy_r.top, copy_r.right - 6.0 * s, copy_r.bottom),
        pal.on_accent,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
    );

    draw_header_pill_btn(
        gfx,
        rt,
        brush,
        icons,
        md_r,
        &i18n.tr("导出", "Export"),
        None,
        false,
        win.hover_footer_btn == FooterButton::ExportMd,
        true,
        pal,
        s,
    );
    draw_header_pill_btn(
        gfx,
        rt,
        brush,
        icons,
        close_r,
        &i18n.tr("关闭", "Close"),
        None,
        false,
        win.hover_footer_btn == FooterButton::Close,
        true,
        pal,
        s,
    );
}

fn estimate_pill_width(label: &str, has_icon: bool, s: f32) -> f32 {
    let text_w = label.chars().fold(0.0f32, |acc, c| {
        acc + if c.is_ascii() { 7.0 * s } else { 12.2 * s }
    });
    let icon_w = if has_icon { 16.0 * s } else { 0.0 };
    (text_w + icon_w + 18.0 * s).max(46.0 * s)
}

fn format_engine_badge(win: &OcrResultWindow) -> String {
    if !win.status_badge.trim().is_empty() {
        return win.status_badge.trim().to_string();
    }
    let i18n = OverlayI18n::global();
    let engine_disp = match win.active_engine.as_str() {
        "windows_ocr" | "" => i18n.tr("系统 OCR", "Windows OCR"),
        "ppocr_v6_medium" | "ppocr_v5" => "PP-OCR".to_string(),
        "rapidocr" => "RapidOCR".to_string(),
        other => other.to_string(),
    };
    if win.elapsed_ms > 0 {
        format!("{engine_disp} · {} · {}ms", win.source_lang_label, win.elapsed_ms)
    } else {
        format!("{engine_disp} · {}", win.source_lang_label)
    }
}
