//! 划词翻译浮窗 D2D 渲染器与原生 Win32 下拉菜单 (`quick_translate_ui.rs`)。
//!
//! 拆分职责以严格控制单文件行数 `<= 2200` 行，覆盖 `QT-03 / QT-05 / QT-08 / QT-09`：
//! - 10 语种本地化短名与完整菜单名（1:1 对齐 `main:QuickTranslatePopupWindow.cpp:74-85`）；
//! - 原生 `TrackPopupMenuEx` 源语种 / 目标语种（含智能自动 + OpenCC 3 项简繁预设 + 打开翻译设置）/ 动态引擎菜单；
//! - `Error` 态「重试」按钮与简繁/就地模式「替换原文」按钮渲染及命中注册；
//! - `ID2D1PathGeometry` 真实弧形旋转 Loading 动画、右侧圆角滚动条滑块、下拉箭头与悬停供应商详情提示。

use std::ffi::c_void;
use std::mem::size_of;

use serde_json::json;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_overlays::quick_translate::{
    SUPPORTED_TRANSLATE_LANGUAGES, ZH_CONVERT_TARGET_AUTO, ZH_CONVERT_TARGET_SIMP,
    ZH_CONVERT_TARGET_TRAD,
};
use t3k_overlays::{QuickTranslatePopup, QuickTranslatePopupState, SelectionTranslateTrigger};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, IDC_HAND, KillTimer, LoadCursorW,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SC_CONTEXTHELP, SC_KEYMENU,
    SetCursor, SetForegroundWindow, SetTimer, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TPM_TOPALIGN, TrackPopupMenuEx, WM_CAPTURECHANGED, WM_CLOSE, WM_HELP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};
use windows::core::PCWSTR;
use windows_numerics::Vector2;

use super::quick_translate::{
    CLASS_SELECTION_TRANSLATE_BADGE, QuickDictionaryEntry, QuickTranslateHitBox,
    QuickTranslateHitTarget, QuickTranslateSceneModel,
};
use super::{global_quick_translate_popup, global_selection_translate_badge};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_ellipse,
    draw_glass_capsule_d2d, draw_icon_pill_button_d2d, draw_line, draw_rounded_rect,
    draw_themed_window_card_d2d, fill_rounded_rect, measure_text_size_dip,
    overlay_effective_scale_for_point, overlay_text_format, place_popup_near_cursor,
    query_monitor_work_area_at_point, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

#[derive(Debug, Clone, Default)]
pub struct QuickTranslateProviderOption {
    pub id: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct QuickTranslateRenderExtras {
    pub zh_convert_mode: bool,
    pub can_replace_in_place: bool,
    pub pressed_target: Option<QuickTranslateHitTarget>,
    pub provider_detail: String,
}

pub enum SourceMenuChoice {
    Auto,
    Lang(&'static str),
}

pub enum TargetMenuChoice {
    Auto,
    Lang(&'static str),
    ZhConvert(&'static str),
    OpenSettings,
}

pub enum ProviderMenuChoice {
    Select(String, String, String),
    OpenSettings,
}

pub fn default_quick_providers() -> Vec<QuickTranslateProviderOption> {
    vec![
        QuickTranslateProviderOption {
            id: "edge_free".to_string(),
            label: "Edge / Bing".to_string(),
            detail: "Microsoft Edge Translate (Free)".to_string(),
        },
        QuickTranslateProviderOption {
            id: "google_free".to_string(),
            label: "Google".to_string(),
            detail: "Google Translate (Free)".to_string(),
        },
        QuickTranslateProviderOption {
            id: "deepl".to_string(),
            label: "DeepL".to_string(),
            detail: "DeepL API".to_string(),
        },
        QuickTranslateProviderOption {
            id: "openai_compatible".to_string(),
            label: "OpenAI".to_string(),
            detail: "OpenAI Compatible LLM".to_string(),
        },
        QuickTranslateProviderOption {
            id: "claude".to_string(),
            label: "Claude".to_string(),
            detail: "Anthropic Claude".to_string(),
        },
        QuickTranslateProviderOption {
            id: "index_translate".to_string(),
            label: "IndexTranslate".to_string(),
            detail: "Index Translate".to_string(),
        },
    ]
}

fn is_zh_ui(i18n: &OverlayI18n) -> bool {
    matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    )
}

/// 按当前界面语言本地化源/目标语种胶囊短文案（QT-09）。
pub fn short_lang_label_localized(code: &str, detected: &str, i18n: &OverlayI18n) -> String {
    let zh = is_zh_ui(i18n);
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        let base = if zh { "自动" } else { "Auto" };
        if !detected.trim().is_empty() && !detected.eq_ignore_ascii_case("auto") {
            let det_lbl = QuickTranslatePopup::find_supported_language(detected)
                .map(|e| if zh { e.zh_short } else { e.en_short })
                .unwrap_or(detected);
            return format!("{base}({det_lbl})");
        }
        return base.to_string();
    }
    if QuickTranslatePopup::is_zh_convert_target_code(trimmed) {
        return match trimmed {
            ZH_CONVERT_TARGET_TRAD => if zh { "转繁体" } else { "To Trad" }.to_string(),
            ZH_CONVERT_TARGET_SIMP => if zh { "转简体" } else { "To Simp" }.to_string(),
            _ => if zh { "简繁互转" } else { "Simp/Trad" }.to_string(),
        };
    }
    if let Some(entry) = QuickTranslatePopup::find_supported_language(trimmed) {
        return if zh { entry.zh_short } else { entry.en_short }.to_string();
    }
    trimmed
        .split('-')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_uppercase()
}

/// QT-05: 源语种原生 `TrackPopupMenuEx` 下拉菜单。
pub fn show_source_lang_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_source: &str,
    i18n: &OverlayI18n,
) -> Option<SourceMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_AUTO: usize = 4001;
    const CMD_LANG_BASE: usize = 4100;

    let auto_lbl = to_wide_null(if zh { "自动检测语言" } else { "Auto-detect language" });
    let auto_chk = if current_source.eq_ignore_ascii_case("auto") || current_source.is_empty() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING | auto_chk, CMD_AUTO, PCWSTR(auto_lbl.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (idx, entry) in SUPPORTED_TRANSLATE_LANGUAGES.iter().enumerate() {
        let lbl = to_wide_null(if zh { entry.zh_menu } else { entry.en_menu });
        let chk = if current_source.eq_ignore_ascii_case(entry.code) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_LANG_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    if cmd == CMD_AUTO {
        return Some(SourceMenuChoice::Auto);
    }
    if cmd >= CMD_LANG_BASE && (cmd - CMD_LANG_BASE) < SUPPORTED_TRANSLATE_LANGUAGES.len() {
        return Some(SourceMenuChoice::Lang(
            SUPPORTED_TRANSLATE_LANGUAGES[cmd - CMD_LANG_BASE].code,
        ));
    }
    None
}

/// QT-05: 目标语种原生 `TrackPopupMenuEx` 下拉菜单（智能自动 + 10 语种 + OpenCC 3 项简繁预设 + 打开设置）。
pub fn show_target_lang_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_target: &str,
    i18n: &OverlayI18n,
) -> Option<TargetMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_AUTO: usize = 5001;
    const CMD_LANG_BASE: usize = 5100;
    const CMD_ZH_AUTO: usize = 5201;
    const CMD_ZH_TRAD: usize = 5202;
    const CMD_ZH_SIMP: usize = 5203;
    const CMD_SETTINGS: usize = 5300;

    let auto_lbl = to_wide_null(if zh {
        "智能自动（按设置双向互译）"
    } else {
        "Smart Auto (Bidirectional)"
    });
    let auto_chk = if current_target.eq_ignore_ascii_case("auto") || current_target.is_empty() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING | auto_chk, CMD_AUTO, PCWSTR(auto_lbl.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (idx, entry) in SUPPORTED_TRANSLATE_LANGUAGES.iter().enumerate() {
        let lbl = to_wide_null(if zh { entry.zh_menu } else { entry.en_menu });
        let chk = if current_target.eq_ignore_ascii_case(entry.code) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_LANG_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }

    // OpenCC 3 项离线简繁转换预设
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (cmd_id, code, zh_txt, en_txt) in [
        (
            CMD_ZH_AUTO,
            ZH_CONVERT_TARGET_AUTO,
            "离线简繁互转 · 自动方向 (OpenCC)",
            "Offline Simp/Trad · Auto (OpenCC)",
        ),
        (
            CMD_ZH_TRAD,
            ZH_CONVERT_TARGET_TRAD,
            "离线简体 -> 繁体中文 (OpenCC)",
            "Offline Simplified -> Traditional (OpenCC)",
        ),
        (
            CMD_ZH_SIMP,
            ZH_CONVERT_TARGET_SIMP,
            "离线繁体 -> 简体中文 (OpenCC)",
            "Offline Traditional -> Simplified (OpenCC)",
        ),
    ] {
        let lbl = to_wide_null(if zh { zh_txt } else { en_txt });
        let chk = if current_target == code {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING | chk, cmd_id, PCWSTR(lbl.as_ptr()));
        }
    }

    let set_lbl = to_wide_null(if zh {
        "打开翻译引擎与互译设置..."
    } else {
        "Open Translation Settings..."
    });
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, PCWSTR(set_lbl.as_ptr()));
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    match cmd {
        CMD_AUTO => Some(TargetMenuChoice::Auto),
        CMD_ZH_AUTO => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_AUTO)),
        CMD_ZH_TRAD => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_TRAD)),
        CMD_ZH_SIMP => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_SIMP)),
        CMD_SETTINGS => Some(TargetMenuChoice::OpenSettings),
        _ if cmd >= CMD_LANG_BASE && (cmd - CMD_LANG_BASE) < SUPPORTED_TRANSLATE_LANGUAGES.len() => {
            Some(TargetMenuChoice::Lang(
                SUPPORTED_TRANSLATE_LANGUAGES[cmd - CMD_LANG_BASE].code,
            ))
        }
        _ => None,
    }
}

/// QT-05: 动态翻译引擎原生 `TrackPopupMenuEx` 下拉菜单。
pub fn show_provider_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_engine_id: &str,
    providers: &[QuickTranslateProviderOption],
    i18n: &OverlayI18n,
) -> Option<ProviderMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_PROV_BASE: usize = 6100;
    const CMD_SETTINGS: usize = 6300;

    for (idx, p) in providers.iter().enumerate() {
        let lbl = to_wide_null(&p.label);
        let chk = if p.id.eq_ignore_ascii_case(current_engine_id) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_PROV_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }
    let set_lbl = to_wide_null(if zh {
        "配置翻译引擎..."
    } else {
        "Configure Translation Providers..."
    });
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, PCWSTR(set_lbl.as_ptr()));
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    if cmd == CMD_SETTINGS {
        return Some(ProviderMenuChoice::OpenSettings);
    }
    if cmd >= CMD_PROV_BASE && (cmd - CMD_PROV_BASE) < providers.len() {
        let p = &providers[cmd - CMD_PROV_BASE];
        return Some(ProviderMenuChoice::Select(
            p.id.clone(),
            p.label.clone(),
            p.detail.clone(),
        ));
    }
    None
}

fn draw_dropdown_chevron(rt: &ID2D1RenderTarget, rect: RectF, s: f32, is_rtl: bool, color: ColorF) {
    let cx = if is_rtl {
        rect.left + 7.0 * s
    } else {
        rect.right - 7.0 * s
    };
    let cy = rect.top + rect.height() * 0.5 + 0.5;
    let hw = 3.0 * s;
    draw_line(rt, PointF::new(cx - hw, cy - hw * 0.45), PointF::new(cx, cy + hw * 0.55), 1.25, color);
    draw_line(rt, PointF::new(cx, cy + hw * 0.55), PointF::new(cx + hw, cy - hw * 0.45), 1.25, color);
}

/// QT-08: 使用真实 `ID2D1PathGeometry` 圆弧绘制平滑旋转加载动画（替代静止短直线）。
#[allow(clippy::too_many_arguments)]
fn draw_rotating_arc_spinner_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    phase: f32,
    track_col: ColorF,
    arc_col: ColorF,
    stroke_w: f32,
) {
    draw_ellipse(rt, PointF::new(cx, cy), radius, radius, stroke_w, track_col);
    let Ok(path) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { path.Open() }) else {
        return;
    };
    let sweep = 2.15f32; // ~123 deg arc
    let start = Vector2 {
        x: cx + phase.cos() * radius,
        y: cy + phase.sin() * radius,
    };
    let end = Vector2 {
        x: cx + (phase + sweep).cos() * radius,
        y: cy + (phase + sweep).sin() * radius,
    };
    unsafe {
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok()
            && let Ok(brush) = rt.CreateSolidColorBrush(&color_to_d2d(arc_col), None)
        {
            rt.DrawGeometry(&path, &brush, stroke_w, None);
        }
    }
}

/// 纯 D2D 渲染划词悬浮球 (`Tools3000_SelectionTranslateOrb`)。
#[allow(clippy::too_many_arguments)]
pub fn render_selection_badge_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    hovered: bool,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    _i18n: &OverlayI18n,
) {
    if !bounds.is_valid() {
        return;
    }
    let radius = (bounds.width().min(bounds.height()) * 0.34).max(7.0);
    draw_glass_capsule_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);
    if hovered {
        fill_rounded_rect(
            rt,
            bounds.inset(1.0, 1.0),
            (radius - 1.0).max(4.0),
            palette.accent_soft_bg,
        );
        draw_rounded_rect(
            rt,
            bounds.inset(0.8, 0.8),
            (radius - 0.8).max(4.0),
            1.25,
            palette.accent_border,
        );
    }
    let icon_pad = (bounds.width().min(bounds.height()) * 0.22).max(4.0);
    let icon_rect = bounds.inset(icon_pad, icon_pad);
    let fg = if hovered {
        palette.accent_text
    } else {
        resolve_wcag_accessible_fg(palette.accent, palette.panel_bg, palette)
    };
    render_vector_icon_d2d(gfx, rt, VectorIconId::ActionTranslate, icon_rect, fg, None);
}

/// 纯 D2D 场景渲染：完整 1:1 呈现 `Tools3000_QuickTranslatePopup`（保持既有公开签名不变）。
#[allow(clippy::too_many_arguments)]
pub fn render_quick_translate_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<QuickTranslateHitBox> {
    render_quick_translate_scene_with_scroll_and_extras_d2d(
        gfx,
        rt,
        bounds,
        model,
        &QuickTranslateRenderExtras::default(),
        palette,
        floating_style,
        backdrop,
        i18n,
        0.0,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_quick_translate_scene_with_scroll_and_extras_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    extras: &QuickTranslateRenderExtras,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
    scroll_offset_dip: f32,
) -> (Vec<QuickTranslateHitBox>, f32) {
    let mut hits = Vec::new();
    let mut max_scroll_dip = 0.0f32;
    if !bounds.is_valid() {
        return (hits, max_scroll_dip);
    }
    let s = model.scale.clamp(0.85, 3.0);
    let pad = 14.0 * s;
    let header_h = 40.0 * s;
    let footer_h = 42.0 * s;
    let is_rtl = i18n.is_rtl();
    let radius = (12.0 * s).min(bounds.height() * 0.25);

    draw_themed_window_card_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);

    // 1. 顶栏：[源语种 ▾] [互换] [目标语种 ▾] [引擎 ▾] ... [钉选] [全窗] [关闭]
    let header_top = bounds.top + 8.0 * s;
    let pill_h = 26.0 * s;
    let icon_sz = 26.0 * s;
    let gap = 5.0 * s;

    let src_lbl = short_lang_label_localized(&model.source_lang, &model.detected_source_lang, i18n);
    let dst_lbl = short_lang_label_localized(&model.target_lang, "", i18n);
    let src_w = ((src_lbl.chars().count() as f32) * 8.0 * s + 28.0 * s).clamp(66.0 * s, 114.0 * s);
    let dst_w = ((dst_lbl.chars().count() as f32) * 8.0 * s + 26.0 * s).clamp(58.0 * s, 94.0 * s);

    let mut x = bounds.left + pad;
    let src_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, src_w, pill_h), is_rtl);
    let src_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::SourceLang);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if src_pressed { src_rc.inset(0.6, 0.6) } else { src_rc },
            radius: 7.0 * s,
            label: Some(&src_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SourceLang) || src_pressed,
            active: !model.source_lang.eq_ignore_ascii_case("auto"),
            font_size_dip: 11.8,
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_dropdown_chevron(rt, src_rc, s, is_rtl, palette.secondary_text);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceLang,
        rect: src_rc,
    });
    x += src_w + gap;

    let swap_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, icon_sz, pill_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: swap_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionSwap),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SwapLang),
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SwapLang,
        rect: swap_rc,
    });
    x += icon_sz + gap;

    let dst_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, dst_w, pill_h), is_rtl);
    let dst_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::TargetLang);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if dst_pressed { dst_rc.inset(0.6, 0.6) } else { dst_rc },
            radius: 7.0 * s,
            label: Some(&dst_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::TargetLang) || dst_pressed,
            active: true,
            font_size_dip: 11.8,
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_dropdown_chevron(rt, dst_rc, s, is_rtl, palette.accent_text);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::TargetLang,
        rect: dst_rc,
    });
    x += dst_w + gap;

    let close_x = bounds.right - pad - icon_sz;
    let open_x = close_x - gap - icon_sz;
    let pin_x = open_x - gap - icon_sz;

    let eng_avail = (pin_x - gap - x).max(0.0);
    if eng_avail >= 48.0 * s {
        let eng_w = eng_avail.min(110.0 * s);
        let eng_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, eng_w, pill_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: eng_rc,
                radius: 7.0 * s,
                label: Some(&model.engine_label),
                hovered: model.hovered == Some(QuickTranslateHitTarget::EngineSelector),
                font_size_dip: 11.8,
                ..Default::default()
            },
            palette,
            i18n,
        );
        draw_dropdown_chevron(rt, eng_rc, s, is_rtl, palette.secondary_text);
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::EngineSelector,
            rect: eng_rc,
        });
    }

    for (tx, target, icon, active) in [
        (pin_x, QuickTranslateHitTarget::Pin, VectorIconId::ActionPin, model.pinned),
        (open_x, QuickTranslateHitTarget::OpenFullWindow, VectorIconId::ActionExternalLink, false),
        (close_x, QuickTranslateHitTarget::Close, VectorIconId::ActionClose, false),
    ] {
        let brc = rtl_rect(bounds, RectF::from_xywh(tx, header_top, icon_sz, pill_h), is_rtl);
        let pressed = extras.pressed_target == Some(target);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: if pressed { brc.inset(0.6, 0.6) } else { brc },
                radius: 7.0 * s,
                icon: Some(icon),
                hovered: model.hovered == Some(target) || pressed,
                active,
                icon_size_dip: 14.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox { target, rect: brc });
    }

    let div_y = bounds.top + header_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, div_y),
        PointF::new(bounds.right - pad, div_y),
        1.0,
        palette.divider,
    );

    // 2. 主体区
    let footer_top = bounds.bottom - footer_h;
    let body_left = bounds.left + pad;
    let body_w = (bounds.width() - pad * 2.0).max(80.0);
    let mut cur_y = div_y + 8.0 * s;

    // QT-09: 悬停引擎标签时在顶部分割线下展示供应商详情小提示条
    if model.hovered == Some(QuickTranslateHitTarget::EngineSelector)
        && !extras.provider_detail.trim().is_empty()
    {
        let tip_rc = RectF::from_xywh(body_left, cur_y, body_w, 20.0 * s);
        fill_rounded_rect(rt, tip_rc, 5.0 * s, palette.accent_soft_bg);
        if let Ok(tfmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            11.8,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tip_lbl = format!("{}: {}", i18n.tr("当前引擎", "Provider"), extras.provider_detail);
            draw_dwrite_text(rt, &tip_lbl, &tfmt, tip_rc.inset(8.0 * s, 0.0), palette.accent_text);
        }
        cur_y += 24.0 * s;
    }

    // 2a. 可折叠原文区
    let src_card_h = if model.source_expanded {
        66.0 * s
    } else {
        32.0 * s
    };
    let src_card = RectF::from_xywh(body_left, cur_y, body_w, src_card_h);
    fill_rounded_rect(rt, src_card, 8.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, src_card, 8.0 * s, 1.0, palette.chip_border);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceExpandToggle,
        rect: src_card,
    });

    if let Ok(src_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        model.source_expanded,
        i18n,
    ) {
        let src_col = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        let hint_lbl = if model.source_expanded {
            model.source_text.clone()
        } else if model.source_text.chars().count() > 36 {
            let short: String = model.source_text.chars().take(34).collect();
            format!("{short}... · {}", i18n.tr("点击展开原文", "Click to expand source"))
        } else if model.source_text.is_empty() {
            i18n.tr("点击展开原文", "Click to expand source")
        } else {
            model.source_text.clone()
        };
        draw_dwrite_text(rt, &hint_lbl, &src_fmt, src_card.inset(9.0 * s, 4.0 * s), src_col);
    }
    cur_y += src_card_h + 8.0 * s;

    // 2b. 译文区 / Loading 弧形动画 / Error + 重试按钮
    let min_dict_h = if model.dictionary.is_some() { 64.0 * s } else { 0.0 };
    let max_trans_bottom = (footer_top
        - 8.0 * s
        - if min_dict_h > 0.0 {
            min_dict_h + 10.0 * s
        } else {
            0.0
        })
    .max(cur_y + 38.0 * s);
    let max_trans_h = (max_trans_bottom - cur_y).max(38.0 * s);

    let trans_bottom = match model.state {
        QuickTranslatePopupState::Loading => {
            let trans_rect = RectF::new(
                body_left,
                cur_y,
                body_left + body_w,
                (cur_y + 42.0 * s).min(max_trans_bottom),
            );
            let cx = if is_rtl {
                trans_rect.right - 14.0 * s
            } else {
                trans_rect.left + 12.0 * s
            };
            let cy = trans_rect.top + 15.0 * s;
            draw_rotating_arc_spinner_d2d(
                gfx,
                rt,
                cx,
                cy,
                6.8 * s,
                model.spinner_phase,
                palette.accent_soft_bg,
                palette.accent,
                2.2 * s.min(1.5),
            );

            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                13.5,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let text_rc = if is_rtl {
                    RectF::new(
                        trans_rect.left,
                        trans_rect.top + 4.0 * s,
                        trans_rect.right - 28.0 * s,
                        trans_rect.bottom,
                    )
                } else {
                    RectF::new(
                        trans_rect.left + 28.0 * s,
                        trans_rect.top + 4.0 * s,
                        trans_rect.right,
                        trans_rect.bottom,
                    )
                };
                let fg =
                    resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &i18n.tr("正在翻译...", "Translating..."), &fmt, text_rc, fg);
            }
            trans_rect.bottom
        }
        QuickTranslatePopupState::Error => {
            let err_txt = if model.error_message.is_empty() {
                i18n.tr("翻译失败", "Translation failed")
            } else {
                model.error_message.clone()
            };
            let retry_h = 28.0 * s;
            let err_text_max_h = (max_trans_h - retry_h - 10.0 * s).max(28.0 * s);
            let text_used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                12.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) = measure_text_size_dip(&gfx.dwrite_factory, &err_txt, &fmt, body_w);
                let h = (th + 8.0 * s).clamp(28.0 * s, err_text_max_h);
                let err_rc = RectF::new(body_left, cur_y, body_left + body_w, cur_y + h);
                draw_dwrite_text(rt, &err_txt, &fmt, err_rc, palette.danger_text);
                h
            } else {
                32.0 * s
            };

            // QT-03 核心修复：Error 态显式绘制带刷新图标的「重试 / Retry」胶囊按钮并写入命中框
            let retry_lbl = i18n.tr("重试", "Retry");
            let retry_w = 88.0 * s;
            let retry_y = cur_y + text_used_h + 6.0 * s;
            let retry_rc = rtl_rect(
                bounds,
                RectF::from_xywh(body_left, retry_y, retry_w, retry_h),
                is_rtl,
            );
            let retry_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::Retry);
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: if retry_pressed {
                        retry_rc.inset(0.6, 0.6)
                    } else {
                        retry_rc
                    },
                    radius: 7.0 * s,
                    icon: Some(VectorIconId::ActionRefresh),
                    label: Some(&retry_lbl),
                    hovered: model.hovered == Some(QuickTranslateHitTarget::Retry) || retry_pressed,
                    active: true,
                    accent_override: Some(palette.accent),
                    font_size_dip: 12.0,
                    icon_size_dip: 13.5 * s.min(1.2),
                    ..Default::default()
                },
                palette,
                i18n,
            );
            hits.push(QuickTranslateHitBox {
                target: QuickTranslateHitTarget::Retry,
                rect: retry_rc,
            });
            retry_rc.bottom + 4.0 * s
        }
        QuickTranslatePopupState::Ready | QuickTranslatePopupState::Hidden => {
            let out_txt = if model.translated_text.is_empty() {
                model.source_text.as_str()
            } else {
                model.translated_text.as_str()
            };
            let used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                14.0,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) =
                    measure_text_size_dip(&gfx.dwrite_factory, out_txt, &fmt, body_w - 8.0 * s);
                let full_h = th + 12.0 * s;
                let h = full_h.clamp(38.0 * s, max_trans_h);
                let overflow = (full_h - h).max(0.0);
                max_scroll_dip = overflow;
                let has_sb = overflow > 0.5;
                let text_w = if has_sb { body_w - 9.0 * s } else { body_w };
                let text_l = if has_sb && is_rtl {
                    body_left + 9.0 * s
                } else {
                    body_left
                };
                let clamped_scroll = scroll_offset_dip.clamp(0.0, overflow);
                let trans_rect = RectF::new(text_l, cur_y, text_l + text_w, cur_y + h);
                let draw_rect = RectF::new(
                    text_l,
                    cur_y - clamped_scroll,
                    text_l + text_w,
                    cur_y - clamped_scroll + full_h.max(h),
                );
                let body_fg =
                    resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                unsafe {
                    rt.PushAxisAlignedClip(
                        &rect_f_to_d2d(trans_rect),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                }
                draw_dwrite_text(rt, out_txt, &fmt, draw_rect, body_fg);
                unsafe {
                    rt.PopAxisAlignedClip();
                }

                // QT-08: 长译文视口右侧绘制 4dip 圆角半透明滚动条滑块
                if has_sb {
                    let sb_w = 4.0 * s;
                    let sb_x = if is_rtl {
                        body_left + 1.0 * s
                    } else {
                        body_left + body_w - sb_w
                    };
                    fill_rounded_rect(
                        rt,
                        RectF::from_xywh(sb_x, cur_y, sb_w, h),
                        sb_w * 0.5,
                        palette.divider.with_alpha(0.35),
                    );
                    let ratio = (h / full_h.max(1.0)).clamp(0.14, 1.0);
                    let thumb_h = (h * ratio).max(20.0 * s);
                    let prog = (clamped_scroll / overflow.max(1.0)).clamp(0.0, 1.0);
                    fill_rounded_rect(
                        rt,
                        RectF::from_xywh(sb_x, cur_y + (h - thumb_h) * prog, sb_w, thumb_h),
                        sb_w * 0.5,
                        palette.secondary_text.with_alpha(0.58),
                    );
                }
                h
            } else {
                42.0 * s
            };
            cur_y + used_h
        }
    };

    // 2c. 词典卡片
    if let Some(ref dict) = model.dictionary {
        let dict_top = trans_bottom + 8.0 * s;
        let dict_h = (footer_top - 10.0 * s - dict_top).clamp(64.0 * s, 112.0 * s);
        let dict_rc = RectF::from_xywh(body_left, dict_top, body_w, dict_h);
        fill_rounded_rect(rt, dict_rc, 8.0 * s, palette.chip_bg);
        draw_rounded_rect(rt, dict_rc, 8.0 * s, 1.0, palette.chip_border);

        let dict_title = i18n.tr("词典释义", "Dictionary");
        let badge_rc = rtl_rect(
            dict_rc,
            RectF::from_xywh(dict_rc.left + 8.0 * s, dict_rc.top + 6.0 * s, 72.0 * s, 20.0 * s),
            is_rtl,
        );
        draw_badge_pill_d2d(
            gfx,
            rt,
            badge_rc,
            5.0 * s,
            &dict_title,
            palette.accent_soft_bg,
            Some(palette.accent_border),
            palette.accent_text,
            11.8,
            i18n,
        );
        if let Ok(dfmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            let head_line = format!("{} {}  {}", dict.word, dict.phonetic, dict.part_of_speech);
            let head_rc = rtl_rect(
                dict_rc,
                RectF::from_xywh(
                    dict_rc.left + 86.0 * s,
                    dict_rc.top + 6.0 * s,
                    (dict_rc.width() - 94.0 * s).max(40.0),
                    20.0 * s,
                ),
                is_rtl,
            );
            draw_dwrite_text(rt, head_line.trim(), &dfmt, head_rc, fg);
        }
        if let Ok(def_fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        ) {
            let mut def_txt = dict.definitions.join(" ; ");
            if dict_h >= 82.0 * s && !dict.examples.is_empty() {
                def_txt.push('\n');
                def_txt.push_str(&dict.examples[0]);
            }
            let def_rc = RectF::new(
                dict_rc.left + 8.0 * s,
                dict_rc.top + 28.0 * s,
                dict_rc.right - 8.0 * s,
                dict_rc.bottom - 4.0 * s,
            );
            let sec_fg =
                resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
            draw_dwrite_text(rt, &def_txt, &def_fmt, def_rc, sec_fg);
        }
    }

    // 3. 底栏分割线 + 操作按钮
    draw_line(
        rt,
        PointF::new(bounds.left + pad, footer_top),
        PointF::new(bounds.right - pad, footer_top),
        1.0,
        palette.divider,
    );
    let btn_y = footer_top + (footer_h - 28.0 * s) * 0.5;
    let btn_h = 28.0 * s;

    let mut fx = bounds.left + pad;
    let speak_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: speak_rc,
            radius: 7.0 * s,
            icon: Some(if model.tts_speaking {
                VectorIconId::ActionSpeakerMuted
            } else {
                VectorIconId::ActionSpeaker
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SpeakTts),
            active: model.tts_speaking,
            icon_size_dip: 15.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SpeakTts,
        rect: speak_rc,
    });
    fx += 28.0 * s + gap;

    let vocab_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: vocab_rc,
            radius: 7.0 * s,
            icon: Some(if model.in_vocab {
                VectorIconId::ActionStarFilled
            } else {
                VectorIconId::ActionStar
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::ToggleVocab),
            active: model.in_vocab,
            accent_override: model.in_vocab.then_some(ColorF::from_hex(0xF59E0B, 1.0)),
            icon_size_dip: 15.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::ToggleVocab,
        rect: vocab_rc,
    });
    fx += 28.0 * s + gap;

    // 右侧：复制译文按钮
    let copy_lbl = if model.copied_feedback {
        i18n.tr("已复制", "Copied!")
    } else {
        i18n.tr("复制译文", "Copy Translation")
    };
    let copy_w = if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let (tw, _) = measure_text_size_dip(&gfx.dwrite_factory, &copy_lbl, &fmt, 148.0 * s);
        (tw + 36.0 * s).clamp(80.0 * s, 148.0 * s)
    } else {
        98.0 * s
    };
    let copy_left_ltr = bounds.right - pad - copy_w;
    let copy_rc = rtl_rect(
        bounds,
        RectF::from_xywh(copy_left_ltr, btn_y, copy_w, btn_h),
        is_rtl,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: copy_rc,
            radius: 7.0 * s,
            icon: Some(if model.copied_feedback {
                VectorIconId::ActionCheck
            } else {
                VectorIconId::ActionCopy
            }),
            label: Some(&copy_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::CopyTranslation),
            active: true,
            font_size_dip: 12.0,
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::CopyTranslation,
        rect: copy_rc,
    });

    // QT-03: 简繁模式或可原位替换场景下，在底栏左侧绘制「替换原文」按钮；否则绘制「简繁转换」按钮
    let show_replace = extras.zh_convert_mode || extras.can_replace_in_place;
    let avail_mid = (copy_left_ltr - gap - fx).max(0.0);
    if show_replace && avail_mid >= 68.0 * s {
        let rep_lbl = i18n.tr("替换原文", "Replace");
        let rep_w = ((rep_lbl.chars().count() as f32) * 11.0 * s + 28.0 * s)
            .clamp(78.0 * s, avail_mid.min(124.0 * s));
        let rep_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, rep_w, btn_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: rep_rc,
                radius: 7.0 * s,
                icon: Some(VectorIconId::TextReplaceEdit),
                label: Some(&rep_lbl),
                hovered: model.hovered == Some(QuickTranslateHitTarget::ReplaceText),
                active: true,
                accent_override: Some(palette.accent),
                font_size_dip: 11.8,
                icon_size_dip: 13.5 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::ReplaceText,
            rect: rep_rc,
        });
        fx += rep_w + gap;
    }

    let remain_mid = (copy_left_ltr - gap - fx).max(0.0);
    if remain_mid >= 60.0 * s {
        let zh_lbl = i18n.tr("简繁转换", "Simp / Trad");
        let zh_w = ((zh_lbl.chars().count() as f32) * 8.0 * s + 16.0 * s)
            .clamp(62.0 * s, remain_mid.min(126.0 * s));
        let zh_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, zh_w, btn_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: zh_rc,
                radius: 7.0 * s,
                label: Some(&zh_lbl),
                hovered: model.hovered == Some(QuickTranslateHitTarget::ZhConvert),
                active: model.is_traditional_chinese || extras.zh_convert_mode,
                font_size_dip: 11.8,
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::ZhConvert,
            rect: zh_rc,
        });
    }

    (hits, max_scroll_dip)
}

const TIMER_ID_ORB_AUTOHIDE: usize = 0x30D1;
const TIMER_ID_ORB_FADE: usize = 0x30D2;

/// 1. 划词悬浮球触发按钮 (`Tools3000_SelectionTranslateOrb`)。
#[derive(Debug, Clone)]
pub struct SelectionTranslateBadge {
    pub visible: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub fade_alpha: u8,
    pub rect: RectI,
    pub anchor_pt: (i32, i32),
    pub selected_text: String,
    pub hwnd_raw: usize,
}

impl Default for SelectionTranslateBadge {
    fn default() -> Self {
        Self {
            visible: false,
            hovered: false,
            pressed: false,
            fade_alpha: 248,
            rect: RectI::from_xywh(400, 300, 32, 32),
            anchor_pt: (400, 300),
            selected_text: String::new(),
            hwnd_raw: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionBadgeClickOutcome {
    OpenDirectPopup { pt: (i32, i32), text: String },
    NotifyOrbClicked { x: i32, y: i32 },
}

impl SelectionTranslateBadge {
    pub fn show_near_selection(
        &mut self,
        anchor_pt: (i32, i32),
        work_area: RectI,
        selected_text: &str,
    ) {
        let scale = overlay_effective_scale_for_point(anchor_pt);
        let size = (32.0 * scale).round().clamp(28.0, 56.0) as i32;
        let offset = (12.0 * scale).round() as i32;
        let effective_work = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_at_point(anchor_pt)
        };
        self.rect =
            place_popup_near_cursor(anchor_pt, (size, size), (offset, offset), effective_work, 6);
        self.anchor_pt = anchor_pt;
        self.selected_text = QuickTranslatePopup::sanitize_and_trim_input(selected_text, 4000);
        self.hovered = false;
        self.pressed = false;
        self.fade_alpha = 248;
        self.visible = true;
        let _ = self.render_badge();
        self.arm_auto_hide_timer(SelectionTranslateTrigger::AUTO_HIDE_DELAY_MS);
        self.notify_orb_rect(true);
    }

    pub(super) fn arm_auto_hide_timer(&self, delay_ms: u32) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_FADE);
            let _ = SetTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE, delay_ms.max(200), None);
        }
    }

    pub(super) fn pause_auto_hide_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE);
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_FADE);
        }
    }

    pub(super) fn start_fade_out_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE);
            let _ = SetTimer(Some(hwnd), TIMER_ID_ORB_FADE, 16, None);
        }
    }

    fn notify_orb_rect(&self, visible: bool) {
        if !OverlayIpcClient::global().has_pipe_session() {
            return;
        }
        let _ = OverlayIpcClient::global().notify_host(
            "translate.orbRectChanged",
            json!({
                "visible": visible,
                "hwnd": self.hwnd_raw,
                "rect": {
                    "left": self.rect.left,
                    "top": self.rect.top,
                    "right": self.rect.right,
                    "bottom": self.rect.bottom
                }
            }),
        );
    }

    pub fn render_badge(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SELECTION_TRANSLATE_BADGE,
            "Tools3000 Selection Translate Orb",
            Some(selection_badge_wnd_proc),
            IDC_HAND,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let hovered = self.hovered || self.pressed;
        let alpha = self.fade_alpha.max(1);
        let i18n = crate::overlay_i18n::OverlayI18n::global();
        present_layered_glass_d2d_window(
            "selection_translate_badge",
            hwnd,
            rect,
            10,
            alpha,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                render_selection_badge_scene_d2d(
                    gfx, rt, bounds, hovered, palette, style, bg_ctx, i18n,
                );
            },
        )
    }

    pub fn hide(&mut self) {
        self.pause_auto_hide_timer();
        self.pressed = false;
        self.hovered = false;
        if self.visible {
            self.visible = false;
            hide_native_window("selection_translate_badge", self.hwnd_raw);
            self.notify_orb_rect(false);
        }
    }

    pub fn build_selection_orb_clicked_payload(x: i32, y: i32) -> serde_json::Value {
        json!({ "x": x, "y": y })
    }

    pub fn handle_click(&mut self) -> SelectionBadgeClickOutcome {
        let pt = self.anchor_pt;
        let trimmed = self.selected_text.trim().to_string();
        self.hide();
        if trimmed.is_empty() {
            SelectionBadgeClickOutcome::NotifyOrbClicked { x: pt.0, y: pt.1 }
        } else {
            SelectionBadgeClickOutcome::OpenDirectPopup { pt, text: trimmed }
        }
    }
}

pub(super) fn is_single_lookup_word(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && t.len() <= 40
        && !t.contains(char::is_whitespace)
        && t.chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}

pub(super) fn write_text_to_clipboard_utf16(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * size_of::<u16>();
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

pub(super) fn build_convert_chinese_script_payload(text: &str, to_trad: bool) -> serde_json::Value {
    json!({
        "text": text,
        "toTraditional": to_trad,
        "target": if to_trad { "zh-TW" } else { "zh-CN" },
    })
}

pub(super) fn parse_dictionary_response(
    resp: &serde_json::Value,
    fallback_word: &str,
) -> Option<QuickDictionaryEntry> {
    let ok = resp
        .get("success")
        .or_else(|| resp.get("ok"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if !ok {
        return None;
    }
    let word = resp
        .get("word")
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_word)
        .to_string();

    let phonetic_flat = resp.get("phonetic").and_then(|v| v.as_str()).unwrap_or("").trim();
    let phonetic_us = resp.get("phoneticUs").and_then(|v| v.as_str()).unwrap_or("").trim();
    let phonetic_uk = resp.get("phoneticUk").and_then(|v| v.as_str()).unwrap_or("").trim();
    let phonetic = if !phonetic_flat.is_empty() {
        phonetic_flat.to_string()
    } else if !phonetic_us.is_empty() && !phonetic_uk.is_empty() && phonetic_us != phonetic_uk {
        format!("US {phonetic_us}  UK {phonetic_uk}")
    } else if !phonetic_us.is_empty() {
        phonetic_us.to_string()
    } else {
        phonetic_uk.to_string()
    };

    let mut part_of_speech = resp
        .get("partOfSpeech")
        .or_else(|| resp.get("pos"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let collect_strs = |key: &str| -> Vec<String> {
        resp.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut definitions = collect_strs("definitions");
    let mut examples = collect_strs("examples");

    if let Some(meanings) = resp.get("meanings").and_then(|v| v.as_array()) {
        let multi_meaning = meanings.len() > 1;
        for m in meanings {
            let m_pos = m
                .get("partOfSpeech")
                .or_else(|| m.get("pos"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if part_of_speech.is_empty() && !m_pos.is_empty() {
                part_of_speech = m_pos.to_string();
            }
            if let Some(defs) = m.get("definitions").and_then(|v| v.as_array()) {
                for d in defs {
                    if let Some(ds) = d.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        if multi_meaning && !m_pos.is_empty() {
                            definitions.push(format!("[{m_pos}] {ds}"));
                        } else {
                            definitions.push(ds.to_string());
                        }
                    }
                }
            }
            if let Some(exs) = m.get("examples").and_then(|v| v.as_array()) {
                for ex in exs {
                    if let Some(es) = ex.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        examples.push(es.to_string());
                    }
                }
            }
        }
    }

    if phonetic.is_empty() && definitions.is_empty() {
        return None;
    }
    Some(QuickDictionaryEntry {
        word,
        phonetic,
        part_of_speech,
        definitions,
        examples,
    })
}

pub(super) unsafe extern "system" fn selection_badge_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_HAND) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.pause_auto_hide_timer();
                if !g.hovered || g.fade_alpha < 248 {
                    g.hovered = true;
                    g.fade_alpha = 248;
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                if g.hovered {
                    g.hovered = false;
                    if g.visible {
                        let _ = g.render_badge();
                    }
                }
                if g.visible && !g.pressed {
                    g.arm_auto_hide_timer(SelectionTranslateTrigger::AUTO_HIDE_AFTER_LEAVE_MS);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.pause_auto_hide_timer();
                g.pressed = true;
                let _ = g.render_badge();
            }
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_selection_translate_badge().lock()
                && g.pressed
            {
                g.pressed = false;
                if g.visible {
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let outcome = global_selection_translate_badge()
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.pressed = false;
                    let w = g.rect.width().max(1);
                    let h = g.rect.height().max(1);
                    let inside = x >= -4 && x <= w + 4 && y >= -4 && y <= h + 4;
                    if inside {
                        Some(g.handle_click())
                    } else {
                        if g.visible {
                            let _ = g.render_badge();
                            g.arm_auto_hide_timer(
                                SelectionTranslateTrigger::AUTO_HIDE_AFTER_LEAVE_MS,
                            );
                        }
                        None
                    }
                });
            match outcome {
                Some(SelectionBadgeClickOutcome::OpenDirectPopup { pt, text }) => {
                    if let Ok(mut qt) = global_quick_translate_popup().lock() {
                        let work = query_monitor_work_area_at_point(pt);
                        qt.show_at_cursor(&text, pt, work);
                    }
                }
                Some(SelectionBadgeClickOutcome::NotifyOrbClicked { x, y })
                    if OverlayIpcClient::global().has_pipe_session() =>
                {
                    let _ = OverlayIpcClient::global().notify_host(
                        "translate.selectionOrbClicked",
                        SelectionTranslateBadge::build_selection_orb_clicked_payload(x, y),
                    );
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_ORB_AUTOHIDE => {
            if let Ok(g) = global_selection_translate_badge().lock()
                && g.visible
                && !g.hovered
                && !g.pressed
            {
                g.start_fade_out_timer();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_ORB_FADE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                if !g.visible || g.hovered || g.pressed {
                    g.pause_auto_hide_timer();
                } else if g.fade_alpha <= 24 {
                    g.hide();
                } else {
                    g.fade_alpha = g.fade_alpha.saturating_sub(24);
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
