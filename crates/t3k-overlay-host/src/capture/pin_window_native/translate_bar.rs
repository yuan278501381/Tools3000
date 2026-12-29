//! 贴图原位翻译控制条 (`pin_window_native/translate_bar.rs`)。
//!
//! 1:1 复刻 `main:PinTranslateBarWindow.cpp`（高 `30 DIP`、圆角 `10 DIP`）：
//! - 完整按钮集：`[源语 ▾] -> [目标语 ▾] | [原文] [译文] [双语] [复制] [重译] [关闭]`；
//! - 点击「源语 ▾」或「目标语 ▾」弹出同源微晶菜单选择语种（彻底杜绝点击盲循环狂发翻译请求！）；
//! - 独立「重译」按钮显式触发当前语言对重新翻译；
//! - 与贴图悬停桥接走廊协同实现悬停自动隐显 + 拦截 `SC_KEYMENU`/`SC_CONTEXTHELP`/`WM_HELP`。

use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, IsWindow, IsWindowVisible,
    LoadCursorW, PostMessageW, SW_HIDE, SetCursor, ShowWindow, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_SETCURSOR,
};

const WM_APP_DEFERRED_TRANSLATE_BAR_D2D: u32 = 0x8000 + 0x252;

use super::context_menu::open_pin_standalone_submenu;
use super::{
    CLASS_PIN_TRANSLATE_BAR, PinBatchRestoreCtx, arm_pin_hover_bridge_timer,
    filter_pin_window_sys_help, lookup_pin_id_by_hwnd, register_hwnd_pin_id,
    unregister_hwnd_pin_id,
};
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::pin_windows::{
    PinHostInstance, PinSubmenuKind, copy_pin_translated_text, hide_pin_translate_bar,
    pin_registry, query_work_area_for_rect, set_pin_translate_mode,
    start_pin_inplace_translate_with_script,
};
use crate::native_win::{
    compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::studio_ocr::glass_tooltip::measure_themed_text_width_global;
use crate::theme_sync::OverlayThemeHub;

const BAR_HEIGHT_DIP: f32 = 30.0;
const BAR_RADIUS_DIP: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TranslateBarBtnKind {
    SourceLang,
    ArrowStatic,
    TargetLang,
    ModeSource,
    ModeTranslated,
    ModeBilingual,
    CopyAll,
    Retranslate,
    Close,
}

#[derive(Clone, Debug)]
pub(crate) struct TranslateBarButton {
    pub kind: TranslateBarBtnKind,
    pub rect: RectF,
    pub label: String,
    pub icon: Option<VectorIconId>,
    pub active: bool,
    pub danger: bool,
}

impl TranslateBarButton {
    #[inline]
    pub fn is_clickable(&self) -> bool {
        !matches!(self.kind, TranslateBarBtnKind::ArrowStatic)
    }
}

/// 1:1 对齐 `main:PinContextMenuBuilder::resolveOcrScriptShortLabel` / `resolveTranslateTargetShortLabel` 本地化短标签。
fn short_lang_badge(raw: &str, i18n: &OverlayI18n) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "auto" {
        return i18n.tr("自动", "Auto");
    }
    match lower.as_str() {
        "cjk" | "zh_en" => i18n.tr("中英", "CJK"),
        "zh-cn" | "zh" | "zh_cn" => i18n.tr("中文", "ZH"),
        "zh-tw" | "zh-hk" | "zh_tw" => i18n.tr("繁中", "ZH-TW"),
        "en-us" | "en" | "en-gb" => i18n.tr("英文", "EN"),
        "japan" | "ja-jp" | "ja" => i18n.tr("日语", "JA"),
        "korean" | "ko-kr" | "ko" => i18n.tr("韩语", "KO"),
        "de-de" | "de" => i18n.tr("德语", "DE"),
        "fr-fr" | "fr" => i18n.tr("法语", "FR"),
        "es-es" | "es" => i18n.tr("西语", "ES"),
        "latin" => i18n.tr("西/葡", "LA"),
        "cyrillic" | "ru-ru" | "ru" => i18n.tr("俄语", "RU"),
        "arabic" | "ar-sa" | "ar" => i18n.tr("阿语", "AR"),
        "thai" | "th-th" | "th" => i18n.tr("泰语", "TH"),
        other => other.to_ascii_uppercase(),
    }
}

/// 计算原位翻译控制条按钮布局（源语选择 / 箭头 / 目标语选择 | 原文 / 译文 / 双语 / 复制 / 重译 / 关闭）。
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

    let src_code = if !inst.translate_bar.ocr_script_mode.is_empty()
        && !inst.translate_bar.ocr_script_mode.eq_ignore_ascii_case("auto")
    {
        inst.translate_bar.ocr_script_mode.as_str()
    } else {
        inst.translate_state.source_lang.as_str()
    };
    let src_lbl = format!("{} \u{25BE}", short_lang_badge(src_code, i18n));
    let dst_lbl = if inst.translate_state.pending {
        i18n.tr("翻译中...", "Translating...")
    } else {
        format!(
            "{} \u{25BE}",
            short_lang_badge(&inst.translate_bar.target_lang, i18n)
        )
    };

    let measure_w = |text: &str, min_w: f32| -> f32 {
        let measured = measure_themed_text_width_global(
            text,
            12.0 * scale,
            TextWeight::Medium,
            None,
            true,
            true,
        );
        (measured + 14.0 * scale).max(min_w * scale).round()
    };

    let mode = inst.translate_state.mode;
    let orig_lbl = i18n.tr("原文", "Original");
    let tr_lbl = i18n.tr("译文", "Translate");
    let bi_lbl = i18n.tr("双语", "Bilingual");
    let retry_lbl = i18n.tr("重译", "Retry");

    let specs = vec![
        (
            TranslateBarBtnKind::SourceLang,
            src_lbl.clone(),
            None,
            false,
            false,
            measure_w(&src_lbl, 46.0),
        ),
        (
            TranslateBarBtnKind::ArrowStatic,
            if rtl {
                "\u{2190}".to_string()
            } else {
                "\u{2192}".to_string()
            },
            None,
            false,
            false,
            (18.0 * scale).round(),
        ),
        (
            TranslateBarBtnKind::TargetLang,
            dst_lbl.clone(),
            None,
            false,
            false,
            measure_w(&dst_lbl, 46.0),
        ),
        (
            TranslateBarBtnKind::ModeSource,
            orig_lbl.clone(),
            None,
            matches!(mode, InPlaceTranslateMode::Source),
            false,
            measure_w(&orig_lbl, 42.0),
        ),
        (
            TranslateBarBtnKind::ModeTranslated,
            tr_lbl.clone(),
            None,
            matches!(mode, InPlaceTranslateMode::Translated),
            false,
            measure_w(&tr_lbl, 42.0),
        ),
        (
            TranslateBarBtnKind::ModeBilingual,
            bi_lbl.clone(),
            None,
            matches!(mode, InPlaceTranslateMode::Bilingual),
            false,
            measure_w(&bi_lbl, 42.0),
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
            TranslateBarBtnKind::Retranslate,
            retry_lbl.clone(),
            None,
            false,
            false,
            measure_w(&retry_lbl, 42.0),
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

fn collect_floating_bar_avoid_rect(inst: &PinHostInstance) -> Option<RectI> {
    if !inst.floating_bar.visible {
        return None;
    }
    let merge = |avoid: &mut Option<RectI>, r: RectI| {
        if r.width() <= 0 || r.height() <= 0 {
            return;
        }
        *avoid = Some(match *avoid {
            Some(a) => RectI::new(
                a.left.min(r.left),
                a.top.min(r.top),
                a.right.max(r.right),
                a.bottom.max(r.bottom),
            ),
            None => r,
        });
    };
    let mut avoid: Option<RectI> = None;
    merge(&mut avoid, inst.floating_bar.anchor_rect);
    merge(&mut avoid, inst.floating_bar.win_rect);
    if avoid.is_none() && inst.floating_bar.hwnd_raw != 0 {
        let fh = HWND(inst.floating_bar.hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(fh)).as_bool() && IsWindowVisible(fh).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(fh, &mut rc).is_ok() } {
                merge(&mut avoid, RectI::new(rc.left, rc.top, rc.right, rc.bottom));
            }
        }
    }
    avoid
}

/// 1:1 复刻 `main:PinTranslateBarWindow::computeExternalPlacement`：
/// 按 `Below -> Above -> RightOutside -> LeftOutside -> InsideBottom` 四向搜索，
/// 并在每一方向均执行多轮多障碍（备注胶囊 + 常规贴图悬浮栏）避让，彻底消除翻译条与常规工具栏重叠重影！
fn compute_translate_bar_placement(
    inst: &PinHostInstance,
    bar_w: i32,
    bar_h: i32,
    scale: f32,
    work_override: Option<RectI>,
) -> RectI {
    let s = scale.clamp(1.0, 2.5);
    let gap = (6.0 * s).round() as i32;
    let edge_pad = (4.0 * s).round() as i32;
    let work = work_override.unwrap_or_else(|| query_work_area_for_rect(inst.rect));
    let wa_l = work.left + edge_pad;
    let wa_r = (work.right - edge_pad).max(wa_l + bar_w);
    let wa_t = work.top + edge_pad;
    let wa_b = (work.bottom - edge_pad).max(wa_t + bar_h);

    let note_avoid = if inst.note_caption.visible && !inst.note_caption.caption.trim().is_empty() {
        let r = inst.note_caption.rect;
        if r.width() > 0 && r.height() > 0 {
            Some(r)
        } else {
            Some(RectI::from_xywh(
                inst.rect.left,
                inst.rect.bottom + gap,
                inst.rect.width(),
                (30.0 * s).round() as i32,
            ))
        }
    } else {
        None
    };
    let bar_avoid = collect_floating_bar_avoid_rect(inst);

    let centered_x =
        (inst.rect.left + (inst.rect.width() - bar_w) / 2).clamp(wa_l, (wa_r - bar_w).max(wa_l));

    // 1. 首选贴图正下方（4 轮循环同时避让备注胶囊与常规工具栏）
    let mut below_y = inst.rect.bottom + gap;
    for _ in 0..4 {
        let mut shifted = false;
        if let Some(nr) = note_avoid
            && RectI::from_xywh(centered_x, below_y, bar_w, bar_h).intersects(nr)
        {
            below_y = nr.bottom + gap;
            shifted = true;
        }
        if let Some(br) = bar_avoid
            && RectI::from_xywh(centered_x, below_y, bar_w, bar_h).intersects(br)
        {
            below_y = br.bottom + gap;
            shifted = true;
        }
        if !shifted {
            break;
        }
    }
    if below_y + bar_h <= wa_b {
        return RectI::from_xywh(centered_x, below_y, bar_w, bar_h);
    }

    // 2. 次选贴图正上方（4 轮循环同时避让常规工具栏与备注胶囊，绝不砸在常规工具栏头上！）
    let mut above_y = inst.rect.top - gap - bar_h;
    for _ in 0..4 {
        let mut shifted = false;
        if let Some(br) = bar_avoid
            && RectI::from_xywh(centered_x, above_y, bar_w, bar_h).intersects(br)
        {
            above_y = br.top - gap - bar_h;
            shifted = true;
        }
        if let Some(nr) = note_avoid
            && RectI::from_xywh(centered_x, above_y, bar_w, bar_h).intersects(nr)
        {
            above_y = nr.top - gap - bar_h;
            shifted = true;
        }
        if !shifted {
            break;
        }
    }
    if above_y >= wa_t {
        return RectI::from_xywh(centered_x, above_y, bar_w, bar_h);
    }

    // 3. 贴图右侧 / 左侧外侧避让
    let resolve_side_y = |side_x: i32| -> i32 {
        let mut y = (inst.rect.bottom - bar_h).clamp(wa_t, (wa_b - bar_h).max(wa_t));
        for _ in 0..4 {
            let mut shifted = false;
            for obs in [bar_avoid, note_avoid].into_iter().flatten() {
                if RectI::from_xywh(side_x, y, bar_w, bar_h).intersects(obs) {
                    let try_up = obs.top - gap - bar_h;
                    let try_down = obs.bottom + gap;
                    if try_up >= wa_t {
                        y = try_up;
                        shifted = true;
                    } else if try_down + bar_h <= wa_b {
                        y = try_down;
                        shifted = true;
                    }
                }
            }
            if !shifted {
                break;
            }
        }
        y.clamp(wa_t, (wa_b - bar_h).max(wa_t))
    };

    let right_x = inst.rect.right + gap;
    if right_x + bar_w <= wa_r {
        return RectI::from_xywh(right_x, resolve_side_y(right_x), bar_w, bar_h);
    }
    let left_x = inst.rect.left - gap - bar_w;
    if left_x >= wa_l {
        return RectI::from_xywh(left_x, resolve_side_y(left_x), bar_w, bar_h);
    }

    // 4. 极端满屏贴图回退至贴图内底边（仍尽量避开常规工具栏）
    let mut inner_y = (inst.rect.bottom - bar_h - gap).clamp(wa_t, (wa_b - bar_h).max(wa_t));
    if let Some(br) = bar_avoid
        && RectI::from_xywh(centered_x, inner_y, bar_w, bar_h).intersects(br)
        && br.top - gap - bar_h >= wa_t
    {
        inner_y = br.top - gap - bar_h;
    }
    RectI::from_xywh(centered_x, inner_y, bar_w, bar_h)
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
        let is_hov = btn.is_clickable() && hov_idx == Some(idx);
        if btn.is_clickable() {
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
        }
        let fg = if !btn.is_clickable() {
            palette.muted_text
        } else if btn.danger && is_hov {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else if btn.active {
            palette.accent
        } else {
            palette.primary_text
        };
        if let Some(icon) = btn.icon {
            render_vector_icon_d2d(gfx, rt, icon, btn.rect, fg, Some(1.55 * ui_scale));
        } else {
            draw_themed_text_d2d(
                gfx,
                rt,
                &btn.label,
                btn.rect,
                fg,
                12.0 * ui_scale,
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
    let prev_rect = inst.translate_bar.rect;
    let was_visible = inst.translate_bar.hwnd_raw != 0 && unsafe {
        let h = HWND(inst.translate_bar.hwnd_raw as *mut std::ffi::c_void);
        IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool()
    };
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, ui_scale, None);
    inst.translate_bar.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.translate_bar.hwnd_raw,
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(pin_translate_bar_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    // 防自拍与防常规浮条残影：若翻译条自身已在同区域可见或与常规悬浮栏存在邻接重影风险，跳过桌面背板自拍
    let snap = OverlayThemeHub::global().snapshot();
    let self_overlap = was_visible && prev_rect.width() > 0 && prev_rect.intersects(rect);
    let floating_bar_overlap = collect_floating_bar_avoid_rect(inst)
        .is_some_and(|br| br.intersects(rect));
    let bq = if capture_backdrop && !self_overlap && !floating_bar_overlap {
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
        255,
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

/// 50ms 账本重建专用的高速翻译条建窗与异步 D2D 渲染。
pub fn sync_pin_translate_bar_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_translate_bar_window_fast_with_work(inst, None)
}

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
    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.bottom,
    ))
    .clamp(1.0, 2.5);
    let bar_w = (340.0 * ui_scale).round() as i32;
    let bar_h = (BAR_HEIGHT_DIP * ui_scale).round() as i32;
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, ui_scale, work_override);
    inst.translate_bar.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.translate_bar.hwnd_raw,
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(pin_translate_bar_wnd_proc),
        IDC_ARROW,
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
    let ui_scale = ctx.resolve_ui_scale_cached(
        (inst.rect.left + inst.rect.width() / 2, inst.rect.bottom),
        work_override,
    );
    let bar_w = (340.0 * ui_scale).round() as i32;
    let bar_h = (BAR_HEIGHT_DIP * ui_scale).round() as i32;
    let rect = compute_translate_bar_placement(inst, bar_w, bar_h, ui_scale, work_override);
    inst.translate_bar.rect = rect;

    let hwnd = ctx.ensure_window(
        2,
        &mut inst.translate_bar.hwnd_raw,
        rect,
        false,
        false,
        inst.pin_id,
        inst.hwnd_raw,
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
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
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
                    if let Ok(reg) = pin_registry().try_lock()
                        && let Some(inst) = reg.instances.get(&pin_id)
                    {
                        let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                        over_btn = btns.iter().any(|b| {
                            b.is_clickable()
                                && x >= b.rect.left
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
                    inst.translate_bar.hover_outside_since_ms = 0;
                    let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                    let hit = btns.iter().position(|b| {
                        b.is_clickable()
                            && x >= b.rect.left
                            && x <= b.rect.right
                            && y >= b.rect.top
                            && y <= b.rect.bottom
                    });
                    if inst.translate_bar.hovered_button != hit {
                        inst.translate_bar.hovered_button = hit;
                        let _ = sync_pin_translate_bar_window(inst);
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
                    if inst.translate_bar.hovered_button.is_some() {
                        inst.translate_bar.hovered_button = None;
                        let _ = sync_pin_translate_bar_window(inst);
                    }
                    arm_pin_hover_bridge_timer(inst.hwnd_raw);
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

                let hit_info = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let (btns, _, _, _) = compute_translate_bar_buttons(inst, ui_scale, rtl);
                        btns.into_iter()
                            .find(|b| {
                                b.is_clickable()
                                    && x >= b.rect.left
                                    && x <= b.rect.right
                                    && y >= b.rect.top
                                    && y <= b.rect.bottom
                            })
                            .map(|b| {
                                let ax = inst.translate_bar.rect.left
                                    + b.rect.left.round() as i32;
                                let ay = inst.translate_bar.rect.bottom + 4;
                                (b.kind, ax, ay)
                            })
                    })
                };

                if let Some((kind, ax, ay)) = hit_info {
                    match kind {
                        TranslateBarBtnKind::SourceLang => {
                            // 弹出源语识别语言菜单，严禁点击盲循环狂发翻译请求
                            open_pin_standalone_submenu(pin_id, PinSubmenuKind::OcrScript, ax, ay);
                        }
                        TranslateBarBtnKind::TargetLang => {
                            // 弹出目标语选择菜单，严禁点击盲循环狂发翻译请求
                            open_pin_standalone_submenu(
                                pin_id,
                                PinSubmenuKind::TranslateTarget,
                                ax,
                                ay,
                            );
                        }
                        TranslateBarBtnKind::ArrowStatic => {}
                        TranslateBarBtnKind::ModeSource => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Source);
                        }
                        TranslateBarBtnKind::ModeTranslated => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Translated);
                        }
                        TranslateBarBtnKind::ModeBilingual => {
                            set_pin_translate_mode(pin_id, InPlaceTranslateMode::Bilingual);
                        }
                        TranslateBarBtnKind::CopyAll => {
                            let _ = copy_pin_translated_text(pin_id);
                        }
                        TranslateBarBtnKind::Retranslate => {
                            start_pin_inplace_translate_with_script(pin_id, None, None);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::build_pin_host_instance;
    use t3k_graphics::{ImageBuf, PixelFormat};

    #[test]
    fn translate_bar_exposes_source_target_menus_and_retranslate_button() {
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let inst = build_pin_host_instance(
            15,
            RectI::from_xywh(100, 100, 320, 200),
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
        let (btns, _, total_w, bar_h) = compute_translate_bar_buttons(&inst, 1.0, false);
        assert!(total_w > 220 && bar_h >= 30);
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::SourceLang));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::TargetLang));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::Retranslate));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::CopyAll));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::Close));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::ArrowStatic && b.label == "\u{2192}"));
        assert!(btns.iter().any(|b| b.kind == TranslateBarBtnKind::SourceLang && b.label.contains('\u{25BE}')));
    }

    #[test]
    fn translate_bar_placement_never_overlaps_visible_floating_bar_even_near_screen_edges() {
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let mut inst = build_pin_host_instance(
            16,
            RectI::from_xywh(400, 900, 360, 160),
            144,
            1.5,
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
        let work = RectI::from_xywh(0, 0, 1920, 1080);
        // 贴图贴近底边，常规工具栏停靠在贴图正上方
        inst.floating_bar.visible = true;
        inst.floating_bar.anchor_rect = RectI::from_xywh(350, 840, 460, 48);
        inst.floating_bar.win_rect = inst.floating_bar.anchor_rect;

        let placed = compute_translate_bar_placement(&inst, 460, 45, 1.5, Some(work));
        assert!(
            !placed.intersects(inst.floating_bar.anchor_rect),
            "翻译条 {placed:?} 绝不能与常规工具栏 {:?} 重叠产生重影",
            inst.floating_bar.anchor_rect
        );
    }
}
