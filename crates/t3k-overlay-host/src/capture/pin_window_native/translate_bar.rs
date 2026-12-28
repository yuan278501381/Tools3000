//! 贴图原位翻译控制条 (`pin_window_native/translate_bar.rs`)。
//!
//! 1:1 复刻 `Tools3000_PinTranslateBarWindow`（高 `30 DIP`、圆角 `10 DIP`）：
//! - 分段切换「原文 / 译文 / 双语对照」；
//! - 源语 -> 目标语微标（点击目标语弹出/切换目标语言并触发重译）；
//! - 复制全部译文按钮 + 关闭按钮；
//! - 自动避让备注字幕条与悬浮工具栏，全面接入 16 语种与 RTL 镜像。

use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, LoadCursorW, PostMessageW,
    SW_HIDE, SetCursor, ShowWindow, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETCURSOR,
};

const WM_APP_DEFERRED_TRANSLATE_BAR_D2D: u32 = 0x8000 + 0x252;

use super::{
    CLASS_PIN_TRANSLATE_BAR, PinBatchRestoreCtx, lookup_pin_id_by_hwnd, register_hwnd_pin_id,
    unregister_hwnd_pin_id,
};
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::pin_windows::{
    PinHostInstance, copy_pin_translated_text, hide_pin_translate_bar, pin_registry,
    query_work_area_for_rect, set_pin_translate_mode, start_pin_inplace_translate,
};
use crate::native_win::{
    compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

const BAR_HEIGHT_DIP: f32 = 30.0;
const BAR_RADIUS_DIP: f32 = 10.0;
const TARGET_LANG_CYCLE: &[&str] = &[
    "zh-CN", "en-US", "ja-JP", "ko-KR", "zh-TW", "de-DE", "fr-FR", "es-ES", "ru-RU", "ar-SA",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TranslateBarBtnKind {
    ModeSource,
    ModeTranslated,
    ModeBilingual,
    TargetLang,
    CopyAll,
    Close,
}

#[derive(Clone)]
pub(crate) struct TranslateBarButton {
    pub kind: TranslateBarBtnKind,
    pub rect: RectF,
    pub label: String,
    pub icon: Option<VectorIconId>,
    pub active: bool,
    pub danger: bool,
}

fn short_lang_badge(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "auto" {
        return "AUTO".to_string();
    }
    match lower.as_str() {
        "zh-cn" | "zh" => "ZH".to_string(),
        "zh-tw" | "zh-hk" => "ZH-TW".to_string(),
        "en-us" | "en" | "en-gb" => "EN".to_string(),
        "ja-jp" | "ja" => "JA".to_string(),
        "ko-kr" | "ko" => "KO".to_string(),
        "de-de" | "de" => "DE".to_string(),
        "fr-fr" | "fr" => "FR".to_string(),
        "es-es" | "es" => "ES".to_string(),
        "ru-ru" | "ru" => "RU".to_string(),
        "ar-sa" | "ar" => "AR".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

pub(crate) fn compute_translate_bar_buttons(
    inst: &PinHostInstance,
    scale: f32,
    rtl: bool,
) -> (Vec<TranslateBarButton>, f32, i32, i32) {
    let i18n = OverlayI18n::global();
    let pad_x = (5.0 * scale).round();
    let pad_y = (3.0 * scale).round();
    let gap = (3.0 * scale).round();
    let sep_w = (9.0 * scale).round();
    let btn_h = ((BAR_HEIGHT_DIP - 6.0) * scale).round();
    let bar_h = (BAR_HEIGHT_DIP * scale).round() as i32;

    let src_badge = short_lang_badge(&inst.translate_state.source_lang);
    let dst_badge = short_lang_badge(&inst.translate_bar.target_lang);
    let lang_pill = if inst.translate_state.pending {
        i18n.tr("正在翻译...", "Translating...")
    } else if rtl {
        format!("{dst_badge} <- {src_badge}")
    } else {
        format!("{src_badge} -> {dst_badge}")
    };

    let measure_w = |text: &str, min_w: f32| -> f32 {
        let approx = text
            .chars()
            .map(|c| if c.is_ascii() { 7.4 } else { 12.8 })
            .sum::<f32>()
            * scale
            + 16.0 * scale;
        approx.max(min_w * scale).round()
    };

    let mode = inst.translate_state.mode;
    let mut specs = vec![
        (
            TranslateBarBtnKind::ModeSource,
            i18n.tr("原文", "Original"),
            None,
            matches!(mode, InPlaceTranslateMode::Source),
            false,
            measure_w(&i18n.tr("原文", "Original"), 44.0),
        ),
        (
            TranslateBarBtnKind::ModeTranslated,
            i18n.tr("译文", "Translate"),
            None,
            matches!(mode, InPlaceTranslateMode::Translated),
            false,
            measure_w(&i18n.tr("译文", "Translate"), 44.0),
        ),
        (
            TranslateBarBtnKind::ModeBilingual,
            i18n.tr("双语", "Bilingual"),
            None,
            matches!(mode, InPlaceTranslateMode::Bilingual),
            false,
            measure_w(&i18n.tr("双语", "Bilingual"), 44.0),
        ),
        (
            TranslateBarBtnKind::TargetLang,
            lang_pill.clone(),
            None,
            false,
            false,
            measure_w(&lang_pill, 68.0),
        ),
        (
            TranslateBarBtnKind::CopyAll,
            String::new(),
            Some(VectorIconId::ActionCopy),
            false,
            false,
            (24.0 * scale).round(),
        ),
        (
            TranslateBarBtnKind::Close,
            String::new(),
            Some(VectorIconId::ActionClose),
            false,
            true,
            (24.0 * scale).round(),
        ),
    ];

    let _ = &mut specs;
    let mut btns = Vec::with_capacity(specs.len());
    let mut x = pad_x;
    let mut sep_x = 0.0f32;
    for (idx, (kind, label, icon, active, danger, bw)) in specs.into_iter().enumerate() {
        if idx == 3 {
            sep_x = x + sep_w * 0.5;
            x += sep_w;
        }
        btns.push(TranslateBarButton {
            kind,
            rect: RectF::new(x, pad_y, x + bw, pad_y + btn_h),
            label,
            icon,
            active,
            danger,
        });
        x += bw + gap;
    }

    let total_w = (x - gap + pad_x).round() as i32;
    if rtl {
        let fw = total_w as f32;
        for b in &mut btns {
            b.rect = RectF::new(fw - b.rect.right, b.rect.top, fw - b.rect.left, b.rect.bottom);
        }
        sep_x = fw - sep_x;
    }
    (btns, sep_x, total_w, bar_h)
}

fn compute_translate_bar_placement(
    inst: &PinHostInstance,
    bar_w: i32,
    bar_h: i32,
    work_override: Option<RectI>,
) -> RectI {
    let work = work_override.unwrap_or_else(|| query_work_area_for_rect(inst.rect));
    let x = (inst.rect.left + (inst.rect.width() - bar_w) / 2)
        .clamp(work.left + 6, (work.right - bar_w - 6).max(work.left + 6));
    let mut y = inst.rect.bottom + 6;
    if inst.note_caption.visible && !inst.note_caption.caption.trim().is_empty() {
        y = inst.note_caption.rect.bottom.max(inst.rect.bottom + 36) + 6;
    }
    if inst.floating_bar.visible && inst.floating_bar.anchor_rect.top >= inst.rect.bottom {
        let cand = RectI::from_xywh(x, y, bar_w, bar_h);
        if cand.intersects(inst.floating_bar.anchor_rect) {
            y = inst.floating_bar.anchor_rect.bottom + 6;
        }
    }
    if y + bar_h > work.bottom - 6 {
        y = (inst.rect.top - bar_h - 6).max(work.top + 6);
    }
    RectI::from_xywh(x, y, bar_w, bar_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_translate_bar_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    bw: f32,
    bh: f32,
    radius: f32,
    ui_scale: f32,
    sep_x: f32,
    btns: &[TranslateBarButton],
    hov_idx: Option<usize>,
) {
    draw_themed_card_with_backdrop_d2d(rt, bw, bh, radius, palette, style, bg_ctx);
    draw_separator(rt, sep_x, 6.0 * ui_scale, bh - 6.0 * ui_scale, 0.9, palette.is_dark);

    for (idx, btn) in btns.iter().enumerate() {
        let is_hov = hov_idx == Some(idx);
        draw_button_pill(
            rt,
            btn.rect,
            7.0 * ui_scale,
            &ButtonPillState {
                is_hovered: is_hov,
                is_active: btn.active,
                is_danger: btn.danger,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let fg = if btn.danger && is_hov {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else if btn.active {
            palette.accent
        } else {
            palette.primary_text
        };
        if let Some(icon) = btn.icon {
            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                btn.rect,
                fg,
                Some(1.55 * ui_scale),
            );
        } else {
            draw_themed_text_d2d(
                gfx,
                rt,
                &btn.label,
                btn.rect,
                fg,
                12.0,
                if btn.active {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                TextAlign::Center,
                TextParaAlign::Center,
            );
        }
    }
}

/// 同步贴图原位翻译控制条 `Tools3000_PinTranslateBarWindow`。
pub fn sync_pin_translate_bar_window(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_translate_bar_window_ex(inst, true)
}

/// 可选是否实时捕获桌面毛玻璃背板的翻译控制条同步入口。
pub fn sync_pin_translate_bar_window_ex(
    inst: &mut PinHostInstance,
    capture_backdrop: bool,
) -> Result<(), String> {
    if !inst.translate_bar.visible || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_tr_{}", inst.pin_id),
            inst.translate_bar.hwnd_raw,
        );
        return Ok(());
    }

    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.bottom,
    ))
    .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let (btns, sep_x, bar_w, bar_h) = compute_translate_bar_buttons(inst, ui_scale, rtl);
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, None);
    inst.translate_bar.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.translate_bar.hwnd_raw,
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(pin_translate_bar_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = if capture_backdrop {
        Some(make_backdrop_query(rect, &snap))
    } else {
        None
    };
    let hov_idx = inst.translate_bar.hovered_button;
    let radius = BAR_RADIUS_DIP * ui_scale;

    present_layered_glass_d2d_window(
        &format!("pin_tr_{}", inst.pin_id),
        hwnd,
        rect,
        radius.round() as i32,
        248,
        true,
        bq.as_ref(),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_translate_bar_scene_d2d(
                gfx,
                rt,
                palette,
                style,
                bg_ctx,
                bar_w as f32,
                bar_h as f32,
                radius,
                ui_scale,
                sep_x,
                &btns,
                hov_idx,
            );
        },
    )
}

/// 50ms 账本重建专用的高速翻译条建窗与异步 D2D 渲染（零 D2D/DWrite/GDI 阻塞）。
pub fn sync_pin_translate_bar_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_translate_bar_window_fast_with_work(inst, None)
}

/// 支持批量重建复用显示器工作区的翻译条高速建窗入口。
pub(crate) fn sync_pin_translate_bar_window_fast_with_work(
    inst: &mut PinHostInstance,
    work_override: Option<RectI>,
) -> Result<(), String> {
    if !inst.translate_bar.visible || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_tr_{}", inst.pin_id),
            inst.translate_bar.hwnd_raw,
        );
        return Ok(());
    }
    let bar_w = 280;
    let bar_h = 30;
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, work_override);
    inst.translate_bar.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.translate_bar.hwnd_raw,
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(pin_translate_bar_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            WM_APP_DEFERRED_TRANSLATE_BAR_D2D,
            WPARAM(0),
            LPARAM(0),
        );
    }
    Ok(())
}

/// 批量账本恢复专用：零类查锁 + 批量 HWND 注册的翻译条高速建窗入口。
pub(crate) fn sync_pin_translate_bar_window_fast_batch_ctx(
    inst: &mut PinHostInstance,
    work_override: Option<RectI>,
    ctx: &mut PinBatchRestoreCtx,
) -> Result<(), String> {
    if !inst.translate_bar.visible || inst.collapsed || inst.all_hidden {
        hide_native_window(
            &format!("pin_tr_{}", inst.pin_id),
            inst.translate_bar.hwnd_raw,
        );
        return Ok(());
    }
    let bar_w = 280;
    let bar_h = 30;
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, work_override);
    inst.translate_bar.rect = rect;

    let hwnd = ctx.ensure_window(
        2,
        &mut inst.translate_bar.hwnd_raw,
        rect,
        false,
        false,
        inst.pin_id,
    )?;

    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            WM_APP_DEFERRED_TRANSLATE_BAR_D2D,
            WPARAM(0),
            LPARAM(0),
        );
    }
    Ok(())
}

pub(crate) unsafe extern "system" fn pin_translate_bar_wnd_proc_pub(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { pin_translate_bar_wnd_proc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn pin_translate_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_DEFERRED_TRANSLATE_BAR_D2D => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let _ = sync_pin_translate_bar_window_ex(inst, false);
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut over_btn = false;
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok()
                    && unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok()
                {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    let ui_scale =
                        compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                    let rtl = OverlayI18n::global().is_rtl();
                    if let Ok(reg) = pin_registry().lock()
                        && let Some(inst) = reg.instances.get(&pin_id)
                    {
                        let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                        over_btn = btns.iter().any(|b| {
                            x >= b.rect.left
                                && x <= b.rect.right
                                && y >= b.rect.top
                                && y <= b.rect.bottom
                        });
                    }
                }
            }
            let cid = if over_btn { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                unsafe { SetCursor(Some(cur)) };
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
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                    let hit = btns.iter().position(|b| {
                        x >= b.rect.left
                            && x <= b.rect.right
                            && y >= b.rect.top
                            && y <= b.rect.bottom
                    });
                    if inst.translate_bar.hovered_button != hit {
                        inst.translate_bar.hovered_button = hit;
                        let _ = sync_pin_translate_bar_window(inst);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id)
                    && inst.translate_bar.hovered_button.is_some()
                {
                    inst.translate_bar.hovered_button = None;
                    let _ = sync_pin_translate_bar_window(inst);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                let hit_kind = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                        btns.into_iter()
                            .find(|b| {
                                x >= b.rect.left
                                    && x <= b.rect.right
                                    && y >= b.rect.top
                                    && y <= b.rect.bottom
                            })
                            .map(|b| (b.kind, inst.translate_bar.target_lang.clone()))
                    })
                };

                if let Some((kind, cur_lang)) = hit_kind {
                    match kind {
                        TranslateBarBtnKind::ModeSource => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Source);
                        }
                        TranslateBarBtnKind::ModeTranslated => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Translated);
                        }
                        TranslateBarBtnKind::ModeBilingual => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Bilingual);
                        }
                        TranslateBarBtnKind::TargetLang => {
                            let cur_idx = TARGET_LANG_CYCLE
                                .iter()
                                .position(|l| l.eq_ignore_ascii_case(&cur_lang))
                                .unwrap_or(0);
                            let next_lang =
                                TARGET_LANG_CYCLE[(cur_idx + 1) % TARGET_LANG_CYCLE.len()];
                            start_pin_inplace_translate(pin_id, Some(next_lang.to_string()));
                        }
                        TranslateBarBtnKind::CopyAll => {
                            let _ = copy_pin_translated_text(pin_id);
                        }
                        TranslateBarBtnKind::Close => {
                            hide_pin_translate_bar(pin_id);
                        }
                    }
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
