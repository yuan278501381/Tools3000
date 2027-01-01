//! 16 语种微晶右键菜单与级联子菜单窗口过程 (`pin_window_native/context_menu.rs`)。
//!
//! 关键修复：
//! - 彻底修复子菜单 `WM_MOUSEMOVE` 误将 `active_submenu.rect` 当 `parent_rect` 传入导致划一行飞出屏幕的严重 Bug；
//! - 彻底修复根菜单向下/向上翻转后子菜单锚点误用 `screen_y` 导致错位的问题（严格基于 `root_rect.top` 计算）；
//! - 1:1 校准 6 格快捷栏（复制 / 标注 / 识字 / 旋转[Shift 逆旋] / 反色 / 保存）与禁用态渲染；
//! - 新增 `open_pin_standalone_submenu` 供翻译控制条与分组微标直接复用同源微晶菜单（源语 / 目标语 / 分组）。

use t3k_capture_pin::{
    GROUP_PALETTE_HEXES, compute_pin_context_menu_root_pos,
    compute_pin_context_menu_submenu_pos_dir, opacity_from_slider_x, slider_x_from_opacity,
};
use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, PostMessageW, SW_HIDE, ShowWindow, WA_INACTIVE,
    WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL,
};

pub(crate) use super::context_menu_model::{
    MenuActionKind, MenuLayoutMetrics, MenuPoolMeta, MenuRow, OCR_SCRIPT_OPTIONS,
    TRANSLATE_TARGET_OPTIONS, build_root_rows_with_meta, build_submenu_rows_with_meta,
    compute_root_layout, compute_submenu_layout,
};
use super::{
    CLASS_PIN_CONTEXT_MENU, filter_pin_window_sys_help, lookup_pin_id_by_hwnd,
    register_hwnd_pin_id, unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinHostInstance, PinRuntimePreferences, PinSubmenuKind, arrange_all_pins, arrange_group_pins,
    assign_pin_to_group, auto_group_ungrouped_pins, close_all_pins, close_group_pins,
    close_other_pins_action, close_pin_window, copy_all_pin_ocr_text, copy_pin_image_to_clipboard,
    copy_pin_ocr_or_image, copy_pin_translated_text, create_new_group_and_assign,
    dissolve_pin_group, fit_pin_to_screen, flip_pin_horizontal, flip_pin_vertical,
    handle_pin_edit_shortcut, handle_pin_f2_shortcut, merge_all_pins_to_collage,
    open_translate_settings_panel, pick_pin_color_at_client_point, pin_registry,
    query_work_area_for_rect, reset_pin_group_meta, reset_pin_scale, rotate_pin_ccw, rotate_pin_cw,
    save_pin_image_with_dialog, select_all_pin_ocr_text, set_global_group_filter,
    set_pin_border_style, set_pin_double_click_action, set_pin_group_color_preset,
    set_pin_ocr_script_mode, set_pin_opacity, start_pin_crop_mode, start_pin_inplace_translate,
    start_pin_text_replace, toggle_all_pins_visibility, toggle_pin_always_on_top,
    toggle_pin_border_chrome, toggle_pin_click_through, toggle_pin_fold, toggle_pin_gif_playback,
    toggle_pin_grayscale, toggle_pin_invert, toggle_pin_lock, toggle_pin_ocr_mode,
    toggle_pin_translation_overlay, undo_close_last_pin,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, hide_native_window, make_backdrop_query, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_PIN_CONTEXT_SUBMENU: &str = "Tools3000_PinContextSubmenu";

/// 向后兼容 `visual_snapshot.rs` 的根菜单行构建签名。
pub(crate) fn build_root_rows(inst: &PinHostInstance, group_counts: &[usize; 7]) -> Vec<MenuRow> {
    build_root_rows_with_meta(inst, &MenuPoolMeta::from_counts(*group_counts))
}

fn collect_pool_meta_locked(reg: &crate::capture::pin_windows::PinHostRegistry) -> MenuPoolMeta {
    let mut counts = [0usize; 10];
    let mut visible_total = 0usize;
    for inst in reg.instances.values() {
        if !inst.all_hidden {
            visible_total += 1;
        }
        if let Ok(g) = inst.group_id.parse::<usize>()
            && (1..=9).contains(&g)
        {
            counts[g] += 1;
        }
    }
    let group_custom_names: [Option<String>; 10] = std::array::from_fn(|gid| {
        if gid == 0 {
            None
        } else {
            reg.group_manager
                .custom_meta
                .get(&(gid as i32))
                .and_then(|m| m.custom_name.clone())
        }
    });
    let group_accent_hexes: [String; 10] = std::array::from_fn(|gid| {
        if gid == 0 {
            "#64748B".to_string()
        } else {
            reg.group_manager.group_accent_hex(gid as i32)
        }
    });
    let group_has_customization: [bool; 10] = std::array::from_fn(|gid| {
        if gid == 0 {
            false
        } else {
            reg.group_manager.has_group_customization(gid as i32)
        }
    });
    let prefs = PinRuntimePreferences::load();
    MenuPoolMeta {
        total_visible_pins: visible_total,
        closed_recycle_count: reg.last_closed_stack.len(),
        all_hidden: reg.all_hidden_flag,
        active_group_filter: reg.global_group_bar.active_filter,
        group_counts: counts,
        group_custom_names,
        group_accent_hexes,
        group_has_customization,
        hide_all_shortcut_text: prefs.hide_all_shortcut_text,
    }
}

/// 隐藏右键主菜单及其级联子菜单。
pub fn hide_pin_context_menu_window(inst: &mut PinHostInstance) {
    inst.context_menu.visible = false;
    inst.context_menu.standalone_kind = PinSubmenuKind::None;
    inst.context_menu.active_submenu.visible = false;
    inst.context_menu.active_submenu.kind = PinSubmenuKind::None;
    inst.context_menu.active_submenu.hovered_index = None;
    hide_native_window(
        &format!("pin_menu_{}", inst.pin_id),
        inst.context_menu.hwnd_raw,
    );
    hide_native_window(
        &format!("pin_submenu_{}", inst.pin_id),
        inst.context_menu.submenu_hwnd_raw,
    );
}

/// 1:1 对齐 `main:PinContextMenuModel.cpp` 顶部 6 格快捷栏与滑块、分层菜单绘制（签名 100% 兼容 `visual_snapshot.rs`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_context_menu_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    metrics: &MenuLayoutMetrics,
    ui_scale: f32,
    rtl: bool,
    opacity: f32,
    hovered_header: Option<usize>,
    hovered_item: Option<usize>,
) {
    draw_pin_context_menu_scene_ex_d2d(
        gfx,
        rt,
        palette,
        style,
        bg_ctx,
        metrics,
        ui_scale,
        rtl,
        opacity,
        hovered_header,
        hovered_item,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_pin_context_menu_scene_ex_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    metrics: &MenuLayoutMetrics,
    ui_scale: f32,
    rtl: bool,
    opacity: f32,
    hovered_header: Option<usize>,
    hovered_item: Option<usize>,
    is_inverted: bool,
) {
    let i18n = OverlayI18n::global();
    // 1:1 校准 main 顶部 6 格快捷栏：复制 / 标注 / 识字 / 旋转 / 反色 / 保存
    let header_specs: [(VectorIconId, String, bool); 6] = [
        (VectorIconId::ActionCopy, i18n.tr("复制", "Copy"), false),
        (VectorIconId::ActionAnnotator, i18n.tr("标注", "Edit"), false),
        (VectorIconId::ActionExtractText, i18n.tr("识字", "OCR"), false),
        (VectorIconId::ActionRotateCw, i18n.tr("旋转", "Rotate"), false),
        (VectorIconId::ActionInvert, i18n.tr("反色", "Invert"), is_inverted),
        (VectorIconId::ActionSave, i18n.tr("保存", "Save"), false),
    ];
    let opacity_label = i18n.tr("不透明度", "Opacity");
    let pct_label = format!("{}%", (opacity * 100.0).round() as i32);

    let w = metrics.win_w as f32;
    let h = metrics.win_h as f32;
    draw_themed_card_with_backdrop_d2d(rt, w, h, 12.0 * ui_scale, palette, style, bg_ctx);

    // 1. 顶部 6 枚快捷图文按钮
    for (idx, ((icon, lbl, is_active), hrc)) in
        header_specs.iter().zip(metrics.header_rects.iter()).enumerate()
    {
        let is_hov = hovered_header == Some(idx);
        draw_button_pill(
            rt,
            *hrc,
            8.0 * ui_scale,
            &ButtonPillState {
                is_hovered: is_hov,
                is_active: *is_active,
                is_danger: false,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let fg = if *is_active {
            palette.accent
        } else {
            palette.primary_text
        };
        let icon_sz = 18.0 * ui_scale;
        let icx = (hrc.left + hrc.right) * 0.5;
        let icy = hrc.top + 16.0 * ui_scale;
        render_vector_icon_d2d(
            gfx,
            rt,
            *icon,
            RectF::new(
                icx - icon_sz * 0.5,
                icy - icon_sz * 0.5,
                icx + icon_sz * 0.5,
                icy + icon_sz * 0.5,
            ),
            fg,
            Some(1.6 * ui_scale),
        );
        draw_themed_text_d2d(
            gfx,
            rt,
            lbl,
            RectF::new(
                hrc.left + 2.0 * ui_scale,
                hrc.top + 26.0 * ui_scale,
                hrc.right - 2.0 * ui_scale,
                hrc.bottom - 2.0 * ui_scale,
            ),
            fg,
            12.0 * ui_scale,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    // 2. 实时不透明度滑块
    let sr = metrics.slider_row_rect;
    let tr = metrics.slider_track_rect;
    let label_rc = if rtl {
        RectF::new(tr.right + 6.0 * ui_scale, sr.top, sr.right, sr.bottom)
    } else {
        RectF::new(sr.left + 6.0 * ui_scale, sr.top, tr.left - 6.0 * ui_scale, sr.bottom)
    };
    let pct_rc = if rtl {
        RectF::new(sr.left, sr.top, tr.left - 6.0 * ui_scale, sr.bottom)
    } else {
        RectF::new(tr.right + 6.0 * ui_scale, sr.top, sr.right, sr.bottom)
    };
    draw_themed_text_d2d(
        gfx,
        rt,
        &opacity_label,
        label_rc,
        palette.secondary_text,
        12.0 * ui_scale,
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &pct_label,
        pct_rc,
        palette.primary_text,
        12.0 * ui_scale,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
    );

    let track_cy = (tr.top + tr.bottom) * 0.5;
    let track_h = 5.0 * ui_scale;
    let knob_x = slider_x_from_opacity(opacity, tr.left, tr.right);
    if let Ok(track_br) =
        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
    {
        let rr = rounded_rect(
            rect_f(tr.left, track_cy - track_h * 0.5, tr.right, track_cy + track_h * 0.5),
            track_h * 0.5,
        );
        unsafe {
            rt.FillRoundedRectangle(&rr, &track_br);
        }
    }
    if let Ok(fill_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
        let (fl, fr) = if rtl { (knob_x, tr.right) } else { (tr.left, knob_x) };
        let rr = rounded_rect(
            rect_f(fl, track_cy - track_h * 0.5, fr, track_cy + track_h * 0.5),
            track_h * 0.5,
        );
        unsafe {
            rt.FillRoundedRectangle(&rr, &fill_br);
        }
        let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: windows_numerics::Vector2 { x: knob_x, y: track_cy },
            radiusX: 6.5 * ui_scale,
            radiusY: 6.5 * ui_scale,
        };
        unsafe {
            rt.FillEllipse(&ell, &fill_br);
        }
    }

    // 3. 分层菜单行
    draw_menu_rows_d2d(gfx, rt, &metrics.row_rects, hovered_item, ui_scale, rtl, palette);
}

fn try_collect_pool_meta() -> MenuPoolMeta {
    pin_registry()
        .try_lock()
        .map(|reg| collect_pool_meta_locked(&reg))
        .unwrap_or_else(|_| MenuPoolMeta::from_counts([0; 7]))
}

/// 同步贴图 16 语种微晶右键菜单 `Tools3000_PinContextMenu`。
pub fn sync_pin_context_menu(inst: &mut PinHostInstance) -> Result<(), String> {
    let meta = try_collect_pool_meta();
    sync_pin_context_menu_with_meta(inst, &meta)
}

pub(crate) fn sync_pin_context_menu_with_counts(
    inst: &mut PinHostInstance,
    counts: &[usize; 7],
) -> Result<(), String> {
    let meta = pin_registry()
        .try_lock()
        .map(|r| collect_pool_meta_locked(&r))
        .unwrap_or_else(|_| MenuPoolMeta::from_counts(*counts));
    sync_pin_context_menu_with_meta(inst, &meta)
}

pub(crate) fn sync_pin_context_menu_with_meta(
    inst: &mut PinHostInstance,
    meta: &MenuPoolMeta,
) -> Result<(), String> {
    if !inst.context_menu.visible {
        hide_pin_context_menu_window(inst);
        return Ok(());
    }

    let ui_scale =
        compute_effective_ui_scale_for_point((inst.context_menu.screen_x, inst.context_menu.screen_y))
            .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let rows = build_root_rows_with_meta(inst, meta);
    let metrics = compute_root_layout(rows, ui_scale, rtl);
    let work = query_work_area_for_rect(RectI::from_xywh(
        inst.context_menu.screen_x,
        inst.context_menu.screen_y,
        metrics.win_w,
        metrics.win_h,
    ));
    let pos = compute_pin_context_menu_root_pos(
        inst.context_menu.screen_x,
        inst.context_menu.screen_y,
        metrics.win_w,
        metrics.win_h,
        work,
        0,
    );
    let rect = RectI::from_xywh(pos.x, pos.y, metrics.win_w, metrics.win_h);
    // 记录真实翻转后的根菜单矩形，彻底消除子菜单基于 screen_y 错位的问题
    inst.context_menu.root_rect = rect;

    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut inst.context_menu.hwnd_raw,
        CLASS_PIN_CONTEXT_MENU,
        "Tools3000 Pin Context Menu",
        Some(pin_context_menu_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        false,
        hide_assist,
        inst.pin_id as isize,
    )?;
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let hovered_header = inst.context_menu.hovered_header;
    let hovered_item = inst.context_menu.hovered_item;
    let opacity = inst.opacity;
    let is_inverted = inst.inverted;

    crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        &format!("pin_menu_{}", inst.pin_id),
        hwnd,
        rect,
        12,
        252,
        false,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_context_menu_scene_ex_d2d(
                gfx,
                rt,
                palette,
                style,
                bg_ctx,
                &metrics,
                ui_scale,
                rtl,
                opacity,
                hovered_header,
                hovered_item,
                is_inverted,
            );
        },
    )?;

    if inst.context_menu.active_submenu.visible {
        let _ = sync_pin_context_submenu(inst, rect, meta);
    } else {
        hide_native_window(
            &format!("pin_submenu_{}", inst.pin_id),
            inst.context_menu.submenu_hwnd_raw,
        );
    }
    Ok(())
}

/// 打开独立微晶弹出菜单（供翻译控制条源语/目标语选择与悬浮栏分组微标复用，绝不触发主根菜单）。
pub fn open_pin_standalone_submenu(
    pin_id: u64,
    kind: PinSubmenuKind,
    anchor_x: i32,
    anchor_y: i32,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let meta = collect_pool_meta_locked(&reg);
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    hide_pin_context_menu_window(inst);
    inst.context_menu.standalone_kind = kind;
    inst.context_menu.active_submenu.kind = kind;
    inst.context_menu.active_submenu.visible = true;
    inst.context_menu.active_submenu.hovered_index = None;

    let ui_scale = compute_effective_ui_scale_for_point((anchor_x, anchor_y)).clamp(1.0, 2.5);
    let rows = build_submenu_rows_with_meta(inst, kind, &meta);
    let metrics = compute_submenu_layout(rows, ui_scale);
    let work = query_work_area_for_rect(RectI::from_xywh(
        anchor_x,
        anchor_y,
        metrics.win_w,
        metrics.win_h,
    ));
    let pos = compute_pin_context_menu_root_pos(
        anchor_x,
        anchor_y,
        metrics.win_w,
        metrics.win_h,
        work,
        0,
    );
    let rect = RectI::from_xywh(pos.x, pos.y, metrics.win_w, metrics.win_h);
    inst.context_menu.root_rect = rect;
    inst.context_menu.active_submenu.rect = rect;
    inst.context_menu.active_submenu.anchor_y = pos.y;
    let _ = present_submenu_at_rect(inst, rect, &metrics, ui_scale, false);
}

/// 纯几何求解级联子菜单窗口矩形（严格以根菜单真实 `parent_rect` 与 `anchor_y` 为基准，划行绝不漂移）。
pub(crate) fn compute_submenu_screen_rect(
    parent_rect: RectI,
    anchor_y: i32,
    sub_w: i32,
    sub_h: i32,
    work_area: RectI,
    rtl: bool,
) -> RectI {
    let clamped_anchor_y = anchor_y.clamp(parent_rect.top, parent_rect.bottom.max(parent_rect.top));
    let pos = compute_pin_context_menu_submenu_pos_dir(
        parent_rect,
        clamped_anchor_y,
        sub_w,
        sub_h,
        work_area,
        0,
        3,
        rtl,
    );
    RectI::from_xywh(pos.x, pos.y, sub_w, sub_h)
}

fn sync_pin_context_submenu(
    inst: &mut PinHostInstance,
    parent_rect: RectI,
    meta: &MenuPoolMeta,
) -> Result<(), String> {
    let kind = inst.context_menu.active_submenu.kind;
    if !inst.context_menu.active_submenu.visible || kind == PinSubmenuKind::None {
        hide_native_window(
            &format!("pin_submenu_{}", inst.pin_id),
            inst.context_menu.submenu_hwnd_raw,
        );
        return Ok(());
    }
    let ui_scale =
        compute_effective_ui_scale_for_point((parent_rect.left, parent_rect.top)).clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let rows = build_submenu_rows_with_meta(inst, kind, meta);
    let metrics = compute_submenu_layout(rows, ui_scale);

    // 若为独立弹出菜单，固定在既定 rect 原地重绘悬停态，绝不横向偏移飞屏！
    let rect = if inst.context_menu.standalone_kind != PinSubmenuKind::None
        && inst.context_menu.active_submenu.rect.is_valid()
    {
        RectI::from_xywh(
            inst.context_menu.active_submenu.rect.left,
            inst.context_menu.active_submenu.rect.top,
            metrics.win_w,
            metrics.win_h,
        )
    } else {
        let work = query_work_area_for_rect(parent_rect);
        compute_submenu_screen_rect(
            parent_rect,
            inst.context_menu.active_submenu.anchor_y,
            metrics.win_w,
            metrics.win_h,
            work,
            rtl,
        )
    };
    inst.context_menu.active_submenu.rect = rect;
    present_submenu_at_rect(inst, rect, &metrics, ui_scale, true)
}

fn present_submenu_at_rect(
    inst: &mut PinHostInstance,
    rect: RectI,
    metrics: &MenuLayoutMetrics,
    ui_scale: f32,
    no_activate: bool,
) -> Result<(), String> {
    let rtl = OverlayI18n::global().is_rtl();
    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut inst.context_menu.submenu_hwnd_raw,
        CLASS_PIN_CONTEXT_SUBMENU,
        "Tools3000 Pin Submenu",
        Some(pin_context_submenu_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        no_activate,
        hide_assist,
        inst.pin_id as isize,
    )?;
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let hovered = inst.context_menu.active_submenu.hovered_index;

    crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        &format!("pin_submenu_{}", inst.pin_id),
        hwnd,
        rect,
        10,
        252,
        no_activate,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_themed_card_with_backdrop_d2d(
                rt,
                metrics.win_w as f32,
                metrics.win_h as f32,
                10.0 * ui_scale,
                palette,
                style,
                bg_ctx,
            );
            draw_menu_rows_d2d(gfx, rt, &metrics.row_rects, hovered, ui_scale, rtl, palette);
        },
    )
}

fn draw_menu_rows_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    row_rects: &[(RectF, MenuRow)],
    hovered_idx: Option<usize>,
    scale: f32,
    rtl: bool,
    palette: &t3k_graphics::ThemePalette,
) {
    for (idx, (r, row)) in row_rects.iter().enumerate() {
        if matches!(row.action, MenuActionKind::Separator) {
            let cy = (r.top + r.bottom) * 0.5;
            if let Ok(br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
            {
                unsafe {
                    rt.DrawLine(
                        windows_numerics::Vector2 { x: r.left + 8.0, y: cy },
                        windows_numerics::Vector2 { x: r.right - 8.0, y: cy },
                        &br,
                        1.0,
                        None,
                    );
                }
            }
            let _ = draw_separator;
            continue;
        }

        let is_hov = !row.disabled && hovered_idx == Some(idx);
        draw_button_pill(
            rt,
            *r,
            7.0 * scale,
            &ButtonPillState {
                is_hovered: is_hov,
                is_active: row.checked && !is_hov && !row.disabled,
                is_danger: row.danger && !row.disabled,
                is_confirm: false,
                alpha: if row.disabled { 0.45 } else { 1.0 },
            },
            palette,
        );

        let text_col = if row.disabled {
            palette.muted_text
        } else if row.danger && is_hov {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else if row.checked {
            palette.accent
        } else {
            palette.primary_text
        };

        let lead_w = 28.0 * scale;
        let trail_w = 66.0 * scale;
        let lead_rc = if rtl {
            RectF::new(r.right - lead_w, r.top, r.right, r.bottom)
        } else {
            RectF::new(r.left, r.top, r.left + lead_w, r.bottom)
        };

        if let Some(dot_col) = row.dot_color {
            let cx = (lead_rc.left + lead_rc.right) * 0.5;
            let cy = (lead_rc.top + lead_rc.bottom) * 0.5;
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
                let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: windows_numerics::Vector2 { x: cx, y: cy },
                    radiusX: 5.5 * scale,
                    radiusY: 5.5 * scale,
                };
                unsafe {
                    rt.FillEllipse(&ell, &br);
                }
            }
        } else if let Some(icon) = row.icon {
            let icon_sz = 16.0 * scale;
            let cx = (lead_rc.left + lead_rc.right) * 0.5;
            let cy = (lead_rc.top + lead_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                RectF::new(
                    cx - icon_sz * 0.5,
                    cy - icon_sz * 0.5,
                    cx + icon_sz * 0.5,
                    cy + icon_sz * 0.5,
                ),
                text_col,
                Some(1.55 * scale),
            );
        }

        let lbl_rc = if rtl {
            RectF::new(r.left + trail_w, r.top, lead_rc.left - 4.0, r.bottom)
        } else {
            RectF::new(lead_rc.right + 4.0, r.top, r.right - trail_w, r.bottom)
        };
        draw_themed_text_d2d(
            gfx,
            rt,
            &row.label,
            lbl_rc,
            text_col,
            12.4 * scale,
            TextWeight::Medium,
            if rtl { TextAlign::Trailing } else { TextAlign::Leading },
            TextParaAlign::Center,
        );

        let trail_rc = if rtl {
            RectF::new(r.left + 8.0 * scale, r.top, r.left + trail_w, r.bottom)
        } else {
            RectF::new(r.right - trail_w, r.top, r.right - 8.0 * scale, r.bottom)
        };
        if row.has_submenu {
            let sz = 14.0 * scale;
            let cx = if rtl {
                trail_rc.left + sz * 0.5
            } else {
                trail_rc.right - sz * 0.5
            };
            let cy = (trail_rc.top + trail_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                if rtl {
                    VectorIconId::ActionCollapse
                } else {
                    VectorIconId::UiChevronRight
                },
                RectF::new(cx - sz * 0.5, cy - sz * 0.5, cx + sz * 0.5, cy + sz * 0.5),
                palette.secondary_text,
                Some(1.5 * scale),
            );
        } else if row.checked {
            let sz = 14.0 * scale;
            let cx = if rtl {
                trail_rc.left + sz * 0.5
            } else {
                trail_rc.right - sz * 0.5
            };
            let cy = (trail_rc.top + trail_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionCheck,
                RectF::new(cx - sz * 0.5, cy - sz * 0.5, cx + sz * 0.5, cy + sz * 0.5),
                palette.accent,
                Some(1.8 * scale),
            );
        } else if !row.shortcut.is_empty() {
            draw_themed_text_d2d(
                gfx,
                rt,
                &row.shortcut,
                trail_rc,
                palette.muted_text,
                11.8 * scale,
                TextWeight::Medium,
                if rtl { TextAlign::Leading } else { TextAlign::Trailing },
                TextParaAlign::Center,
            );
        }
    }
}

fn dispatch_menu_action(pin_id: u64, action: MenuActionKind, anchor_screen: (i32, i32)) {
    match action {
        MenuActionKind::Separator => {}
        MenuActionKind::OpenSubmenu(kind) => {
            open_pin_standalone_submenu(pin_id, kind, anchor_screen.0, anchor_screen.1);
        }
        MenuActionKind::CopySelectedText => {
            let _ = copy_pin_ocr_or_image(pin_id);
        }
        MenuActionKind::ToggleGifPlayback => {
            let _ = toggle_pin_gif_playback(pin_id);
        }
        MenuActionKind::EditNote => handle_pin_f2_shortcut(pin_id),
        MenuActionKind::ToggleAlwaysOnTop => toggle_pin_always_on_top(pin_id),
        MenuActionKind::ToggleLock => toggle_pin_lock(pin_id),
        MenuActionKind::ToggleClickThrough => toggle_pin_click_through(pin_id),
        MenuActionKind::ToggleFold => toggle_pin_fold(pin_id),
        MenuActionKind::TranslateInPlace | MenuActionKind::RetranslateInPlace => {
            start_pin_inplace_translate(pin_id, None);
        }
        MenuActionKind::ExtractText => toggle_pin_ocr_mode(pin_id),
        MenuActionKind::StartTextReplace => start_pin_text_replace(pin_id),
        MenuActionKind::OpenOcrScriptPicker => {
            open_pin_standalone_submenu(
                pin_id,
                PinSubmenuKind::OcrScript,
                anchor_screen.0,
                anchor_screen.1,
            );
        }
        MenuActionKind::OpenTranslateTargetPicker => {
            open_pin_standalone_submenu(
                pin_id,
                PinSubmenuKind::TranslateTarget,
                anchor_screen.0,
                anchor_screen.1,
            );
        }
        MenuActionKind::OpenTranslateSettings => open_translate_settings_panel(),
        MenuActionKind::OpenPinSettings => {
            crate::capture::pin_windows::actions::open_pin_settings_panel()
        }
        MenuActionKind::ToggleTranslationOverlay => {
            let _ = toggle_pin_translation_overlay(pin_id);
        }
        MenuActionKind::CopyTranslatedText => {
            let _ = copy_pin_translated_text(pin_id);
        }
        MenuActionKind::SelectAllText => select_all_pin_ocr_text(pin_id),
        MenuActionKind::CopyAllText => {
            let _ = copy_all_pin_ocr_text(pin_id);
        }
        MenuActionKind::SetOcrScript(idx) => {
            if let Some(&(code, _, _)) = OCR_SCRIPT_OPTIONS.get(idx) {
                set_pin_ocr_script_mode(pin_id, code.to_string());
            }
        }
        MenuActionKind::SetTranslateTarget(idx) => {
            if let Some(&(code, _, _)) = TRANSLATE_TARGET_OPTIONS.get(idx) {
                let target = if code == "auto" {
                    let ui_lang = OverlayI18n::global().current_language();
                    if matches!(ui_lang, t3k_i18n::UiLanguage::EnUS) {
                        "en-US".to_string()
                    } else {
                        ui_lang.canonical_tag().to_string()
                    }
                } else {
                    code.to_string()
                };
                start_pin_inplace_translate(pin_id, Some(target));
            }
        }
        MenuActionKind::StartCropMode => start_pin_crop_mode(pin_id),
        MenuActionKind::PickPixelColor => {
            let sample_pt = pin_registry()
                .lock()
                .ok()
                .and_then(|r| {
                    let i = r.instances.get(&pin_id)?;
                    Some(
                        i.last_right_click_client_pt
                            .unwrap_or((i.rect.width() / 2, i.rect.height() / 2)),
                    )
                })
                .unwrap_or((0, 0));
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
            let _ = pick_pin_color_at_client_point(pin_id, sample_pt, shift);
        }
        MenuActionKind::SaveImage => save_pin_image_with_dialog(pin_id),
        MenuActionKind::CopyImage => {
            let _ = copy_pin_image_to_clipboard(pin_id);
        }
        MenuActionKind::ArrangeAll => arrange_all_pins(),
        MenuActionKind::MergeAllPinsToCollage => {
            let _ = merge_all_pins_to_collage();
        }
        MenuActionKind::UndoClosePin => {
            let _ = undo_close_last_pin();
        }
        MenuActionKind::ToggleHideAll => toggle_all_pins_visibility(),
        MenuActionKind::CloseOthers => close_other_pins_action(pin_id),
        MenuActionKind::CloseAll => close_all_pins(),
        MenuActionKind::ClosePin => {
            let _ = close_pin_window(pin_id);
        }
        MenuActionKind::RotateCw => rotate_pin_cw(pin_id),
        MenuActionKind::RotateCcw => rotate_pin_ccw(pin_id),
        MenuActionKind::FlipH => flip_pin_horizontal(pin_id),
        MenuActionKind::FlipV => flip_pin_vertical(pin_id),
        MenuActionKind::Grayscale => toggle_pin_grayscale(pin_id),
        MenuActionKind::Invert => toggle_pin_invert(pin_id),
        MenuActionKind::ResetScale => reset_pin_scale(pin_id),
        MenuActionKind::FitScreen => fit_pin_to_screen(pin_id),
        MenuActionKind::SetBorderStyle(style) => set_pin_border_style(pin_id, style),
        MenuActionKind::ToggleBorderlessPure => toggle_pin_border_chrome(pin_id),
        MenuActionKind::GroupAssign(gid) => assign_pin_to_group(pin_id, gid),
        MenuActionKind::GroupNew => {
            let _ = create_new_group_and_assign(pin_id);
        }
        MenuActionKind::GroupRemove => assign_pin_to_group(pin_id, 0),
        MenuActionKind::GroupAutoUngrouped => auto_group_ungrouped_pins(pin_id),
        MenuActionKind::GroupViewAll => set_global_group_filter(-1),
        MenuActionKind::GroupViewOnly(gid) => set_global_group_filter(gid),
        MenuActionKind::GroupArrangeCurrent(gid) => arrange_group_pins(gid),
        MenuActionKind::GroupRenameCurrent(gid) => {
            let popup_rc = RectI::from_xywh(anchor_screen.0, anchor_screen.1, 168, 30);
            super::group_bar::begin_group_inline_rename(gid, popup_rc);
        }
        MenuActionKind::GroupSetColorPreset(gid, slot) => {
            let hex = GROUP_PALETTE_HEXES[slot % GROUP_PALETTE_HEXES.len()];
            set_pin_group_color_preset(gid, hex.to_string());
        }
        MenuActionKind::GroupResetMeta(gid) => reset_pin_group_meta(gid),
        MenuActionKind::GroupDissolveCurrent(gid) => dissolve_pin_group(gid),
        MenuActionKind::GroupCloseCurrent(gid) => close_group_pins(gid),
        MenuActionKind::SetDblClick(act) => set_pin_double_click_action(pin_id, act),
    }
}

fn close_menu_for_pin(pin_id: u64) {
    let to_hide = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get_mut(&pin_id).map(|inst| {
            inst.context_menu.visible = false;
            inst.context_menu.standalone_kind = PinSubmenuKind::None;
            inst.context_menu.active_submenu.visible = false;
            inst.context_menu.active_submenu.kind = PinSubmenuKind::None;
            inst.context_menu.active_submenu.hovered_index = None;
            (inst.context_menu.hwnd_raw, inst.context_menu.submenu_hwnd_raw)
        })
    };
    if let Some((menu_raw, sub_raw)) = to_hide {
        hide_native_window(&format!("pin_menu_{pin_id}"), menu_raw);
        hide_native_window(&format!("pin_submenu_{pin_id}"), sub_raw);
    }
}

unsafe extern "system" fn pin_context_menu_wnd_proc(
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
                let meta = collect_pool_meta_locked(&reg);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let rows = build_root_rows_with_meta(inst, &meta);
                    let metrics = compute_root_layout(rows, ui_scale, rtl);
                    if inst.context_menu.dragging_slider {
                        let op = opacity_from_slider_x(
                            x,
                            metrics.slider_track_rect.left,
                            metrics.slider_track_rect.right,
                        );
                        inst.opacity = op;
                        drop(reg);
                        set_pin_opacity(pin_id, op);
                        let mut reg2 = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                        let meta2 = collect_pool_meta_locked(&reg2);
                        if let Some(inst2) = reg2.instances.get_mut(&pin_id) {
                            let _ = sync_pin_context_menu_with_meta(inst2, &meta2);
                        }
                        return LRESULT(0);
                    }
                    let hh = metrics
                        .header_rects
                        .iter()
                        .position(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
                    let hi = metrics.row_rects.iter().position(|(r, row)| {
                        !matches!(row.action, MenuActionKind::Separator)
                            && !row.disabled
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    });

                    let mut changed = false;
                    if inst.context_menu.hovered_header != hh {
                        inst.context_menu.hovered_header = hh;
                        changed = true;
                    }
                    if inst.context_menu.hovered_item != hi {
                        inst.context_menu.hovered_item = hi;
                        changed = true;
                        if let Some(row_idx) = hi
                            && let MenuActionKind::OpenSubmenu(kind) =
                                metrics.row_rects[row_idx].1.action
                        {
                            inst.context_menu.active_submenu.kind = kind;
                            inst.context_menu.active_submenu.visible = true;
                            inst.context_menu.active_submenu.hovered_index = None;
                            // 关键修复：使用根菜单真实 root_rect.top（而非翻转前的 screen_y）计算子菜单锚点 Y！
                            let root_top = if inst.context_menu.root_rect.is_valid() {
                                inst.context_menu.root_rect.top
                            } else {
                                inst.context_menu.screen_y
                            };
                            inst.context_menu.active_submenu.anchor_y =
                                root_top + metrics.row_rects[row_idx].0.top.round() as i32;
                        } else {
                            inst.context_menu.active_submenu.visible = false;
                            inst.context_menu.active_submenu.hovered_index = None;
                        }
                    }
                    if changed {
                        let _ = sync_pin_context_menu_with_meta(inst, &meta);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let meta = collect_pool_meta_locked(&reg);
                if let Some(inst) = reg.instances.get_mut(&pin_id)
                    && (inst.context_menu.hovered_header.is_some()
                        || inst.context_menu.hovered_item.is_some())
                {
                    // 仅清除头按钮悬停；若子菜单正展开且光标移向子菜单则保持父行高亮与子菜单开启
                    inst.context_menu.hovered_header = None;
                    if !inst.context_menu.active_submenu.visible {
                        inst.context_menu.hovered_item = None;
                    }
                    let _ = sync_pin_context_menu_with_meta(inst, &meta);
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

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let meta = collect_pool_meta_locked(&reg);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let rows = build_root_rows_with_meta(inst, &meta);
                    let metrics = compute_root_layout(rows, ui_scale, rtl);
                    let sr = metrics.slider_row_rect;
                    if x >= metrics.slider_track_rect.left - 8.0
                        && x <= metrics.slider_track_rect.right + 8.0
                        && y >= sr.top
                        && y <= sr.bottom
                    {
                        inst.context_menu.dragging_slider = true;
                        let op = opacity_from_slider_x(
                            x,
                            metrics.slider_track_rect.left,
                            metrics.slider_track_rect.right,
                        );
                        inst.opacity = op;
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                        drop(reg);
                        set_pin_opacity(pin_id, op);
                        let mut reg2 = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                        let meta2 = collect_pool_meta_locked(&reg2);
                        if let Some(inst2) = reg2.instances.get_mut(&pin_id) {
                            let _ = sync_pin_context_menu_with_meta(inst2, &meta2);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                enum ClickResult {
                    None,
                    SliderDone,
                    Header(usize),
                    Row(MenuActionKind),
                }
                let click_res = {
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let meta = collect_pool_meta_locked(&reg);
                    if let Some(inst) = reg.instances.get_mut(&pin_id) {
                        if inst.context_menu.dragging_slider {
                            inst.context_menu.dragging_slider = false;
                            ClickResult::SliderDone
                        } else {
                            let rows = build_root_rows_with_meta(inst, &meta);
                            let metrics = compute_root_layout(rows, ui_scale, rtl);
                            if let Some(hi) = metrics.header_rects.iter().position(|r| {
                                x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
                            }) {
                                ClickResult::Header(hi)
                            } else if let Some((_, row)) = metrics.row_rects.iter().find(|(r, row)| {
                                !matches!(row.action, MenuActionKind::Separator)
                                    && !row.disabled
                                    && x >= r.left
                                    && x <= r.right
                                    && y >= r.top
                                    && y <= r.bottom
                            }) {
                                ClickResult::Row(row.action)
                            } else {
                                ClickResult::None
                            }
                        }
                    } else {
                        ClickResult::None
                    }
                };

                match click_res {
                    ClickResult::SliderDone | ClickResult::None => {}
                    ClickResult::Header(idx) => {
                        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                        close_menu_for_pin(pin_id);
                        match idx {
                            0 => {
                                let _ = copy_pin_ocr_or_image(pin_id);
                            }
                            1 => handle_pin_edit_shortcut(pin_id),
                            2 => toggle_pin_ocr_mode(pin_id),
                            3 => {
                                if shift {
                                    rotate_pin_ccw(pin_id);
                                } else {
                                    rotate_pin_cw(pin_id);
                                }
                            }
                            4 => toggle_pin_invert(pin_id),
                            5 => save_pin_image_with_dialog(pin_id),
                            _ => {}
                        }
                    }
                    ClickResult::Row(MenuActionKind::OpenSubmenu(_)) => {}
                    ClickResult::Row(act) => {
                        close_menu_for_pin(pin_id);
                        dispatch_menu_action(pin_id, act, (pt.x, pt.y));
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                let step = if delta > 0 { 0.05 } else { -0.05 };
                let new_op = {
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get_mut(&pin_id).map(|inst| {
                        inst.opacity = (inst.opacity + step).clamp(0.10, 1.0);
                        inst.opacity
                    })
                };
                if let Some(op) = new_op {
                    set_pin_opacity(pin_id, op);
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let meta = collect_pool_meta_locked(&reg);
                    if let Some(inst) = reg.instances.get_mut(&pin_id) {
                        let _ = sync_pin_context_menu_with_meta(inst, &meta);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let next_hwnd = lparam.0;
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let sub_raw = pin_registry()
                        .try_lock()
                        .ok()
                        .and_then(|r| {
                            r.instances
                                .get(&pin_id)
                                .map(|i| i.context_menu.submenu_hwnd_raw)
                        })
                        .unwrap_or(0);
                    if next_hwnd == 0 || next_hwnd != sub_raw as isize {
                        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    }
                } else {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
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

unsafe extern "system" fn pin_context_submenu_wnd_proc(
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
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let meta = collect_pool_meta_locked(&reg);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let kind = inst.context_menu.active_submenu.kind;
                    let rows = build_submenu_rows_with_meta(inst, kind, &meta);
                    let metrics = compute_submenu_layout(rows, ui_scale);
                    let hi = metrics.row_rects.iter().position(|(r, row)| {
                        !matches!(row.action, MenuActionKind::Separator)
                            && !row.disabled
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    });
                    if inst.context_menu.active_submenu.hovered_index != hi {
                        inst.context_menu.active_submenu.hovered_index = hi;
                        // 关键修复：传入根菜单真实 root_rect（严禁传入 active_submenu.rect 导致划一行飞出屏幕！）
                        let parent_rc = inst.context_menu.root_rect;
                        let _ = sync_pin_context_submenu(inst, parent_rc, &meta);
                    }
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

                let picked = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let meta = collect_pool_meta_locked(&reg);
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let kind = inst.context_menu.active_submenu.kind;
                        let rows = build_submenu_rows_with_meta(inst, kind, &meta);
                        let metrics = compute_submenu_layout(rows, ui_scale);
                        metrics
                            .row_rects
                            .iter()
                            .find(|(r, row)| {
                                !matches!(row.action, MenuActionKind::Separator)
                                    && !row.disabled
                                    && x >= r.left
                                    && x <= r.right
                                    && y >= r.top
                                    && y <= r.bottom
                            })
                            .map(|(_, row)| row.action)
                    })
                };
                if let Some(act) = picked {
                    close_menu_for_pin(pin_id);
                    dispatch_menu_action(pin_id, act, (pt.x, pt.y));
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let next_hwnd = lparam.0;
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let (parent_raw, is_standalone) = pin_registry()
                        .try_lock()
                        .ok()
                        .and_then(|r| {
                            r.instances.get(&pin_id).map(|i| {
                                (
                                    i.context_menu.hwnd_raw,
                                    i.context_menu.standalone_kind != PinSubmenuKind::None,
                                )
                            })
                        })
                        .unwrap_or((0, false));
                    if is_standalone || next_hwnd == 0 || next_hwnd != parent_raw as isize {
                        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    }
                } else {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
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
    use t3k_capture_pin::{PinShortcutAction, resolve_pin_key_down};
    use t3k_graphics::{ImageBuf, PixelFormat};

    #[test]
    fn context_menu_root_decouples_always_on_top_lock_eliminates_l_conflict_and_includes_collage() {
        let img = ImageBuf::new_zeroed(32, 32, PixelFormat::Bgra8Straight).unwrap();
        let mut inst = build_pin_host_instance(
            77,
            RectI::from_xywh(100, 100, 32, 32),
            96,
            1.0,
            1.0,
            false,
            true,
            false,
            "2".to_string(),
            String::new(),
            "ctx_test".to_string(),
            img,
            OverlayThemeHub::global().current_floating_style(),
        );
        inst.always_on_top = false;
        let mut meta = MenuPoolMeta::from_counts([0, 1, 4, 0, 0, 0, 0]);
        meta.total_visible_pins = 3;
        meta.closed_recycle_count = 1;
        meta.hide_all_shortcut_text = "Ctrl+Alt+Shift+H".to_string();
        let rows = build_root_rows_with_meta(&inst, &meta);
        let top_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleAlwaysOnTop))
            .expect("ToggleAlwaysOnTop row");
        assert_eq!(top_row.shortcut, "P");
        assert!(!top_row.checked);

        // 消除 L 冲突：锁定项绝不标 L，穿透标 T
        let lock_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleLock))
            .expect("ToggleLock row");
        assert_eq!(lock_row.shortcut, "");
        assert!(lock_row.checked);

        let ct_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleClickThrough))
            .expect("ToggleClickThrough row");
        assert_eq!(ct_row.shortcut, "T");

        // 逆时针旋转 90° 标 L，与 policy.rs resolve_pin_key_down('L') 100% 统一
        let tr_rows = build_submenu_rows_with_meta(&inst, PinSubmenuKind::Transform, &meta);
        let ccw_row = tr_rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::RotateCcw))
            .expect("RotateCcw row");
        assert_eq!(ccw_row.shortcut, "L");
        assert_eq!(
            resolve_pin_key_down(b'L' as u16, false, false, false, false).action,
            PinShortcutAction::RotateCounterClockwise90
        );

        // 分组计数
        let group_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::OpenSubmenu(PinSubmenuKind::Group)))
            .expect("Group submenu row");
        assert_eq!(group_row.shortcut, "4");

        // 多贴图批量管理子菜单必须包含「合并全部贴图为拼图」，>=2 张时可用，<2 张时置灰
        let multi_rows = build_submenu_rows_with_meta(&inst, PinSubmenuKind::MultiPin, &meta);
        let collage_row = multi_rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::MergeAllPinsToCollage))
            .expect("MergeAllPinsToCollage row");
        assert!(!collage_row.disabled);

        let single_meta = MenuPoolMeta {
            total_visible_pins: 1,
            ..meta
        };
        let single_multi_rows =
            build_submenu_rows_with_meta(&inst, PinSubmenuKind::MultiPin, &single_meta);
        let collage_single = single_multi_rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::MergeAllPinsToCollage))
            .expect("MergeAllPinsToCollage row in single pin");
        assert!(collage_single.disabled);
    }

    #[test]
    fn submenu_hover_recompute_stays_anchored_to_root_rect_never_flies_offscreen() {
        let work = RectI::new(0, 0, 1920, 1040);
        // 模拟根菜单因靠近屏幕底部而向上翻转（screen_y=980，但真实 root_rect.top=520）
        let root_rect = RectI::from_xywh(600, 520, 318, 460);
        let anchor_y = root_rect.top + 220;

        let first = compute_submenu_screen_rect(root_rect, anchor_y, 256, 260, work, false);
        // 连续多次基于同一 root_rect + anchor_y 重新计算（模拟子菜单内划行悬停刷新）必须完全幂等零漂移
        let second = compute_submenu_screen_rect(root_rect, anchor_y, 256, 260, work, false);
        let third = compute_submenu_screen_rect(root_rect, anchor_y, 256, 260, work, false);

        assert_eq!(first, second);
        assert_eq!(second, third);
        assert_eq!(first.left, root_rect.right - 3);
        assert_eq!(first.top, anchor_y);
        assert!(work.contains_rect(first));
    }

    #[test]
    fn context_menu_includes_crop_color_pick_9_groups_governance_ocr_options_and_hide_hotkey() {
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let mut inst = build_pin_host_instance(
            88,
            RectI::from_xywh(100, 100, 64, 64),
            96,
            1.0,
            1.0,
            false,
            false,
            false,
            "8".to_string(),
            String::new(),
            String::new(),
            img,
            OverlayThemeHub::global().current_floating_style(),
        );
        inst.translate_state.translated_lines.push("Hello".to_string());

        let mut meta = MenuPoolMeta::from_counts([0, 1, 0, 0, 0, 0, 0]);
        meta.group_counts[8] = 2;
        meta.group_custom_names[8] = Some("设计评审".to_string());
        meta.group_has_customization[8] = true;
        meta.hide_all_shortcut_text = "Ctrl+Alt+Shift+H".to_string();

        // 1) Transform 子菜单包含局部裁剪 (K) 与取此处像素颜色 (C)
        let tf = build_submenu_rows_with_meta(&inst, PinSubmenuKind::Transform, &meta);
        assert!(tf.iter().any(|r| matches!(r.action, MenuActionKind::StartCropMode) && r.shortcut == "K"));
        assert!(tf.iter().any(|r| matches!(r.action, MenuActionKind::PickPixelColor) && r.shortcut == "C"));

        // 2) Group 子菜单覆盖 1..=9 组、重命名、换组色、重置分组元数据
        let grp = build_submenu_rows_with_meta(&inst, PinSubmenuKind::Group, &meta);
        assert!(grp.iter().any(|r| matches!(r.action, MenuActionKind::GroupAssign(9)) && r.shortcut == "Ctrl+9"));
        assert!(grp.iter().any(|r| matches!(r.action, MenuActionKind::GroupAssign(8)) && r.label.contains("设计评审")));
        assert!(grp.iter().any(|r| matches!(r.action, MenuActionKind::GroupRenameCurrent(8))));
        assert!(grp.iter().any(|r| matches!(r.action, MenuActionKind::OpenSubmenu(PinSubmenuKind::GroupColor))));
        assert!(grp.iter().any(|r| matches!(r.action, MenuActionKind::GroupResetMeta(8))));

        // 3) OcrAndTranslate 子菜单覆盖重译、源语切换、目标语切换、打开翻译设置
        let ocr = build_submenu_rows_with_meta(&inst, PinSubmenuKind::OcrAndTranslate, &meta);
        assert!(ocr.iter().any(|r| matches!(r.action, MenuActionKind::RetranslateInPlace) && !r.disabled));
        assert!(ocr.iter().any(|r| matches!(r.action, MenuActionKind::OpenOcrScriptPicker)));
        assert!(ocr.iter().any(|r| matches!(r.action, MenuActionKind::OpenTranslateTargetPicker)));
        assert!(ocr.iter().any(|r| matches!(r.action, MenuActionKind::OpenTranslateSettings)));

        // 4) MultiPin 子菜单「隐藏全部贴图」显示真实快捷键文案
        let multi = build_submenu_rows_with_meta(&inst, PinSubmenuKind::MultiPin, &meta);
        let hide_row = multi
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleHideAll))
            .expect("ToggleHideAll row");
        assert_eq!(hide_row.shortcut, "Ctrl+Alt+Shift+H");
    }
}
