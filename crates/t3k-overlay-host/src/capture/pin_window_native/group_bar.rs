//! 顶部居中贴图分组导览胶囊栏 (`pin_window_native/group_bar.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinGroupBarOverlay.cpp`：
//! - 创建 `Tools3000_PinGroupBarOverlay` 窗口后激活 `CS_DBLCLKS`，确保双击分组胶囊原位改名 100% 生效；
//! - 严守默认 `Off` 模式（绝不因建图/归组强行改为 `Always`）；
//! - 真正实现 `AutoPeek` 自动隐显（切组/建组瞬态唤醒 + 鼠标触顶热区唤醒 + 离开到期定时器自动收起）；
//! - 拦截 `SC_KEYMENU`/`SC_CONTEXTHELP`/`WM_HELP`。

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use t3k_capture_pin::GROUP_PALETTE_HEXES;
use t3k_graphics::{ButtonPillState, ColorF, RectF, RectI, draw_button_pill, parse_hex_color};
use t3k_window_manager::core::win_utils::to_wide;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, ES_AUTOHSCROLL, ES_LEFT, GWLP_USERDATA,
    GWLP_WNDPROC, GetCursorPos, GetWindowLongPtrW, GetWindowRect, IDC_ARROW, IDC_HAND, IsWindow,
    KillTimer, MoveWindow, PostMessageW, SW_HIDE, SW_SHOW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_TIMER, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

use super::note_popup::read_edit_text_direct;
use super::{
    CLASS_PIN_GROUP_BAR, enable_class_dblclks, filter_pin_window_sys_help, unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinGroupBarDisplayMode, arrange_all_pins, create_new_group_and_assign, dissolve_pin_group,
    pin_registry, query_work_area_for_rect, rename_pin_group, set_global_group_filter,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, ensure_class_registered, hide_native_window, make_backdrop_query,
    now_epoch_ms, query_primary_work_area,
    to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::studio_ocr::glass_tooltip::measure_themed_text_width_global;
use crate::theme_sync::{OverlayThemeHub, apply_overlay_rounded_corners};

const CLASS_GROUP_INLINE_EDIT_POPUP: &str = "Tools3000_PinGroupInlineEditPopup";
const WM_APP_DEFERRED_GROUP_BAR_D2D: u32 = 0x8000 + 0x252;
const TIMER_GROUP_AUTO_PEEK_ID: usize = 0x5B01;
const AUTO_PEEK_HOVER_HOLD_MS: u64 = 1200;

static ORIG_GROUP_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
static GROUP_EDIT_CHILD_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, Copy)]
pub(crate) enum GroupChipAction {
    Filter(i32),
    CreateNew,
    Arrange,
    RenameActive(i32),
    DissolveActive(i32),
}

#[derive(Clone)]
pub(crate) struct GroupChip {
    pub action: GroupChipAction,
    pub label: String,
    pub dot_color: Option<ColorF>,
    pub active: bool,
    pub rect: RectF,
}

/// 纯策略：判定 `Off / AutoPeek / Always` 三模式下分组栏当前是否应当可见（供逻辑与单元测试共用 SSOT）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn should_show_group_bar_for_mode(
    mode: PinGroupBarDisplayMode,
    eligible: bool,
    now_ms: u64,
    peek_until_ms: u64,
    cursor_over_bar: bool,
    cursor_in_top_hot_zone: bool,
    renaming_active: bool,
) -> bool {
    if !eligible {
        return false;
    }
    match mode {
        PinGroupBarDisplayMode::Off => false,
        PinGroupBarDisplayMode::Always => true,
        PinGroupBarDisplayMode::AutoPeek => {
            renaming_active || cursor_over_bar || cursor_in_top_hot_zone || now_ms < peek_until_ms
        }
    }
}

/// 判定光标是否落入当前显示器顶部 AutoPeek 触顶热区（顶部 8 DIP、中间 60% 水平带）。
pub(crate) fn is_cursor_in_top_peek_hot_zone(cursor: (i32, i32), work: RectI, ui_scale: f32) -> bool {
    let s = ui_scale.clamp(1.0, 4.0);
    let hot_h = (8.0 * s).round().max(6.0) as i32;
    let margin_x = ((work.width() as f32) * 0.20).round() as i32;
    cursor.0 >= work.left + margin_x
        && cursor.0 <= work.right - margin_x
        && cursor.1 >= work.top
        && cursor.1 <= work.top + hot_h
}

pub(crate) fn layout_group_bar_chips(
    mut chips: Vec<GroupChip>,
    scale: f32,
    rtl: bool,
) -> (Vec<GroupChip>, i32, i32) {
    let pad_x = (8.0 * scale).round();
    let pad_y = (5.0 * scale).round();
    let gap = (5.0 * scale).round();
    let chip_h = (26.0 * scale).round();
    let mut x = pad_x;
    for c in &mut chips {
        let dot_extra = if c.dot_color.is_some() {
            14.0 * scale
        } else {
            0.0
        };
        let text_w = measure_themed_text_width_global(
            &c.label,
            12.0 * scale,
            if c.active {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            None,
            true,
            true,
        );
        let cw = (text_w + 18.0 * scale + dot_extra).max(52.0 * scale).round();
        c.rect = RectF::new(x, pad_y, x + cw, pad_y + chip_h);
        x += cw + gap;
    }
    let total_w = (x - gap + pad_x).round() as i32;
    let total_h = (chip_h + pad_y * 2.0).round() as i32;
    if rtl {
        let fw = total_w as f32;
        for c in &mut chips {
            c.rect = RectF::new(fw - c.rect.right, c.rect.top, fw - c.rect.left, c.rect.bottom);
        }
    }
    (chips, total_w, total_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_group_bar_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    bar_w: f32,
    bar_h: f32,
    ui_scale: f32,
    rtl: bool,
    chips: &[GroupChip],
    hovered_chip: Option<usize>,
) {
    draw_themed_card_with_backdrop_d2d(rt, bar_w, bar_h, 10.0 * ui_scale, palette, style, bg_ctx);
    for (idx, chip) in chips.iter().enumerate() {
        draw_button_pill(
            rt,
            chip.rect,
            7.0 * ui_scale,
            &ButtonPillState {
                is_hovered: hovered_chip == Some(idx),
                is_active: chip.active,
                is_danger: false,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let mut text_rc = chip.rect;
        if let Some(dot) = chip.dot_color {
            let cx = if rtl {
                chip.rect.right - 10.0 * ui_scale
            } else {
                chip.rect.left + 10.0 * ui_scale
            };
            let cy = (chip.rect.top + chip.rect.bottom) * 0.5;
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
            if rtl {
                text_rc.right -= 12.0 * ui_scale;
            } else {
                text_rc.left += 12.0 * ui_scale;
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &chip.label,
            text_rc,
            if chip.active {
                palette.accent
            } else {
                palette.primary_text
            },
            12.0 * ui_scale,
            if chip.active {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

/// 触发 `AutoPeek` 瞬态唤醒（如切组/归组后浮现 2.6 秒，若当前为 `Off` 则完全保持隐藏）。
pub fn trigger_global_group_bar_transient_peek(duration_ms: u64) {
    let clamped = duration_ms.clamp(800, 10_000);
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.ensure_group_bar_mode_loaded();
    if reg.global_group_bar.mode == PinGroupBarDisplayMode::AutoPeek {
        let target = now_epoch_ms().saturating_add(clamped);
        reg.global_group_bar.peek_until_ms = reg.global_group_bar.peek_until_ms.max(target);
    }
}

fn compute_global_group_bar_chips(
    scale: f32,
    rtl: bool,
    work: RectI,
) -> (bool, bool, PinGroupBarDisplayMode, i32, Vec<GroupChip>, i32, i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.ensure_group_bar_mode_loaded();
    let total = reg.instances.len();
    let mut ungrouped = 0usize;
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for inst in reg.instances.values() {
        if let Ok(g) = inst.group_id.parse::<i32>()
            && g > 0
        {
            *counts.entry(g).or_insert(0) += 1;
        } else {
            ungrouped += 1;
        }
    }
    let has_grouped = !counts.is_empty();
    let active_filter = reg.global_group_bar.active_filter;
    let mode = reg.global_group_bar.mode;
    let eligible = !reg.all_hidden_flag && total > 0 && (has_grouped || active_filter != -1);

    let now = now_epoch_ms();
    let mut cursor_over_bar = false;
    let mut cursor_in_hot_zone = false;
    let mut pt = POINT::default();
    if mode == PinGroupBarDisplayMode::AutoPeek
        && eligible
        && unsafe { GetCursorPos(&mut pt) }.is_ok()
    {
        if reg.global_group_bar.visible && reg.global_group_bar.hwnd_raw != 0 {
            let mut wr = RECT::default();
            if unsafe {
                GetWindowRect(
                    HWND(reg.global_group_bar.hwnd_raw as *mut c_void),
                    &mut wr,
                )
            }
            .is_ok()
            {
                let pad = (10.0 * scale).round() as i32;
                if pt.x >= wr.left - pad
                    && pt.x <= wr.right + pad
                    && pt.y >= wr.top - pad
                    && pt.y <= wr.bottom + pad
                {
                    cursor_over_bar = true;
                    reg.global_group_bar.peek_until_ms = reg
                        .global_group_bar
                        .peek_until_ms
                        .max(now.saturating_add(AUTO_PEEK_HOVER_HOLD_MS));
                }
            }
        }
        if !cursor_over_bar && is_cursor_in_top_peek_hot_zone((pt.x, pt.y), work, scale) {
            cursor_in_hot_zone = true;
            reg.global_group_bar.peek_until_ms = reg
                .global_group_bar
                .peek_until_ms
                .max(now.saturating_add(1800));
        }
    }

    let renaming_active = reg.global_group_bar.renaming_group_id.is_some();
    let visible = should_show_group_bar_for_mode(
        mode,
        eligible,
        now,
        reg.global_group_bar.peek_until_ms,
        cursor_over_bar,
        cursor_in_hot_zone,
        renaming_active,
    );
    if !visible {
        return (eligible, false, mode, active_filter, Vec::new(), 0, 0);
    }

    let i18n = OverlayI18n::global();
    let mut chips = Vec::new();
    chips.push(GroupChip {
        action: GroupChipAction::Filter(-1),
        label: format!("{} ({total})", i18n.tr("全部", "All")),
        dot_color: None,
        active: active_filter == -1,
        rect: RectF::default(),
    });
    for (&gid, &cnt) in &counts {
        let g_str = gid.to_string();
        let custom_name = reg
            .group_manager
            .custom_meta
            .get(&gid)
            .and_then(|m| m.custom_name.clone())
            .filter(|s| !s.is_empty());
        let base_name =
            custom_name.unwrap_or_else(|| i18n.tr_fmt("{0}组", "Group {0}", &[&g_str]));
        let dot = parse_hex_color(GROUP_PALETTE_HEXES[((gid - 1) as usize) % GROUP_PALETTE_HEXES.len()]);
        chips.push(GroupChip {
            action: GroupChipAction::Filter(gid),
            label: format!("{base_name} ({cnt})"),
            dot_color: dot,
            active: active_filter == gid,
            rect: RectF::default(),
        });
    }
    if ungrouped > 0 {
        chips.push(GroupChip {
            action: GroupChipAction::Filter(0),
            label: format!("{} ({ungrouped})", i18n.tr("未分组", "Ungrouped")),
            dot_color: Some(ColorF::from_hex(0x64748B, 1.0)),
            active: active_filter == 0,
            rect: RectF::default(),
        });
    }
    chips.push(GroupChip {
        action: GroupChipAction::CreateNew,
        label: i18n.tr("+ 新组", "+ Group"),
        dot_color: None,
        active: false,
        rect: RectF::default(),
    });
    chips.push(GroupChip {
        action: GroupChipAction::Arrange,
        label: i18n.tr("整理本组", "Arrange"),
        dot_color: None,
        active: false,
        rect: RectF::default(),
    });
    if active_filter >= 1 {
        chips.push(GroupChip {
            action: GroupChipAction::RenameActive(active_filter),
            label: i18n.tr("改名", "Rename"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        });
        chips.push(GroupChip {
            action: GroupChipAction::DissolveActive(active_filter),
            label: i18n.tr("解散本组 (保留贴图)", "Ungroup (Keep Pins)"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        });
    }
    drop(reg);

    let (chips, total_w, total_h) = layout_group_bar_chips(chips, scale, rtl);
    (eligible, true, mode, active_filter, chips, total_w, total_h)
}

pub fn refresh_global_group_bar_window() {
    refresh_global_group_bar_window_ex(true);
}

pub fn refresh_global_group_bar_window_ex(capture_backdrop: bool) {
    refresh_global_group_bar_window_inner(capture_backdrop, false);
}

pub fn refresh_global_group_bar_window_fast() {
    refresh_global_group_bar_window_inner(false, true);
}

fn sync_auto_peek_timer(hwnd: HWND, enable: bool) {
    if hwnd.is_invalid() || hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        if enable {
            let _ = SetTimer(Some(hwnd), TIMER_GROUP_AUTO_PEEK_ID, 120, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_GROUP_AUTO_PEEK_ID);
        }
    }
}

fn refresh_global_group_bar_window_inner(capture_backdrop: bool, defer_d2d: bool) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.ensure_group_bar_mode_loaded();
        if reg.global_group_bar.mode == PinGroupBarDisplayMode::Off
            && reg.global_group_bar.hwnd_raw == 0
        {
            reg.global_group_bar.visible = false;
            return;
        }
    }
    let work = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .values()
            .find(|inst| !inst.all_hidden)
            .map(|inst| query_work_area_for_rect(inst.rect))
    }
    .unwrap_or_else(|| {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1))
        } else {
            query_primary_work_area()
        }
    });
    let ui_scale =
        compute_effective_ui_scale_for_point((work.left + work.width() / 2, work.top + 20))
            .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let (eligible, visible, mode, _active_filter, chips, bar_w, bar_h) =
        compute_global_group_bar_chips(ui_scale, rtl, work);

    let (mut hwnd_raw, hovered_chip) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.visible = visible;
        (reg.global_group_bar.hwnd_raw, reg.global_group_bar.hovered_chip)
    };

    if !visible || bar_w <= 0 || bar_h <= 0 {
        hide_native_window("pin_global_group_bar", hwnd_raw);
        // AutoPeek 模式在仍有符合条件的分组贴图时保持隐藏宿主的 120ms 顶边热区巡检定时器
        if mode == PinGroupBarDisplayMode::AutoPeek && eligible {
            if hwnd_raw == 0 {
                let dummy = RectI::from_xywh(work.left + work.width() / 2, work.top + 10, 120, 36);
                if let Ok(hw) = crate::dcomp_surface::ensure_dcomp_popup_window(
                    &mut hwnd_raw,
                    CLASS_PIN_GROUP_BAR,
                    "Tools3000 Pin Group",
                    Some(pin_global_group_bar_wnd_proc),
                    IDC_HAND,
                    dummy,
                    false,
                    true,
                    false,
                    0,
                ) {
                    enable_class_dblclks(hw);
                    if let Ok(mut reg) = pin_registry().lock() {
                        reg.global_group_bar.hwnd_raw = hwnd_raw;
                    }
                    hide_native_window("pin_global_group_bar", hwnd_raw);
                    sync_auto_peek_timer(hw, true);
                }
            } else {
                sync_auto_peek_timer(HWND(hwnd_raw as *mut c_void), true);
            }
        } else if hwnd_raw != 0 {
            sync_auto_peek_timer(HWND(hwnd_raw as *mut c_void), false);
        }
        return;
    }

    let x = work.left + (work.width() - bar_w) / 2;
    let y = work.top + 10;
    let bar_rect = RectI::from_xywh(x, y, bar_w, bar_h);
    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let Ok(hwnd) = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut hwnd_raw,
        CLASS_PIN_GROUP_BAR,
        "Tools3000 Pin Group",
        Some(pin_global_group_bar_wnd_proc),
        IDC_HAND,
        bar_rect,
        false,
        true,
        hide_assist,
        0,
    ) else {
        return;
    };
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    enable_class_dblclks(hwnd);
    sync_auto_peek_timer(hwnd, mode == PinGroupBarDisplayMode::AutoPeek);
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.hwnd_raw = hwnd_raw;
        reg.global_group_bar.rect = bar_rect;
    }

    if defer_d2d {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_GROUP_BAR_D2D, WPARAM(0), LPARAM(0));
        }
        return;
    }

    let snap = OverlayThemeHub::global().snapshot();
    let bq = if capture_backdrop {
        Some(make_backdrop_query(bar_rect, &snap))
    } else {
        None
    };
    let _ = crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        "pin_global_group_bar",
        hwnd,
        bar_rect,
        10,
        248,
        true,
        Some(true),
        bq.as_ref(),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_group_bar_scene_d2d(
                gfx,
                rt,
                palette,
                style,
                bg_ctx,
                bar_w as f32,
                bar_h as f32,
                ui_scale,
                rtl,
                &chips,
                hovered_chip,
            );
        },
    );
}

/// 供 `show_group_bar` 兼容入口同步单组胶囊 `Tools3000_PinGroupBarOverlay`。
pub fn sync_pin_group_bar_window(
    hwnd_raw: &mut usize,
    group_id: &str,
    member_count: usize,
    bar_rect: RectI,
    visible: bool,
) -> Result<(), String> {
    if !visible {
        hide_native_window(&format!("pin_group_{group_id}"), *hwnd_raw);
        return Ok(());
    }
    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
        hwnd_raw,
        CLASS_PIN_GROUP_BAR,
        "Tools3000 Pin Group",
        Some(pin_global_group_bar_wnd_proc),
        IDC_ARROW,
        bar_rect,
        false,
        true,
        hide_assist,
        0,
    )?;
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    enable_class_dblclks(hwnd);
    let rtl = OverlayI18n::global().is_rtl();
    let title = OverlayI18n::global().tr_fmt(
        "第 {0} 组 ({1})",
        "Group {0} ({1})",
        &[group_id, &member_count.to_string()],
    );
    let ui_scale = compute_effective_ui_scale_for_point((
        bar_rect.left + bar_rect.width() / 2,
        bar_rect.top + bar_rect.height() / 2,
    ))
    .clamp(1.0, 2.5);
    crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        &format!("pin_group_{group_id}"),
        hwnd,
        bar_rect,
        (8.0 * ui_scale).round() as i32,
        245,
        true,
        Some(true),
        None,
        |gfx, rt, palette, style, bg_ctx| {
            let w = bar_rect.width().max(1) as f32;
            let h = bar_rect.height().max(1) as f32;
            draw_themed_card_with_backdrop_d2d(rt, w, h, 8.0 * ui_scale, palette, style, bg_ctx);
            draw_themed_text_d2d(
                gfx,
                rt,
                &title,
                RectF::new(
                    10.0 * ui_scale,
                    2.0 * ui_scale,
                    (w - 10.0 * ui_scale).max(16.0),
                    (h - 2.0 * ui_scale).max(12.0),
                ),
                palette.accent,
                12.0 * ui_scale,
                TextWeight::SemiBold,
                if rtl {
                    TextAlign::Trailing
                } else {
                    TextAlign::Leading
                },
                TextParaAlign::Center,
            );
        },
    )
}

/// 在顶部导览栏原位打开分组重命名输入窗。
pub fn begin_group_inline_rename(group_id: i32, chip_screen_rect: RectI) {
    let Ok(hinst) = ensure_class_registered(
        CLASS_GROUP_INLINE_EDIT_POPUP,
        Some(pin_group_inline_edit_wnd_proc),
        IDC_ARROW,
    ) else {
        return;
    };
    let existing = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.renaming_group_id = Some(group_id);
        reg.global_group_bar.edit_popup_hwnd_raw
    };
    let w = chip_screen_rect.width().max(120);
    let h = chip_screen_rect.height().max(28);
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = MoveWindow(hw, chip_screen_rect.left, chip_screen_rect.top, w, h, true);
        }
        hw
    } else {
        let cls_w = to_wide_null(CLASS_GROUP_INLINE_EDIT_POPUP);
        let title_w = to_wide_null("Tools3000 Group Rename");
        let Ok(created) = (unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                chip_screen_rect.left,
                chip_screen_rect.top,
                w,
                h,
                None,
                None,
                Some(hinst),
                None,
            )
        }) else {
            return;
        };
        if let Ok(mut reg) = pin_registry().lock() {
            reg.global_group_bar.edit_popup_hwnd_raw = created.0 as usize;
        }
        created
    };
    let _ = apply_overlay_rounded_corners(hwnd, w, h, 6);

    let init_name = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.group_manager
            .custom_meta
            .get(&group_id)
            .and_then(|m| m.custom_name.clone())
            .unwrap_or_default()
    };

    let mut edit = HWND(GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire) as *mut c_void);
    if edit.0.is_null() {
        let cls_w = to_wide("EDIT");
        let init_w = to_wide(&init_name);
        if let Ok(eh) = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(init_w.as_ptr()),
                WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32),
                ),
                4,
                3,
                (w - 8).max(60),
                (h - 6).max(20),
                Some(hwnd),
                None,
                None,
                None,
            )
        } {
            let prev = unsafe {
                SetWindowLongPtrW(
                    eh,
                    GWLP_WNDPROC,
                    pin_group_edit_subclass_proc as *const () as isize,
                )
            };
            if ORIG_GROUP_EDIT_PROC.load(Ordering::Acquire) == 0 && prev != 0 {
                ORIG_GROUP_EDIT_PROC.store(prev, Ordering::Release);
            }
            unsafe {
                SetWindowLongPtrW(eh, GWLP_USERDATA, hwnd.0 as isize);
            }
            GROUP_EDIT_CHILD_HWND.store(eh.0 as isize, Ordering::Release);
            edit = eh;
        }
    } else {
        let wide = to_wide(&init_name);
        unsafe {
            let _ = MoveWindow(edit, 4, 3, (w - 8).max(60), (h - 6).max(20), true);
            let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
        }
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if !edit.0.is_null() {
            let _ = SetFocus(Some(edit));
            let _ = PostMessageW(Some(edit), EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
    }
}

unsafe extern "system" fn pin_global_group_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_APP_DEFERRED_GROUP_BAR_D2D => {
            refresh_global_group_bar_window_ex(false);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_GROUP_AUTO_PEEK_ID {
                refresh_global_group_bar_window_ex(false);
            }
            LRESULT(0)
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
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let work = query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1));
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, _, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl, work);
            let hit = chips.iter().position(|c| {
                x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom
            });
            let changed = {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if reg.global_group_bar.hovered_chip != hit {
                    reg.global_group_bar.hovered_chip = hit;
                    true
                } else {
                    false
                }
            };
            if changed {
                refresh_global_group_bar_window();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if reg.global_group_bar.hovered_chip.is_some() {
                    reg.global_group_bar.hovered_chip = None;
                    true
                } else {
                    false
                }
            };
            if changed {
                refresh_global_group_bar_window();
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let work = query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1));
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, _, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl, work);
            let bar_rc = {
                pin_registry()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .global_group_bar
                    .rect
            };
            if let Some(chip) = chips.iter().find(|c| {
                x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom
            }) && let GroupChipAction::Filter(gid) = chip.action
                && gid >= 1
            {
                let chip_screen = RectI::new(
                    bar_rc.left + chip.rect.left.round() as i32,
                    bar_rc.top + chip.rect.top.round() as i32,
                    bar_rc.left + chip.rect.right.round() as i32,
                    bar_rc.top + chip.rect.bottom.round() as i32,
                );
                begin_group_inline_rename(gid, chip_screen);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let work = query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1));
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, _, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl, work);
            let bar_rc = {
                pin_registry()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .global_group_bar
                    .rect
            };
            if let Some(chip) = chips.iter().find(|c| {
                x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom
            }) {
                match chip.action {
                    GroupChipAction::Filter(gid) => set_global_group_filter(gid),
                    GroupChipAction::CreateNew => {
                        let first_id = {
                            pin_registry()
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .instances
                                .keys()
                                .copied()
                                .next()
                        };
                        if let Some(pid) = first_id {
                            let _ = create_new_group_and_assign(pid);
                        }
                    }
                    GroupChipAction::Arrange => arrange_all_pins(),
                    GroupChipAction::RenameActive(gid) => {
                        let chip_screen = RectI::new(
                            bar_rc.left + chip.rect.left.round() as i32,
                            bar_rc.top + chip.rect.top.round() as i32,
                            bar_rc.left + chip.rect.right.round() as i32,
                            bar_rc.top + chip.rect.bottom.round() as i32,
                        );
                        begin_group_inline_rename(gid, chip_screen);
                    }
                    GroupChipAction::DissolveActive(gid) => dissolve_pin_group(gid),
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
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_GROUP_AUTO_PEEK_ID);
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_group_inline_edit_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let child = GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire);
                if lparam.0 != child {
                    commit_group_inline_rename(hwnd, true);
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
            GROUP_EDIT_CHILD_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_group_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN || msg == WM_CHAR {
        let vk = wparam.0 as u16;
        let parent = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void);
        if vk == VK_RETURN.0 {
            if msg == WM_KEYDOWN {
                commit_group_inline_rename(parent, true);
            }
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            if msg == WM_KEYDOWN {
                commit_group_inline_rename(parent, false);
            }
            return LRESULT(0);
        }
    }
    let orig = ORIG_GROUP_EDIT_PROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(orig) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

fn commit_group_inline_rename(popup_hwnd: HWND, save: bool) {
    let gid_opt = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.renaming_group_id.take()
    };
    let child_raw = GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire);
    if save && let Some(gid) = gid_opt && child_raw != 0 {
        let text = read_edit_text_direct(HWND(child_raw as *mut c_void));
        rename_pin_group(gid, text);
    }
    if !popup_hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(popup_hwnd, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::{
        assign_pin_to_group, close_all_pins, create_pin_from_image, set_global_group_bar_mode,
    };
    use t3k_graphics::{ImageBuf, PixelFormat};
    use windows::Win32::UI::WindowsAndMessaging::{CS_DBLCLKS, GCL_STYLE, GetClassLongPtrW};

    #[test]
    fn group_bar_auto_peek_visibility_and_default_off_policy() {
        // Off 恒隐
        assert!(!should_show_group_bar_for_mode(
            PinGroupBarDisplayMode::Off,
            true,
            1000,
            5000,
            true,
            true,
            true
        ));
        // Always 有分组即显
        assert!(should_show_group_bar_for_mode(
            PinGroupBarDisplayMode::Always,
            true,
            1000,
            0,
            false,
            false,
            false
        ));
        // AutoPeek：未触顶未悬停且超时必须自动隐藏
        assert!(!should_show_group_bar_for_mode(
            PinGroupBarDisplayMode::AutoPeek,
            true,
            3000,
            2000,
            false,
            false,
            false
        ));
        // AutoPeek：瞬态唤醒期内 / 悬停栏上 / 触顶热区均显
        assert!(should_show_group_bar_for_mode(
            PinGroupBarDisplayMode::AutoPeek,
            true,
            1000,
            2600,
            false,
            false,
            false
        ));
        assert!(should_show_group_bar_for_mode(
            PinGroupBarDisplayMode::AutoPeek,
            true,
            5000,
            2000,
            false,
            true,
            false
        ));
        let work = RectI::new(0, 0, 1920, 1040);
        assert!(is_cursor_in_top_peek_hot_zone((960, 4), work, 1.0));
        assert!(!is_cursor_in_top_peek_hot_zone((960, 40), work, 1.0));
    }

    #[test]
    fn group_bar_stays_off_by_default_and_activates_cs_dblclks_when_shown() {
        let _ui = crate::native_win::lock_test_ui();
        close_all_pins();
        set_global_group_bar_mode(PinGroupBarDisplayMode::Off);
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                close_all_pins();
                set_global_group_bar_mode(PinGroupBarDisplayMode::Off);
            }
        }
        let _c = Cleanup;

        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let pid = create_pin_from_image(
            None,
            img,
            RectI::from_xywh(120, 120, 64, 64),
            String::new(),
            String::new(),
            false,
        )
        .unwrap();
        // 归组不得擅自将 Off 改写成 Always
        assign_pin_to_group(pid, 1);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            assert_eq!(reg.global_group_bar.mode, PinGroupBarDisplayMode::Off);
            assert!(!reg.global_group_bar.visible);
        }

        // 切至 Always 后窗口必启用 CS_DBLCLKS 支持双击改名
        set_global_group_bar_mode(PinGroupBarDisplayMode::Always);
        let hwnd_raw = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            assert!(reg.global_group_bar.visible);
            reg.global_group_bar.hwnd_raw
        };
        assert_ne!(hwnd_raw, 0);
        let cls_style =
            unsafe { GetClassLongPtrW(HWND(hwnd_raw as *mut c_void), GCL_STYLE) } as u32;
        assert_ne!(
            cls_style & CS_DBLCLKS.0,
            0,
            "PinGroupBarOverlay class must have CS_DBLCLKS for double-click rename"
        );
    }
}
